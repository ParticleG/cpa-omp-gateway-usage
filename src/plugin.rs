use std::borrow::Cow;
use std::sync::{Arc, Mutex, MutexGuard};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::usage::{Config, UsageClient};

const PROVIDER: &str = "omp-gateway";
const ENCODING_FALLBACK: &[u8] =
    br#"{"ok":false,"error":{"code":"encoding_error","message":"cannot encode plugin response"}}"#;

struct Runtime {
    config: Config,
    client: UsageClient,
}

pub(crate) struct Plugin {
    state: Mutex<Option<Arc<Runtime>>>,
}

impl Plugin {
    pub(crate) const fn new() -> Self {
        Self {
            state: Mutex::new(None),
        }
    }

    pub(crate) fn dispatch(&self, method: &str, raw: &[u8]) -> Vec<u8> {
        match self.handle(method, raw) {
            Ok(result) => encode_envelope(Envelope {
                ok: true,
                result: Some(result),
                error: None,
            }),
            Err(message) => encode_envelope(Envelope {
                ok: false,
                result: None,
                error: Some(RpcError {
                    code: "plugin_error",
                    message: &message,
                }),
            }),
        }
    }

    pub(crate) fn shutdown(&self) {
        let mut state = self.state();
        let _ = state.take();
    }

    fn handle(&self, method: &str, raw: &[u8]) -> Result<Value, Cow<'static, str>> {
        match method {
            "plugin.register" | "plugin.reconfigure" => Ok(self.configure(raw)?),
            "quota.identifier" => Ok(json!({"identifier": PROVIDER})),
            "quota.describe" => Ok(json!({
                "supported_providers": [PROVIDER],
                "display_name": "OMP Gateway Usage",
                "supports_reset": false
            })),
            "quota.fetch" => {
                validate_credential(raw)?;
                let runtime = self.snapshot().ok_or("Gateway is not configured")?;
                Ok(runtime.client.fetch(&runtime.config)?)
            }
            "quota.reset" => Ok(json!({"success": false, "message": "Quota is read-only"})),
            _ => Err("unsupported plugin method".into()),
        }
    }

    fn configure(&self, raw: &[u8]) -> Result<Value, &'static str> {
        let (schema_version, config_yaml) = parse_registration(raw)?;
        if schema_version < 6 {
            return Err("plugin requires CPA RPC schema 6 or later");
        }
        let config = Config::from_yaml(config_yaml.as_deref().unwrap_or(&[]))?;
        // Validation completed before this point, so a rejected reconfiguration never
        // replaces the last usable configuration or its pooled client.
        let mut state = self.state();
        let client = state
            .as_ref()
            .map_or_else(UsageClient::new, |runtime| runtime.client.clone());
        *state = Some(Arc::new(Runtime { config, client }));
        drop(state);
        Ok(registration_metadata())
    }

    fn state(&self) -> MutexGuard<'_, Option<Arc<Runtime>>> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn snapshot(&self) -> Option<Arc<Runtime>> {
        self.state().as_ref().cloned()
    }
}

#[derive(Serialize)]
struct Envelope<'a> {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<RpcError<'a>>,
}

#[derive(Serialize)]
struct RpcError<'a> {
    code: &'static str,
    message: &'a str,
}

fn encode_envelope(envelope: Envelope<'_>) -> Vec<u8> {
    serde_json::to_vec(&envelope).unwrap_or_else(|_| ENCODING_FALLBACK.to_vec())
}

#[derive(Default, Deserialize)]
struct Registration<'a> {
    #[serde(default)]
    schema_version: u32,
    #[serde(borrow)]
    config_yaml: Option<&'a str>,
}

fn parse_registration(raw: &[u8]) -> Result<(u32, Option<Vec<u8>>), &'static str> {
    const INVALID: &str = "invalid plugin configuration envelope";
    let request: Option<Registration<'_>> = serde_json::from_slice(raw).map_err(|_| INVALID)?;
    let request = request.unwrap_or_default();
    let yaml = request
        .config_yaml
        .map(|encoded| STANDARD.decode(encoded))
        .transpose()
        .map_err(|_| INVALID)?;
    Ok((request.schema_version, yaml))
}

#[derive(Deserialize)]
struct QuotaRequest<'a> {
    auth_index: &'a str,
    provider: &'a str,
    #[serde(borrow)]
    metadata: Credential<'a>,
}

#[derive(Deserialize)]
struct Credential<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    gateway_id: &'a str,
    #[serde(default)]
    disabled: bool,
}

// CPA's explicit plugin route accepts an arbitrary auth_index. Only a matching
// file can select this Gateway; connection details always come from server config.
fn validate_credential(raw: &[u8]) -> Result<(), &'static str> {
    const INVALID: &str = "Expected an enabled omp-gateway credential with gateway_id default";
    let request: QuotaRequest<'_> = serde_json::from_slice(raw).map_err(|_| INVALID)?;
    if request.auth_index.trim().is_empty()
        || request.provider != PROVIDER
        || request.metadata.kind != PROVIDER
        || request.metadata.gateway_id != "default"
        || request.metadata.disabled
    {
        return Err(INVALID);
    }
    Ok(())
}

fn registration_metadata() -> Value {
    json!({
        "schema_version": 6,
        "metadata": {
            "Name": "OMP Gateway Usage",
            "Version": crate::VERSION,
            "Author": "ParticleG",
            "GitHubRepository": "https://github.com/ParticleG/cpa-omp-gateway-usage",
            "ConfigFields": [
                {
                    "Name": "gateway_url",
                    "Type": "string",
                    "Description": "Private OMP Gateway origin; no credentials or path."
                },
                {
                    "Name": "token_file",
                    "Type": "string",
                    "Description": "Read-only server-side file containing the Gateway main token."
                }
            ]
        },
        "capabilities": {"quota_provider": true}
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn configuration_yaml(gateway_url: &str) -> String {
        let token_file = std::env::temp_dir().join("omp-gateway-usage-test.token");
        serde_yaml_ng::to_string(&json!({
            "gateway_url": gateway_url,
            "token_file": token_file.to_str().expect("UTF-8 temporary path"),
        }))
        .expect("configuration YAML")
    }

    fn registration(yaml: &str, schema_version: u32) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "config_yaml": STANDARD.encode(yaml),
            "schema_version": schema_version,
        }))
        .expect("registration request")
    }

    fn envelope(plugin: &Plugin, method: &str, raw: &[u8]) -> Value {
        serde_json::from_slice(&plugin.dispatch(method, raw)).expect("JSON envelope")
    }

    #[test]
    fn rejected_registration_does_not_install_configuration_or_echo_input() {
        let plugin = Plugin::new();
        let config = configuration_yaml("http://127.0.0.1:9");
        for request in [
            registration(&config, 5),
            br#"{"config_yaml":"secret-sentinel!","schema_version":6}"#.to_vec(),
            br#"{"schema_version":"secret-sentinel"}"#.to_vec(),
        ] {
            let response = envelope(&plugin, "plugin.register", &request);
            assert_eq!(response["ok"], false);
            assert_eq!(response["error"]["code"], "plugin_error");
            assert!(response.get("result").is_none());
            assert!(!response.to_string().contains("secret-sentinel"));
            assert!(plugin.snapshot().is_none());
        }
    }

    #[test]
    fn rejected_reconfiguration_preserves_the_last_valid_configuration() {
        let plugin = Plugin::new();
        let config = configuration_yaml("http://127.0.0.1:9");
        assert_eq!(
            envelope(&plugin, "plugin.register", &registration(&config, 6))["ok"],
            true
        );
        let before = plugin.snapshot().expect("configured plugin");
        for invalid in [
            configuration_yaml("https://user:password@example.test"),
            "gateway_url: [unterminated".to_owned(),
        ] {
            let response = envelope(&plugin, "plugin.reconfigure", &registration(&invalid, 7));
            assert_eq!(response["ok"], false);
            let after = plugin.snapshot().expect("previous configuration retained");
            assert_eq!(after.config.gateway_url, before.config.gateway_url);
            assert_eq!(after.config.token_file, before.config.token_file);
        }
    }

    #[test]
    fn rejects_unrelated_or_disabled_credentials_before_gateway_access() {
        let plugin = Plugin::new();
        let valid = json!({
            "auth_index": "test",
            "provider": "omp-gateway",
            "metadata": {"type": "omp-gateway", "gateway_id": "default"}
        });
        for (path, value) in [
            ("/auth_index", json!(" ")),
            ("/provider", json!("claude")),
            ("/metadata/type", json!("claude")),
            ("/metadata/gateway_id", json!("secret-sentinel")),
            ("/metadata/gateway_id", Value::Null),
            ("/metadata", Value::Null),
            (
                "/metadata",
                json!({"type": PROVIDER, "gateway_id": "default", "disabled": true}),
            ),
        ] {
            let mut request = valid.clone();
            *request.pointer_mut(path).unwrap() = value;
            let response = envelope(&plugin, "quota.fetch", request.to_string().as_bytes());
            assert_eq!(response["ok"], false);
            assert!(
                response["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("credential")
            );
            assert!(!response.to_string().contains("secret-sentinel"));
        }
    }

    #[test]
    fn shutdown_releases_runtime_after_the_last_in_flight_snapshot() {
        let plugin = Plugin::new();
        let config = configuration_yaml("http://127.0.0.1:9");
        assert_eq!(
            envelope(&plugin, "plugin.register", &registration(&config, 6))["ok"],
            true
        );
        let request = plugin.snapshot().expect("in-flight runtime");
        let lifetime = Arc::downgrade(&request);
        plugin.shutdown();
        assert!(plugin.snapshot().is_none());
        assert!(lifetime.upgrade().is_some());
        drop(request);
        assert!(lifetime.upgrade().is_none());
    }
}

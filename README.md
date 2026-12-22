# OMP Gateway Usage

A read-only native [CLIProxyAPI](https://github.com/router-for-me/CLIProxyAPI) plugin that displays Claude subscription quota from a private [OMP Auth Gateway](https://github.com/can1357/oh-my-pi/blob/main/docs/auth-broker-gateway.md).

View quota in CPA Management Center's **Quota Management** page. A single non-secret credential links the card to your Gateway. The plugin only supplies quota: it does not handle login, advertise models, execute requests or change inference routing. Claude OAuth credentials remain in OMP Auth Broker.

## Features and scope

- Claude five-hour, weekly and any reported model-specific percentage windows.
- Remaining percentages and reset times when reported by Gateway.
- Missing quota stays unavailable instead of being presented as zero usage.
- Manual refresh using the existing Gateway/Broker cache; no database or background poller.
- Native management authentication; no separate page or saved browser password required.
- Sanitized responses: no account IDs, email addresses, organization metadata, tokens or non-Claude reports.

Quota is account-wide and includes usage outside CPA. It is not a per-key allowance, a token-cost estimate, or a guarantee of future model availability. Monetary extra-usage limits are not shown. The plugin does not provide OAuth login, bypass provider policies, or claim to reduce account suspension risk.

## Compatibility

| Component | Supported or tested configuration |
| --- | --- |
| CLIProxyAPI | Native plugin build with v8 credential quota support (smoke target: `8.0.44`), RPC schema 6+ |
| OMP Gateway | Tested with `18.12.6` and its `GET /v1/usage` report format |
| Linux ABI | Debian 12 / glibc; not musl or Alpine |
| Management Center | A version with plugin quota cards and `quota_plugin_id` support |

The backend is a Rust `cdylib` using CPA's language-neutral native ABI. This is an independent community plugin, not an official Anthropic or OMP integration. CPA Usage Keeper has a separate provider registry; native CPA support does not automatically add Keeper support.

## Install

### 1. Install the native library

Install **OMP Gateway Usage** version **0.2.0 or later** from the official CPA plugin store. For manual installation, download the ZIP for your OS and architecture and `checksums.txt` from [GitHub Releases](https://github.com/ParticleG/cpa-omp-gateway-usage/releases). Archives are named `omp-gateway-usage_<version>_<goos>_<goarch>.zip`.

Compare the downloaded ZIP's SHA-256 with its entry in `checksums.txt`. GNU users can run `sha256sum --ignore-missing -c checksums.txt`; macOS users can compute the hash with `shasum -a 256`, and Windows users with PowerShell `Get-FileHash -Algorithm SHA256`.

Extract the native library to the matching platform path under `<plugins.dir>`:

| Platform | Library path relative to `<plugins.dir>` |
| --- | --- |
| Linux x64 | `linux/amd64/omp-gateway-usage.so` |
| Linux ARM64 | `linux/arm64/omp-gateway-usage.so` |
| macOS Intel | `darwin/amd64/omp-gateway-usage.dylib` |
| macOS Apple Silicon | `darwin/arm64/omp-gateway-usage.dylib` |
| Windows x64 | `windows/amd64/omp-gateway-usage.dll` |

Each archive also includes the project license and third-party notices. Both installation methods require private Gateway connectivity and token-file access.

### 2. Provide private Gateway connectivity and token-file access

CPA must be able to reach the Gateway and read its main-token file. For Docker deployments, add both services to the same private network and merge this volume into the **existing** CPA service:

```yaml
services:
  cli-proxy-api:
    volumes:
      - /path/to/gateway/.omp/auth-gateway.token:/run/secrets/omp-gateway-usage.token:ro
```

Mount only the Gateway main-token file, not the Broker vault or an entire credentials directory. Recreate the CPA container after adding the mount. Keep the existing scoped token on the Claude inference provider unchanged.

For native CPA on macOS or Windows, provide a private token file readable by the CPA process and configure its absolute path below. The Gateway can remain on another privately reachable host; its credentials must not be exposed through the browser.

### 3. Enable the plugin

Merge this into the existing CPA configuration without removing other plugins:

```yaml
plugins:
  enabled: true
  configs:
    omp-gateway-usage:
      enabled: true
      gateway_url: http://omp-gateway:4000
      token_file: /run/secrets/omp-gateway-usage.token
```

`gateway_url` must be an HTTP(S) origin without credentials, query or path. Private Docker-network HTTP is supported; use HTTPS for connections outside that private network. `token_file` must be an absolute server-side path. The defaults match the Linux Docker example above. On native Windows, configure a drive-qualified path such as `C:/omp-gateway/usage.token` before enabling the plugin; replace this example with the actual main-token file location. On native macOS, use the actual absolute path on that host.

### 4. Add the quota credential

Upload [omp-gateway.json](omp-gateway.json) once in Management Center's credential list, or place it under `auth-dir`:

```json
{
  "type": "omp-gateway",
  "gateway_id": "default",
  "disabled": false
}
```

Keep the credential enabled. Use `omp-gateway`, not `claude`, so CPA selects the plugin card instead of its built-in Claude OAuth flow. `default` refers to the single Gateway configured above. Do not add keys, tokens, URLs or paths to this file. Keep your existing inference provider and scoped token unchanged.

Open **Quota Management**, find `omp-gateway.json` under plugin credentials, and refresh the card. Refresh reads the Gateway cache; it does not force an upstream refresh. Each Claude report with usable percentages gets its own group. Group numbers are not persistent account IDs. Unknown limits are omitted, not counted as exhausted. An empty result means no reportable windows.

## Authentication and security boundary

CPA resolves the credential's `auth_index` from `GET /v8/management/credentials`. Look for `supports_quota: true` and `quota_plugin_id: "omp-gateway-usage"`. Management Center sends:

```http
POST /v8/management/plugins/omp-gateway-usage/quota
Authorization: Bearer <CPA management key>
Content-Type: application/json

{"auth_index":"<credential index>"}
```

- Ordinary CPA inference API keys cannot read this endpoint, even when they can use Claude models.
- OMP denies `/v1/usage` to scoped client tokens. The plugin therefore reads the Gateway **main token** from the private file on each authenticated query. This token has broader privileges than a read-only quota token; it is never sent to the browser or returned by the plugin.
- The plugin does not follow upstream HTTP redirects or use environment-selected HTTP proxies, preventing the main token from being sent to those destinations.
- CPA native plugins are trusted in-process code. The token mount does not isolate this plugin from other native plugins or CPA administrators.
- Only the server-side plugin configuration selects the Gateway origin and token file. Credential metadata cannot redirect requests or select a different token.
- Transport failures and unexpected responses produce sanitized errors, not zero-usage fallbacks.

Do not expose Gateway port 4000 publicly to make this dashboard work. If a token file is replaced with a new inode, recreate the CPA container so its file bind mount follows the replacement.

## Build and validate

Install Rust through `rustup`; `rust-toolchain.toml` pins the compiler. Local development also requires the platform's native linker:

```sh
cargo test --locked
```

Release packaging requires Python 3.12+. Linux uses Docker with the pinned Rust compiler on Debian 12. macOS requires Rust and Xcode Command Line Tools; Windows requires Rust's MSVC target and Visual Studio C++ Build Tools. The Windows library uses the static CRT rather than depending on a compiler installation's runtime DLLs.

```sh
python scripts/package.py 0.2.0
python scripts/smoke.py dist/omp-gateway-usage_0.2.0_linux_amd64.zip 0.2.0
```

Use your Python 3 executable (`python3` if appropriate). The smoke command above is a Linux x64 example; pass the archive produced for your native platform.

The packager detects the native OS/architecture, runs the Rust tests, embeds the supplied numeric release version, and writes the platform ZIP under `dist/`. Linux builds stay inside Debian 12 Docker to preserve the glibc baseline on both architectures. macOS and Windows use their native Rust targets. All builds use `Cargo.lock`; no Go toolchain is needed to build the plugin.

Refresh `THIRD_PARTY_NOTICES.md` when changing `Cargo.lock` or the pinned Rust compiler. It contains the Rust standard-library distribution notices and dependency license texts for all five targets.

The smoke check requires GitHub CLI (`gh`). It downloads and checksum-verifies the official CPA `8.0.44` release, extracts the plugin from the ZIP, and runs CPA natively with synthetic quota data and temporary credentials. It checks credential discovery, quota routing, window conversion, management authentication and inference isolation. It does not use a real Claude account or production configuration.

The release workflow builds and smoke-tests every supported platform on native GitHub-hosted runners. Only after all platform jobs succeed does it combine the ZIPs, generate one `checksums.txt`, and publish the release. A failed platform prevents a partial release.

Push a `v<major>.<minor>.<patch>` tag to release that tag, or manually run the workflow with a new numeric `version`. Manual runs create the tag at the verified source commit only after all platform jobs pass. The workflow never replaces existing tags or release assets.

## Upgrades and removal

**Migrating from 0.1.x:** Keep the Gateway configuration and token mount. Add the quota credential from step 4 and switch to the native quota card. Version 0.2.0 removes the standalone plugin menu, `/v0/resource/plugins/omp-gateway-usage/status` and `/v0/management/plugins/omp-gateway-usage/usage`. Update any API clients to use the v8 request above.

Do not overwrite a loaded native library (`.so`, `.dylib` or `.dll`) in place. Use the CPA store's supported upgrade flow, or stop CPA before replacing the library and start it afterward. Preserve existing plugins, upstream providers and access policies.

To remove this integration, remove the quota-only `omp-gateway.json` file, plugin configuration, library and token-file mount, then restart CPA. Recreate Docker containers when removing bind mounts. Do not delete the Gateway token or Broker OAuth credentials, which belong to the existing Gateway deployment.

## License and acknowledgements

Project code is released under the [MIT License](LICENSE). [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) preserves notices for CPA's native ABI examples, the Rust standard library and linked dependencies. Those components retain their respective licenses.

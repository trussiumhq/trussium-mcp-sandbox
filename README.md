# Trussium MCP Sandbox

Rust MCP server for workspace, browser, and desktop tools (`POST /v1/mcp`),
designed to pair with the Trussium runtime via `RemoteMCPTool` and
`ToolPolicyAdapter`.

## Exposed Tools

* **Workspace tools**:
  * `get_workspace_info` (read-only; returns `WORKSPACE_ROOT` without invoking a shell), `read_file`, `write_file`, `edit_file`, `search_files`, `run_command`
  * File tools are scoped to `WORKSPACE_ROOT`. Commands run with the Sandbox process's OS permissions. Leave `run_command` off the allowlist unless the deployment needs it and the host or container supplies the required isolation.
* **Browser Computer Use (optional Rust CDP feature)**:
  * `browser_navigate`, `browser_click`, `browser_click_at`, `browser_type`, `browser_type_text`, `browser_press_key`, `browser_scroll`, `browser_back`, `browser_forward`, `browser_screenshot` (returns base64 PNG)
  * `WS /v1/browser/stream` polls PNG screenshots twice per second and sends JSON text frames. In a token-authenticated deployment, use an `Authorization: Bearer …` header.
* **Native OS Desktop UI (optional Rust feature)**:
  * `desktop_screenshot`, `desktop_click`, `desktop_type`, `desktop_hotkey`, `desktop_scroll`, `app_list_windows`, `app_focus`
  * Enable desktop tools with `SANDBOX_ENABLE_DESKTOP=true` on a build with the Rust `desktop` feature. The Rust backend uses the host display session.
  * Set `SCREENSHOT_MAX_DIM` (e.g. `1024`) for the default desktop screenshot size. Pass `max_dim` to `desktop_screenshot` or `browser_screenshot` to set the size for a single capture.
  * On **macOS**, grant **Screen Recording** and **Accessibility** permissions (in *System Settings → Privacy & Security*) to the Sandbox process, and keep host-native approval gates enabled.

## Hosted workspace review

The hosted Cloud control plane can read staged, unstaged, and untracked Git
changes from the checkout in `WORKSPACE_ROOT`. The Rust container includes
Git. Configure a distinct, random `SANDBOX_REVIEW_TOKEN` of at least 32 bytes
for each hosted sandbox and keep this service endpoint internal. The Cloud
control plane uses that token for `GET /v1/workspace/review`. A missing or
short token disables the route. The bearer token for MCP tools does not
grant review access.

The summary returns a bounded file list. Pass both `scope` (one of
`staged`, `working`, or `untracked`) and the listed `path` as query
parameters for a bounded patch. The endpoint reads a regular Git checkout
and reports when a file list or patch hits the preview limit.

## Standard MCP stdio mode

To use the Rust Sandbox directly from any standard local MCP client (such as Claude Desktop, Cursor, or VS Code) without starting an HTTP listener or mDNS advertiser:

```bash
WORKSPACE_ROOT=/path/to/workspace trussium-mcp-sandbox-rs stdio
```

In `stdio` mode, the server reads newline-delimited JSON-RPC 2.0 messages (`initialize`, `notifications/initialized`, `ping`, `tools/list`, `tools/call`) from `stdin` and writes responses to `stdout` (respecting `WORKSPACE_ROOT`, `SANDBOX_ALLOWED_TOOLS`, and optional `browser`/`desktop` build features).

## Updates

There are two update paths with separate trust checks. Harness worker updates
use the release's Ed25519-signed manifest and a supervised updater for
supported package installs. The optional `update_sandbox` MCP tool downloads a
GitHub release archive, verifies its checksum and GitHub Actions Sigstore
attestation, then stages and health-checks the new binary. It is disabled by
default; enabling it requires `SANDBOX_ENABLE_SELF_UPDATE=true`, fleet mode, an
approval secret, and an allowlist entry for `update_sandbox`. It is unavailable
when systemd or launchd supervises the process. A single node briefly
disconnects during restart. Kubernetes workers should be updated through a
signed image and Deployment or Operator rollout, not by a pod replacing its
own binary.

## Local Run (Docker Compose)

```bash
mkdir -p workspace
MCP_SANDBOX_TOKEN=dev-sandbox-token docker compose up --build
```

This example uses a development token and publishes port 8080 on all host
interfaces. For local-only use, change the Compose port mapping to
`127.0.0.1:8080:8080`. Use a unique token and verified TLS when connecting from
another host.

`Dockerfile`, `compose.yaml`, and `deploy/kubernetes.yaml` default to the Rust
service (`trussium-mcp-sandbox-rs`). `Dockerfile.python` is a legacy
compatibility image; the Rust service is the supported runtime and release
path. Browser and desktop support are optional Rust build features and are not
enabled in the default container image.

To build a browser-capable Rust Sandbox, install Chrome or Chromium on the node
and build the optional `browser` feature:

```bash
cargo build --release --manifest-path rust/Cargo.toml --features browser
```

Set `SANDBOX_CHROME_PATH` when Chrome is not discoverable through the system
path. The Sandbox advertises browser tools only when its browser backend can
start. Desktop control is independent and is enabled with `--features desktop`.
The macOS release binaries target macOS 11.0 and later; browser use also
depends on a Chrome or Chromium build that supports the worker's macOS version.
See [Fleet setup](docs/FLEET_SETUP.md#macos-version-range) for the current
validation boundary.

## Kubernetes Deployment

The standalone manifest is a worker-only deployment. It expects a
`trussium-mcp-sandbox` Secret with `token` and `approval-secret` keys plus a
`trussium-mcp-sandbox-tls` TLS Secret. Configure the certificate for the
in-cluster service DNS name and make its issuing CA trusted by the Harness.
The service is reachable inside the cluster at
`https://trussium-mcp-sandbox.trussium-system.svc:8080/v1/mcp`; mDNS is disabled
for this deployment. The supplied manifest uses a disposable workspace and
restarts its single worker when the Deployment changes. See the storage,
network, and health checks in [Kubernetes worker setup](docs/FLEET_SETUP.md#kubernetes-worker).

This manifest does not install or configure the Harness. The Trussium Operator
integration is implemented and released. This remains a separate direct
Harness-to-Service deployment path.

## Trussium Wiring

See [docs/TRUSSIUM_INTEGRATION.md](docs/TRUSSIUM_INTEGRATION.md) for registering tools with `RemoteMCPTool` and gating side-effecting calls via `ToolPolicyAdapter`.

## Agent Harness integration

The [Trussium Agent Harness](https://github.com/trussiumhq/trussium-agent-harness)
can use this server for approved filesystem, shell, browser, desktop, and other
MCP tool calls. Chat and model-only Harness workflows do not require the
Sandbox. For a manual setup, the Harness and Sandbox can still be installed
and started separately.

For a local worker on the same computer, the Harness provides a guided
`trussium setup` command. It installs this worker from the matching release,
creates the node credentials, starts the worker and Harness services, and
saves the local connection in Harness settings without shell environment
exports. That integrated setup binds the worker to loopback and disables LAN
advertising. For another computer, use the worker's platform installer and
the explicit Fleet pairing flow; do not reuse the loopback-only setup for a
remote worker.

For a single local Sandbox, set the Harness MCP endpoint to
`http://127.0.0.1:8080/v1/mcp` and provide its `MCP_SANDBOX_TOKEN` in Settings.
For remote computer use, run one Sandbox per computer, give each node a unique
ID, bearer token, fleet approval secret, and approved `WORKSPACE_ROOT`. The
Rust Sandbox automatically advertises itself on the local link with mDNS/DNS-SD
when a stable `SANDBOX_NODE_ID` and node bearer token are configured. Set
`SANDBOX_MDNS_ENABLED=false` to disable Rust advertising. A standalone Rust
server without those credentials stays quiet unless discovery is explicitly
enabled; explicit enablement still requires the ID and token. The legacy Python
implementation is not the supported release path. The Harness still requires
an explicit user connect and authenticated node verification. The friendly
hostname shown to users is separate from the unique DNS-SD endpoint hostname
used to connect.
For HTTPS, the trusted certificate must include that endpoint hostname in its
SAN. Manual endpoint entry remains available. Discovery does not require
internet access and does not authorize a node. The Harness owns node
registration, run targeting, and dispatch; the Sandbox enforces its own tool
allowlist and workspace boundary. Remote actions are never silently redirected
to another node.

Fleet approval is a **preview** feature. Configure a unique
`SANDBOX_FLEET_APPROVAL_SECRET` (at least 32 random bytes) on each Sandbox node
and enter the same value for that node in Harness **Settings → Fleet**. In
fleet mode, mutating tools require a short-lived, single-use Hub-signed permit
for the selected node and run, carrying the tool and arguments. The Sandbox
validates the permit's signature, node, run ID (against the request's
`X-Trussium-Run-ID` header), tool, arguments, expiry, and replay
status. It still applies `SANDBOX_ALLOWED_TOOLS` and `WORKSPACE_ROOT` policy.
Local mode remains compatible and does not require fleet permits. Short-lived
pairing codes are supported through HTTPS when the Harness trusts the node
certificate and its SAN matches the discovered endpoint. Plain HTTP manual
registration does not support secure pairing. NAT traversal and broad subnet
scanning are not supported. mDNS/DNS-SD is limited to the local network link
and may be blocked by Wi-Fi client isolation, multicast filtering, or firewall
rules. It normally does not cross routers or VLANs.

Consumed permit nonces are stored transactionally in SQLite at
`SANDBOX_APPROVAL_STATE_PATH`. Keep this file on durable, node-local storage so
replay protection survives process restarts. The service fails to initialize
when this database cannot be created. Compose mounts a named volume for it;
`deploy/kubernetes.yaml` provisions a PVC. Clusters without a default
StorageClass must configure one before applying that manifest. Do not replace
the database volume with ephemeral storage.

Fleet nodes start with restricted tools, including `get_workspace_info` for
read-only requests such as `pwd`; this does not enable arbitrary shell commands.
Enable desktop capability explicitly
with `SANDBOX_ENABLE_DESKTOP=true` and grant the process the required OS display
and accessibility permissions. Add write, shell, or desktop tools to
`SANDBOX_ALLOWED_TOOLS` only when needed (shell access in fleet mode also
requires `SANDBOX_UNSAFE_HOST_SHELL=true`). Do not expose the Sandbox port to the
public internet. See the [fleet node setup guide](docs/FLEET_SETUP.md)
for configuration and security details.

## Development

```bash
uv sync
uv run ruff check src tests
uv run mypy src tests
uv run pytest
```

## Rust implementation

The Rust service (`trussium-mcp-sandbox-rs`) in [`rust/`](rust/) is now the
default for `Dockerfile`, `compose.yaml`, and `deploy/kubernetes.yaml`
(`Dockerfile.python` is retained for the Python + Playwright image). It covers
health, node metadata, Prometheus metrics, JSON-RPC
`ping`/`tools/list`/`tools/call`, and workspace file/shell tools. Its optional
`browser` feature uses `chromiumoxide` over CDP and requires an installed
Chrome/Chromium executable; set `SANDBOX_CHROME_PATH` if it is not found
automatically. Browser tools and the authenticated screenshot WebSocket are
advertised only when the browser starts. Native desktop control is
available through an optional Rust `desktop` feature, and the Rust screenshot
stream polls PNG frames rather than using Playwright's screencast stream.
IPv4 mDNS/DNS-SD node advertising is implemented. Rust advertises when
`SANDBOX_NODE_ID` and a node bearer token are configured; set
`SANDBOX_MDNS_ENABLED=false` to disable it. A standalone Rust server without
those node credentials stays quiet unless discovery is explicitly enabled;
explicit enablement still requires a stable node ID and token. Discovery
remains non-authoritative: the Harness verifies a selected node using its
bearer token, and manual endpoint entry remains available when multicast is
blocked. Python discovery remains opt-in.
The Rust service selects private LAN addresses by enumerating active,
non-point-to-point local interfaces, so address selection does not depend on
resolving the machine hostname through a DNS server. Set
`SANDBOX_DISCOVERY_INTERFACE` on multi-homed hosts to choose the intended
private IPv4 address.
Rust supports direct HTTPS when both `SANDBOX_TLS_CERTFILE` and
`SANDBOX_TLS_KEYFILE` point to PEM files. Its mDNS record advertises the HTTPS
scheme and listener port; the certificate must be trusted by the Harness and
include the unique DNS-SD endpoint hostname in its subject alternative names.
If a reverse proxy terminates TLS, connect to the proxy URL manually because
mDNS advertises the Sandbox listener, not a proxy endpoint. Rust `browser` and
`desktop` features remain opt-in Cargo features; use `Dockerfile.python` when
you need the bundled Playwright Chromium container image.

```bash
cargo test --manifest-path rust/Cargo.toml
cargo run --manifest-path rust/Cargo.toml
```

To opt into the Rust browser backend, install Chromium and run
```bash
SANDBOX_CHROME_PATH=/path/to/chrome \
  cargo run --manifest-path rust/Cargo.toml --features browser
```

The Chromium sandbox is on by default. Set `SANDBOX_CHROME_NO_SANDBOX=1` only
for isolated test/container environments that cannot provide Chromium's Linux
sandbox. Do not use this option when browsing untrusted pages in a deployed
service.

See [Rust migration status and validation](docs/RUST_MIGRATION.md) for current
coverage and the parity gate.
# Fleet node setup

To connect this sandbox to a Trussium Agent Harness hub, assign it a stable
`SANDBOX_NODE_ID` and a per-node bearer token. Configure the same token as both
`MCP_SANDBOX_TOKEN` and `SANDBOX_NODE_TOKEN`, and scope file access with
`WORKSPACE_ROOT`:

```bash
export SANDBOX_NODE_ID="gpu-worker-1"
export MCP_SANDBOX_TOKEN="$(python -c 'import secrets; print(secrets.token_urlsafe(32))')"
export SANDBOX_NODE_TOKEN="$MCP_SANDBOX_TOKEN"
export WORKSPACE_ROOT="/path/to/approved/workspace"
export SANDBOX_ALLOWED_TOOLS="get_workspace_info,read_file,search_files,browser_navigate,browser_click,browser_click_at,browser_type_text,browser_scroll,browser_back,browser_forward,browser_screenshot"
# Rust advertises automatically when a node ID and bearer token are configured.
# Set SANDBOX_MDNS_ENABLED=false to disable discovery.
export SANDBOX_MDNS_HOSTNAME="gpu-worker-1" # defaults to the machine hostname
# Optional on multi-network hosts: bind discovery to the LAN interface address.
# export SANDBOX_DISCOVERY_INTERFACE="192.168.1.42"
trussium-mcp-sandbox-rs
```

Fleet nodes with `SANDBOX_NODE_ID` set use a restricted tool set unless
`SANDBOX_ALLOWED_TOOLS` explicitly grants more. Configure write, edit, shell,
or desktop tools only when intended. Exposing `run_command` in fleet mode also
requires `SANDBOX_UNSAFE_HOST_SHELL=true`. The hub checks the bearer token for both
node health and MCP calls; removing the node from the hub is not a substitute
for rotating the token on this sandbox. Keep the service on a private network or
authenticated VPN and protect `/metrics` with network policy when exposed.

### Optional LAN discovery

The Sandbox advertises itself over mDNS/DNS-SD for Harness Fleet discovery.
Python discovery is disabled by default. Rust discovery starts automatically
when `SANDBOX_NODE_ID` and a node bearer token are configured; set
`SANDBOX_MDNS_ENABLED=false` to disable it. Set `SANDBOX_MDNS_ENABLED=true` to
explicitly enable discovery on a standalone Rust server (which must also have a
stable `SANDBOX_NODE_ID` and node bearer token). The legacy
`SANDBOX_DISCOVERY_ENABLED` setting remains supported. Records contain only the
stable node ID, hostname, scheme, port, and capability hints. They never include
tokens, approval secrets, workspace paths, or allowlists. Discovery does not
authenticate or authorize a node: the Harness must explicitly connect and
authenticate `/node/info` and MCP requests using the node credential.

When running Rust from source, export `SANDBOX_NODE_ID`, `MCP_SANDBOX_TOKEN`,
`SANDBOX_NODE_TOKEN` (the same token value), and, for fleet mutations,
`SANDBOX_FLEET_APPROVAL_SECRET` in the shell that starts `cargo run`. If startup
reports that `SANDBOX_NODE_ID` is not configured, those variables were not
present in the server process environment. The Harness discovers the node by
its mDNS hostname; no IP address needs to be entered or shared. The node token
and approval secret still need to be entered into the Harness's local Fleet
settings so it can authenticate and authorize requests.

`SANDBOX_MDNS_HOSTNAME` selects the hostname used by both the advertisement and
authenticated node identity (default: system hostname). The legacy
`SANDBOX_DISCOVERY_HOSTNAME` remains a fallback when the new variable is unset.
On multi-homed hosts, set `SANDBOX_DISCOVERY_INTERFACE` to one private LAN IP
(not an interface name). In the Rust preview this also restricts mDNS multicast
to the OS interface that owns that address; the Python implementation binds
discovery to the selected address/interface. Addresses are refreshed every 30
seconds without changing the node ID. If no eligible private address remains,
the service record is withdrawn and is registered again with the same identity
when an address returns. The HTTPS scheme is advertised only when both
`SANDBOX_TLS_CERTFILE` and `SANDBOX_TLS_KEYFILE` are configured for the actual
Sandbox listener. Both Python and Rust listeners support direct TLS; Rust
rejects configurations where only one of the two variables is set. The
certificate must be trusted by the Harness and cover the unique DNS-SD endpoint
hostname. A reverse proxy endpoint is not advertised by mDNS.

Allow local-link multicast DNS (IPv4 UDP 5353 to 224.0.0.251) and the Sandbox
listener port through the host firewall. mDNS is link-local; routers/VLANs,
Wi-Fi client isolation, multicast filtering, and host firewalls can block it.
Discovery needs no internet gateway, cloud account, or DNS server. Without TLS,
credentials and tool traffic travel over plaintext HTTP; a spoofed record can
capture the token before identity verification. Use HTTP only on a trusted LAN
and acknowledge this risk in the Harness. See [Fleet node setup](docs/FLEET_SETUP.md)
for OS-specific firewall guidance and manual connection fallback. DNS-SD
advertising does not install a resolver on the Harness host: the Harness HTTP
client needs the host OS to resolve the advertised `.local` endpoint. Some
Linux installations need systemd-resolved or Avahi/NSS configured for mDNS. If
the discovered name does not resolve, configure the OS resolver or use the
reachable node IP as a manual endpoint.

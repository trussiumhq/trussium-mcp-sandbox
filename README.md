# Trussium MCP Sandbox

Containerized coding and Playwright computer-use MCP server (`POST /v1/mcp`)
designed to pair with the Trussium runtime via `RemoteMCPTool` and `ToolPolicyAdapter`.

## Exposed Tools

* **Coding (jailed to `WORKSPACE_ROOT`)**:
  * `read_file`, `write_file`, `edit_file`, `search_files`, `run_command`
* **Browser Computer Use (Playwright Chromium)**:
  * `browser_navigate`, `browser_click`, `browser_click_at`, `browser_type`, `browser_type_text`, `browser_press_key`, `browser_scroll`, `browser_back`, `browser_forward`, `browser_screenshot` (returns base64 PNG)
  * `WS /v1/browser/stream`: live CDP `Page.startScreencast` JPEG frame stream, authenticated with an `Authorization: Bearer …` header.
* **Native OS Desktop UI (`DesktopSession`)**:
  * `desktop_screenshot`, `desktop_click`, `desktop_type`, `desktop_hotkey`, `desktop_scroll`, `app_list_windows`, `app_focus`
  * Select backend via `DESKTOP_BACKEND` (`macos`, `linux-x11`, `linux-wayland`, `linux-xvfb`, `windows`) or auto-detect from `sys.platform`.
  * Set `SCREENSHOT_MAX_DIM` (e.g. `1024`) or pass `max_dim` to `desktop_screenshot` or `browser_screenshot` to proportionally downscale high-DPI/Retina PNGs for low-context local vision-language models.
  * On **macOS**, grant **Screen Recording** and **Accessibility** permissions (in *System Settings → Privacy & Security*) to the terminal/Python process running the server, and keep host-native approval gates enabled.

## Local Run (Docker Compose)

```bash
mkdir -p workspace
MCP_SANDBOX_TOKEN=dev-sandbox-token docker compose up --build
```

## Kubernetes Deployment

Apply [deploy/kubernetes.yaml](deploy/kubernetes.yaml) after creating the `trussium-mcp-sandbox` Secret (`token` key) in `trussium-system`.

## Trussium Wiring

See [docs/TRUSSIUM_INTEGRATION.md](docs/TRUSSIUM_INTEGRATION.md) for registering tools with `RemoteMCPTool` and gating side-effecting calls via `ToolPolicyAdapter`.

## Agent Harness integration

The [Trussium Agent Harness](https://github.com/trussiumhq/trussium-agent-harness)
can use this server for approved filesystem, shell, browser, desktop, and other
MCP tool calls. The projects are installed and started separately: the Harness
does not install or launch a Sandbox node for you. Chat and model-only Harness
workflows do not require the Sandbox.

For a single local Sandbox, set the Harness MCP endpoint to
`http://127.0.0.1:8080/v1/mcp` and provide its `MCP_SANDBOX_TOKEN` in Settings.
For remote computer use, run one Sandbox per computer, give each node a unique
ID, bearer token, fleet approval secret, and approved `WORKSPACE_ROOT`. The
Sandbox can optionally advertise its hostname on the local link with mDNS/DNS-SD
when `SANDBOX_DISCOVERY_ENABLED=true`; the Harness still requires an explicit
user connect and authenticated node verification. Manual endpoint entry remains
available. Discovery does not require internet access and does not authorize a
node. The Harness owns node registration, run targeting, and dispatch; the
Sandbox enforces its own tool allowlist and workspace boundary. Remote actions
are never silently redirected to another node.

Fleet approval is a **preview** feature. Configure a unique
`SANDBOX_FLEET_APPROVAL_SECRET` (at least 32 random bytes) on each Sandbox node
and enter the same value for that node in Harness **Settings → Fleet**. In
fleet mode, mutating tools require a short-lived, single-use Hub-signed permit
for the selected node and run, carrying the tool and arguments. The Sandbox
validates the permit's signature, node, run ID (against the request's
`X-Trussium-Run-ID` header), tool, arguments, expiry, and replay
status. It still applies `SANDBOX_ALLOWED_TOOLS` and `WORKSPACE_ROOT` policy.
Local mode remains compatible and does not require fleet permits. Pairing codes,
NAT traversal, and broad subnet scanning are not supported. mDNS/DNS-SD is
limited to the local network link and may be blocked by Wi-Fi client isolation,
multicast filtering, or firewall rules. It normally does not cross routers or
VLANs.

Consumed permit nonces are stored transactionally in SQLite at
`SANDBOX_APPROVAL_STATE_PATH`. Keep this file on durable, node-local storage so
replay protection survives process restarts. The service fails to initialize
when this database cannot be created. Compose mounts a named volume for it;
`deploy/kubernetes.yaml` provisions a PVC. Clusters without a default
StorageClass must configure one before applying that manifest. Do not replace
the database volume with ephemeral storage.

Fleet nodes start with restricted tools. Enable desktop capability explicitly
with `SANDBOX_DESKTOP_ENABLED=true` and grant the process the required OS display
and accessibility permissions. Add write, shell, or desktop tools to
`SANDBOX_ALLOWED_TOOLS` only when needed. Do not expose the Sandbox port to the
public internet. See the [fleet node setup guide](docs/FLEET_SETUP.md)
for configuration and security details.

## Development

```bash
uv sync
uv run ruff check src tests
uv run mypy src tests
uv run pytest
```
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
export SANDBOX_ALLOWED_TOOLS="read_file,search_files,browser_navigate,browser_click,browser_click_at,browser_type_text,browser_scroll,browser_back,browser_forward,browser_screenshot"
# Optional: advertise this node over the local Wi-Fi/LAN (off by default).
export SANDBOX_DISCOVERY_ENABLED=true
export SANDBOX_DISCOVERY_HOSTNAME="gpu-worker-1" # defaults to the machine hostname
# Optional on multi-network hosts: bind discovery to the LAN interface address.
# export SANDBOX_DISCOVERY_INTERFACE="192.168.1.42"
trussium-mcp-sandbox
```

Fleet nodes with `SANDBOX_NODE_ID` set use a restricted tool set unless
`SANDBOX_ALLOWED_TOOLS` explicitly grants more. Configure write, edit, shell,
or desktop tools only when intended. The hub checks the bearer token for both
node health and MCP calls; removing the node from the hub is not a substitute
for rotating the token on this sandbox. Keep the service on a private network or
authenticated VPN and protect `/metrics` with network policy when exposed.

Discovery advertises only the stable node ID, hostname, port, transport scheme,
and capability hints. It never advertises tokens, approval secrets, or workspace
paths. These mDNS records are unauthenticated and can be spoofed; the Harness
must authenticate the selected endpoint and compare its reported node ID and
hostname before saving credentials. The Sandbox and Harness must be on the same
local link. The access point must pass multicast and allow peer-to-peer traffic.
Allow UDP 5353 for mDNS and the configured Sandbox TCP port between the two
computers; do not open either service to the public internet.

Use HTTPS on a LAN when you can. Install a certificate and its issuing CA on the
Sandbox and Harness computers, with a certificate name matching the advertised
`.local` hostname, then set both `SANDBOX_TLS_CERTFILE` and
`SANDBOX_TLS_KEYFILE`; for example, use port `8443` by setting `PORT=8443`.
The Harness advertises and uses HTTPS for that node. Without TLS, the bearer
token and tool traffic use plaintext HTTP and can be observed by other devices
on the Wi-Fi. A spoofed discovery record can capture the bearer token before
identity verification; the Harness requires an explicit acknowledgement before
sending credentials to a discovered HTTP endpoint. Prefer trusted HTTPS; use
HTTP only on a trusted private LAN.
See [Fleet node setup](docs/FLEET_SETUP.md) for the full network and credential
procedure.

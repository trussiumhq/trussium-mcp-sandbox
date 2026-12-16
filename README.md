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
uses this server for approved filesystem, shell, browser, and other MCP tool
calls. The two projects are installed and started separately. Start this
Sandbox, then set the Harness MCP endpoint to
`http://127.0.0.1:8080/v1/mcp` and provide the same `MCP_SANDBOX_TOKEN` in its
Settings. Chat and model-only Harness workflows do not require the Sandbox.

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
trussium-mcp-sandbox
```

Fleet nodes with `SANDBOX_NODE_ID` set use a restricted tool set unless
`SANDBOX_ALLOWED_TOOLS` explicitly grants more. Configure write, edit, shell,
or desktop tools only when intended. The hub checks the bearer token for both
node health and MCP calls; removing the node from the hub is not a substitute
for rotating the token on this sandbox. Keep the service on a private network or
authenticated VPN and protect `/metrics` with network policy when exposed.

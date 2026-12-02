# Trussium MCP Sandbox

Containerized coding and Playwright computer-use MCP server (`POST /v1/mcp`)
designed to pair with the Trussium runtime via `RemoteMCPTool` and `ToolPolicyAdapter`.

## Exposed Tools

* **Coding (jailed to `WORKSPACE_ROOT`)**:
  * `read_file`, `write_file`, `edit_file`, `search_files`, `run_command`
* **Browser Computer Use (Playwright Chromium)**:
  * `browser_navigate`, `browser_click`, `browser_type`, `browser_scroll`, `browser_screenshot` (returns base64 PNG)

## Local Run (Docker Compose)

```bash
mkdir -p workspace
MCP_SANDBOX_TOKEN=dev-sandbox-token docker compose up --build
```

## Kubernetes Deployment

Apply [deploy/kubernetes.yaml](deploy/kubernetes.yaml) after creating the `trussium-mcp-sandbox` Secret (`token` key) in `trussium-system`.

## Trussium Wiring

See [docs/TRUSSIUM_INTEGRATION.md](docs/TRUSSIUM_INTEGRATION.md) for registering tools with `RemoteMCPTool` and gating side-effecting calls via `ToolPolicyAdapter`.

## Development

```bash
uv sync
uv run ruff check src tests
uv run mypy src tests
uv run pytest
```

# Fleet node setup

Use this guide when a Trussium Agent Harness hub needs to control a computer
running this MCP Sandbox. The Harness owns node registration, run targeting,
and dispatch. The Sandbox is installed and managed separately on each node and
enforces its own tool allowlist and workspace boundary.

## Configure a node

Run one Sandbox process per computer. Give each node a stable unique ID, a
different high-entropy bearer token, and a workspace directory containing only
files that node should expose:

```bash
export SANDBOX_NODE_ID="worker-1"
export MCP_SANDBOX_TOKEN="$(python -c 'import secrets; print(secrets.token_urlsafe(32))')"
export SANDBOX_NODE_TOKEN="$MCP_SANDBOX_TOKEN"
export WORKSPACE_ROOT="/path/to/approved/workspace"
export SANDBOX_NODE_TAGS="linux"
export SANDBOX_NODE_POLICY="ask-first"
trussium-mcp-sandbox
```

Keep the generated token in a secret manager or protected environment file. Do
not reuse a token across nodes. Configure the node's private MCP URL and token
in Harness **Settings → Fleet → Add a computer**, then test the connection.
Use a private network or authenticated VPN/tailnet; do not expose the Sandbox
port directly to the public internet. Disconnecting a node in the Harness does
not revoke its credential; rotate `SANDBOX_NODE_TOKEN` on the Sandbox and update
the Harness registration to revoke/replace access.

## Tool permissions

Fleet nodes (`SANDBOX_NODE_ID` is set) start with a restricted allowlist for
read-only files and browser actions. Set `SANDBOX_ALLOWED_TOOLS` to an explicit
comma-separated list when additional tools are intended. That list replaces
the default fleet allowlist, so include every tool the node should expose.
Grant write, edit, and shell tools only to nodes that need them.

Desktop controls require both the explicit capability opt-in and corresponding
allowlist entries:

```bash
export SANDBOX_DESKTOP_ENABLED=true
export SANDBOX_ALLOWED_TOOLS="read_file,search_files,desktop_screenshot,desktop_click,desktop_type,desktop_hotkey,desktop_scroll"
```

The host must also have a usable desktop session. On macOS, grant Screen
Recording and Accessibility permissions to the process running the Sandbox. On
Linux, configure a supported X11, Wayland, or Xvfb backend and its display
environment. Browser automation is separate from desktop control.

The Harness sends each run's actions only to its selected node; an offline or
unauthorized node fails closed rather than redirecting actions elsewhere. Node
health and MCP requests use the node bearer token. Protect the metrics endpoint
with network policy if it is exposed. For Harness UI behavior and its current
fleet limitations, see the [Harness fleet guide](https://docs.trussiumhq.com/agent-harness/fleet-and-observability/).

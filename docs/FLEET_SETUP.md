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
export SANDBOX_FLEET_APPROVAL_SECRET="$(python -c 'import secrets; print(secrets.token_urlsafe(48))')"
export SANDBOX_APPROVAL_STATE_PATH="$HOME/.local/share/trussium-mcp-sandbox/approval-nonces.sqlite3"
export WORKSPACE_ROOT="/path/to/approved/workspace"
export SANDBOX_NODE_TAGS="linux"
export SANDBOX_NODE_POLICY="ask-first"
# Optional: advertise the node via mDNS/DNS-SD (disabled by default).
export SANDBOX_DISCOVERY_ENABLED=true
export SANDBOX_DISCOVERY_HOSTNAME="worker-1" # defaults to the system hostname
# Optional: select one private LAN interface on multi-homed computers.
# export SANDBOX_DISCOVERY_INTERFACE="192.168.1.42"
trussium-mcp-sandbox
```

Keep the generated credentials in a secret manager or protected environment
file. Do not reuse either credential across nodes. The Harness can discover the
node when both computers are on the same local network link and discovery is
enabled. In Harness **Settings → Fleet**, enable LAN discovery, scan, select the
node, and enter its bearer token and matching `SANDBOX_FLEET_APPROVAL_SECRET`.
The Harness authenticates `/node/info`, checks the returned node ID and hostname
against the advertised record, and only then saves the node credentials. The
node is not selected for a run until the user chooses it separately. Use **Add a
computer** to enter a private MCP endpoint manually when discovery is disabled
or unavailable.
Generate a different approval secret for every node; the example creates 48
random bytes (above the 32-byte minimum). Treat both values as secrets: do not
put them in source control, screenshots, or logs. The Harness and Sandbox must
use the same approval secret for a node. Consumed permit nonces are stored
transactionally in SQLite so replay checks survive process restarts and are
shared across workers using the same database. The service creates the parent
directory with owner-only permissions and restricts the database file to its
owner. Keep the database on durable storage; deleting or rolling it back can
make an unexpired permit reusable. Kubernetes deployments should use the PVC
from `deploy/kubernetes.yaml`; custom deployments must mount durable storage at
`SANDBOX_APPROVAL_STATE_PATH` and restrict it to the Sandbox service account.
The service fails closed if the ledger is unavailable.
Use a private network or authenticated VPN/tailnet; do not expose the Sandbox
port directly to the public internet. Disconnecting a node in the Harness does
not revoke its credential; rotate `SANDBOX_NODE_TOKEN` on the Sandbox and update
the Harness registration to revoke/replace access.

## Fleet approval preview

Remote fleet **mutating tools** require a Hub-signed, short-lived, single-use
permit for the selected node and run, carrying the tool and arguments. The
Sandbox validates the signature, node, tool, arguments, expiry, and replay
status, verifies the permit run ID against `X-Trussium-Run-ID`, and rejects a
missing or mismatched permit. The node still enforces
`SANDBOX_ALLOWED_TOOLS` and `WORKSPACE_ROOT`, so a permit does not grant access
beyond its local policy. This approval flow is in preview. Local Harness mode
remains compatible and does not require fleet permits.

Discovery is opt-in, on-demand, and link-local. DNS-SD advertises only the node
ID, hostname, port, transport scheme, and capability hints—never credentials or
workspace paths. The information is unauthenticated and can be spoofed; it does
not grant access. The Harness verifies the selected node with its bearer token
before saving credentials. Pairing codes, broad subnet scans, NAT traversal, and
cloud relay are not supported.

An internet gateway is not required: the Harness and Sandbox can communicate
over the same Wi-Fi access point while it has no internet uplink. The access
point must pass local multicast and peer-to-peer device traffic. Permit UDP
5353 for mDNS and the configured Sandbox TCP port between the computers. mDNS
usually stays on one local link and does not cross a router or VLAN. If discovery
is blocked, check Wi-Fi client isolation and firewalls or use manual endpoint
entry.

The Sandbox can use HTTPS when started with both `SANDBOX_TLS_CERTFILE` and
`SANDBOX_TLS_KEYFILE`; set `PORT` to the certificate listener port. The
certificate must be trusted by the Harness host and match the advertised
hostname. The Harness advertises `https` when TLS is configured. Without TLS,
the bearer token and tool requests travel over plaintext HTTP and can be
observed on the LAN. A spoofed advertisement can capture the bearer token before
the Harness has verified the node identity. The Harness requires an explicit
plaintext-risk acknowledgement before it sends credentials to a discovered HTTP
endpoint. Prefer HTTPS with a trusted certificate; use HTTP only on a trusted
private network. Discovery itself does not provide encryption or authentication.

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

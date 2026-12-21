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
export SANDBOX_MDNS_ENABLED=true
export SANDBOX_MDNS_HOSTNAME="worker-1" # defaults to the system hostname
# Optional: select one private LAN interface on multi-homed computers.
# export SANDBOX_DISCOVERY_INTERFACE="192.168.1.42"
trussium-mcp-sandbox
```

Keep the generated credentials in a secret manager or protected environment
file. Do not reuse either credential across nodes. The Harness can discover the
node when both computers are on the same local network link and discovery is
enabled. In Harness **Settings → Fleet**, enable LAN discovery; the Harness
scans automatically while that settings section is open. Select a discovered
node and enter its bearer token and matching `SANDBOX_FLEET_APPROVAL_SECRET`.
Use **Scan local network** to rescan immediately after a network change.
The Harness authenticates `/node/info`, checks the returned node ID and hostname
against the advertised record, and only then saves the node credentials. The
node is not selected for a run until the user chooses it separately. Use **Add a
computer** to enter a private MCP endpoint manually when discovery is disabled
or unavailable.

In the broader Trussium platform, local mDNS is one edge discovery source for
the Harness fleet view. It only finds nodes on the same multicast-enabled link;
it is not a cloud registry, relay, or cross-network connection. A future remote
fleet transport can feed the same explicit registration and trust flow, while
LAN discovery remains usable without internet access or a Trussium Cloud
account.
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

## Optional local-network discovery

mDNS/DNS-SD advertising is disabled by default. To advertise a node on the same
local link as the Harness, set `SANDBOX_MDNS_ENABLED=true`; keep the stable
`SANDBOX_NODE_ID` and a node bearer token configured. The service type is
`_trussium-mcp._tcp.local.`. The record contains only node ID, friendly hostname,
HTTP or HTTPS scheme, port, and capability hints. DNS-SD also supplies a unique
resolvable endpoint hostname whose label includes a stable digest of the node
ID. The Harness displays the friendly hostname and stable ID, connects using
the endpoint hostname, then checks `/node/info` with that node's bearer token
and verifies the authenticated node ID and friendly hostname before saving it.
Discovery never selects a run target or grants tool permissions.

Use `SANDBOX_MDNS_HOSTNAME` to choose the canonical host label advertised and
returned by authenticated `/node/info`; it takes precedence over the legacy
`SANDBOX_DISCOVERY_HOSTNAME` setting. If neither is set, the system hostname is
used. Both mDNS advertising and authenticated identity use the same hostname
normalization. DNS-SD publishes a separate, unique endpoint hostname derived
from the friendly hostname plus a stable digest of the node ID; this avoids
name collisions while preserving the friendly identity. The Harness uses the
endpoint hostname for network requests and TLS verification. Configure
`SANDBOX_TLS_CERTFILE` and `SANDBOX_TLS_KEYFILE` to make the actual Sandbox
listener serve HTTPS; mDNS reflects this listener configuration automatically.
The certificate must be trusted by the Harness and include the DNS-SD endpoint
hostname in its subject alternative names (SAN). `SANDBOX_DISCOVERY_INTERFACE`
can select the private LAN IPv4 address placed in the service record (not an
interface name). Zeroconf keeps its multicast listener on its normal interface
set so local DNS-SD packets are received on macOS and BSD hosts. Address records
refresh every 30 seconds without changing the stable node ID. A host
must have the node ID and token configured; an unauthenticated Sandbox does not
advertise.

The Rust preview enumerates active, non-point-to-point local network
interfaces directly to select private IPv4 addresses; it does not resolve the
machine hostname through a DNS server to find its LAN address. The Python
implementation also enumerates local adapters directly through `ifaddr`, so
advertising does not depend on hostname resolution. The friendly hostname is an
identity label, while DNS-SD supplies a separate `.local` endpoint. On
multi-homed machines, set `SANDBOX_DISCOVERY_INTERFACE` to use the intended LAN
for both the advertised address and multicast traffic.

Rust logs that registration was queued separately from a confirmed multicast
announcement. A log stating that the Trussium service was announced on an
interface confirms the local daemon sent it; daemon errors are reported during
the periodic refresh. A queued registration or absence of an error does not
prove that another device can receive it. Verify discovery from the Harness on
the same LAN; multicast filters and client isolation can still block delivery.
The GitHub-hosted Ubuntu runner used for current CI did not receive the two
advertisements when strict live-mDNS mode was enabled; the normal fixture-backed
CI pass does not validate multicast. Physical-device Wi-Fi testing is still
required, including a run with the internet gateway disconnected.

Both Python and Rust services can serve HTTPS directly when both TLS files are
configured and the Harness host trusts the certificate. Rust rejects a
configuration that provides only one of the two files. Its mDNS record
advertises the HTTPS scheme and Sandbox listener port; the certificate must
include the unique DNS-SD endpoint hostname in its subject alternative names.
If a reverse proxy terminates TLS for Rust, connect manually to the proxy's
HTTPS URL because mDNS advertises the Sandbox listener, not the proxy endpoint.
Without TLS, restrict HTTP to a trusted private network and acknowledge the
Harness plaintext warning.

mDNS uses local-link multicast DNS (IPv4 UDP 5353 to 224.0.0.251). It needs no
internet gateway, cloud account, DNS server, or broad subnet scan. It normally
does not cross routers or VLANs. Wi-Fi client isolation, multicast filtering,
firewalls, VPN topology, container bridge networking, and Kubernetes pod
networking can prevent announcements from reaching the Harness; those setups
are not verified by this feature. Keep the Sandbox TCP listener reachable from
the Harness on the configured port (8080 by default).

Service discovery does not configure hostname resolution on the Harness host.
After receiving the DNS-SD record, the Harness HTTP client asks the host OS to
resolve the advertised `.local` endpoint. On Linux, an mDNS-capable resolver
(for example systemd-resolved or Avahi/NSS) must be enabled; some minimal
distributions do not resolve `.local` names by default. macOS includes Bonjour
resolution, subject to local-network privacy permissions. On Windows, confirm
the active network profile and firewall allow local multicast and `.local`
resolution. If the endpoint name does not resolve, configure the OS resolver
or add the reachable node IP manually in Harness → Settings → Fleet.

Allow the Sandbox process and local-link UDP 5353 through the host firewall.
Also allow inbound TCP on the configured Sandbox port, restricted to the
trusted LAN where possible:

- **macOS:** In System Settings → Network → Firewall → Options, allow incoming
  connections for the Python/Trussium Sandbox process. Keep local-network
  multicast enabled.

  On macOS 15 and later, Bonjour is subject to Local Network privacy. Apple
  automatically allows command-line tools launched from Terminal or SSH, so a
  Sandbox started that way may not appear in **System Settings → Privacy &
  Security → Local Network**. For packaged processes requiring consent, macOS
  attributes the request to its responsible app. See [Apple’s local network
  privacy guidance](https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy).
- **Windows:** In an elevated PowerShell, replace `192.168.1.0/24` with the
  trusted LAN CIDR and `8080` with the configured port:

  ```powershell
  New-NetFirewallRule -DisplayName "Trussium Sandbox mDNS" -Direction Inbound -Protocol UDP -LocalPort 5353 -RemoteAddress 192.168.1.0/24 -Action Allow
  New-NetFirewallRule -DisplayName "Trussium Sandbox" -Direction Inbound -Protocol TCP -LocalPort 8080 -RemoteAddress 192.168.1.0/24 -Action Allow
  ```

- **Linux with UFW:** Replace the CIDR and port as above:

  ```bash
  sudo ufw allow from 192.168.1.0/24 to any port 5353 proto udp
  sudo ufw allow from 192.168.1.0/24 to any port 8080 proto tcp
  ```

For firewalld, add equivalent UDP 5353 and TCP listener rules in the active
trusted zone, limited to the LAN. The Harness host also needs outbound and
inbound local-link UDP 5353 for mDNS browsing/replies.

Discovery records are unauthenticated hints, not proof of identity. Never put
secrets, workspace paths, or allowlists in mDNS. Plain HTTP exposes credentials
and tool traffic to anyone who can observe the LAN; the Harness requires an
explicit acknowledgement before sending credentials over HTTP. Use a trusted
HTTPS certificate for protected transport. If discovery is blocked, enter the
endpoint manually in Fleet Settings; manual connection still authenticates the
node before saving.

## Two-computer Wi-Fi smoke test

Use this procedure to validate one Harness computer and one Sandbox computer on
the same Wi-Fi link. Keep the access point powered on; its internet uplink may
be disconnected. Do not use Docker bridge networking for this test because
bridges may not pass link-local multicast. Use a disposable workspace and a
temporary node ID and credentials.

Install the Sandbox from its source repository on the second computer (Python
3.12 or newer):

```bash
git clone https://github.com/trussiumhq/trussium-mcp-sandbox.git
cd trussium-mcp-sandbox
python3.12 -m venv .venv
.venv/bin/python -m pip install -e .
```

In that terminal, configure a test node and a disposable workspace. Keep the
generated token and approval secret available to enter into Harness Settings;
do not put them in source control, screenshots, or chat:

```bash
export SANDBOX_NODE_ID="lan-smoke-node-1"
export MCP_SANDBOX_TOKEN="$(python -c 'import secrets; print(secrets.token_urlsafe(32))')"
export SANDBOX_NODE_TOKEN="$MCP_SANDBOX_TOKEN"
export SANDBOX_FLEET_APPROVAL_SECRET="$(python -c 'import secrets; print(secrets.token_urlsafe(48))')"
export SANDBOX_APPROVAL_STATE_PATH="$HOME/.local/share/trussium-lan-smoke/approval-nonces.sqlite3"
export WORKSPACE_ROOT="$HOME/trussium-lan-smoke"
export SANDBOX_ALLOWED_TOOLS="read_file,write_file"
export SANDBOX_MDNS_ENABLED=true
export SANDBOX_MDNS_HOSTNAME="lan-smoke-node-1"
export HOST=0.0.0.0
export PORT=8080
mkdir -p "$WORKSPACE_ROOT" "$(dirname "$SANDBOX_APPROVAL_STATE_PATH")"
.venv/bin/trussium-mcp-sandbox
```

On Windows, create the virtual environment and install from PowerShell:

```powershell
git clone https://github.com/trussiumhq/trussium-mcp-sandbox.git
Set-Location trussium-mcp-sandbox
py -3.12 -m venv .venv
.\.venv\Scripts\python -m pip install -e .
```

Then set the same variables in that PowerShell session (`$env:NAME = "value"`),
create the workspace and approval-state parent directories, and start
`.\.venv\Scripts\trussium-mcp-sandbox.exe`. Generate each secret locally with
`py -c "import secrets; print(secrets.token_urlsafe(32))"`; use 48 bytes for
`SANDBOX_FLEET_APPROVAL_SECRET`. Set `HOST` to `0.0.0.0`, `PORT` to `8080`,
`SANDBOX_MDNS_ENABLED` to `true`, and set `SANDBOX_NODE_TOKEN` to the same value
as `MCP_SANDBOX_TOKEN`.

For a repeatable PowerShell setup, configure and start the service in the same
session:

```powershell
$env:SANDBOX_NODE_ID = "lan-smoke-node-1"
$env:MCP_SANDBOX_TOKEN = py -c "import secrets; print(secrets.token_urlsafe(32))"
$env:SANDBOX_NODE_TOKEN = $env:MCP_SANDBOX_TOKEN
$env:SANDBOX_FLEET_APPROVAL_SECRET = py -c "import secrets; print(secrets.token_urlsafe(48))"
$env:SANDBOX_APPROVAL_STATE_PATH = "$HOME\AppData\Local\trussium-lan-smoke\approval-nonces.sqlite3"
$env:WORKSPACE_ROOT = "$HOME\trussium-lan-smoke"
$env:SANDBOX_ALLOWED_TOOLS = "read_file,write_file"
$env:SANDBOX_MDNS_ENABLED = "true"
$env:SANDBOX_MDNS_HOSTNAME = "lan-smoke-node-1"
$env:HOST = "0.0.0.0"
$env:PORT = "8080"
New-Item -ItemType Directory -Force $env:WORKSPACE_ROOT | Out-Null
New-Item -ItemType Directory -Force (Split-Path $env:SANDBOX_APPROVAL_STATE_PATH) | Out-Null
& .\.venv\Scripts\trussium-mcp-sandbox.exe
```

On the Harness computer, enable discovery under **Settings → Fleet**, scan,
check the advertised hostname and node ID, then explicitly connect with the
second computer's token and approval secret. If using HTTP, acknowledge the
plaintext warning only on a trusted private network. Select that node under
**Run on computer** and submit this harmless write action:

> Create `lan-smoke-result.txt` in the selected Sandbox workspace with the exact
> contents `approved LAN test`.

Keep approval mode set to **Ask first** and approve the `write_file` action only
after confirming the selected node ID. Verify the file on the second computer.
Stop the Sandbox and confirm the node goes offline and a later action fails
closed without being sent to a different node. Then disconnect the node, remove
the disposable workspace, and rotate both temporary credentials if the network
was shared or untrusted.

This procedure proves behavior only for the tested OS, Wi-Fi access point, and
firewall configuration. To test gateway-off operation, disconnect the access
point's internet uplink while keeping its Wi-Fi radio and local peer traffic
enabled, then repeat discovery and the approved action. For multicast-blocked or
client-isolated networks, confirm the Harness explains the discovery failure
and use manual endpoint entry as the fallback; those network configurations
must be recorded separately.

## Fleet approval preview

Remote fleet **mutating tools** require a Hub-signed, short-lived, single-use
permit for the selected node and run, carrying the tool and arguments. The
Sandbox validates the signature, node, tool, arguments, expiry, and replay
status, verifies the permit run ID against `X-Trussium-Run-ID`, and rejects a
missing or mismatched permit. The node still enforces
`SANDBOX_ALLOWED_TOOLS` and `WORKSPACE_ROOT`, so a permit does not grant access
beyond its local policy. This approval flow is in preview. Local Harness mode
remains compatible and does not require fleet permits.

Discovery is opt-in and link-local. Once enabled, the Harness refreshes records
when Fleet Settings opens and periodically while that panel remains open; the
user can also request an immediate scan. DNS-SD advertises only the node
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
certificate must be trusted by the Harness host and include the unique DNS-SD
SRV endpoint hostname (not just the friendly display hostname) in its subject
alternative names (SAN). The Harness advertises `https` when TLS is configured.
Without TLS,
the bearer token and tool requests travel over plaintext HTTP and can be
observed on the LAN. A spoofed advertisement can capture the bearer token before
the Harness has verified the node identity. The Harness requires an explicit
plaintext-risk acknowledgement before it sends credentials to a discovered HTTP
endpoint. Prefer HTTPS with a trusted certificate; use HTTP only on a trusted
private network. Discovery itself does not provide encryption or authentication.

## Tool permissions

Fleet nodes (`SANDBOX_NODE_ID` is set) start with a restricted allowlist for
read-only workspace information, files, and browser actions. The
`get_workspace_info` tool returns the canonical `WORKSPACE_ROOT` for requests
such as `pwd` without executing a shell. Set `SANDBOX_ALLOWED_TOOLS` to an explicit
comma-separated list when additional tools are intended. That list replaces
the default fleet allowlist, so include every tool the node should expose.
Grant write, edit, and shell tools only to nodes that need them.

If the Harness reports that `get_workspace_info` is unavailable, update the
Sandbox package on that host and restart the service. If the host sets
`SANDBOX_ALLOWED_TOOLS`, add `get_workspace_info` to that list; the Harness
refresh should then show it under the node's allowed tools. Do not enable
`run_command` just to answer `pwd`.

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

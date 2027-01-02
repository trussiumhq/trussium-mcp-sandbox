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
# Rust advertises automatically once SANDBOX_NODE_ID and a bearer token are set.
# Set this explicitly only to override the default behavior.
# export SANDBOX_MDNS_ENABLED=true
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

In the broader Trussium platform, local mDNS is the workstation discovery
source for the Harness fleet view. It only finds nodes on the same
multicast-enabled link; it is not a cloud registry, relay, or cross-network
connection. Kubernetes workers use their Service DNS name instead of mDNS.
Both paths still require explicit registration and authenticated trust.

## Kubernetes worker

Run one Rust Sandbox worker behind a ClusterIP Service and register its stable
Service DNS name with the Harness. Do not enable mDNS in Kubernetes: pod IPs are
ephemeral, multicast is commonly unavailable across pod networks, and the
Service provides a stable in-cluster name. For the supplied manifest, the
endpoint is:

```text
https://trussium-mcp-sandbox.trussium-system.svc:8080/v1/mcp
```

The manifest is worker-only. It does not install the Harness. Create distinct
per-deployment bearer and fleet approval secrets, and create a TLS Secret whose
certificate SAN includes `trussium-mcp-sandbox.trussium-system.svc`:

```bash
kubectl -n trussium-system create secret generic trussium-mcp-sandbox \
  --from-literal=token="$(openssl rand -hex 32)" \
  --from-literal=approval-secret="$(openssl rand -hex 32)"

kubectl -n trussium-system create secret tls trussium-mcp-sandbox-tls \
  --cert=server.crt --key=server.key
```

Install the issuing CA in the Harness trust configuration before connecting.
Do not use a certificate that is merely self-signed and untrusted by the
Harness, and do not switch to plain HTTP to bypass certificate validation. The
Harness must connect from a network that can resolve and reach the ClusterIP
Service; a ClusterIP is not reachable from an ordinary laptop outside the
cluster. For an external Harness, use an authenticated HTTPS ingress or
load-balancer endpoint with a matching certificate SAN and restrict its
network access. Do not publish the worker directly to the public internet.

The supplied NetworkPolicy restricts ingress to Harness-labeled pods in the
same namespace (or the explicitly allowed Harness label). If your Harness uses
different labels or a different namespace, adjust the policy narrowly and
validate it with your cluster's CNI. Kubernetes Service DNS provides routing,
not identity or authorization: bearer authentication, per-node approval
secrets, tool allowlists, workspace scope, and user-selected run targets still
apply. The standalone manifest uses `emptyDir` for `/workspace`, so files are lost
when its pod is replaced. The approval nonce database uses a separate
`ReadWriteOnce` claim. Keep this deployment at one replica: its `Recreate`
strategy stops the old pod before mounting that claim on the replacement, so
updates interrupt service. Both probes call `GET /health/live`; verify
authenticated `GET /node/info` and MCP tool listing from the Harness after
deployment. Restrict `GET /metrics` to trusted monitoring clients with a
network or proxy policy because it does not check the MCP bearer token.

The Trussium Operator integration is implemented and released. The standalone
manifest described here remains a separate direct Harness-to-Service path.

To run the Rust port from the repository root, keep the same node environment
variables and start it with `cargo run --release --manifest-path rust/Cargo.toml`.
The variables must be exported in the same shell that starts the process; a
successful build does not configure the running server. If startup says
`SANDBOX_NODE_ID is not configured`, set the ID and token before running it.
For a release archive, the included setup script can install and start a
per-user background process without manually exporting every variable:

```bash
./install-worker.sh
```

On Windows, run `install-worker.ps1` from PowerShell. It registers a task at
user logon. The macOS `.pkg` creates and starts a per-user LaunchAgent during
installation when a user is logged in. Setup generates unique node and
approval credentials, saves them in a user-only configuration file, and
defaults to the user’s home workspace. Credentials still need to be entered
into **Harness → Settings → Fleet** only when using the manual credential
fallback. The preferred enrollment path is a one-time code: configure a
certificate trusted by the Harness with `manage-worker.sh set-tls CERT KEY`
(or `manage-worker.ps1 set-tls CERT KEY`), which updates `node.env` and
restarts the Sandbox with HTTPS enabled, then run `manage-worker.sh pair-code`
(or `manage-worker.ps1 pair-code`) and enter
the short-lived code in Fleet. The pairing code expires after five minutes and
can be claimed once. The Harness receives credentials only over verified TLS;
the local CLI never prints permanent credentials. Do not send the protected
node configuration file over chat or commit it. Installers default to HTTP
until a trusted certificate is configured; HTTP pairing fails closed. Until
then, use only a trusted private LAN. Firewall rules must allow the service's
TCP listener and local-link mDNS UDP 5353.

For archive-based Linux and macOS installs, use `manage-worker.sh` to inspect
or control the user service without printing credentials:

```bash
./manage-worker.sh status
./manage-worker.sh restart
./manage-worker.sh stop
./manage-worker.sh start
./manage-worker.sh set-tls CERT KEY
./manage-worker.sh pair-code
./manage-worker.sh update MANIFEST ARTIFACT
./manage-worker.sh uninstall
```

`uninstall` stops and removes the service and per-user binary, while retaining
the protected credential file. Add `--purge` to remove that file too. For a
macOS `.pkg` install, the LaunchAgent and generated credentials are managed for
the logged-in user. Use `trussium-mcp-sandbox-manage status|start|stop|restart|pair-code|set-tls|update|uninstall`
for that package install; it removes the per-user LaunchAgent but leaves the
root-owned binary at `/usr/local/bin`. On Windows, run the equivalent commands
with `manage-worker.ps1`; use `-Purge` with `uninstall` to delete saved
credentials.
These scripts manage the current user’s service only.

Browser control is an optional Rust build feature and requires Chrome or
Chromium installed on the node. Start a browser-enabled node with:

```bash
SANDBOX_ALLOWED_TOOLS="get_workspace_info,read_file,search_files,browser_navigate,browser_click,browser_type,browser_type_text,browser_press_key,browser_screenshot" \
SANDBOX_CHROME_PATH="/path/to/chrome" \
  cargo run --release --manifest-path rust/Cargo.toml --features browser
```

Browser tools are not added to the default fleet allowlist. Include only the
browser actions this node should be able to perform in
`SANDBOX_ALLOWED_TOOLS`, as in the example above. Restart the Sandbox after
changing its build or environment; the Harness learns capabilities and
effective permissions from the running node after it reconnects.

### macOS version range

The macOS compatibility target is the full range from macOS 11.0 through every
later supported macOS release, including macOS 11, 12, 13, 14, 15, and newer
versions. This covers Intel (`x86_64`) and Apple Silicon (`arm64`) on releases
that support each architecture. CI builds on Apple Silicon macOS 15, cross-
compiles the Intel target, sets
`MACOSX_DEPLOYMENT_TARGET=11.0`, and checks the produced binary's minimum OS
metadata. The release workflow also installs each architecture's `.pkg` on its
macOS 15 runner and checks that the per-user LaunchAgent starts and passes the
local health endpoint. Release `v0.21.3` (run
[`53070631915`](https://github.com/trussiumhq/trussium-mcp-sandbox/actions/runs/53070631915))
succeeded on both Intel (`x86_64`) and Apple Silicon (`arm64`). The core release binary
has also passed a local Harness MCP smoke on macOS 15.8.1 Intel. CI does not
run on macOS 11. The packaged service installer and runtime behavior still need
an actual macOS 11.7.4 test before compatibility across the full macOS 11+
range is confirmed. macOS 11.7.4 and 15 are validation checkpoints; passing
those alone does not demonstrate behavior on every intervening or later
release. Optional browser and desktop features need validation on
each target OS as well.

### Signed worker updates

Published release workflows create an Ed25519-signed JSON manifest for each
platform executable and include the matching raw public verification key in
the release archive and installers. The manifest authenticates executable
bytes, target, version, size, and SHA-256. Release maintainers must configure
the GitHub Actions secret `TRUSSIUM_UPDATE_SIGNING_KEY_PEM` with an Ed25519
private key before publishing. The private key is never included in source or
release assets; installers store only the derived public key in the protected
worker environment file.

Updates can be applied locally with the platform manager's `update MANIFEST
ARTIFACT` command, or requested for a selected registered worker in the Harness
using **Install latest signed update** (CLI: `trussium fleet update NODE_ID
--confirm`). The Harness relay requires verified HTTPS, a saved worker
approval secret, a worker that reports remote activation available, and
explicit confirmation. It fetches only the platform's manifest and executable
from the latest GitHub release, checks the release metadata, and sends the
artifact to the worker. The worker independently verifies the signed manifest,
target, version, digest, and size before staging it; update requests and
artifact bytes are protected by per-operation HMAC approval.

Activation runs through the installed per-user updater service/task. The
worker waits for in-flight MCP tool calls to finish before queueing the
restart, then temporarily refuses new tool calls until the service manager
restarts it. The worker manager checks an authenticated response for the
expected node ID and version. If the health/version check fails, it restores
the previous executable. The worker briefly disconnects during this single-node
restart; this is not zero-downtime. `GET /v1/updates/status`
reports the selected worker's version, target, policy, progress/state, and
whether its updater helper is available. A missing helper or unavailable
platform asset fails closed; the Harness does not route the update to another
node. The feature is implemented in both repositories, but end-to-end package
activation and rollback still require successful release-workflow and
installed-worker validation before being described as verified.

The optional MCP `update_sandbox` tool is a separate update path. It fetches a
GitHub release archive, checks the SHA-256 checksum and GitHub Actions Sigstore
attestation, stages the executable, and starts a short-lived helper to restart
and health-check the same node with rollback on failure. It is disabled unless
`SANDBOX_ENABLE_SELF_UPDATE=true`; it is only advertised when the node is in
fleet mode, has an approval secret, and its tool allowlist includes
`update_sandbox`. The Harness must still approve the mutating tool. This path
is unavailable when systemd or launchd supervises the process, because the
service manager must own restart and rollback. The worker-relay update path
above is intended for packaged workers with the matching updater service.

Kubernetes pods should not use this self-update tool. Update the image through
the signed release workflow and let Kubernetes or the Operator perform a
rolling Deployment update; each replica then follows normal readiness and
rollout behavior. In-cluster workers use Kubernetes Service DNS and TLS, not
LAN mDNS. One replica may restart during a rollout; availability depends on
replica count, readiness configuration, and disruption policy.

Authenticated `GET /v1/updates/status` reports the worker's version, target,
manual policy, current state/progress, and whether remote activation is
available. It is a read-only capability/status endpoint; update creation,
artifact upload, and activation use separate authenticated routes. Packaged
installs include the supervised updater helper; source deployments need the
matching service/task installed before remote activation is available.

On macOS `.pkg` installs, the LaunchAgent runs a per-user copy under
`~/.local/share/trussium-mcp-sandbox`, so the logged-in user can apply a
verified update without replacing the root-owned `/usr/local/bin` installer
copy. Reinstalling a newer `.pkg` refreshes the per-user copy as well.

For Rust desktop control, build with `--features desktop` and set
`SANDBOX_ENABLE_DESKTOP=true`; the `desktop` feature requires Rust 1.88 or later.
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

mDNS/DNS-SD advertising is automatic for Rust fleet nodes when a stable
`SANDBOX_NODE_ID` and a node bearer token are configured. Standalone servers
without a node ID stay quiet. Set `SANDBOX_MDNS_ENABLED=false` to disable
advertising, or `true` to explicitly enable it (a stable node ID and token are
still required). The service type is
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
used. Loopback names such as `localhost` are never advertised as a node's
friendly name: if the system hostname or an explicit hostname setting resolves
to a loopback name, the Sandbox falls back to its stable `SANDBOX_NODE_ID` (or
the real system hostname when one is available). DNS-SD advertising and
authenticated `/node/info` use the same resolver so a host cannot advertise one
name and authenticate as another. Set `SANDBOX_MDNS_HOSTNAME` when you want a
particular friendly name, and restart the Sandbox after changing it. DNS-SD
publishes a separate, unique endpoint hostname derived from the friendly
hostname plus a stable digest of the node ID; this avoids
name collisions while preserving the friendly identity. The Harness uses the
endpoint hostname for network requests and TLS verification. Configure
`SANDBOX_TLS_CERTFILE` and `SANDBOX_TLS_KEYFILE` to make the actual Sandbox
listener serve HTTPS; mDNS reflects this listener configuration automatically.
The certificate must be trusted by the Harness and include the DNS-SD endpoint
hostname in its subject alternative names (SAN). `SANDBOX_DISCOVERY_INTERFACE`
can select the private LAN IPv4 address placed in the service record (not an
interface name). Zeroconf keeps its multicast listener on its normal interface
set so local DNS-SD packets are received on macOS and BSD hosts. Address records
refresh every 30 seconds without changing the stable node ID. If the mDNS daemon
reports an asynchronous error or disconnects, the Rust advertiser drops its
stale handle and retries on a later refresh. A host
must have the node ID and token configured; an unauthenticated Sandbox does not
advertise.

At startup, `LAN discovery disabled` identifies an absent node ID or an
explicitly disabled discovery setting. `LAN discovery registration submitted`
means the local publisher accepted the registration request; it does not prove
that another device can see the record. If Fleet Settings still finds no node,
check the startup diagnostic, active LAN interface, multicast/firewall policy,
and client isolation.

The current Rust Sandbox enumerates active, non-point-to-point local network
interfaces directly to select private IPv4 addresses; it does not resolve the
machine hostname through a DNS server to find its LAN address. The friendly
hostname is an identity label, while DNS-SD supplies a separate `.local`
endpoint. On multi-homed machines, set `SANDBOX_DISCOVERY_INTERFACE` to use the
intended LAN for both the advertised address and multicast traffic.

The Rust Sandbox logs when it submits registration to the local mDNS daemon.
The daemon may report that registration is queued and later report a matching
service announcement on an interface. That announcement confirms the local
daemon sent it; it does not prove that another device received it. Daemon errors
are reported during periodic refresh. Verify discovery from the Harness on the
same LAN; multicast filters and client isolation can still block delivery.
The GitHub-hosted Ubuntu runner used for current CI did not receive the two
advertisements when strict live-mDNS mode was enabled; the normal fixture-backed
CI pass does not validate multicast. Physical-device Wi-Fi testing is still
required, including a run with the internet gateway disconnected.

The current Rust service can serve HTTPS directly when both TLS files are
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
resolution, subject to local-network privacy permissions. On Windows, local
multicast must reach the host, while `.local` resolution depends on the OS and
network configuration; firewall rules alone do not provide a resolver. If the
endpoint name does not resolve, configure a compatible OS mDNS resolver or add
the reachable node IP manually in Harness → Settings → Fleet.

Allow the Sandbox process and local-link UDP 5353 through the host firewall.
Also allow inbound TCP on the configured Sandbox port, restricted to the
trusted LAN where possible:

- **macOS:** In System Settings → Network → Firewall → Options, allow incoming
  connections for the Rust Sandbox executable (`trussium-mcp-sandbox-rs`).
  Keep local-network multicast enabled.

  On macOS 15 and later, Bonjour is subject to Local Network privacy. Apple
  automatically allows command-line tools launched from Terminal or SSH, so a
  Sandbox started that way may not appear in **System Settings → Privacy &
  Security → Local Network**. For packaged processes requiring consent, macOS
  attributes the request to its responsible app. See [Apple’s local network
  privacy guidance](https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy).
- **Windows:** The firewall rules below allow mDNS and Sandbox TCP traffic;
  they do not install or enable a `.local` resolver. Name resolution depends
  on the Windows version and network configuration. If the advertised
  endpoint hostname does not resolve on the Harness host, configure a
  compatible mDNS resolver or use the manual endpoint fallback in Fleet
  Settings. In an elevated PowerShell, replace `192.168.1.0/24` with the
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
before saving credentials. Broad subnet scans, NAT traversal, and cloud relay
are not supported. One-time pairing codes require verified HTTPS with a trusted
certificate whose SAN matches the discovered endpoint hostname; plain HTTP
pairing fails closed.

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
alternative names (SAN). The Sandbox advertises `https` when TLS is configured.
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
Grant write, edit, and shell tools only to nodes that need them. In fleet mode,
`run_command` is also stripped from `SANDBOX_ALLOWED_TOOLS` unless
`SANDBOX_UNSAFE_HOST_SHELL=true` is set.

If the Harness reports that `get_workspace_info` is unavailable, update the
Sandbox package on that host and restart the service. If the host sets
`SANDBOX_ALLOWED_TOOLS`, add `get_workspace_info` to that list; the Harness
refresh should then show it under the node's allowed tools. Do not enable
`run_command` just to answer `pwd`.

Desktop controls require both the explicit capability opt-in and corresponding
allowlist entries:

```bash
export SANDBOX_ENABLE_DESKTOP=true
export SANDBOX_ALLOWED_TOOLS="get_workspace_info,read_file,search_files,desktop_screenshot,desktop_click,desktop_type,desktop_hotkey,desktop_scroll,app_list_windows,app_focus"
cargo run --release --manifest-path rust/Cargo.toml --features desktop
```

For native application control, the Harness can ask the Sandbox to list visible
windows and focus or launch an application by its display name (for example,
`TextEdit` or `Calculator`). You do not need to provide an executable path for
each application. After it is focused, desktop screenshot, click, type, hotkey,
and scroll tools operate on that node's active desktop session. This is
separate from browser automation, which controls the Sandbox's browser session
rather than the worker's existing desktop browser window.

The host must also have a usable desktop session. On macOS, grant Screen
Recording and Accessibility permissions to the process running the Sandbox. On
Linux, configure a supported X11, Wayland, or Xvfb backend and its display
environment. Grant only the node tools needed for the task; desktop input
tools can interact with any application in that desktop session.

The Harness sends each run's actions only to its selected node; an offline or
unauthorized node fails closed rather than redirecting actions elsewhere. Node
health and MCP requests use the node bearer token. Protect the metrics endpoint
with network policy if it is exposed. For Harness UI behavior and its current
fleet limitations, see the [Harness fleet guide](https://docs.trussiumhq.com/harness/FLEET_AND_OBSERVABILITY/).

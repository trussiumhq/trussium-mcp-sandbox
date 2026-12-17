# Rust implementation: migration status

The Rust service is an incremental implementation in this repository. Python
remains the supported default for local, container, Kubernetes, and published
releases until the Rust implementation demonstrates full contract and
operational parity.

## Current preview coverage

The Rust binary currently implements:

- `GET /health/live`
- bearer-authenticated `GET /node/info` and `GET /metrics`
- CPU, memory, load, disk, and optional NVIDIA device discovery on the node
- authenticated JSON-RPC `POST /v1/mcp` for `ping`, `tools/list`, and
  `tools/call`
- `read_file`, `write_file`, `edit_file`, `search_files`, and `run_command`
- fleet tool allowlists, fail-closed mutation permits, and bounded workspace
  file/command output
- opt-in IPv4 mDNS/DNS-SD advertising using the existing service name and
  metadata, requiring a configured node ID and bearer token, with address
  refresh and graceful unregister in the server lifecycle

Workspace file operations use capability-relative filesystem access. This
does not make `run_command` an operating-system sandbox: an approved shell
command runs with the service process's host permissions, with the workspace
as its working directory. Keep shell disabled for fleet nodes unless needed,
and isolate the service using OS/container policy.

The Rust preview does not yet implement browser tools or
`WS /v1/browser/stream`, or native desktop tools. Their absence is reflected in
the Rust `tools/list` and node capabilities. Use the Python service for these
capabilities. Rust LAN discovery is implemented and opt-in. If address
resolution fails or no eligible private address remains, the old record is
withdrawn; periodic refresh retries registration when an address returns.
Discovery still needs interoperability testing across supported operating
systems, firewalls, Wi-Fi access points, VPNs, and container/network topologies
before production reliance. If multicast is unavailable, add the node manually
in Harness Fleet Settings; the Harness still authenticates node identity with
its bearer token. The Rust preview serves HTTP only, always advertises `http`,
and rejects `SANDBOX_TLS_CERTFILE` and `SANDBOX_TLS_KEYFILE`. To use HTTPS via a
reverse proxy, manually connect to the proxy's HTTPS URL and ensure its
certificate is trusted by the Harness host; mDNS does not yet advertise proxy
endpoints. Otherwise, use the Python service with direct TLS or restrict Rust
HTTP to a trusted LAN and acknowledge the Harness plaintext warning.

## Browser backend direction

The intended Rust replacement for the Python Playwright backend is
`chromiumoxide`, an optional Rust client for the Chrome DevTools Protocol
(CDP). It will control a locally installed Chrome or Chromium process; it is
not a browser engine and does not eliminate that runtime dependency. Keep it
behind a Cargo feature so file/shell-only nodes do not compile or launch a
browser. The Python service remains the supported browser backend until the
Rust implementation passes the same Harness-facing contract.

Parity means more than opening a page: implement and test the existing browser
MCP tool names and result shapes, navigation, selector and coordinate input,
typing, key presses, scrolling, screenshots, bounded timeouts, and the
authenticated `/v1/browser/stream` WebSocket with frame bounds and safe
shutdown. Browser mutations must continue to use the existing allowlist and
fleet approval checks. Do not advertise browser capability when the feature
is absent or Chromium cannot start. `chromiumoxide` does not provide
Playwright's locator auto-wait behavior, so the Rust adapter must add bounded
waits explicitly. Version 0.9.1 is now recorded as an optional Cargo dependency
for this work, but no Rust browser tools are wired into the service yet. Do not
switch the default Sandbox implementation until parity and CI checks pass.

## Local build and tests

The repository CI runs Rust formatting, Clippy, unit tests, and a binary build
on Ubuntu, macOS, and Windows. This validates compilation and the platform
independent test suite on those runners; it does **not** establish mDNS
interoperability across operating systems, firewall behavior, LAN hostname
resolution, or physical Wi-Fi support. Harness process-level smoke tests
remain Linux-only.

```bash
cargo fmt --manifest-path rust/Cargo.toml --all -- --check
cargo clippy --manifest-path rust/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path rust/Cargo.toml
cargo build --manifest-path rust/Cargo.toml
```

The `rust-harness-smoke` script launches the Rust binary and uses the same
`MCPSandboxClient` used by the Trussium Agent Harness to validate authentication,
tool discovery, workspace reads, and policy-denied calls. Set
`TRUSSIUM_HARNESS_SRC` to the Harness `src` directory, then run:

```bash
TRUSSIUM_HARNESS_SRC=../trussium-agent-harness/src \
  python rust/scripts/harness_smoke.py target/debug/trussium-mcp-sandbox-rs
```

`harness_two_node_discovery_smoke.py` starts two Rust nodes and a deterministic
Harness, calls the real discovery and explicit-connect APIs, checks authenticated
identity, approves a `write_file` run on the selected node, and verifies the
other node is neither connected nor modified. CI first attempts live mDNS; when
multicast or native `.local` resolution is unavailable it reports and uses a
service-record fixture plus a loopback resolver shim. That fallback validates
Harness routing and approval integration, not network discovery. To require
live mDNS and native hostname resolution on a multicast-capable network, set
`TRUSSIUM_REQUIRE_LIVE_MDNS=1`; strict mode has no fixture or resolver fallback:

```bash
TRUSSIUM_REQUIRE_LIVE_MDNS=1 \
  python rust/scripts/harness_two_node_discovery_smoke.py \
  rust/target/debug/trussium-mcp-sandbox-rs \
  ../trussium-agent-harness/src
```

`harness_fail_closed_smoke.py` starts two Rust nodes through the Harness, rotates
one node's bearer token, verifies the previous token is rejected and the saved
registration reports `authentication_failed`, then stops that selected node and
confirms a run fails with `fleet_node_offline` while the healthy peer is not
used as a fallback. CI runs this smoke alongside the selected-node approval
smoke. It covers token rotation and offline dispatch, but does not prove live
mDNS or a gateway-disconnected Wi-Fi network.

The discovery/approval smoke checks the shared client contract for the
implemented subset; it is not a replacement for
`tests/integration/test_two_node_fleet.py`. Full two-node parity remains blocked
on Rust browser automation, WebSocket stream, runtime integration and
cross-platform validation of mDNS/DNS-SD.

## Rollout gate

Do not change `Dockerfile`, `compose.yaml`, `deploy/kubernetes.yaml`, or release
artifacts to make Rust the default until all of the following are complete:

1. Harness two-node integration passes against the Rust service, including
   identity checks, selected-node routing, policy enforcement, approval and
   denial behavior, and token rotation.
2. Browser tools and authenticated browser streaming work with the Chromium
   runtime used by the current deployment, or the product explicitly documents
   a separate supported deployment mode.
3. Native desktop support is either ported and tested on supported OSes or
   explicitly maintained by the Python service.
4. LAN discovery interoperates across supported OS/network combinations,
   refreshes addresses reliably when multicast is available, multicast failure
   remains nonfatal, and manual endpoint flow remains available when blocked.
5. Existing Python unit, container, Kubernetes, and Harness workflows pass.
6. Benchmarks compare like-for-like workloads and images before performance or
   memory claims are made.

## Architecture notes

The Rust implementation preserves the existing HTTP/MCP surface for the
implemented subset and returns only capabilities it can execute. Browser and
desktop remain optional components; they must not add their dependencies to
the core binary or be advertised when absent. The MCP sandbox limits file
tool paths to `WORKSPACE_ROOT`, but shell commands still have the service
process's OS permissions. Provider routing, model inference, GPU/TPU scheduling,
and Harness approvals remain separate responsibilities.

# Rust implementation: migration status

`trussium-mcp-sandbox-rs` is now the default implementation for `Dockerfile`,
`compose.yaml`, and `deploy/kubernetes.yaml`. `Dockerfile.python` and the
Python package remain available for the Playwright Chromium container image and
Python-only workflows.

Rust is the target implementation for this repository. Python remains a
migration reference and compatibility path while parity and release validation
continue. New Sandbox implementation behavior belongs in Rust; do not add new
Sandbox features to the Python implementation.

## Current coverage

The Rust binary implements:

- `GET /health/live`
- bearer-authenticated `GET /node/info` and `GET /metrics`
- CPU, memory, load, disk, and optional NVIDIA device discovery
- authenticated JSON-RPC `POST /v1/mcp` for `ping`, `tools/list`, and `tools/call`
- workspace `get_workspace_info`, `read_file`, `write_file`, `edit_file`, `search_files`, and `run_command`
- fleet tool allowlists, fail-closed mutation permits, and bounded workspace output
- optional native desktop screenshot/input, visible-window listing, and application focus
- opt-in IPv4 mDNS/DNS-SD advertising with address refresh and graceful unregister
- direct HTTPS via `SANDBOX_TLS_CERTFILE` and `SANDBOX_TLS_KEYFILE` (using `rustls`, with `https` mDNS scheme)
- multi-stage container packaging via `Dockerfile` (with `Dockerfile.rust` kept in sync and `Dockerfile.python` retained for the Python + Playwright image)

Workspace file operations use capability-relative filesystem access. This does
not make `run_command` an operating-system sandbox: approved shell commands run
with the service process's host permissions. Keep shell disabled for fleet
nodes unless needed, and isolate the service using OS/container policy.

Rust LAN discovery starts automatically for a configured fleet node (stable
`SANDBOX_NODE_ID` and a bearer token). Set `SANDBOX_MDNS_ENABLED=false` to
disable it; standalone servers remain undiscoverable unless explicitly enabled.
It withdraws old records when no eligible private address remains and retries
registration as addresses return. Discovery still needs interoperability
testing across operating systems, firewalls,
Wi-Fi access points, VPNs, and container/network topologies. If multicast is
unavailable, connect manually in Harness Fleet Settings. The Harness still
authenticates node identity using its bearer token. Direct HTTPS is supported
when both `SANDBOX_TLS_CERTFILE` and `SANDBOX_TLS_KEYFILE` are set (PEM
format), and mDNS advertises the `https` scheme when enabled; setting only one
of the two variables is rejected. For HTTPS via a reverse proxy, manually
connect to the proxy URL and trust its certificate; mDNS does not advertise
proxy endpoints. Otherwise, restrict Rust HTTP to a trusted LAN and
acknowledge the Harness plaintext warning.

## Optional Rust browser build

The Rust preview has an optional `browser` Cargo feature backed by
`chromiumoxide`, which controls a locally installed Chrome/Chromium executable
through the Chrome DevTools Protocol (CDP). It does not bundle Chromium. Build
it on a node with Chrome/Chromium installed:

```bash
SANDBOX_CHROME_PATH=/path/to/chrome \
  cargo run --manifest-path rust/Cargo.toml --features browser
```

This feature wires the Harness-facing browser MCP tools: navigation, selector
and coordinate clicks, typing, key presses, scrolling, history, and screenshots.
It also exposes authenticated `WS /v1/browser/stream` using the same bearer
token as MCP. The stream polls bounded PNG screenshots at 2 frames per second;
it does not implement Playwright's screencast protocol. The Rust adapter adds
bounded selector waits, action timeouts, and screenshot size limits. Browser
mutations still require fleet approval and node policy permission; screenshots
are read-only.

Browser startup is attempted when the feature is enabled. If Chrome is missing
or cannot start, the service continues for non-browser tools and omits browser
tools and capability from MCP and node metadata. Use `SANDBOX_CHROME_PATH` to
override executable discovery. This is not yet full Playwright parity. Rust
browser behavior still needs its CI smoke test, Harness contract validation,
and broader OS/network coverage before release cutover.

Chromium's own sandbox remains enabled by default. `SANDBOX_CHROME_NO_SANDBOX=1`
is an explicit escape hatch for isolated CI/container environments that prevent
Chromium from creating its normal Linux sandbox (for example, due to disabled
unprivileged user namespaces). Do not enable it for a browser service exposed to
untrusted pages or users; use a host that supports Chromium's sandbox instead.

## Optional Rust desktop build

The Rust service also has an optional `desktop` Cargo feature backed by `xcap`
and `enigo` for native desktop automation (`desktop_screenshot`,
`desktop_click`, `desktop_type`, `desktop_hotkey`, `desktop_scroll`,
`app_list_windows`, and `app_focus`):

```bash
SANDBOX_ENABLE_DESKTOP=true \
  cargo run --manifest-path rust/Cargo.toml --features desktop
```

Even when compiled with `--features desktop`, the `"desktop"` capability and
`desktop_*` tools are only advertised when `SANDBOX_ENABLE_DESKTOP=true` (or
`1`) and not excluded by `SANDBOX_ALLOWED_TOOLS`. `desktop_screenshot` is
read-only, while `desktop_click`, `desktop_type`, `desktop_hotkey`, and
`desktop_scroll`, and `app_focus` require fleet approval permits in fleet mode.
`app_list_windows` is read-only. This optional
feature requires Rust 1.88 or later because its Wayland capture dependency uses
language/library features stabilized in that toolchain. On Linux, building
with `--features desktop` requires X11/Wayland/PipeWire/EGL development libraries
(`libxdo-dev`, `libxcb1-dev`, `libxrandr-dev`, `libdbus-1-dev`,
`libpipewire-0.3-dev`, `libwayland-dev`, `libgbm-dev`, `libdrm-dev`,
`libegl1-mesa-dev`, `libclang-dev`, `pkg-config`).

## Local build and tests

Standard Rust CI runs formatting, Clippy, unit tests, and a binary build on
Ubuntu, macOS, and Windows without browser support. A dedicated Linux CI job
installs Chromium and builds, tests, and smoke-tests the optional Rust browser
tools and authenticated screenshot stream. The browser smoke opts out of the
Chromium sandbox only for its ephemeral hosted-runner process, which loads its
local test page. CI does not prove physical Wi-Fi
discovery or behavior across routers, VLANs, firewalls, and client isolation.
Harness process-level smoke tests are Linux-only.

```bash
cargo fmt --manifest-path rust/Cargo.toml --all -- --check
cargo clippy --manifest-path rust/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path rust/Cargo.toml --locked
cargo build --manifest-path rust/Cargo.toml --locked
cargo test --manifest-path rust/Cargo.toml --locked --features browser
cargo clippy --manifest-path rust/Cargo.toml --locked --all-targets --features browser -- -D warnings
cargo test --manifest-path rust/Cargo.toml --locked --features desktop
cargo clippy --manifest-path rust/Cargo.toml --locked --all-targets --features desktop -- -D warnings
```

The `rust-harness-smoke` script uses the Harness `MCPSandboxClient` to validate
authentication, tool discovery, workspace reads, and policy-denied calls. Set
`TRUSSIUM_HARNESS_SRC` to the Harness `src` directory and run:

```bash
TRUSSIUM_HARNESS_SRC=../trussium-agent-harness/src \
  python rust/scripts/harness_smoke.py target/debug/trussium-mcp-sandbox-rs
```

`harness_two_node_discovery_smoke.py` starts two Rust nodes and a deterministic
Harness, uses discovery and explicit connect, checks authenticated identity,
approves a `write_file` run on the selected node, and verifies the other node
is not connected or modified. CI attempts live mDNS; when multicast or native
`.local` resolution is unavailable it reports and uses a service-record
fixture plus loopback resolver shim. The latest GitHub-hosted Rust CI run
observed the two live mDNS advertisements but used that test-only loopback
shim for endpoint requests. This validates advertisement and Harness routing,
not native `.local` resolution or discovery between physical devices.
`TRUSSIUM_REQUIRE_LIVE_MDNS=1` requires observed live DNS-SD records; the smoke
still uses its loopback resolver shim for endpoint requests. There is no strict
native `.local` resolution mode in this smoke yet, so native hostname resolution
must be checked separately on each target OS. Keep the physical Wi-Fi checks
listed in [Fleet setup](FLEET_SETUP.md) marked unverified until they are run on
two real devices, including with the internet gateway disconnected.

`harness_fail_closed_smoke.py` rotates one node's bearer token, verifies the
old token is rejected and registration reports `authentication_failed`, then
stops the selected node and confirms dispatch fails as `fleet_node_offline`
without using a healthy peer as fallback. CI runs this alongside approval
coverage; it does not prove live mDNS or gateway-disconnected Wi-Fi.

The browser CI smoke uses a local test page and covers tool discovery,
navigation, typing, key press, clicks, scrolling, screenshot resizing, history,
and the authenticated screenshot WebSocket. It does not replace complete
Harness browser integration or browser-enabled checks on every operating
system.

### Parity & benchmark verification

`rust/scripts/benchmark_parity.py` launches both the Python sandbox
(`trussium_mcp_sandbox.app`) and the compiled Rust binary
(`trussium-mcp-sandbox-rs`) on ephemeral localhost ports with identical
workspace and auth configuration. It verifies `/health/live`, `/node/info`, and
`tools/list` contract parity and reports startup time, `tools/list` p50/p95
latency, process RSS memory, and Rust binary size:

```bash
cargo build --manifest-path rust/Cargo.toml --locked
uv run python rust/scripts/benchmark_parity.py
```

Linux CI runs this check in the `rust` job on every push and pull request.

## Rollout status

`Dockerfile`, `compose.yaml`, and `deploy/kubernetes.yaml` now default to
`trussium-mcp-sandbox-rs` (`Dockerfile.python` is retained for the Python +
Playwright image). Remaining parity and release criteria are:

1. Harness two-node integration passes against Rust: identity, selected-node
   routing, policy, approval/denial, and token rotation.
2. Browser tools and authenticated streaming pass the Chromium-backed CI smoke
   and the same Harness-facing integration contract.
3. Native desktop support is tested on supported OSes, or unsupported
   operations are clearly reported by Rust without falling back to Python.
4. LAN discovery interoperates across supported OS/network combinations,
   refreshes addresses, keeps multicast failure nonfatal, and retains manual
   endpoint entry when discovery is blocked.
5. Rust unit, container, Kubernetes, and Harness workflows pass; legacy Python
   checks may remain during migration but are not the target release path.
6. Benchmarks compare like-for-like workloads and images before performance or
   memory claims are made.

## Architecture notes

Rust preserves the HTTP/MCP surface for its implemented subset and returns only
capabilities it can execute. Browser and desktop are optional components; they
must not add dependencies to the core binary or be advertised when absent.
File tools are scoped to `WORKSPACE_ROOT`, but shell commands retain the service
process's OS permissions. Provider routing, model inference, GPU/TPU scheduling,
and Harness approvals remain separate responsibilities.

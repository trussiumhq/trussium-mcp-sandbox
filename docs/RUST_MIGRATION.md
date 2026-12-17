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
- opt-in IPv4 mDNS/DNS-SD node advertisement using the existing service name,
  metadata, token precondition, and refresh lifecycle

Workspace file operations use capability-relative filesystem access. This
does not make `run_command` an operating-system sandbox: an approved shell
command runs with the service process's host permissions, with the workspace
as its working directory. Keep shell disabled for fleet nodes unless needed,
and isolate the service using OS/container policy.

The Rust preview does not yet implement browser tools or
`WS /v1/browser/stream`, or native desktop tools. Their absence is reflected in
the Rust `tools/list` and node capabilities. Use the Python service for these
capabilities. The mDNS publisher is opt-in and skips startup when multicast or
LAN address resolution is unavailable; validate discovery between the target
operating systems and networks before relying on it in production. The Rust
preview serves HTTP only; it rejects `SANDBOX_TLS_CERTFILE` and
`SANDBOX_TLS_KEYFILE`. Terminate TLS at a trusted reverse proxy or use the
Python service when direct TLS is required.

## Local build and tests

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

This smoke test checks the shared client contract for the implemented subset;
it is not a replacement for `tests/integration/test_two_node_fleet.py`. Full
two-node parity remains blocked on Rust browser automation, WebSocket stream,
and mDNS/DNS-SD support.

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
   refreshes addresses reliably when multicast is available, and manual
   endpoint flow remains available when it is blocked.
5. Existing Python unit, container, Kubernetes, and Harness workflows pass.
6. Benchmarks compare like-for-like workloads and images before performance or
   memory claims are made.

## Architecture notes

The Rust implementation preserves the existing HTTP/MCP surface for the
implemented subset and returns only capabilities it can execute. Browser and
desktop remain optional future components; they must not add their dependencies
to the core binary or be advertised when absent. The MCP sandbox limits file
tool paths to `WORKSPACE_ROOT`, but shell commands still have the service
process's OS permissions. Provider routing, model inference, GPU/TPU scheduling,
and Harness approvals remain separate responsibilities.

# ADR 0001: Incremental Rust service with Python parity gate

- **Status:** Accepted
- **Date:** 2026-12-17

## Context

The Sandbox is a Python FastAPI application with MCP tools, Playwright browser
control, native desktop backends, mDNS/DNS-SD, and durable single-use fleet
approval permits. Replacing it all at once would risk breaking the Harness
contract and dropping platform-specific behavior. Rust may improve throughput
and resource use, but those benefits must be measured with equivalent features
and workloads.

## Decision

Develop Rust in the same repository as an incremental implementation. Keep the
Python service as the default for local use, containers, Kubernetes, and
releases until the Rust service passes the Harness contract and feature parity
gate. The Rust service must advertise only implemented tools and capabilities.

The Rust core uses Tokio and Axum for async HTTP, Serde for JSON, `subtle` for
constant-time bearer comparison, and capability-relative filesystem access for
workspace file operations. Optional browser and desktop implementations stay
outside the minimum core and must be validated on their actual runtimes and
operating systems.

The optional Rust `browser` feature now uses `chromiumoxide` over the Chrome
DevTools Protocol and requires a separately installed Chrome/Chromium binary.
It implements the current browser MCP tools and an authenticated screenshot
WebSocket, but the stream uses bounded PNG polling rather than Playwright's
screencast protocol. This is partial browser support, not feature parity; the
Python Playwright implementation remains the supported default.

## Consequences

- Python and Rust CI run side by side during migration.
- Full browser parity and native desktop support remain explicit work; Python
  continues to serve the supported default path. Rust's optional browser
  feature is separately built and tested with Chromium in Linux CI. Rust also
  has opt-in mDNS/DNS-SD advertising in its server lifecycle; multi-OS/network
  interoperability and failure behavior still need validation. Manual endpoint
  entry remains the fallback when multicast is blocked.
- A Rust binary or image is a preview until the Harness integration and
  operational checks pass.
- Shell execution is not an OS sandbox. It runs with the service process's
  permissions and needs explicit policy/isolation.
- Performance, memory, static-linking, and image-size claims require measured
  benchmarks after parity.

## Revisit when

Rust passes the two-node Harness integration, browser/desktop behavior has a
documented support strategy, LAN discovery works, and equivalent workload
benchmarks are available.

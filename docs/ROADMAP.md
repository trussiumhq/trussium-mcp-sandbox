# Trussium MCP Sandbox roadmap

This roadmap tracks the Rust Sandbox work with the Agent Harness. “Implemented”
means code and automated tests exist; it does not imply every operating system
or physical LAN setup has been tested.

## Current foundation

- Rust is the supported implementation path. Python remains a compatibility
  reference during the migration.
- Core MCP, workspace, policy, discovery advertisement, and direct HTTPS
  support are implemented.
- Worker installers create a per-user background service on macOS, Linux, and
  Windows. The macOS installer builds separate Intel and Apple Silicon
  packages.
- A one-time local pairing code and HTTPS claim route are implemented. The
  Harness must trust the node certificate and the certificate SAN must match
  the discovered endpoint. Pairing remains unavailable over plain HTTP.
- Signed update verification, release manifest signing, public-key
  provisioning, and stage/activate/rollback service scripts are implemented.
- Harness pairing, first-launch local worker setup, Cloud/local routing, and
  native local bundles landed in Harness PRs [#339](https://github.com/trussiumhq/trussium-agent-harness/pull/339)
  and [#341](https://github.com/trussiumhq/trussium-agent-harness/pull/341).
  Their CI passed, including Linux/Windows desktop bundles, macOS PKG
  validation, and CPU/Rust two-node fleet integration. This is CI evidence;
  it does not replace testing on separate physical computers.
- Sandbox release `v0.21.3` (run
  [`53070631915`](https://github.com/trussiumhq/trussium-mcp-sandbox/actions/runs/53070631915))
  includes the first-install `verify-install` command and signed worker update
  assets across Linux (`x86_64` archive and `.deb`), Windows (`x86_64` zip and
  `.msi`), macOS Intel (`x86_64` archive and `.pkg`), and macOS Apple Silicon
  (`arm64` archive and `.pkg`). Earlier `v0.20.0` missed arm64 uploads because
  the package install smoke ran on an Intel runner; Sandbox PR
  [#96](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/96) fixed that
  by moving arm64 package build/install checks to Apple Silicon, and PR
  [#97](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/97) added
  `set-tls` to the worker management scripts. Both PRs are merged. This is CI
  packaging evidence, not physical installed-worker update/rollback evidence or
  runtime compatibility on macOS 11.7.4.

## Next milestones

1. **Pairing release validation:** extend cross-repository CI to exercise the
   complete HTTPS pairing flow, including certificate validation, failed
   storage, and credential redaction on macOS, Windows, and Linux. Harness
   unit coverage exercises expiry, replay, rotation, and independent
   pairing-service instances. Existing two-node CI validates discovery,
   authenticated registration, approval, and selected-node routing, but not a
   complete pairing-code claim between separate physical computers.
2. **TLS setup:** provide a clear certificate provisioning path for local
   nodes. Preserve system CA and hostname validation. Do not silently accept
   self-signed certificates or fall back to HTTP for pairing.
3. **Worker update release validation:** exercise the existing Harness update
   status, manual install, and signed artifact relay against an installed
   packaged worker. The Rust worker drains in-flight MCP tool calls before
   accepting an update restart and rejects new calls after restart is queued
   ([issue #92](https://github.com/trussiumhq/trussium-mcp-sandbox/issues/92));
   focused tests cover both behaviors and passed in post-merge run
   [#195](https://github.com/trussiumhq/trussium-mcp-sandbox/actions/runs/51668846725).
   Rust tests passed for signature/tamper/target/version/size/digest checks and
   staged-file rollback. The Linux/macOS installer smoke uses a fake worker to
   exercise update success plus health/version-mismatch rollback; the Windows
   installer smoke does not run an update. These do not replace an installed
   release-worker update/rollback test. The worker exposes a manual-only update capability. Harness PR
   [#347](https://github.com/trussiumhq/trussium-agent-harness/pull/347) merged
   per-worker automatic and maintenance-window policies on the Harness side
   while retaining the worker's signed verification and active-call drain.
   Verify activation, authenticated version confirmation,
   health-check failure, and rollback on an installed packaged worker; retain
   safeguards against updating during active work.
4. **Offline relay validation:** test Harness relay of signed update bytes on
   a trusted LAN without an internet gateway. Verify the worker enforces the
   same signature, target, version, size, and digest checks regardless of
   artifact source.
5. **LAN validation:** test automatic discovery and explicit pairing on a
   Wi-Fi LAN with the internet gateway disconnected. Test blocked multicast,
   client isolation, firewall denial, hostname/IP changes, stale records, and
   manual endpoint fallback.
6. **macOS compatibility:** target the full macOS range beginning with macOS
   11.0 and continuing through every later supported macOS release, for Intel
   and Apple Silicon where the OS release supports that hardware. Build on both
   Apple Silicon CI runners, cross-compiling the Intel architecture. The core
   release binary passes a Harness MCP smoke on macOS 15.8.1 Intel. The release
   workflow [#81](https://github.com/trussiumhq/trussium-mcp-sandbox/actions/runs/51668846556)
   passed the Intel package install/service-health smoke and arm64 package
   install/architecture checks on macOS 15 CI. The arm64 service-health check
   was skipped because its runner was x86_64. Test the packaged installer and
   service on macOS 11.7.4 before calling
   the full package range runtime-validated. These macOS 15 package checks do
   not establish 11.7.4 compatibility. Also verify each optional browser and
   desktop feature on the
   OS versions it claims to support.
7. **Deployment validation:** verify the standalone Kubernetes manifest's
   storage, single-replica update behavior, probe meaning, and restricted metrics
   access in a representative cluster.
8. **Documentation/release gate:** keep README, fleet setup, Harness CLI/UI
   docs, ADRs, release notes, and downloads aligned with tested behavior. Run
   the full CI matrix and the two-node Harness integration before release.

## Compatibility statement

The intended macOS support range starts at macOS 11.0 and includes every later
supported macOS release, not only the versions named in this document. This
includes macOS 11, 12, 13, 14, 15, and newer releases. Support applies to Intel
and Apple Silicon where each macOS release supports that hardware. Release builds set a macOS 11.0
deployment target and CI checks the resulting binary metadata on Apple Silicon
macOS 15, including a cross-compiled Intel artifact. Release workflow
[#81](https://github.com/trussiumhq/trussium-mcp-sandbox/actions/runs/51668846556)
completed successfully, including the Intel package install/service-health
smoke and arm64 package install/architecture checks on macOS 15 CI, plus the
universal macOS binary archive (the arm64 service-health check was skipped on
the x86_64 runner in that earlier run). Subsequent release `v0.21.3` (run
[`53070631915`](https://github.com/trussiumhq/trussium-mcp-sandbox/actions/runs/53070631915))
succeeded on both Intel (`x86_64`) and Apple Silicon (`arm64`) runners. The core binary
also passed a Harness MCP smoke on macOS 15.8.1 Intel. Until the
packaged service is run on macOS 11.7.4, report full package compatibility as
unverified. Keep Intel (`x86_64`) and Apple Silicon (`arm64`) package and test
results separate. Actual macOS 11.7.4 PKG and service behavior remains
unverified.

## Follow-up tracking

Remaining Harness and Sandbox release-readiness work is tracked in
[Harness issue #342](https://github.com/trussiumhq/trussium-agent-harness/issues/342):
signed remote update lifecycle validation, physical-host macOS 11.7.4 and 15
checks, and accurate documentation of completed versus unverified behavior.

### Physical validation blockers

**Status: blocked; no individual is assigned.** The owner role is the Sandbox
release maintainer. The next action is to assign a maintainer with access to a
macOS 11.7.4 Intel host and a two-host Wi-Fi LAN. Keep both checks open until
dated evidence is recorded.

- **macOS 11.7.4 Intel:** record the host model and architecture, tested
  package version and SHA-256, package install result, LaunchAgent/service
  health, and a Harness MCP smoke result.
- **Physical LAN:** with the internet gateway disconnected, record discovery,
  pairing, one approved action, fail-closed behavior after stopping the
  Sandbox, and the manual endpoint fallback. Record the host models and
  network conditions.

These checks remain incomplete until the evidence is attached to issue #342.

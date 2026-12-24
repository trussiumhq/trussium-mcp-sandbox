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
  The `TRUSSIUM_UPDATE_SIGNING_KEY_PEM` Actions secret is configured and its
  key pair was validated. A tagged release still needs to publish and verify
  signed update assets end to end.

## Next milestones

1. **Pairing release validation:** exercise the merged Harness pairing API in
   cross-repository CI; test certificate validation, failed storage, and
   credential redaction on macOS, Windows, and Linux. Harness unit coverage
   already exercises expiry, replay, rotation, and independent pairing-service
   instances. The two-node Rust smoke validates discovery, explicit credential
   registration, approval, and selected-node routing; it does not yet exercise
   the full HTTPS pairing flow.
2. **TLS setup:** provide a clear certificate provisioning path for local
   nodes. Preserve system CA and hostname validation. Do not silently accept
   self-signed certificates or fall back to HTTP for pairing.
3. **Worker updates:** expose update policy, version, and progress in the
   Harness; add authenticated post-restart version confirmation. The Rust
   worker now drains active MCP tool calls before accepting an update restart
   and rejects new calls once restart is queued ([issue #92](https://github.com/trussiumhq/trussium-mcp-sandbox/issues/92)).
   Focused tests cover both behaviors; CI validation is pending.
4. **Offline relay:** let the Harness relay verified update bytes across the
   trusted LAN when a worker cannot reach the internet. The worker must verify
   the same signature and manifest.
5. **LAN validation:** test automatic discovery and explicit pairing on a
   Wi-Fi LAN with the internet gateway disconnected. Test blocked multicast,
   client isolation, firewall denial, hostname/IP changes, stale records, and
   manual endpoint fallback.
6. **macOS compatibility:** target the full macOS range beginning with macOS
   11.0 and continuing through every later supported macOS release, for Intel
   and Apple Silicon where the OS release supports that hardware. Build on both
   Apple Silicon CI runners, cross-compiling the Intel architecture. The core
   release binary passes a Harness MCP smoke on macOS 15.8.1 Intel. The release
   workflow now installs each architecture's package and checks its service
   health on the matching macOS 15 runner; obtain a passing package-test Actions
   run before treating that as evidence. Test the packaged installer and service on macOS
   11.7.4 before calling the full package range runtime-validated. Also verify
   each optional browser and desktop feature on the OS versions it claims to
   support.
7. **Documentation/release gate:** keep README, fleet setup, Harness CLI/UI
   docs, ADRs, release notes, and downloads aligned with tested behavior. Run
   the full CI matrix and the two-node Harness integration before release.

## Compatibility statement

The intended macOS support range starts at macOS 11.0 and includes every later
supported macOS release, not only the versions named in this document. This
includes macOS 11, 12, 13, 14, 15, and newer releases. Support applies to Intel
and Apple Silicon where each macOS release supports that hardware. Release builds set a macOS 11.0
deployment target and CI checks the resulting binary metadata on Apple Silicon
macOS 15, including a cross-compiled Intel artifact. The release workflow
includes package install and service-health smokes for both architectures on
Apple Silicon macOS 15, pending a successful package-test Actions run. The
core binary also passed a Harness MCP smoke on macOS 15.8.1 Intel. Until the
packaged service is run on macOS 11.7.4, report full package compatibility as
unverified. Keep Intel (`x86_64`) and Apple Silicon (`arm64`) package and test
results separate.

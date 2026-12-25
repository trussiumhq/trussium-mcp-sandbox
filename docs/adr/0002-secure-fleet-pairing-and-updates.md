# ADR 0002: Explicit LAN pairing and signed worker updates

- **Status:** Accepted; core implementation is merged, end-to-end release validation remains in progress
- **Date:** 2026-12-22

## Context

The Harness needs to discover and operate Sandbox nodes on a private Wi-Fi LAN,
including when the internet gateway is unavailable. mDNS records are
unauthenticated and can be spoofed, so discovery cannot establish trust or
grant access. Copying permanent node credentials by hand makes enrollment
error-prone. Remote worker updates must also work without treating LAN
discovery or a downloaded artifact as trustworthy.

## Decision

- mDNS/DNS-SD advertises only non-secret node identity and capability hints.
  The user explicitly selects and pairs each node; discovery never selects a
  run target or silently redirects work.
- A node issues a short-lived, single-use pairing code locally. The Harness
  claims it over HTTPS with normal certificate-chain and hostname validation,
  checks the returned stable node ID using the issued node token, and only
  then persists credentials. There is no plaintext HTTP pairing or silent
  trust-on-first-use certificate bypass.
- Each Harness run retains its selected node. If that node goes offline, the
  action fails closed rather than moving to a different worker.
- Worker update packages are verified against a signed manifest and a
  configured public key before staging. Activation keeps a rollback copy;
  the service must restart and pass a health check before the prior version is
  discarded. Activation waits for in-flight MCP tool calls to finish, then
  rejects new tool calls once restart is queued. A single-node restart still
  causes a brief disconnect and can interrupt clients that are not represented
  as active MCP calls.
- Offline LAN update relay is a Harness distribution path, not a trust bypass:
  the worker performs the same signature, version, target, size, and digest
  checks regardless of where bytes came from.

## Consequences

- Pairing requires a certificate trusted by the Harness and whose SAN matches
  the advertised endpoint hostname. Installers must make this trust setup
  understandable and may not claim one-click pairing before certificate
  provisioning is available.
- HTTP remains available only as an explicitly acknowledged trusted-LAN
  fallback for existing manual registration. It is unencrypted and is not a
  secure pairing transport.
- Platform manager scripts can apply a locally supplied signed artifact,
  restart the user service, check `/health/live`, and roll back on failure.
  Harness manual update/status and signed artifact relay flows are implemented.
  Sandbox release `v0.20.0` includes first-install `verify-install` and
  signed worker update assets. Linux, Windows, macOS Intel, and universal
  macOS archive jobs passed. The arm64 archive and PKG upload did not complete
  because the arm64 package was installed on an Intel runner and failed in
  postinstall. Sandbox PR
  [#96](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/96) adds
  native-architecture package install validation and routes the arm64 job to
  Apple Silicon. The arm64 package and release assets still need to be rebuilt
  after that fix. Sandbox post-merge run
  [#195](https://github.com/trussiumhq/trussium-mcp-sandbox/actions/runs/51668846725)
  passed all 10 jobs, including two-node Harness dispatch and optional desktop
  checks. Rust tests cover signature/tamper/target/version/size/digest checks
  and staged-file rollback. The Linux/macOS installer smoke uses a fake worker
  for update success and health/version-mismatch rollback; the Windows
  installer smoke does not run an update. A packaged release worker has not yet
  completed an end-to-end update followed
  by forced rollback. The released Harness remains manual-only. Harness PR
  [#347](https://github.com/trussiumhq/trussium-agent-harness/pull/347) adds
  configurable automatic and maintenance-window policies; its current-head CI
  and desktop checks passed, but it is still open and is not part of a released
  Harness. The worker continues to enforce
  signed artifact verification and drain active MCP calls before restart. Do
  not call worker updates release-validated until installed-package update and
  rollback checks pass.
- macOS compatibility targets the full range from 11.0 through every later
  supported macOS release, on Intel and Apple Silicon where the OS supports
  that architecture. Packages use a minimum deployment target of 11.0. This
  build setting is not proof of runtime support; test the oldest release and
  current release on each architecture before making a compatibility claim.

## Revisit when

The pairing flow has cross-process single-use guarantees and tested certificate
validation; installers provide a documented trusted TLS setup; signed updates
are staged, restarted, health-checked, and rolled back on failure; and package
tests pass on macOS 11.7.4 and the current macOS release on both supported
architectures where hardware is available. Those checkpoints do not replace
dependency and release validation across the full 11+ target range.

The next release-readiness work is tracked in
[Harness issue #342](https://github.com/trussiumhq/trussium-agent-harness/issues/342).

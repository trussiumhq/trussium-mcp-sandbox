# CHANGELOG

<!-- version list -->

## v0.22.1 (2027-01-02)

### Bug Fixes

- **ci**: Load the Kubernetes manifest image tag
  ([#101](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/101),
  [`3a49fb9`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/3a49fb9f8994dfad9eaf4dd8230f299875b417de))

### Documentation

- Assign Kubernetes validation follow-ups
  ([#101](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/101),
  [`3a49fb9`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/3a49fb9f8994dfad9eaf4dd8230f299875b417de))

- Assign physical validation follow-up
  ([#99](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/99),
  [`d46c459`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d46c459b864d60e6d72885e0c9aea413bfdd4557))

- Clarify Kubernetes deployment validation
  ([#101](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/101),
  [`3a49fb9`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/3a49fb9f8994dfad9eaf4dd8230f299875b417de))

- Clarify Sandbox Kubernetes operations
  ([#101](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/101),
  [`3a49fb9`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/3a49fb9f8994dfad9eaf4dd8230f299875b417de))

- Refresh Sandbox release readiness guidance
  ([#99](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/99),
  [`d46c459`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d46c459b864d60e6d72885e0c9aea413bfdd4557))


## v0.22.0 (2027-01-01)

### Code Style

- **clippy**: Replace manual_unwrap_or in initialize handler
  ([#102](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/102),
  [`49df46c`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/49df46c3d97d6a5fab86360b4ebddd8dc3db914b))

### Features

- **mcp**: Add standard MCP initialize handshake and stdio transport
  ([#102](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/102),
  [`49df46c`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/49df46c3d97d6a5fab86360b4ebddd8dc3db914b))


## v0.21.3 (2027-01-01)

### Bug Fixes

- Normalize worker version checks, harden set-tls, and refresh docs
  ([#98](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/98),
  [`3f3f5fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/3f3f5fb20adf76c3f466bee3609ab8d9fc60ab7f))

### Code Style

- Format rust/src/main.rs ([#98](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/98),
  [`3f3f5fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/3f3f5fb20adf76c3f466bee3609ab8d9fc60ab7f))


## v0.21.2 (2026-12-28)

### Bug Fixes

- Keep mDNS discovery available with selected address
  ([#47](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/47),
  [`ec2cf38`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/ec2cf38b47d24511a0c5233009503ff33aa8b3df))

- Run mDNS advertiser outside async lifespan
  ([#47](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/47),
  [`ec2cf38`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/ec2cf38b47d24511a0c5233009503ff33aa8b3df))

- Run mDNS lifecycle outside async event loop
  ([#47](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/47),
  [`ec2cf38`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/ec2cf38b47d24511a0c5233009503ff33aa8b3df))

### Code Style

- Format refresh wait call ([#47](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/47),
  [`ec2cf38`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/ec2cf38b47d24511a0c5233009503ff33aa8b3df))


## v0.21.1 (2026-12-28)

### Bug Fixes

- **ci**: Export ephemeral update key before signing manifest
  ([#96](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/96),
  [`98782fc`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/98782fcdde0e3abae1a4e101311da9bcc7cdf81b))

- **ci**: Run arm64 macOS package smoke test natively
  ([#96](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/96),
  [`98782fc`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/98782fcdde0e3abae1a4e101311da9bcc7cdf81b))

- **ci**: Verify native macOS package manifests before install
  ([#96](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/96),
  [`98782fc`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/98782fcdde0e3abae1a4e101311da9bcc7cdf81b))

- **ci**: Write ephemeral signing key to runner environment
  ([#96](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/96),
  [`98782fc`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/98782fcdde0e3abae1a4e101311da9bcc7cdf81b))

- **ci**: Write test signing key to GitHub environment
  ([#96](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/96),
  [`98782fc`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/98782fcdde0e3abae1a4e101311da9bcc7cdf81b))

### Testing

- **ci**: Install macOS packages on native architectures
  ([#96](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/96),
  [`98782fc`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/98782fcdde0e3abae1a4e101311da9bcc7cdf81b))


## v0.21.0 (2026-12-28)

### Documentation

- Align update policy roadmap with Harness PR
  ([#94](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/94),
  [`1152528`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1152528d4f14915bdcb2eab0bee1e52f97f2853e))

- Clarify macOS arm64 release smoke limits
  ([#94](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/94),
  [`1152528`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1152528d4f14915bdcb2eab0bee1e52f97f2853e))

- Clarify update test evidence ([#94](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/94),
  [`1152528`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1152528d4f14915bdcb2eab0bee1e52f97f2853e))

- Clarify worker update test coverage
  ([#94](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/94),
  [`1152528`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1152528d4f14915bdcb2eab0bee1e52f97f2853e))

- Distinguish arm64 package architecture smoke
  ([#94](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/94),
  [`1152528`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1152528d4f14915bdcb2eab0bee1e52f97f2853e))

- Qualify macOS arm64 package validation
  ([#94](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/94),
  [`1152528`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1152528d4f14915bdcb2eab0bee1e52f97f2853e))

- Record completed universal macOS release job
  ([#94](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/94),
  [`1152528`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1152528d4f14915bdcb2eab0bee1e52f97f2853e))

- Record current worker release dependency
  ([#94](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/94),
  [`1152528`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1152528d4f14915bdcb2eab0bee1e52f97f2853e))

- Record signed worker release validation
  ([#94](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/94),
  [`1152528`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1152528d4f14915bdcb2eab0bee1e52f97f2853e))

- Record v0.20.0 arm64 package validation gap
  ([#94](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/94),
  [`1152528`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1152528d4f14915bdcb2eab0bee1e52f97f2853e))

- Refresh worker release validation record
  ([#94](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/94),
  [`1152528`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1152528d4f14915bdcb2eab0bee1e52f97f2853e))

- Refresh worker release validation roadmap
  ([#94](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/94),
  [`1152528`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1152528d4f14915bdcb2eab0bee1e52f97f2853e))

- Remove duplicate update validation note
  ([#94](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/94),
  [`1152528`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1152528d4f14915bdcb2eab0bee1e52f97f2853e))

- Update worker release validation status
  ([#94](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/94),
  [`1152528`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1152528d4f14915bdcb2eab0bee1e52f97f2853e))

- **adr**: Clarify Harness update policy status
  ([#94](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/94),
  [`1152528`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1152528d4f14915bdcb2eab0bee1e52f97f2853e))

### Features

- Add set-tls command to manage-worker.sh
  ([#97](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/97),
  [`78d91da`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/78d91dac07e411a97e100e9ca5b7b62aefb1ca1d))

- Add set-tls command to worker management scripts
  ([#97](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/97),
  [`78d91da`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/78d91dac07e411a97e100e9ca5b7b62aefb1ca1d))

- Add set-tls to manage-worker.ps1 and document it
  ([#97](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/97),
  [`78d91da`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/78d91dac07e411a97e100e9ca5b7b62aefb1ca1d))


## v0.20.0 (2026-12-25)

### Bug Fixes

- Allow signed release verification during first install
  ([#91](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/91),
  [`8286771`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/8286771449189f669b26784a7b68724eb215a3f0))

- Preserve upgrade version checks for first-install verifier
  ([#91](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/91),
  [`8286771`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/8286771449189f669b26784a7b68724eb215a3f0))

- Repair Windows install signature verification
  ([#91](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/91),
  [`8286771`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/8286771449189f669b26784a7b68724eb215a3f0))

- Verify signed Sandbox releases on first install
  ([#91](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/91),
  [`8286771`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/8286771449189f669b26784a7b68724eb215a3f0))

### Code Style

- Format signed release verifier ([#91](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/91),
  [`8286771`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/8286771449189f669b26784a7b68724eb215a3f0))

### Features

- Add signed first-install verification command
  ([#91](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/91),
  [`8286771`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/8286771449189f669b26784a7b68724eb215a3f0))

### Testing

- Assert MSI includes signed install manifest
  ([#91](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/91),
  [`8286771`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/8286771449189f669b26784a7b68724eb215a3f0))

- Cover signed first-install verification
  ([#91](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/91),
  [`8286771`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/8286771449189f669b26784a7b68724eb215a3f0))


## v0.19.5 (2026-12-24)

### Bug Fixes

- Drain active calls before worker updates
  ([#95](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/95),
  [`a473571`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/a47357152b62a58530208e392ebbeb33ae4b6ff7))


## v0.19.4 (2026-12-24)

### Bug Fixes

- Drain active calls before worker updates
  ([`f1f68a5`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/f1f68a5c49700addce579882435afd96308d7894))

### Documentation

- Track issue 342 release validation
  ([#90](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/90),
  [`c07a02a`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/c07a02ac64c7a5dd458cbd88a02614c8f516f423))


## v0.19.3 (2026-12-24)

### Bug Fixes

- Skip incompatible macOS package runtime smoke test
  ([#89](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/89),
  [`e040742`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/e040742938b6f2beadf556a68ee228fb697607bd))


## v0.19.2 (2026-12-24)

### Bug Fixes

- Split Windows MSI files into valid components
  ([#87](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/87),
  [`e90ab9d`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/e90ab9da71efeefd8610000f67c8fdbb3d414598))

### Continuous Integration

- Supply test key for Windows MSI validation
  ([#87](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/87),
  [`e90ab9d`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/e90ab9da71efeefd8610000f67c8fdbb3d414598))

- Validate Windows MSI packaging on pull requests
  ([#87](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/87),
  [`e90ab9d`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/e90ab9da71efeefd8610000f67c8fdbb3d414598))


## v0.19.1 (2026-12-23)

### Bug Fixes

- Align Rust toolchain with desktop dependencies
  ([#85](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/85),
  [`6b1230e`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/6b1230e8f22b8d52357b3732cfae03e48df178d0))

- Align sandbox toolchain with desktop dependencies
  ([#85](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/85),
  [`6b1230e`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/6b1230e8f22b8d52357b3732cfae03e48df178d0))

### Continuous Integration

- Use stable Intel macOS runner ([#85](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/85),
  [`6b1230e`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/6b1230e8f22b8d52357b3732cfae03e48df178d0))

- Verify deployment floor for both Mac architectures
  ([#85](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/85),
  [`6b1230e`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/6b1230e8f22b8d52357b3732cfae03e48df178d0))


## v0.19.0 (2026-12-23)

### Bug Fixes

- Address fleet CI platform failures
  ([#83](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/83),
  [`4c53db1`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/4c53db1451b0925f91a7bd2c6495d214b7128eb9))

- Check worker credential permissions portably
  ([#83](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/83),
  [`4c53db1`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/4c53db1451b0925f91a7bd2c6495d214b7128eb9))

- Diff untracked files on Windows
  ([#83](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/83),
  [`4c53db1`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/4c53db1451b0925f91a7bd2c6495d214b7128eb9))

- Make installer smoke portable across CI hosts
  ([#83](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/83),
  [`4c53db1`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/4c53db1451b0925f91a7bd2c6495d214b7128eb9))

- Normalize Windows paths for Git review
  ([#83](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/83),
  [`4c53db1`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/4c53db1451b0925f91a7bd2c6495d214b7128eb9))

### Continuous Integration

- Consolidate macOS verification on Apple Silicon
  ([#83](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/83),
  [`4c53db1`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/4c53db1451b0925f91a7bd2c6495d214b7128eb9))

- Cross-compile Intel macOS assets on Apple Silicon
  ([#83](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/83),
  [`4c53db1`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/4c53db1451b0925f91a7bd2c6495d214b7128eb9))

- Pin current Harness contract and refresh fleet docs
  ([#83](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/83),
  [`4c53db1`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/4c53db1451b0925f91a7bd2c6495d214b7128eb9))

- Run macOS release builds on macOS 15 Intel
  ([#83](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/83),
  [`4c53db1`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/4c53db1451b0925f91a7bd2c6495d214b7128eb9))

### Features

- Expose authenticated hosted workspace review
  ([#83](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/83),
  [`4c53db1`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/4c53db1451b0925f91a7bd2c6495d214b7128eb9))

- Secure and simplify fleet worker setup
  ([#83](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/83),
  [`4c53db1`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/4c53db1451b0925f91a7bd2c6495d214b7128eb9))

### Testing

- Model PowerShell task trigger switches
  ([#83](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/83),
  [`4c53db1`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/4c53db1451b0925f91a7bd2c6495d214b7128eb9))

- Model scheduled tasks across installer scripts
  ([#83](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/83),
  [`4c53db1`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/4c53db1451b0925f91a7bd2c6495d214b7128eb9))

- Report hosted Git review failures
  ([#83](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/83),
  [`4c53db1`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/4c53db1451b0925f91a7bd2c6495d214b7128eb9))


## v0.18.1 (2026-12-23)

### Bug Fixes

- Specify repository for release uploads
  ([#81](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/81),
  [`a617e12`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/a617e129718a0e9df0ddbc7ead2d85f8937d168d))


## v0.18.0 (2026-12-23)

### Features

- Add approval-gated sandbox self-update
  ([#79](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/79),
  [`1f27933`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1f27933777c9414eb7f9cc8977071659f9c79136))


## v0.17.0 (2026-12-23)

### Bug Fixes

- Bind binaries to semantic release tag
  ([#78](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/78),
  [`7ab589d`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/7ab589dff6220fd3b1d4d502e20a4b58314fca9e))

- Flatten Windows release archive
  ([#78](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/78),
  [`7ab589d`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/7ab589dff6220fd3b1d4d502e20a4b58314fca9e))

- Generate Windows checksums consistently
  ([#78](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/78),
  [`7ab589d`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/7ab589dff6220fd3b1d4d502e20a4b58314fca9e))

### Continuous Integration

- Use stable macOS runner for desktop checks
  ([#78](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/78),
  [`7ab589d`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/7ab589dff6220fd3b1d4d502e20a4b58314fca9e))

### Features

- Publish attested Rust Sandbox release binaries
  ([#78](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/78),
  [`7ab589d`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/7ab589dff6220fd3b1d4d502e20a4b58314fca9e))

### Testing

- Verify Rust release archive contents
  ([#78](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/78),
  [`7ab589d`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/7ab589dff6220fd3b1d4d502e20a4b58314fca9e))


## v0.16.0 (2026-12-22)

### Continuous Integration

- Use stable Intel macOS runner ([#72](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/72),
  [`3a93120`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/3a93120fee939f685393b0602b361443006a6b73))

### Documentation

- Clarify live mDNS validation limits
  ([#68](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/68),
  [`1577c2c`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1577c2c553759544f54b04d3cdafb9cea814c6ed))

- Clarify mDNS registration status
  ([#74](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/74),
  [`742a1cf`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/742a1cfc1a1bc38af685f9799d5812e1273a85b5))

- Clarify Rust macOS permissions ([#68](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/68),
  [`1577c2c`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1577c2c553759544f54b04d3cdafb9cea814c6ed))

- Clarify Rust Sandbox firewall guidance
  ([#68](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/68),
  [`1577c2c`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1577c2c553759544f54b04d3cdafb9cea814c6ed))

- Clarify Windows mDNS resolution limits
  ([#68](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/68),
  [`1577c2c`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/1577c2c553759544f54b04d3cdafb9cea814c6ed))

### Features

- Validate native desktop control across platforms
  ([#76](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/76),
  [`308a600`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/308a60041aaca27fa10204f5d0f3b407dabb52c6))


## v0.15.4 (2026-12-22)

### Bug Fixes

- **rust**: Align discovery host identity
  ([#65](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/65),
  [`ccd417a`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/ccd417aea98d63ae38f5036123358928894ea462))

- **rust**: Align mDNS and authenticated hostnames
  ([#65](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/65),
  [`ccd417a`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/ccd417aea98d63ae38f5036123358928894ea462))

- **rust**: Ignore loopback discovery overrides
  ([#65](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/65),
  [`ccd417a`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/ccd417aea98d63ae38f5036123358928894ea462))

- **rust**: Satisfy clippy hostname fallback
  ([#65](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/65),
  [`ccd417a`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/ccd417aea98d63ae38f5036123358928894ea462))


## v0.15.3 (2026-12-21)

### Bug Fixes

- **rust**: Explain LAN discovery startup state
  ([#63](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/63),
  [`134cf3f`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/134cf3f44652914331ecb31f9396a5ae3e0bc510))

### Documentation

- Clarify Rust LAN discovery setup
  ([#63](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/63),
  [`134cf3f`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/134cf3f44652914331ecb31f9396a5ae3e0bc510))


## v0.15.2 (2026-12-21)

### Bug Fixes

- **rust**: Explain LAN discovery startup state
  ([#61](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/61),
  [`911cc72`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/911cc72682d5112ef9c72477f4f45b08da6ee832))


## v0.15.1 (2026-12-21)

### Bug Fixes

- **rust**: Retry LAN discovery after daemon errors
  ([#59](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/59),
  [`027d6da`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/027d6daf59415bab4a354de74372fa05883a9aff))


## v0.15.0 (2026-12-21)

### Chores

- Cut over default container and k8s deployment to rust
  ([#55](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/55),
  [`5c96526`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/5c96526fae3a2fca971ed7bb307a9c9b0c0284e9))

### Features

- **rust**: Complete workspace and desktop app parity
  ([#57](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/57),
  [`d02dd05`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d02dd055356c55a7c2cf40ebf7ee2b700a952e22))


## v0.14.0 (2026-12-21)

### Bug Fixes

- **rust**: Use supported toolchain for desktop feature
  ([`f90cfed`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/f90cfed1d6544b568ce5e271c18cab0f1e90678a))

### Continuous Integration

- Install EGL development package for Rust desktop
  ([`81e2603`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/81e2603529a6cbe3b667711bec65189198aa715f))

- **rust**: Install libwayland-dev, libgbm-dev, libdrm-dev for desktop feature
  ([`56a2262`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/56a226224995e8f450532f292837b0600b27d3fb))

### Features

- **rust**: Enable fleet LAN discovery by default
  ([`e727578`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/e7275784642b5c286099859d8744d71227085bd3))

- **rust**: Port native desktop tools behind optional desktop feature
  ([`961aa84`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/961aa84f1cde8cef67adfd9b410a255bd54927db))

### Testing

- **rust**: Cover duplicate LAN node identity
  ([`abec9a9`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/abec9a905a0325f12c54c98c14d4e71518999f7c))


## v0.13.1 (2026-12-21)

### Bug Fixes

- **rust**: Report live browser URL after clicks
  ([#52](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/52),
  [`a948097`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/a9480976f3126cf22d2b20076b8c2c778240c8e1))

### Documentation

- Correct Rust direct TLS support
  ([#52](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/52),
  [`a948097`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/a9480976f3126cf22d2b20076b8c2c778240c8e1))

### Testing

- **rust**: Add HTTPS/TLS Harness smoke test to CI
  ([#52](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/52),
  [`a948097`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/a9480976f3126cf22d2b20076b8c2c778240c8e1))


## v0.13.0 (2026-12-21)

### Features

- **rust**: Add direct TLS support and Dockerfile.rust
  ([#51](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/51),
  [`a396d56`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/a396d569403c7cb0025a1c2283d092dd1d19b6f7))


## v0.12.0 (2026-12-21)

### Features

- **rust**: Add parity verification and benchmark harness
  ([`5517160`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/5517160be12e6faba4220101eb5b45ab5548afdc))


## v0.11.0 (2026-12-20)

### Bug Fixes

- Keep sandbox alive when browser runtime is unsupported
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- Probe Chromium runtime availability before advertising browser capability
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **ci**: Allow chromium smoke on hosted runner
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **ci**: Install harness upload dependency for integration smoke
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **ci**: Pin browser smoke to supported Ubuntu
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **discovery**: Enumerate LAN interfaces without DNS
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **discovery**: Enumerate Python LAN interfaces directly
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **discovery**: Honor interface and token fallback
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **discovery**: Ignore inactive network interfaces
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **discovery**: Patch interface module in typed tests
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **discovery**: Report asynchronous mDNS state
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **discovery**: Start zeroconf outside event loop
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **discovery**: Withdraw stale LAN advertisements
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **rust**: Await browser history navigation
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **rust**: Replace unsupported browser key chord
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **typing**: Resolve mypy errors in optional playwright probe and test
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

### Build System

- **rust**: Add optional chromium browser dependency
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

### Code Style

- Format python files with ruff ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **discovery**: Format address enumeration test
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

### Continuous Integration

- Set 25m timeout on rust-platform matrix
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

### Documentation

- Clarify DNS-SD endpoint hostname and TLS
  ([#45](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/45),
  [`3bb979b`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/3bb979b8d2490b07e6a6f3f1fc69ef271d5b3bd2))

- Clarify live mDNS CI evidence ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **discovery**: Clarify automatic fleet refresh
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **discovery**: Clarify macOS CLI network access
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **discovery**: Note macOS local network privacy
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **discovery**: Record hosted runner multicast limit
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **fleet**: Clarify mDNS hostname resolver requirement
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **fleet**: Explain platform discovery boundary
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **rust**: Describe optional chromium backend
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

### Features

- Expose read-only workspace info to fleet nodes
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **rust**: Add optional chromium browser backend
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **sandbox**: Add incremental Rust service preview
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **sandbox**: Add opt-in Rust LAN discovery
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

### Testing

- **rust**: Exercise two-node discovery through harness
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **rust**: Preserve browser history in typing smoke
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **rust**: Strengthen parity and platform coverage
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **rust**: Surface browser startup failure in smoke
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))

- **rust**: Verify fleet auth rotation and fail closed
  ([#49](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/49),
  [`d84d7fb`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d84d7fb93418ef0dc5224579ac52da3da06a6fbc))


## v0.10.2 (2026-12-17)

### Bug Fixes

- Unify advertised and authenticated node hostname
  ([#43](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/43),
  [`d09ae4b`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d09ae4b827baa08967bf1fb06ab87f7c155038f8))


## v0.10.1 (2026-12-17)

### Bug Fixes

- Use default interfaces for mdns advertising
  ([#41](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/41),
  [`d2b763f`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d2b763f3c863f631d0464c37592e0fa7f0aae029))

### Testing

- Fix zeroconf enum typing assertion
  ([#41](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/41),
  [`d2b763f`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d2b763f3c863f631d0464c37592e0fa7f0aae029))


## v0.10.0 (2026-12-17)

### Features

- Add opt-in LAN discovery for sandbox nodes
  ([#39](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/39),
  [`c93a55d`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/c93a55d0beb2176f56ec66fd0377dba7107da75a))


## v0.9.0 (2026-12-17)

### Bug Fixes

- **discovery**: Narrow optional DNS record types
  ([#37](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/37),
  [`9ac949c`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/9ac949c7df1790f2ca4f5ee023990f5a772dc9d2))

- **discovery**: Type test service records
  ([#37](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/37),
  [`9ac949c`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/9ac949c7df1790f2ca4f5ee023990f5a772dc9d2))

### Features

- **discovery**: Advertise sandbox on local network
  ([#37](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/37),
  [`9ac949c`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/9ac949c7df1790f2ca4f5ee023990f5a772dc9d2))


## v0.8.1 (2026-12-16)

### Bug Fixes

- Persist fleet approval nonce state
  ([#35](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/35),
  [`d797163`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d7971638a9c3bcb3a68e724333d3662953650c22))


## v0.8.0 (2026-12-16)

### Code Style

- Satisfy sandbox CI checks ([#33](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/33),
  [`27d7f0b`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/27d7f0b3d83f4377a247d1f1620dbd5ae824f45f))

### Documentation

- Clarify harness fleet node setup
  ([#31](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/31),
  [`0260f34`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/0260f3492ac66ddbb6190d03b40e7e355eda2665))

### Features

- Require approval permits for fleet sandbox actions
  ([#33](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/33),
  [`27d7f0b`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/27d7f0b3d83f4377a247d1f1620dbd5ae824f45f))


## v0.7.0 (2026-12-16)

### Bug Fixes

- Narrow GPU probe errors ([#27](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/27),
  [`5704ba3`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/5704ba31a6a8bbc41f15e6fbab1115f95b6959eb))

- Satisfy sandbox CI formatting and typing
  ([#27](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/27),
  [`5704ba3`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/5704ba31a6a8bbc41f15e6fbab1115f95b6959eb))

### Features

- Enforce fleet node capabilities
  ([#27](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/27),
  [`5704ba3`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/5704ba31a6a8bbc41f15e6fbab1115f95b6959eb))


## v0.6.0 (2026-12-16)

### Documentation

- Link Agent Harness integration setup
  ([#21](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/21),
  [`2e443bd`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/2e443bd265f2d299f8768e3ebad4a42708b8c5b5))

### Features

- Add fleet node /node/info, /metrics, and token auth
  ([#25](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/25),
  [`126c0f7`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/126c0f7948118d2625cb7be3ea15a12d589db534))


## v0.5.0 (2026-12-07)

### Code Style

- Sort test imports
  ([`27b8b71`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/27b8b71506b51088c1d843f559d0509e1f8aa47f))

### Features

- Support Cloud Run IAM authentication
  ([`d0690c1`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/d0690c1cc75095d77b61e0d60d74eedf4294096d))

### Testing

- Type hosted auth fixture
  ([`450a3c6`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/450a3c628b73ce3e7a3dd8ba03fc31a97a903431))


## v0.4.0 (2026-12-03)

### Features

- **browser**: Add max_dim and SCREENSHOT_MAX_DIM downscaling to browser_screenshot
  ([#18](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/18),
  [`f5f42c7`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/f5f42c71edbd2ac104ac25ff85c268a01cb92543))


## v0.3.0 (2026-12-03)

### Documentation

- **governance**: Add standard Trussium governance and security policies
  ([#12](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/12),
  [`16e8db2`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/16e8db2dbea40ae3c78978ba8048a23e59f01cca))

### Features

- **browser**: Add coordinate click, keyboard, and history navigation tools
  ([#14](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/14),
  [`ca0f85c`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/ca0f85cb9ec993cf39072a91ba0a75091fc4792f))


## v0.2.0 (2026-12-02)

### Features

- **desktop**: Add configurable max-dimension screenshot downscaling
  ([#10](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/10),
  [`a5dea8f`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/a5dea8f595c9085043e35c88de78e066346cd24c))


## v0.1.1 (2026-12-02)

### Bug Fixes

- **ci**: Pass --name chart-testing to kind load docker-image
  ([#8](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/8),
  [`252d337`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/252d3374ba404623a0924ce8f3a8b771f9be0d56))

- **ci**: Use https://example.com in browser_navigate smoke test
  ([#8](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/8),
  [`252d337`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/252d3374ba404623a0924ce8f3a8b771f9be0d56))

- **docker**: Install libatomic1 for Playwright node driver
  ([#8](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/8),
  [`252d337`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/252d3374ba404623a0924ce8f3a8b771f9be0d56))

- **docker**: Share Playwright browser path with non-root sandbox user
  ([#8](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/8),
  [`252d337`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/252d3374ba404623a0924ce8f3a8b771f9be0d56))

### Continuous Integration

- Add Docker Compose, Playwright, and kind Kubernetes smoke tests
  ([#8](https://github.com/trussiumhq/trussium-mcp-sandbox/pull/8),
  [`252d337`](https://github.com/trussiumhq/trussium-mcp-sandbox/commit/252d3374ba404623a0924ce8f3a8b771f9be0d56))


## v0.1.0 (2026-12-02)

- Initial Release

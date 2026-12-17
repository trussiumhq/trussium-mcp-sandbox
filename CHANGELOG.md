# CHANGELOG

<!-- version list -->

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

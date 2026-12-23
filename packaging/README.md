# Worker package artifacts

The release workflow can build a macOS `.pkg` directly. Linux `.deb` and
Windows `.msi` package builders are available for release automation:

```sh
bash packaging/linux/build-deb.sh \
  rust/target/x86_64-unknown-linux-gnu/release/trussium-mcp-sandbox-rs \
  update-public-key.txt 0.3.0 amd64 dist/trussium-mcp-sandbox_0.3.0_amd64.deb
```

```powershell
./packaging/windows/build-msi.ps1 `
  -Binary rust\target\x86_64-pc-windows-msvc\release\trussium-mcp-sandbox-rs.exe `
  -UpdatePublicKey update-public-key.txt -Version 0.3.0 `
  -Output dist\trussium-mcp-sandbox-0.3.0-x64.msi
```

The Debian package installs the signed worker, pinned update verification key,
and existing setup/management scripts. After installation, run
`trussium-mcp-sandbox-install` to choose the workspace, configure TLS if
available, and start the per-user systemd service. The Windows MSI installs
the same setup materials and adds a Start Menu shortcut that launches the
guided PowerShell setup. Neither package creates a default network service
before a user has chosen a workspace and completed setup.

The package definitions are not release artifacts until the release workflow
builds and tests them. CI should build `.deb` on Ubuntu and `.msi` on Windows,
install each package in a clean runner, run its setup entry point with test
fixtures, verify the service is healthy, and publish the package with a
checksum. Current package builder scripts do not claim OS-level publisher
signing: Debian package signing belongs to the apt repository metadata, and
Windows MSI Authenticode signing requires a configured certificate provider.

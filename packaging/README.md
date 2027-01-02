# Worker package artifacts

The release workflow builds macOS `.pkg`, Linux `.deb`, and Windows `.msi`
packages alongside signed update manifests and checksums. The underlying package
builders can also be invoked directly:

```sh
bash packaging/linux/build-deb.sh \
  rust/target/x86_64-unknown-linux-gnu/release/trussium-mcp-sandbox-rs \
  update-manifest.json update-public-key.txt 0.21.3 amd64 \
  dist/trussium-mcp-sandbox_0.21.3_amd64.deb
```

```powershell
./packaging/windows/build-msi.ps1 `
  -Binary rust\target\x86_64-pc-windows-msvc\release\trussium-mcp-sandbox-rs.exe `
  -UpdateManifest update-manifest.json `
  -UpdatePublicKey update-public-key.txt -Version 0.21.3 `
  -Output dist\trussium-mcp-sandbox-0.21.3-x64.msi
```

The Debian package installs the signed worker, pinned update verification key,
and existing setup/management scripts. After installation, run
`trussium-mcp-sandbox-install` to choose the workspace, configure TLS if
available, and start the per-user systemd service. The Windows MSI installs
the same setup materials and adds a Start Menu shortcut that launches the
guided PowerShell setup. Neither package creates a default network service
before a user has chosen a workspace and completed setup.

The current release jobs install the DEB and MSI, check package payloads,
uninstall them, and publish checksums. Guided setup and authenticated node
health after enrollment still need validation on clean Linux and Windows hosts.

Current package builder scripts do not claim OS-level publisher signing: Debian
package signing belongs to the apt repository metadata, and Windows MSI
Authenticode signing requires a configured certificate provider.

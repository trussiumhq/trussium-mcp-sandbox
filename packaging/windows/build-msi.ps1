param(
  [Parameter(Mandatory = $true)][string]$Binary,
  [Parameter(Mandatory = $true)][string]$UpdatePublicKey,
  [Parameter(Mandatory = $true)][string]$UpdateManifest,
  [Parameter(Mandatory = $true)][string]$Version,
  [Parameter(Mandatory = $true)][string]$Output
)
$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$required = @(
  $Binary,
  $UpdatePublicKey,
  $UpdateManifest,
  (Join-Path $repoRoot 'scripts\install-worker.ps1'),
  (Join-Path $repoRoot 'scripts\manage-worker.ps1'),
  (Join-Path $repoRoot 'scripts\run-update-job.ps1'),
  (Join-Path $repoRoot 'README.md'),
  (Join-Path $repoRoot 'docs\FLEET_SETUP.md')
)
foreach ($path in $required) {
  if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "Missing package input: $path" }
}
if ($Version.StartsWith('v')) { $Version = $Version.Substring(1) }
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw 'MSI version must be a stable numeric major.minor.patch version.' }
$updateKey = (Get-Content -Raw -LiteralPath $UpdatePublicKey).Trim()
if ($updateKey -notmatch '^[A-Za-z0-9_-]{43}$') { throw 'Update public key is malformed.' }
$wix = Get-Command wix -ErrorAction SilentlyContinue
if (-not $wix) { throw 'WiX Toolset v4 is required. Install it and ensure `wix` is on PATH.' }

$stage = Join-Path ([IO.Path]::GetTempPath()) ('trussium-msi-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $stage | Out-Null
try {
  Copy-Item -LiteralPath $Binary -Destination (Join-Path $stage 'trussium-mcp-sandbox-rs.exe')
  Copy-Item -LiteralPath $UpdatePublicKey -Destination (Join-Path $stage 'update-public-key.txt')
  Copy-Item -LiteralPath $UpdateManifest -Destination (Join-Path $stage 'update-manifest.json')
  Copy-Item -LiteralPath (Join-Path $repoRoot 'scripts\install-worker.ps1') -Destination $stage
  Copy-Item -LiteralPath (Join-Path $repoRoot 'scripts\manage-worker.ps1') -Destination $stage
  Copy-Item -LiteralPath (Join-Path $repoRoot 'scripts\run-update-job.ps1') -Destination $stage
  Copy-Item -LiteralPath (Join-Path $repoRoot 'README.md') -Destination $stage
  Copy-Item -LiteralPath (Join-Path $repoRoot 'docs\FLEET_SETUP.md') -Destination (Join-Path $stage 'FLEET_SETUP.md')
  $outputParent = Split-Path -Parent $Output
  if ($outputParent) { New-Item -ItemType Directory -Force -Path $outputParent | Out-Null }
  & wix build -arch x64 -d "Version=$Version" -d "PackageRoot=$stage" `
    -o $Output (Join-Path $PSScriptRoot 'TrussiumMcpSandbox.wxs')
  if ($LASTEXITCODE -ne 0) { throw "WiX failed with exit code $LASTEXITCODE." }
} finally {
  Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
}

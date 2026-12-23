$ErrorActionPreference = "Stop"
$root = Join-Path $env:LOCALAPPDATA "Trussium\McpSandbox"
$job = Join-Path $root "remote-update"
$stateFile = Join-Path $job "state"
$lockDir = Join-Path $job ".lock"
New-Item -ItemType Directory -Force -Path $job | Out-Null
try { New-Item -ItemType Directory -Path $lockDir -ErrorAction Stop | Out-Null }
catch { throw "A Sandbox update job is already active." }
try {
  $state = if (Test-Path -LiteralPath $stateFile) { (Get-Content -Raw -LiteralPath $stateFile).Trim() } else { "" }
  if ($state -ne "queued") { Write-Host "No queued Sandbox update is available."; exit 0 }
  $manifest = Join-Path $job "manifest.json"
  $artifact = Join-Path $job "artifact.bin"
  if (-not (Test-Path -LiteralPath $manifest -PathType Leaf) -or -not (Test-Path -LiteralPath $artifact -PathType Leaf)) {
    Set-Content -Encoding ascii -LiteralPath $stateFile -Value "failed"
    throw "Queued update is missing its signed manifest or artifact."
  }
  Set-Content -Encoding ascii -LiteralPath $stateFile -Value "running"
  & (Join-Path $PSScriptRoot "manage-worker.ps1") update $manifest $artifact
  if ($LASTEXITCODE -ne 0) { throw "Signed Sandbox update failed." }
  Set-Content -Encoding ascii -LiteralPath $stateFile -Value "succeeded"
} catch {
  Set-Content -Encoding ascii -LiteralPath $stateFile -Value "failed"
  throw
} finally {
  Remove-Item -LiteralPath $lockDir -Force -ErrorAction SilentlyContinue
}

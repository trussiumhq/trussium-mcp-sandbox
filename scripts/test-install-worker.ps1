$ErrorActionPreference = "Stop"
$repo = Split-Path -Parent $PSScriptRoot
$temp = Join-Path ([IO.Path]::GetTempPath()) ("trussium-installer-test-" + [guid]::NewGuid().ToString("N"))
$env:LOCALAPPDATA = Join-Path $temp "local"
$env:APPDATA = Join-Path $temp "roaming"
$env:USERPROFILE = Join-Path $temp "profile"
$workspace = Join-Path $temp "workspace"
New-Item -ItemType Directory -Force $workspace | Out-Null
$release = Join-Path $temp "release"
New-Item -ItemType Directory -Force $release | Out-Null
Copy-Item (Join-Path $repo "scripts/install-worker.ps1") $release
Copy-Item (Join-Path $repo "scripts/manage-worker.ps1") $release
Copy-Item (Join-Path $repo "scripts/run-update-job.ps1") $release
$builtBinary = Join-Path $repo "rust/target/debug/trussium-mcp-sandbox-rs.exe"
if (-not (Test-Path -LiteralPath $builtBinary -PathType Leaf)) { throw "Build the Rust worker before running the installer smoke test." }
Copy-Item $builtBinary (Join-Path $release "trussium-mcp-sandbox-rs.exe")
$hasPairCode = $true
$signingKeyFile = Join-Path $temp "test-update-signing-key.pem"
python -c "from cryptography.hazmat.primitives import serialization; from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey; k=Ed25519PrivateKey.generate(); print(k.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()).decode(), end='')" | Set-Content -NoNewline -LiteralPath $signingKeyFile
if ($LASTEXITCODE -ne 0) { throw "Could not create a temporary update signing key." }
$env:TRUSSIUM_UPDATE_SIGNING_KEY_PEM = Get-Content -Raw -LiteralPath $signingKeyFile
python (Join-Path $repo "scripts/sign-update.py") --artifact $builtBinary --version 999.0.0 --target windows-x86_64 --manifest (Join-Path $release "update-manifest.json") --public-key (Join-Path $release "update-public-key.txt")
if ($LASTEXITCODE -ne 0) { throw "Could not create a signed installer fixture." }
Remove-Item Env:TRUSSIUM_UPDATE_SIGNING_KEY_PEM -ErrorAction SilentlyContinue
$global:TrussiumInstallerTestTasks = @{}
$script:promptCount = 0
$script:workspacePromptCount = 0

function Read-Host([string]$Prompt) {
  if ($Prompt.StartsWith("Workspace")) { $script:workspacePromptCount++; return $workspace }
  if ($Prompt.StartsWith("Trusted TLS") -or $Prompt.StartsWith("TLS private")) { return "" }
  return "worker-ci"
}
function New-ScheduledTaskAction { param($Execute, $Argument) return [pscustomobject]@{ Execute = $Execute; Argument = $Argument } }
function New-ScheduledTaskTrigger { param([switch]$AtLogOn, $User) return [pscustomobject]@{ AtLogOn = $AtLogOn.IsPresent; User = $User } }
function Register-ScheduledTask { param($TaskName, $Action, $Trigger, $Description, [switch]$Force) $global:TrussiumInstallerTestTasks[$TaskName] = "Ready" }
function Get-ScheduledTask { param($TaskName, $ErrorAction) if ($global:TrussiumInstallerTestTasks.ContainsKey($TaskName)) { return [pscustomobject]@{ TaskName = $TaskName; State = $global:TrussiumInstallerTestTasks[$TaskName] } }; return $null }
function Start-ScheduledTask { param($TaskName) $global:TrussiumInstallerTestTasks[$TaskName] = "Running" }
function Stop-ScheduledTask { param($TaskName, $ErrorAction) if ($global:TrussiumInstallerTestTasks.ContainsKey($TaskName)) { $global:TrussiumInstallerTestTasks[$TaskName] = "Ready" } }
function Unregister-ScheduledTask { param($TaskName, $Confirm) $global:TrussiumInstallerTestTasks.Remove($TaskName) | Out-Null }

try {
  $env:TRUSSIUM_INSTALL_WORKSPACE = $workspace
  & (Join-Path $release "install-worker.ps1") | Out-Null
  if ($script:workspacePromptCount -ne 0) { throw "Bundled setup unexpectedly prompted for a workspace directory." }
  $envFile = Join-Path $env:APPDATA "Trussium\McpSandbox\node.env"
  if (-not (Test-Path $envFile)) { throw "Installer did not create node.env." }
  $content = Get-Content $envFile -Raw
  if ($content -notmatch [regex]::Escape("WORKSPACE_ROOT=`"$workspace`"")) { throw "Bundled setup did not save its configured workspace." }
  if ($content -notmatch "SANDBOX_NODE_TOKEN=[0-9a-f]{64}") { throw "Node token was not generated securely." }
  if ($content -notmatch "SANDBOX_FLEET_APPROVAL_SECRET=[0-9a-f]{64}") { throw "Approval secret was not generated securely." }
  $acl = Get-Acl $envFile
  if (-not $acl.AreAccessRulesProtected) { throw "Credential file ACL is still inheriting access." }
  & (Join-Path $release "manage-worker.ps1") status | Out-Null
  & (Join-Path $release "manage-worker.ps1") start
  & (Join-Path $release "manage-worker.ps1") stop
  & (Join-Path $release "manage-worker.ps1") restart
  if ($hasPairCode) {
    $pairOutput = & (Join-Path $release "manage-worker.ps1") pair-code | Out-String
    if ($pairOutput -notmatch "[0-9A-HJ-KM-NP-TV-Z]{4}(-[0-9A-HJ-KM-NP-TV-Z]{4}){3}") { throw "Pair-code command did not show an 80-bit one-time code." }
    if ($pairOutput.Contains(($content | Select-String -Pattern "SANDBOX_NODE_TOKEN=([0-9a-f]{64})").Matches[0].Groups[1].Value)) { throw "Pair-code output leaked the permanent node token." }
    $pairPath = ($content | Select-String -Pattern 'SANDBOX_PAIRING_STATE_PATH="(.+)"').Matches[0].Groups[1].Value
    if (-not (Test-Path $pairPath)) { throw "Pair-code did not create its protected state file." }
  }
  & (Join-Path $release "manage-worker.ps1") uninstall
  if (-not (Test-Path $envFile)) { throw "Default uninstall unexpectedly removed saved credentials." }

  Remove-Item Env:TRUSSIUM_INSTALL_WORKSPACE
  & (Join-Path $release "install-worker.ps1") | Out-Null
  $env:TRUSSIUM_INSTALL_LOCAL_ONLY = "1"
  & (Join-Path $release "install-worker.ps1") | Out-Null
  $localOnlyContent = Get-Content $envFile -Raw
  $localOnlyLines = @($localOnlyContent -split "`r?`n" | ForEach-Object { $_.TrimEnd("`r") })
  if ($localOnlyLines -notcontains "HOST=127.0.0.1") { throw "Local-only install did not bind the worker to loopback." }
  if ($localOnlyLines -notcontains "SANDBOX_MDNS_ENABLED=false") { throw "Local-only install unexpectedly enabled LAN discovery." }
  if ($localOnlyContent -notmatch "(?m)^SANDBOX_ALLOWED_TOOLS=.*run_command.*browser_navigate.*desktop_screenshot") { throw "Local-only install did not configure available computer tools." }
  if ($localOnlyLines | Where-Object { $_ -match "^SANDBOX_NODE_ID=" }) { throw "Local-only install unexpectedly enabled fleet mode." }
  Remove-Item Env:TRUSSIUM_INSTALL_LOCAL_ONLY
  & (Join-Path $release "manage-worker.ps1") uninstall -Purge
  if (Test-Path $envFile) { throw "Purge uninstall left credentials behind." }
  Write-Host "Windows installer and service lifecycle smoke passed."
}
finally {
  Remove-Variable TrussiumInstallerTestTasks -Scope Global -ErrorAction SilentlyContinue
  Remove-Item Env:TRUSSIUM_INSTALL_WORKSPACE -ErrorAction SilentlyContinue
  Remove-Item -LiteralPath $temp -Recurse -Force -ErrorAction SilentlyContinue
}

$ErrorActionPreference = "Stop"
$binary = Join-Path $PSScriptRoot "trussium-mcp-sandbox-rs.exe"
if (-not (Test-Path $binary)) { throw "Run this script from the extracted release directory." }
$manifest = Join-Path $PSScriptRoot "update-manifest.json"
$publicKeyFile = Join-Path $PSScriptRoot "update-public-key.txt"
if (-not (Test-Path -LiteralPath $manifest -PathType Leaf) -or -not (Test-Path -LiteralPath $publicKeyFile -PathType Leaf)) {
  throw "Release is missing its signed install manifest or public key."
}
$updateKey = (Get-Content -Raw -LiteralPath $publicKeyFile).Trim()
if ($updateKey -notmatch '^[A-Za-z0-9_-]{43}
$root = Join-Path $env:LOCALAPPDATA "Trussium\McpSandbox"
$config = Join-Path $env:APPDATA "Trussium\McpSandbox"
$envFile = Join-Path $config "node.env"
New-Item -ItemType Directory -Force $root, $config | Out-Null
Copy-Item $binary (Join-Path $root "trussium-mcp-sandbox-rs.exe") -Force
foreach ($helper in @("manage-worker.ps1", "run-update-job.ps1")) {
  $helperSource = Join-Path $PSScriptRoot $helper
  if (-not (Test-Path -LiteralPath $helperSource -PathType Leaf)) { throw "Release is missing required worker helper: $helper" }
  Copy-Item -LiteralPath $helperSource -Destination (Join-Path $root $helper) -Force
}

if ([string]::IsNullOrWhiteSpace($env:TRUSSIUM_INSTALL_WORKSPACE)) {
  $workspace = Read-Host "Workspace directory [$env:USERPROFILE]"
  if ([string]::IsNullOrWhiteSpace($workspace)) { $workspace = $env:USERPROFILE }
} else {
  $workspace = $env:TRUSSIUM_INSTALL_WORKSPACE
}
New-Item -ItemType Directory -Force $workspace | Out-Null
$workspace = (Resolve-Path $workspace).Path
$localOnly = $env:TRUSSIUM_INSTALL_LOCAL_ONLY -eq "1"
if (-not $localOnly) {
  $nodeId = Read-Host "Stable node ID [$env:COMPUTERNAME]"
  if ([string]::IsNullOrWhiteSpace($nodeId)) { $nodeId = $env:COMPUTERNAME }
  if ($nodeId -notmatch '^[A-Za-z0-9._-]{1,128}$') { throw "Node ID may contain only letters, numbers, dot, underscore, and hyphen." }
}
if ($workspace.Contains('"') -or $workspace.Contains("'") -or $workspace.Contains("`n") -or $workspace.Contains("`r")) { throw "Workspace path contains unsupported quote or newline characters." }
if ($localOnly) {
  $tlsCert = ""
  $tlsKey = ""
} else {
  $tlsCert = Read-Host "Trusted TLS certificate PEM path (leave blank to configure later)"
  $tlsKey = Read-Host "TLS private key PEM path (leave blank to configure later)"
}
if (-not [string]::IsNullOrWhiteSpace($tlsCert) -or -not [string]::IsNullOrWhiteSpace($tlsKey)) {
  if ([string]::IsNullOrWhiteSpace($tlsCert) -or [string]::IsNullOrWhiteSpace($tlsKey)) { throw "Provide both existing TLS certificate and private key files, or leave both blank." }
  if (-not (Test-Path -LiteralPath $tlsCert -PathType Leaf) -or -not (Test-Path -LiteralPath $tlsKey -PathType Leaf)) { throw "TLS certificate and private key must be existing files." }
  if ($tlsCert.Contains('"') -or $tlsKey.Contains('"') -or $tlsCert.Contains("`n") -or $tlsKey.Contains("`n")) { throw "TLS file paths cannot contain quote or newline characters." }
  $tlsCert = (Resolve-Path -LiteralPath $tlsCert).Path
  $tlsKey = (Resolve-Path -LiteralPath $tlsKey).Path
}
function New-RandomHex([int]$Length) {
  $bytes = New-Object byte[] $Length
  $generator = [Security.Cryptography.RandomNumberGenerator]::Create()
  try { $generator.GetBytes($bytes) }
  finally { $generator.Dispose() }
  return [BitConverter]::ToString($bytes).Replace('-', '').ToLowerInvariant()
}
$token = New-RandomHex 32
$approval = if ($localOnly) { "" } else { New-RandomHex 32 }
$mdnsEnabled = (-not $localOnly).ToString().ToLowerInvariant()
$listenHost = if ($localOnly) { "127.0.0.1" } else { "0.0.0.0" }
$allowedTools = if ($localOnly) { "get_workspace_info,read_file,write_file,edit_file,search_files,run_command,browser_navigate,browser_click,browser_click_at,browser_type,browser_type_text,browser_press_key,browser_scroll,browser_back,browser_forward,browser_screenshot,desktop_screenshot,desktop_click,desktop_type,desktop_hotkey,desktop_scroll,app_list_windows,app_focus" } else { "get_workspace_info,read_file,search_files" }

@(
  if (-not $localOnly) { "SANDBOX_NODE_ID=$nodeId" }
  "SANDBOX_NODE_TOKEN=$token"
  if (-not $localOnly) { "SANDBOX_FLEET_APPROVAL_SECRET=$approval" }
  "SANDBOX_NODE_POLICY=ask-first"
  "SANDBOX_ALLOWED_TOOLS=$allowedTools"
  "SANDBOX_MDNS_ENABLED=$mdnsEnabled"
  "SANDBOX_PAIRING_STATE_PATH=`"$(Join-Path $root 'pairing-state.json')`""
  "HOST=$listenHost"
  "PORT=8080"
  "WORKSPACE_ROOT=`"$workspace`""
  if (-not [string]::IsNullOrWhiteSpace($tlsCert)) {
    "SANDBOX_TLS_CERTFILE=`"$tlsCert`""
    "SANDBOX_TLS_KEYFILE=`"$tlsKey`""
  }
) | Set-Content -Encoding ascii $envFile
 $publicKeyFile = Join-Path $PSScriptRoot "update-public-key.txt"
if (Test-Path -LiteralPath $publicKeyFile -PathType Leaf) {
  $updateKey = (Get-Content -Raw -LiteralPath $publicKeyFile).Trim()
  if ($updateKey -notmatch '^[A-Za-z0-9_-]{43}$') { throw "Release update public key is malformed; refusing to configure the worker." }
  Add-Content -Encoding ascii $envFile "TRUSSIUM_UPDATE_PUBLIC_KEY=$updateKey"
}

$acl = Get-Acl $envFile
$acl.SetAccessRuleProtection($true, $false)
$rule = [Security.AccessControl.FileSystemAccessRule]::new(
  [Security.Principal.WindowsIdentity]::GetCurrent().Name,
  "FullControl", "Allow")
$acl.SetAccessRule($rule)
Set-Acl $envFile $acl

$launcher = Join-Path $root "start.ps1"
$envFileLiteral = $envFile.Replace("'", "''")
$workspaceLiteral = $workspace.Replace("'", "''")
$binaryLiteral = (Join-Path $root "trussium-mcp-sandbox-rs.exe").Replace("'", "''")
@"
Get-Content '$envFileLiteral' | ForEach-Object {
  if (`$_ -match '^([^=]+)=(.*)$') { [Environment]::SetEnvironmentVariable(`$Matches[1], `$Matches[2].Trim('"'), 'Process') }
}
Set-Location '$workspaceLiteral'
& '$binaryLiteral'
"@ | Set-Content -Encoding utf8 $launcher

$taskName = "Trussium MCP Sandbox"
$action = New-ScheduledTaskAction -Execute "powershell.exe" -Argument "-NoProfile -ExecutionPolicy Bypass -File `"$launcher`""
$trigger = New-ScheduledTaskTrigger -AtLogOn -User ([Security.Principal.WindowsIdentity]::GetCurrent().Name)
Register-ScheduledTask -TaskName $taskName -Action $action -Trigger $trigger -Description "Trussium LAN MCP Sandbox" -Force | Out-Null
$updateTaskName = "Trussium MCP Sandbox Update"
$updateAction = New-ScheduledTaskAction -Execute "powershell.exe" -Argument "-NoProfile -ExecutionPolicy Bypass -File `"$(Join-Path $root 'run-update-job.ps1')`""
$updateTrigger = New-ScheduledTaskTrigger -AtLogOn -User ([Security.Principal.WindowsIdentity]::GetCurrent().Name)
Register-ScheduledTask -TaskName $updateTaskName -Action $updateAction -Trigger $updateTrigger -Description "Apply verified Trussium MCP Sandbox updates" -Force | Out-Null
Start-ScheduledTask -TaskName $taskName
if ($localOnly) {
  Write-Host "Local Sandbox installed on loopback for workspace $workspace. Check service state with manage-worker.ps1 status."
  Write-Host "The Harness setup command will connect this worker automatically. Its generated credentials stay in protected local files."
} else {
  Write-Host "Sandbox installed for node $nodeId. Check service state with manage-worker.ps1 status."
  if (-not [string]::IsNullOrWhiteSpace($tlsCert)) {
    Write-Host "TLS paths are configured. Verify the certificate is system-trusted and includes this node's discovered endpoint hostname in its SAN."
  } else {
    Write-Host "Pairing requires a system-trusted TLS certificate that includes this node's discovered endpoint hostname in its SAN."
  }
  Write-Host "Run manage-worker.ps1 pair-code locally to create a one-time code; enter it in Harness Settings > Fleet."
  Write-Host "Enter the short-lived code in Harness Settings > Fleet. Do not copy or share permanent credentials."
}
Write-Host "The protected node configuration is at $envFile; keep it private."
) { throw "Release update public key is malformed." }
$previousUpdateKey = $env:TRUSSIUM_UPDATE_PUBLIC_KEY
try {
  $env:TRUSSIUM_UPDATE_PUBLIC_KEY = $updateKey
  & $binary verify-install $manifest $binary | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "Signed release verification failed; worker was not installed." }
} finally {
  if ($null -eq $previousUpdateKey) { Remove-Item Env:TRUSSIUM_UPDATE_PUBLIC_KEY -ErrorAction SilentlyContinue }
  else { $env:TRUSSIUM_UPDATE_PUBLIC_KEY = $previousUpdateKey }
}

$root = Join-Path $env:LOCALAPPDATA "Trussium\McpSandbox"
$config = Join-Path $env:APPDATA "Trussium\McpSandbox"
$envFile = Join-Path $config "node.env"
New-Item -ItemType Directory -Force $root, $config | Out-Null
Copy-Item $binary (Join-Path $root "trussium-mcp-sandbox-rs.exe") -Force
foreach ($helper in @("manage-worker.ps1", "run-update-job.ps1")) {
  $helperSource = Join-Path $PSScriptRoot $helper
  if (-not (Test-Path -LiteralPath $helperSource -PathType Leaf)) { throw "Release is missing required worker helper: $helper" }
  Copy-Item -LiteralPath $helperSource -Destination (Join-Path $root $helper) -Force
}

if ([string]::IsNullOrWhiteSpace($env:TRUSSIUM_INSTALL_WORKSPACE)) {
  $workspace = Read-Host "Workspace directory [$env:USERPROFILE]"
  if ([string]::IsNullOrWhiteSpace($workspace)) { $workspace = $env:USERPROFILE }
} else {
  $workspace = $env:TRUSSIUM_INSTALL_WORKSPACE
}
New-Item -ItemType Directory -Force $workspace | Out-Null
$workspace = (Resolve-Path $workspace).Path
$localOnly = $env:TRUSSIUM_INSTALL_LOCAL_ONLY -eq "1"
if (-not $localOnly) {
  $nodeId = Read-Host "Stable node ID [$env:COMPUTERNAME]"
  if ([string]::IsNullOrWhiteSpace($nodeId)) { $nodeId = $env:COMPUTERNAME }
  if ($nodeId -notmatch '^[A-Za-z0-9._-]{1,128}$') { throw "Node ID may contain only letters, numbers, dot, underscore, and hyphen." }
}
if ($workspace.Contains('"') -or $workspace.Contains("'") -or $workspace.Contains("`n") -or $workspace.Contains("`r")) { throw "Workspace path contains unsupported quote or newline characters." }
if ($localOnly) {
  $tlsCert = ""
  $tlsKey = ""
} else {
  $tlsCert = Read-Host "Trusted TLS certificate PEM path (leave blank to configure later)"
  $tlsKey = Read-Host "TLS private key PEM path (leave blank to configure later)"
}
if (-not [string]::IsNullOrWhiteSpace($tlsCert) -or -not [string]::IsNullOrWhiteSpace($tlsKey)) {
  if ([string]::IsNullOrWhiteSpace($tlsCert) -or [string]::IsNullOrWhiteSpace($tlsKey)) { throw "Provide both existing TLS certificate and private key files, or leave both blank." }
  if (-not (Test-Path -LiteralPath $tlsCert -PathType Leaf) -or -not (Test-Path -LiteralPath $tlsKey -PathType Leaf)) { throw "TLS certificate and private key must be existing files." }
  if ($tlsCert.Contains('"') -or $tlsKey.Contains('"') -or $tlsCert.Contains("`n") -or $tlsKey.Contains("`n")) { throw "TLS file paths cannot contain quote or newline characters." }
  $tlsCert = (Resolve-Path -LiteralPath $tlsCert).Path
  $tlsKey = (Resolve-Path -LiteralPath $tlsKey).Path
}
function New-RandomHex([int]$Length) {
  $bytes = New-Object byte[] $Length
  $generator = [Security.Cryptography.RandomNumberGenerator]::Create()
  try { $generator.GetBytes($bytes) }
  finally { $generator.Dispose() }
  return [BitConverter]::ToString($bytes).Replace('-', '').ToLowerInvariant()
}
$token = New-RandomHex 32
$approval = if ($localOnly) { "" } else { New-RandomHex 32 }
$mdnsEnabled = (-not $localOnly).ToString().ToLowerInvariant()
$listenHost = if ($localOnly) { "127.0.0.1" } else { "0.0.0.0" }
$allowedTools = if ($localOnly) { "get_workspace_info,read_file,write_file,edit_file,search_files,run_command,browser_navigate,browser_click,browser_click_at,browser_type,browser_type_text,browser_press_key,browser_scroll,browser_back,browser_forward,browser_screenshot,desktop_screenshot,desktop_click,desktop_type,desktop_hotkey,desktop_scroll,app_list_windows,app_focus" } else { "get_workspace_info,read_file,search_files" }

@(
  if (-not $localOnly) { "SANDBOX_NODE_ID=$nodeId" }
  "SANDBOX_NODE_TOKEN=$token"
  if (-not $localOnly) { "SANDBOX_FLEET_APPROVAL_SECRET=$approval" }
  "SANDBOX_NODE_POLICY=ask-first"
  "SANDBOX_ALLOWED_TOOLS=$allowedTools"
  "SANDBOX_MDNS_ENABLED=$mdnsEnabled"
  "SANDBOX_PAIRING_STATE_PATH=`"$(Join-Path $root 'pairing-state.json')`""
  "HOST=$listenHost"
  "PORT=8080"
  "WORKSPACE_ROOT=`"$workspace`""
  if (-not [string]::IsNullOrWhiteSpace($tlsCert)) {
    "SANDBOX_TLS_CERTFILE=`"$tlsCert`""
    "SANDBOX_TLS_KEYFILE=`"$tlsKey`""
  }
) | Set-Content -Encoding ascii $envFile
 $publicKeyFile = Join-Path $PSScriptRoot "update-public-key.txt"
if (Test-Path -LiteralPath $publicKeyFile -PathType Leaf) {
  $updateKey = (Get-Content -Raw -LiteralPath $publicKeyFile).Trim()
  if ($updateKey -notmatch '^[A-Za-z0-9_-]{43}$') { throw "Release update public key is malformed; refusing to configure the worker." }
  Add-Content -Encoding ascii $envFile "TRUSSIUM_UPDATE_PUBLIC_KEY=$updateKey"
}

$acl = Get-Acl $envFile
$acl.SetAccessRuleProtection($true, $false)
$rule = [Security.AccessControl.FileSystemAccessRule]::new(
  [Security.Principal.WindowsIdentity]::GetCurrent().Name,
  "FullControl", "Allow")
$acl.SetAccessRule($rule)
Set-Acl $envFile $acl

$launcher = Join-Path $root "start.ps1"
$envFileLiteral = $envFile.Replace("'", "''")
$workspaceLiteral = $workspace.Replace("'", "''")
$binaryLiteral = (Join-Path $root "trussium-mcp-sandbox-rs.exe").Replace("'", "''")
@"
Get-Content '$envFileLiteral' | ForEach-Object {
  if (`$_ -match '^([^=]+)=(.*)$') { [Environment]::SetEnvironmentVariable(`$Matches[1], `$Matches[2].Trim('"'), 'Process') }
}
Set-Location '$workspaceLiteral'
& '$binaryLiteral'
"@ | Set-Content -Encoding utf8 $launcher

$taskName = "Trussium MCP Sandbox"
$action = New-ScheduledTaskAction -Execute "powershell.exe" -Argument "-NoProfile -ExecutionPolicy Bypass -File `"$launcher`""
$trigger = New-ScheduledTaskTrigger -AtLogOn -User ([Security.Principal.WindowsIdentity]::GetCurrent().Name)
Register-ScheduledTask -TaskName $taskName -Action $action -Trigger $trigger -Description "Trussium LAN MCP Sandbox" -Force | Out-Null
$updateTaskName = "Trussium MCP Sandbox Update"
$updateAction = New-ScheduledTaskAction -Execute "powershell.exe" -Argument "-NoProfile -ExecutionPolicy Bypass -File `"$(Join-Path $root 'run-update-job.ps1')`""
$updateTrigger = New-ScheduledTaskTrigger -AtLogOn -User ([Security.Principal.WindowsIdentity]::GetCurrent().Name)
Register-ScheduledTask -TaskName $updateTaskName -Action $updateAction -Trigger $updateTrigger -Description "Apply verified Trussium MCP Sandbox updates" -Force | Out-Null
Start-ScheduledTask -TaskName $taskName
if ($localOnly) {
  Write-Host "Local Sandbox installed on loopback for workspace $workspace. Check service state with manage-worker.ps1 status."
  Write-Host "The Harness setup command will connect this worker automatically. Its generated credentials stay in protected local files."
} else {
  Write-Host "Sandbox installed for node $nodeId. Check service state with manage-worker.ps1 status."
  if (-not [string]::IsNullOrWhiteSpace($tlsCert)) {
    Write-Host "TLS paths are configured. Verify the certificate is system-trusted and includes this node's discovered endpoint hostname in its SAN."
  } else {
    Write-Host "Pairing requires a system-trusted TLS certificate that includes this node's discovered endpoint hostname in its SAN."
  }
  Write-Host "Run manage-worker.ps1 pair-code locally to create a one-time code; enter it in Harness Settings > Fleet."
  Write-Host "Enter the short-lived code in Harness Settings > Fleet. Do not copy or share permanent credentials."
}
Write-Host "The protected node configuration is at $envFile; keep it private."

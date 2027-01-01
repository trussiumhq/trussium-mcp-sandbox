param(
  [Parameter(Mandatory = $true, Position = 0)]
  [ValidateSet("status", "start", "stop", "restart", "pair-code", "set-tls", "update", "uninstall")]
  [string]$Action,
  [Parameter(Position = 1)] [string]$Manifest,
  [Parameter(Position = 2)] [string]$Artifact,
  [switch]$Purge
)
$ErrorActionPreference = "Stop"
$taskName = "Trussium MCP Sandbox"
$root = Join-Path $env:LOCALAPPDATA "Trussium\McpSandbox"
$configDir = Join-Path $env:APPDATA "Trussium\McpSandbox"
$binary = Join-Path $root "trussium-mcp-sandbox-rs.exe"
$envFile = Join-Path $configDir "node.env"

function Import-SandboxEnvironment {
  if (-not (Test-Path $envFile)) { throw "Sandbox credential file is missing." }
  Get-Content -LiteralPath $envFile | ForEach-Object {
    if ($_ -match '^([^=]+)=(.*)$') {
      [Environment]::SetEnvironmentVariable($Matches[1], $Matches[2].Trim('"'), 'Process')
    }
  }
}

$task = Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue
if (-not $task -and $Action -ne "uninstall") { throw "Trussium Sandbox scheduled task is not installed for this user." }
switch ($Action) {
  "status" {
    $task | Select-Object TaskName, State
    if (Test-Path $envFile) { Write-Host "Credential file exists (value hidden)." }
  }
  "start" { Start-ScheduledTask -TaskName $taskName }
  "stop" { Stop-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue }
  "restart" {
    Stop-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue
    Start-ScheduledTask -TaskName $taskName
  }
  "pair-code" {
    Import-SandboxEnvironment
    & $binary pair-code
    if ($LASTEXITCODE -ne 0) { throw "Sandbox pairing-code command failed with exit code $LASTEXITCODE." }
  }
  "set-tls" {
    if ([string]::IsNullOrWhiteSpace($Manifest) -or [string]::IsNullOrWhiteSpace($Artifact)) { throw "Usage: manage-worker.ps1 set-tls CERT KEY" }
    if (-not (Test-Path -LiteralPath $envFile -PathType Leaf)) { throw "Sandbox credential file is missing." }
    if (-not (Test-Path -LiteralPath $Manifest -PathType Leaf)) { throw "TLS certificate file is missing: $Manifest" }
    if (-not (Test-Path -LiteralPath $Artifact -PathType Leaf)) { throw "TLS private key file is missing: $Artifact" }
    $certAbs = (Resolve-Path -LiteralPath $Manifest).Path
    $keyAbs = (Resolve-Path -LiteralPath $Artifact).Path
    foreach ($tlsPath in @($Manifest, $Artifact, $certAbs, $keyAbs)) {
      if ($tlsPath.Contains('"') -or $tlsPath.Contains("`r") -or $tlsPath.Contains("`n")) {
        throw "TLS file paths cannot contain quote or newline characters."
      }
    }
    $lines = @(Get-Content -LiteralPath $envFile | Where-Object { $_ -notmatch '^\s*(export\s+)?(SANDBOX_TLS_CERTFILE|SANDBOX_TLS_KEYFILE)=' })
    $lines += "SANDBOX_TLS_CERTFILE=`"$certAbs`""
    $lines += "SANDBOX_TLS_KEYFILE=`"$keyAbs`""
    $tmpEnv = "$envFile.tmp.$([Guid]::NewGuid().ToString('N'))"
    [System.IO.File]::WriteAllLines($tmpEnv, [string[]]$lines, [System.Text.UTF8Encoding]::new($false))
    Move-Item -LiteralPath $tmpEnv -Destination $envFile -Force
    $acl = Get-Acl -LiteralPath $envFile
    $acl.SetAccessRuleProtection($true, $false)
    $rule = [Security.AccessControl.FileSystemAccessRule]::new(
      [Security.Principal.WindowsIdentity]::GetCurrent().Name,
      "FullControl", "Allow")
    $acl.SetAccessRule($rule)
    Set-Acl -LiteralPath $envFile $acl
    Stop-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue
    Start-ScheduledTask -TaskName $taskName
    Write-Host "TLS certificate and key configured; Sandbox scheduled task restarted."
  }
  "update" {
    if ([string]::IsNullOrWhiteSpace($Manifest) -or [string]::IsNullOrWhiteSpace($Artifact)) { throw "Usage: manage-worker.ps1 update MANIFEST ARTIFACT" }
    if (-not (Test-Path -LiteralPath $Manifest -PathType Leaf) -or -not (Test-Path -LiteralPath $Artifact -PathType Leaf)) { throw "Signed manifest or update artifact does not exist." }
    Import-SandboxEnvironment
    $verifyOutput = & $binary verify-update $Manifest $Artifact
    if ($LASTEXITCODE -ne 0) { throw "Signed update verification failed; worker was not stopped." }
    $versionMatch = [regex]::Match(($verifyOutput -join "`n"), '^Verified signed update ([^ ]+) for ', [Text.RegularExpressions.RegexOptions]::Multiline)
    if (-not $versionMatch.Success) { throw "Could not read verified update version from the worker." }
    $updateVersion = $versionMatch.Groups[1].Value.TrimStart('v')
    if ([string]::IsNullOrWhiteSpace($updateVersion)) { throw "Could not read verified update version from the worker." }

    $helperDir = Join-Path $root ("update-helper-" + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $helperDir | Out-Null
    $helper = Join-Path $helperDir "trussium-mcp-sandbox-rs.exe"
    Copy-Item -LiteralPath $binary -Destination $helper
    try {
      Stop-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue
      & $helper apply-update $binary $Manifest $Artifact
      if ($LASTEXITCODE -ne 0) { Start-ScheduledTask -TaskName $taskName; throw "Signed update activation failed; old worker service was restarted." }
      Start-ScheduledTask -TaskName $taskName

      $nodeLabel = $env:SANDBOX_MDNS_HOSTNAME
      if ([string]::IsNullOrWhiteSpace($nodeLabel)) { $nodeLabel = $env:SANDBOX_DISCOVERY_HOSTNAME }
      if ([string]::IsNullOrWhiteSpace($nodeLabel)) { $nodeLabel = $env:HOSTNAME }
      if ([string]::IsNullOrWhiteSpace($nodeLabel)) { $nodeLabel = $env:COMPUTERNAME }
      $nodeLabel = ($nodeLabel.Trim().TrimEnd('.').ToLowerInvariant() -replace '\.local$', '').Split('.')[0]
      $expectedNodeId = if ($null -ne $env:SANDBOX_NODE_ID) { $env:SANDBOX_NODE_ID } else { "" }
      $nodeBytes = [Text.Encoding]::UTF8.GetBytes($expectedNodeId)
      $sha256 = [Security.Cryptography.SHA256]::Create()
      try { $nodeHash = [BitConverter]::ToString($sha256.ComputeHash($nodeBytes)).Replace('-', '').ToLowerInvariant().Substring(0, 10) }
      finally { $sha256.Dispose() }
      $endpointHost = "$nodeLabel-$nodeHash.local"
      $port = if ($env:PORT) { $env:PORT } else { "8080" }
      $scheme = if ($env:SANDBOX_TLS_CERTFILE) { "https" } else { "http" }
      $nodeToken = if (-not [string]::IsNullOrWhiteSpace($env:SANDBOX_NODE_TOKEN)) { $env:SANDBOX_NODE_TOKEN } else { $env:MCP_SANDBOX_TOKEN }
      $healthy = $false
      for ($attempt = 0; $attempt -lt 30; $attempt++) {
        $nodeInfo = & curl.exe --silent --show-error --fail --max-time 1 `
          --header "Authorization: Bearer $nodeToken" `
          --resolve "${endpointHost}:${port}:127.0.0.1" "$scheme`://$endpointHost`:$port/node/info" 2>$null
        if ($LASTEXITCODE -eq 0) {
          try {
            $reportedNode = ($nodeInfo -join "`n") | ConvertFrom-Json
            $reportedVersion = if ($null -ne $reportedNode.version) { ([string]$reportedNode.version).TrimStart('v') } else { "" }
            $nodeIdMatches = [string]::IsNullOrWhiteSpace($expectedNodeId) -or ($reportedNode.node_id -ceq $expectedNodeId)
            if ($nodeIdMatches -and $reportedVersion -ceq $updateVersion) { $healthy = $true; break }
          } catch { }
        }
        Start-Sleep -Seconds 1
      }
      if (-not $healthy) {
        Stop-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue
        & $helper rollback-update $binary
        if ($LASTEXITCODE -ne 0) { throw "Updated worker failed health check and rollback failed; backup was retained." }
        Start-ScheduledTask -TaskName $taskName
        throw "Updated worker failed health check; previous binary was restored."
      }
      & $helper finalize-update $binary
      if ($LASTEXITCODE -ne 0) { throw "Worker is healthy but rollback backup cleanup failed." }
      Write-Host "Signed worker update installed and health-checked."
    } finally {
      Remove-Item -LiteralPath $helperDir -Recurse -Force -ErrorAction SilentlyContinue
    }
  }
  "uninstall" {
    if ($task) { Stop-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue; Unregister-ScheduledTask -TaskName $taskName -Confirm:$false }
    $updateTask = Get-ScheduledTask -TaskName "Trussium MCP Sandbox Update" -ErrorAction SilentlyContinue
    if ($updateTask) { Stop-ScheduledTask -TaskName "Trussium MCP Sandbox Update" -ErrorAction SilentlyContinue; Unregister-ScheduledTask -TaskName "Trussium MCP Sandbox Update" -Confirm:$false }
    Remove-Item -LiteralPath $binary -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath (Join-Path $root "manage-worker.ps1"), (Join-Path $root "run-update-job.ps1") -Force -ErrorAction SilentlyContinue
    if ($Purge) { Remove-Item -LiteralPath $configDir -Recurse -Force -ErrorAction SilentlyContinue }
    Write-Host "Sandbox scheduled task and per-user binary removed."
    if (-not $Purge) { Write-Host "Saved credentials remain in $configDir; add -Purge to remove them." }
  }
}

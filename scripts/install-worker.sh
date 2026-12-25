#!/usr/bin/env bash
set -euo pipefail

if [[ "$(uname -s)" != Darwin && "$(uname -s)" != Linux ]]; then
  echo "Use install-worker.ps1 on Windows." >&2
  exit 2
fi
script_dir="$(cd "$(dirname "$0")" && pwd -P)"
source_binary="$script_dir/trussium-mcp-sandbox-rs"
if [[ ! -x "$source_binary" && -x /usr/local/bin/trussium-mcp-sandbox-rs ]]; then
  source_binary=/usr/local/bin/trussium-mcp-sandbox-rs
fi
if [[ ! -x "$source_binary" ]]; then
  echo "Run this script from the extracted release directory." >&2
  exit 2
fi
manifest="$script_dir/update-manifest.json"
public_key_file="$script_dir/update-public-key.txt"
[[ -f "$manifest" && -f "$public_key_file" ]] || { echo "Release is missing its signed install manifest or public key." >&2; exit 2; }
update_key="$(tr -d '\r\n' < "$public_key_file")"
[[ "$update_key" =~ ^[A-Za-z0-9_-]{43}$ ]] || { echo "Release update public key is malformed." >&2; exit 2; }
TRUSSIUM_UPDATE_PUBLIC_KEY="$update_key" "$source_binary" verify-install "$manifest" "$source_binary" >/dev/null

root="$HOME/.local/share/trussium-mcp-sandbox"
bin="$root/trussium-mcp-sandbox-rs"
config="$HOME/.config/trussium-mcp-sandbox"
env_file="$config/node.env"
mkdir -p "$root" "$config"
chmod 700 "$root" "$config"
install -m 755 "$source_binary" "$bin"
for manager in manage-worker.sh run-update-job.sh; do
  [[ -f "$script_dir/$manager" ]] || { echo "Release is missing required worker helper: $manager" >&2; exit 2; }
  install -m 700 "$script_dir/$manager" "$root/$manager"
done

local_only="${TRUSSIUM_INSTALL_LOCAL_ONLY:-0}"
if [[ -n "${TRUSSIUM_INSTALL_WORKSPACE:-}" ]]; then
  workspace="$TRUSSIUM_INSTALL_WORKSPACE"
else
  read -r -p "Workspace directory [$HOME]: " workspace
  workspace="${workspace:-$HOME}"
fi
mkdir -p "$workspace"
workspace="$(cd "$workspace" && pwd -P)"
if [[ "$local_only" != "1" ]]; then
  read -r -p "Stable node ID [$(hostname -s)]: " node_id
  node_id="${node_id:-$(hostname -s)}"
  if [[ ! "$node_id" =~ ^[A-Za-z0-9._-]{1,128}$ ]]; then
    echo "Node ID may contain only letters, numbers, dot, underscore, and hyphen." >&2
    exit 2
  fi
fi
if [[ "$workspace" == *$'\n'* || "$workspace" == *'"'* || "$workspace" == *'\\'* ]]; then
  echo "Workspace path contains characters that cannot be represented safely in the service environment." >&2
  exit 2
fi
if [[ "${TRUSSIUM_INSTALL_LOCAL_ONLY:-0}" == "1" ]]; then
  tls_cert=""
  tls_key=""
else
  read -r -p "Trusted TLS certificate PEM path (blank to configure later): " tls_cert
  read -r -p "TLS private key PEM path (blank to configure later): " tls_key
fi
if [[ -n "$tls_cert" || -n "$tls_key" ]]; then
  if [[ -z "$tls_cert" || -z "$tls_key" || ! -f "$tls_cert" || ! -f "$tls_key" ]]; then
    echo "Provide both existing TLS certificate and private key files, or leave both blank." >&2
    exit 2
  fi
  if [[ ! "$tls_cert" =~ ^[A-Za-z0-9_./\ -]+$ || ! "$tls_key" =~ ^[A-Za-z0-9_./\ -]+$ ]]; then
    echo "TLS file paths may contain only letters, numbers, spaces, underscore, dot, slash, and hyphen." >&2
    exit 2
  fi
fi
token="$(openssl rand -hex 32)"
host="0.0.0.0"
mdns_enabled=true
allowed_tools="get_workspace_info,read_file,write_file,edit_file,search_files,run_command,browser_navigate,browser_click,browser_click_at,browser_type,browser_type_text,browser_press_key,browser_scroll,browser_back,browser_forward,browser_screenshot,desktop_screenshot,desktop_click,desktop_type,desktop_hotkey,desktop_scroll,app_list_windows,app_focus"
if [[ "$local_only" == "1" ]]; then
  # The integrated Harness installer keeps the default local worker on
  # loopback. Remote fleet installation remains an explicit setup path.
  host="127.0.0.1"
  mdns_enabled=false
fi
if [[ "$local_only" != "1" ]]; then approval="$(openssl rand -hex 32)"; fi

umask 077
if [[ "$local_only" == "1" ]]; then
  cat > "$env_file" <<EOF
SANDBOX_NODE_TOKEN=$token
SANDBOX_NODE_POLICY=ask-first
SANDBOX_ALLOWED_TOOLS=$allowed_tools
SANDBOX_MDNS_ENABLED=$mdns_enabled
SANDBOX_PAIRING_STATE_PATH="$root/pairing-state.json"
HOST=$host
PORT=8080
WORKSPACE_ROOT="$workspace"
EOF
else
  cat > "$env_file" <<EOF
SANDBOX_NODE_ID=$node_id
SANDBOX_NODE_TOKEN=$token
SANDBOX_FLEET_APPROVAL_SECRET=$approval
SANDBOX_NODE_POLICY=ask-first
SANDBOX_ALLOWED_TOOLS=get_workspace_info,read_file,search_files
SANDBOX_MDNS_ENABLED=$mdns_enabled
SANDBOX_PAIRING_STATE_PATH="$root/pairing-state.json"
HOST=$host
PORT=8080
WORKSPACE_ROOT="$workspace"
EOF
fi
if [[ -n "$tls_cert" ]]; then
  printf 'SANDBOX_TLS_CERTFILE="%s"\nSANDBOX_TLS_KEYFILE="%s"\n' "$tls_cert" "$tls_key" >> "$env_file"
fi
chmod 600 "$env_file"
if [[ -f "$script_dir/update-public-key.txt" ]]; then
  update_key="$(tr -d '\r\n' < "$script_dir/update-public-key.txt")"
  if [[ "$update_key" =~ ^[A-Za-z0-9_-]{43}$ ]]; then
    if ! grep -q '^TRUSSIUM_UPDATE_PUBLIC_KEY=' "$env_file"; then
      printf 'TRUSSIUM_UPDATE_PUBLIC_KEY=%s\n' "$update_key" >> "$env_file"
      chmod 600 "$env_file"
    fi
  else
    echo "Release update public key is malformed; refusing to configure the worker." >&2
    exit 2
  fi
fi

if [[ "$(uname -s)" == Darwin ]]; then
  agent_dir="$HOME/Library/LaunchAgents"
  mkdir -p "$agent_dir"
  wrapper="$root/start.sh"
  cat > "$wrapper" <<EOF
#!/bin/bash
set -a
source "$env_file"
set +a
exec "$bin"
EOF
  chmod 700 "$wrapper"
  plist="$agent_dir/com.trussium.mcp-sandbox.plist"
  cat > "$plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>com.trussium.mcp-sandbox</string>
  <key>ProgramArguments</key><array><string>$wrapper</string></array>
  <key>RunAtLoad</key><true/><key>KeepAlive</key><true/>
</dict></plist>
EOF
  launchctl bootout "gui/$(id -u)/com.trussium.mcp-sandbox" >/dev/null 2>&1 || true
  launchctl bootstrap "gui/$(id -u)" "$plist"
  launchctl enable "gui/$(id -u)/com.trussium.mcp-sandbox"
  updater_plist="$agent_dir/com.trussium.mcp-sandbox.updater.plist"
  cat > "$updater_plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>com.trussium.mcp-sandbox.updater</string>
  <key>ProgramArguments</key><array><string>$root/run-update-job.sh</string></array>
  <key>RunAtLoad</key><false/><key>KeepAlive</key><false/>
</dict></plist>
EOF
  launchctl bootout "gui/$(id -u)/com.trussium.mcp-sandbox.updater" >/dev/null 2>&1 || true
  launchctl bootstrap "gui/$(id -u)" "$updater_plist"
  launchctl enable "gui/$(id -u)/com.trussium.mcp-sandbox.updater"
else
  unit_dir="$HOME/.config/systemd/user"
  mkdir -p "$unit_dir"
  cat > "$unit_dir/trussium-mcp-sandbox.service" <<EOF
[Unit]
Description=Trussium MCP Sandbox
After=network-online.target

[Service]
EnvironmentFile=$env_file
ExecStart=$bin
Restart=on-failure
RestartSec=3
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=strict
ProtectHome=read-only
ReadWritePaths=$workspace $HOME/.local/share/trussium-mcp-sandbox

[Install]
WantedBy=default.target
EOF
  systemctl --user daemon-reload
  systemctl --user enable --now trussium-mcp-sandbox.service
  cat > "$unit_dir/trussium-mcp-sandbox-update.service" <<EOF
[Unit]
Description=Apply a verified Trussium MCP Sandbox update

[Service]
Type=oneshot
ExecStart=$root/run-update-job.sh
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=strict
ProtectHome=read-only
ReadWritePaths=$workspace $HOME/.local/share/trussium-mcp-sandbox
EOF
  systemctl --user daemon-reload
fi

if [[ "$local_only" == "1" ]]; then
  echo "Local Sandbox installed on loopback for workspace $workspace. Service status: $script_dir/manage-worker.sh status"
  echo "The Harness setup command will connect this worker automatically. Its generated credentials stay in protected local files."
else
  echo "Sandbox installed for node $node_id. Service status: $script_dir/manage-worker.sh status"
  if [[ -n "$tls_cert" ]]; then
    echo "TLS is configured from the supplied files. Verify the certificate is system-trusted and includes this node's discovered endpoint hostname in its SAN."
  else
    echo "Pairing requires a system-trusted TLS certificate that includes this node's discovered endpoint hostname in its SAN."
  fi
  echo "Run $script_dir/manage-worker.sh pair-code locally to create a one-time code; enter it in Harness Settings → Fleet."
  echo "Enter the short-lived code in Harness Settings → Fleet. Do not copy or share permanent credentials."
fi
echo "The protected node configuration is at $env_file; keep it private."

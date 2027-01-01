#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'USAGE'
Usage: manage-worker.sh {status|start|stop|restart|pair-code|set-tls|update|uninstall} [--purge]

set-tls CERT KEY          Configure HTTPS PEM cert/key paths in node.env and restart.
update MANIFEST ARTIFACT  Verify and apply a local signed release, then health-check it.

--purge  Remove saved node credentials during uninstall.
USAGE
}

command_name="${1:-}"
purge=false
if [[ "${2:-}" == "--purge" ]]; then purge=true; elif [[ "$command_name" != update && "$command_name" != set-tls && -n "${2:-}" ]]; then usage >&2; exit 2; fi
case "$command_name" in status|start|stop|restart|pair-code|set-tls|update|uninstall) ;; *) usage >&2; exit 2 ;; esac
if [[ "$purge" == true && "$command_name" != uninstall ]]; then
  echo "--purge is only valid with uninstall." >&2
  exit 2
fi

write_tls_env() {
  local target_env="$1"
  local cert_arg="$2"
  local key_arg="$3"
  [[ -f "$target_env" ]] || { echo "Sandbox config is missing: $target_env" >&2; exit 3; }
  [[ -f "$cert_arg" && -r "$cert_arg" ]] || { echo "TLS certificate file is missing or unreadable: $cert_arg" >&2; exit 2; }
  [[ -f "$key_arg" && -r "$key_arg" ]] || { echo "TLS private key file is missing or unreadable: $key_arg" >&2; exit 2; }
  local cert_abs key_abs tmp_env path
  cert_abs="$(cd "$(dirname "$cert_arg")" && pwd)/$(basename "$cert_arg")"
  key_abs="$(cd "$(dirname "$key_arg")" && pwd)/$(basename "$key_arg")"
  for path in "$cert_arg" "$key_arg" "$cert_abs" "$key_abs"; do
    if [[ "$path" == *$'\n'* || "$path" == *$'\r'* || "$path" == *'"'* || "$path" == *'\'* ]]; then
      echo "TLS file paths contain characters that cannot be represented safely in the service environment." >&2
      exit 2
    fi
  done
  tmp_env="$(mktemp "${target_env}.tmp.XXXXXX")"
  chmod 600 "$tmp_env"
  grep -v -E '^[[:space:]]*(export[[:space:]]+)?(SANDBOX_TLS_CERTFILE|SANDBOX_TLS_KEYFILE)=' "$target_env" > "$tmp_env" || true
  printf 'SANDBOX_TLS_CERTFILE="%s"\n' "$cert_abs" >> "$tmp_env"
  printf 'SANDBOX_TLS_KEYFILE="%s"\n' "$key_abs" >> "$tmp_env"
  mv "$tmp_env" "$target_env"
  chmod 600 "$target_env"
}

sha256_prefix10() {
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 | awk '{print substr($1,1,10)}'
  else
    sha256sum | awk '{print substr($1,1,10)}'
  fi
}

strip_leading_v() {
  local value="$1"
  printf '%s' "${value#"${value%%[!v]*}"}"
}

os="$(uname -s)"
label=com.trussium.mcp-sandbox
local_bin="$HOME/.local/share/trussium-mcp-sandbox/trussium-mcp-sandbox-rs"
config_dir="$HOME/.config/trussium-mcp-sandbox"
if [[ "$os" == Darwin ]]; then
  domain="gui/$(id -u)"
  plist="$HOME/Library/LaunchAgents/$label.plist"
  app_support="$HOME/Library/Application Support/Trussium/McpSandbox"
  env_file="$config_dir/node.env"
  [[ -f "$env_file" ]] || env_file="$app_support/node.env"
  binary="$local_bin"
  [[ -x "$binary" ]] || binary=/usr/local/bin/trussium-mcp-sandbox-rs
  if [[ ! -f "$plist" ]]; then
    echo "Trussium Sandbox LaunchAgent is not installed for this user." >&2
    exit 3
  fi
  ensure_loaded() {
    if ! launchctl print "$domain/$label" >/dev/null 2>&1; then
      launchctl bootstrap "$domain" "$plist"
    fi
    launchctl enable "$domain/$label"
  }
  case "$command_name" in
    status)
      launch_line="$(launchctl list | awk -v label="$label" '$3 == label { print; found = 1 } END { if (!found) exit 1 }')" || {
        echo "Sandbox LaunchAgent is installed but not loaded."
        exit 1
      }
      echo "Sandbox LaunchAgent loaded: $launch_line"
      ;;
    start) ensure_loaded; launchctl kickstart "$domain/$label" ;;
    stop) launchctl bootout "$domain/$label" ;;
    restart) ensure_loaded; launchctl kickstart -k "$domain/$label" ;;
    update)
      manifest="${2:-}"; artifact="${3:-}"
      [[ -n "$manifest" && -n "$artifact" && -f "$manifest" && -f "$artifact" ]] || { echo "Usage: manage-worker.sh update MANIFEST ARTIFACT" >&2; exit 2; }
      [[ -f "$env_file" && -x "$binary" ]] || { echo "Sandbox config or binary is missing." >&2; exit 3; }
      set -a; source "$env_file"; set +a
      verify_output="$("$binary" verify-update "$manifest" "$artifact")"
      update_version="$(printf '%s\n' "$verify_output" | sed -n 's/^Verified signed update \([^ ]*\) for .*/\1/p')"
      update_version="$(strip_leading_v "$update_version")"
      [[ -n "$update_version" ]] || { echo "Could not read verified update version from the worker." >&2; exit 1; }
      helper_dir="$(mktemp -d "$HOME/.local/share/trussium-mcp-sandbox/update-helper.XXXXXX")"
      helper="$helper_dir/trussium-mcp-sandbox-rs"
      cp "$binary" "$helper"
      cleanup_helper() { rm -rf "$helper_dir"; }
      trap cleanup_helper EXIT
      launchctl bootout "$domain/$label"
      if ! "$helper" apply-update "$binary" "$manifest" "$artifact"; then
        ensure_loaded; launchctl kickstart "$domain/$label"; exit 1
      fi
      ensure_loaded; launchctl kickstart "$domain/$label"
      node_label="${SANDBOX_MDNS_HOSTNAME:-${SANDBOX_DISCOVERY_HOSTNAME:-${HOSTNAME:-$(hostname -s)}}}"
      node_label="$(printf '%s' "$node_label" | tr '[:upper:]' '[:lower:]' | sed 's/\.local\.?$//;s/\.$//')"
      node_label="${node_label%%.*}"
      expected_node_id="${SANDBOX_NODE_ID:-}"
      node_suffix="$(printf '%s' "$expected_node_id" | sha256_prefix10)"
      node_endpoint="${node_label:0:50}-${node_suffix}.local"
      scheme=http; [[ -z "${SANDBOX_TLS_CERTFILE:-}" ]] || scheme=https
      healthy=false
      for _ in $(seq 1 30); do
        node_info="$(curl --silent --show-error --fail --max-time 1 \
          --header "Authorization: Bearer ${SANDBOX_NODE_TOKEN:-${MCP_SANDBOX_TOKEN:-}}" \
          --resolve "$node_endpoint:${PORT:-8080}:127.0.0.1" \
          "$scheme://$node_endpoint:${PORT:-8080}/node/info" 2>/dev/null || true)"
        reported_version="$(printf '%s' "$node_info" | sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')"
        reported_version="$(strip_leading_v "$reported_version")"
        if [[ ( -z "$expected_node_id" || "$node_info" == *"\"node_id\":\"$expected_node_id\""* ) && "$reported_version" == "$update_version" ]]; then
          healthy=true
          break
        fi
        sleep 1
      done
      if [[ "$healthy" != true ]]; then
        launchctl bootout "$domain/$label" >/dev/null 2>&1 || true
        if ! "$helper" rollback-update "$binary"; then
          echo "Update health check failed and automatic rollback failed; backup was retained for recovery." >&2
          exit 1
        fi
        ensure_loaded; launchctl kickstart "$domain/$label"
        echo "Updated worker failed its health check; previous binary restored." >&2
        exit 1
      fi
      "$helper" finalize-update "$binary"
      echo "Signed worker update installed and health-checked."
      ;;
    pair-code)
      [[ -f "$env_file" && -x "$binary" ]] || { echo "Sandbox config or binary is missing." >&2; exit 3; }
      set -a
      # node.env is created by the installer and protected to mode 600.
      source "$env_file"
      set +a
      "$binary" pair-code
      ;;
    set-tls)
      [[ $# -eq 3 ]] || { usage >&2; exit 2; }
      write_tls_env "$env_file" "$2" "$3"
      ensure_loaded
      launchctl kickstart -k "$domain/$label"
      echo "TLS certificate and key configured; Sandbox LaunchAgent restarted."
      ;;
    uninstall)
      launchctl bootout "$domain/$label" >/dev/null 2>&1 || true
      launchctl disable "$domain/$label" >/dev/null 2>&1 || true
      launchctl bootout "$domain/com.trussium.mcp-sandbox.updater" >/dev/null 2>&1 || true
      launchctl disable "$domain/com.trussium.mcp-sandbox.updater" >/dev/null 2>&1 || true
      rm -f "$HOME/Library/LaunchAgents/com.trussium.mcp-sandbox.updater.plist"
      rm -f "$plist" "$local_bin" "$HOME/.local/share/trussium-mcp-sandbox/manage-worker.sh" "$HOME/.local/share/trussium-mcp-sandbox/run-update-job.sh"
      if [[ "$purge" == true ]]; then rm -rf "$config_dir" "$app_support"; fi
      echo "Sandbox LaunchAgent and per-user binary removed."
      [[ ! -x /usr/local/bin/trussium-mcp-sandbox-rs ]] || echo "The pkg-managed binary remains at /usr/local/bin/trussium-mcp-sandbox-rs."
      [[ "$purge" == true ]] || echo "Saved credentials remain in the user config directory; use --purge to remove them."
      ;;
  esac
elif [[ "$os" == Linux ]]; then
  service=trussium-mcp-sandbox.service
  unit="$HOME/.config/systemd/user/$service"
  env_file="$config_dir/node.env"
  if [[ ! -f "$unit" ]]; then
    echo "Trussium Sandbox systemd user service is not installed." >&2
    exit 3
  fi
  case "$command_name" in
    status) systemctl --user status "$service" ;;
    start) systemctl --user start "$service" ;;
    stop) systemctl --user stop "$service" ;;
    restart) systemctl --user restart "$service" ;;
    update)
      manifest="${2:-}"; artifact="${3:-}"
      [[ -n "$manifest" && -n "$artifact" && -f "$manifest" && -f "$artifact" ]] || { echo "Usage: manage-worker.sh update MANIFEST ARTIFACT" >&2; exit 2; }
      [[ -f "$env_file" && -x "$local_bin" ]] || { echo "Sandbox config or binary is missing." >&2; exit 3; }
      set -a; source "$env_file"; set +a
      verify_output="$("$local_bin" verify-update "$manifest" "$artifact")"
      update_version="$(printf '%s\n' "$verify_output" | sed -n 's/^Verified signed update \([^ ]*\) for .*/\1/p')"
      update_version="$(strip_leading_v "$update_version")"
      [[ -n "$update_version" ]] || { echo "Could not read verified update version from the worker." >&2; exit 1; }
      helper_dir="$(mktemp -d "$HOME/.local/share/trussium-mcp-sandbox/update-helper.XXXXXX")"
      helper="$helper_dir/trussium-mcp-sandbox-rs"
      cp "$local_bin" "$helper"
      cleanup_helper() { rm -rf "$helper_dir"; }
      trap cleanup_helper EXIT
      systemctl --user stop "$service"
      if ! "$helper" apply-update "$local_bin" "$manifest" "$artifact"; then
        systemctl --user start "$service"; exit 1
      fi
      systemctl --user start "$service"
      node_label="${SANDBOX_MDNS_HOSTNAME:-${SANDBOX_DISCOVERY_HOSTNAME:-${HOSTNAME:-$(hostname -s)}}}"
      node_label="$(printf '%s' "$node_label" | tr '[:upper:]' '[:lower:]' | sed 's/\.local\.?$//;s/\.$//')"
      node_label="${node_label%%.*}"
      expected_node_id="${SANDBOX_NODE_ID:-}"
      node_suffix="$(printf '%s' "$expected_node_id" | sha256_prefix10)"
      node_endpoint="${node_label:0:50}-${node_suffix}.local"
      scheme=http; [[ -z "${SANDBOX_TLS_CERTFILE:-}" ]] || scheme=https
      healthy=false
      for _ in $(seq 1 30); do
        node_info="$(curl --silent --show-error --fail --max-time 1 \
          --header "Authorization: Bearer ${SANDBOX_NODE_TOKEN:-${MCP_SANDBOX_TOKEN:-}}" \
          --resolve "$node_endpoint:${PORT:-8080}:127.0.0.1" \
          "$scheme://$node_endpoint:${PORT:-8080}/node/info" 2>/dev/null || true)"
        reported_version="$(printf '%s' "$node_info" | sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')"
        reported_version="$(strip_leading_v "$reported_version")"
        if [[ ( -z "$expected_node_id" || "$node_info" == *"\"node_id\":\"$expected_node_id\""* ) && "$reported_version" == "$update_version" ]]; then
          healthy=true
          break
        fi
        sleep 1
      done
      if [[ "$healthy" != true ]]; then
        systemctl --user stop "$service" >/dev/null 2>&1 || true
        if ! "$helper" rollback-update "$local_bin"; then
          echo "Update health check failed and automatic rollback failed; backup was retained for recovery." >&2
          exit 1
        fi
        systemctl --user start "$service"
        echo "Updated worker failed its health check; previous binary restored." >&2
        exit 1
      fi
      "$helper" finalize-update "$local_bin"
      echo "Signed worker update installed and health-checked."
      ;;
    pair-code)
      [[ -f "$env_file" && -x "$local_bin" ]] || { echo "Sandbox config or binary is missing." >&2; exit 3; }
      set -a
      # node.env is created by the installer and protected to mode 600.
      source "$env_file"
      set +a
      "$local_bin" pair-code
      ;;
    set-tls)
      [[ $# -eq 3 ]] || { usage >&2; exit 2; }
      write_tls_env "$env_file" "$2" "$3"
      systemctl --user restart "$service"
      echo "TLS certificate and key configured; Sandbox systemd user service restarted."
      ;;
    uninstall)
      systemctl --user disable --now "$service" >/dev/null 2>&1 || true
      systemctl --user stop trussium-mcp-sandbox-update.service >/dev/null 2>&1 || true
      rm -f "$HOME/.config/systemd/user/trussium-mcp-sandbox-update.service"
      rm -f "$unit" "$local_bin" "$HOME/.local/share/trussium-mcp-sandbox/manage-worker.sh" "$HOME/.local/share/trussium-mcp-sandbox/run-update-job.sh"
      systemctl --user daemon-reload
      if [[ "$purge" == true ]]; then rm -rf "$config_dir"; fi
      echo "Sandbox systemd user service and per-user binary removed."
      [[ "$purge" == true ]] || echo "Saved credentials remain in $config_dir; use --purge to remove them."
      ;;
  esac
else
  echo "Use manage-worker.ps1 on Windows." >&2
  exit 2
fi

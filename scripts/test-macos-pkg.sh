#!/usr/bin/env bash
set -euo pipefail

if [[ "$(uname -s)" != Darwin ]]; then
  echo "This package smoke test requires macOS." >&2
  exit 2
fi
pkg_path="${1:-}"
expected_target="${2:-}"
if [[ -z "$pkg_path" || ! -f "$pkg_path" ]]; then
  echo "Usage: $0 path/to/trussium-mcp-sandbox.pkg [x86_64-apple-darwin|aarch64-apple-darwin]" >&2
  exit 2
fi

uid="$(id -u)"
label=com.trussium.mcp-sandbox
support="$HOME/Library/Application Support/Trussium/McpSandbox"
agent="$HOME/Library/LaunchAgents/$label.plist"
updater_agent="$HOME/Library/LaunchAgents/$label.updater.plist"
local_binary="$HOME/.local/share/trussium-mcp-sandbox/trussium-mcp-sandbox-rs"
local_root="$HOME/.local/share/trussium-mcp-sandbox"
if [[ -e "$agent" || -e "$updater_agent" || -e "$support" || -e "$local_root" || \
      -e /usr/local/bin/trussium-mcp-sandbox-rs || \
      -e /usr/local/bin/trussium-mcp-sandbox-manage || \
      -e /usr/local/share/trussium-mcp-sandbox ]]; then
  echo "Refusing to replace an existing Sandbox installation on this runner." >&2
  exit 1
fi
cleanup() {
  /bin/launchctl bootout "gui/$uid/$label" >/dev/null 2>&1 || true
  /bin/launchctl bootout "gui/$uid/$label.updater" >/dev/null 2>&1 || true
  /bin/rm -f "$agent" "$updater_agent" "$local_binary"
  /bin/rm -rf "$support" "$local_root"
  /usr/bin/sudo -n /bin/rm -f /usr/local/bin/trussium-mcp-sandbox-rs \
    /usr/local/bin/trussium-mcp-sandbox-manage
  /usr/bin/sudo -n /bin/rm -rf /usr/local/share/trussium-mcp-sandbox
}
trap cleanup EXIT

if ! /usr/bin/sudo -n /usr/sbin/installer -verboseR -pkg "$pkg_path" -target /; then
  echo "Sandbox package installation failed. Recent macOS installer messages:" >&2
  /usr/bin/sudo -n /usr/bin/tail -n 100 /var/log/install.log |
    /usr/bin/grep -E 'trussium|Trussium|postinstall|package_script_service' >&2 || true
  exit 1
fi
test -x "$local_binary"
test -f "$agent"
test -f "$support/node.env"
test "$(/usr/bin/stat -f '%Lp' "$support/node.env")" = 600
/bin/launchctl print "gui/$uid/$label" >/dev/null

host_arch="$(/usr/bin/uname -m)"
binary_info="$(/usr/bin/file "$local_binary")"
case "$expected_target" in
  x86_64-apple-darwin)
    expected_pattern='x86_64'
    expected_arch='x86_64'
    ;;
  aarch64-apple-darwin)
    expected_pattern='arm64|aarch64'
    expected_arch='arm64'
    ;;
  '')
    expected_pattern=''
    expected_arch='the package architecture'
    ;;
  *)
    echo "Unsupported macOS package target: $expected_target" >&2
    exit 2
    ;;
esac
if [[ -n "$expected_pattern" ]] && ! /usr/bin/grep -Eq "$expected_pattern" <<<"$binary_info"; then
  echo "Package architecture does not match $expected_target: $binary_info" >&2
  exit 1
fi

host_matches=false
case "$host_arch:$expected_arch" in
  x86_64:x86_64|arm64:arm64|aarch64:arm64) host_matches=true ;;
esac
if [[ "$host_matches" != true ]]; then
  echo "macOS package installation, LaunchAgent setup, permissions, and $expected_arch binary architecture passed. Skipping service health check because runner architecture is $host_arch."
  exit 0
fi

ready=false
for _ in $(/usr/bin/jot 30); do
  if /usr/bin/curl --fail --silent --show-error \
    http://127.0.0.1:8080/health/live >/dev/null 2>&1; then
    ready=true
    break
  fi
  /bin/sleep 1
done
if [[ "$ready" != true ]]; then
  /bin/launchctl print "gui/$uid/$label" >&2 || true
  /usr/bin/log show --last 2m --style compact \
    --predicate 'process == "trussium-mcp-sandbox-rs"' >&2 || true
  echo "The installed macOS Sandbox service did not become healthy." >&2
  exit 1
fi

echo "macOS package install, user LaunchAgent startup, and health check passed."

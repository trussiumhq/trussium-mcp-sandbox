#!/usr/bin/env bash
set -euo pipefail

if [[ "$(uname -s)" != Darwin ]]; then
  echo "This package smoke test requires macOS." >&2
  exit 2
fi
pkg_path="${1:-}"
if [[ -z "$pkg_path" || ! -f "$pkg_path" ]]; then
  echo "Usage: $0 path/to/trussium-mcp-sandbox.pkg" >&2
  exit 2
fi

uid="$(id -u)"
label=com.trussium.mcp-sandbox
support="$HOME/Library/Application Support/Trussium/McpSandbox"
agent="$HOME/Library/LaunchAgents/$label.plist"
local_binary="$HOME/.local/share/trussium-mcp-sandbox/trussium-mcp-sandbox-rs"
local_root="$HOME/.local/share/trussium-mcp-sandbox"
if [[ -e "$agent" || -e "$support" || -e "$local_root" || \
      -e /usr/local/bin/trussium-mcp-sandbox-rs || \
      -e /usr/local/bin/trussium-mcp-sandbox-manage || \
      -e /usr/local/share/trussium-mcp-sandbox ]]; then
  echo "Refusing to replace an existing Sandbox installation on this runner." >&2
  exit 1
fi
cleanup() {
  /bin/launchctl bootout "gui/$uid/$label" >/dev/null 2>&1 || true
  /bin/rm -f "$agent" "$local_binary"
  /bin/rm -rf "$support" "$local_root"
  /usr/bin/sudo -n /bin/rm -f /usr/local/bin/trussium-mcp-sandbox-rs \
    /usr/local/bin/trussium-mcp-sandbox-manage
  /usr/bin/sudo -n /bin/rm -rf /usr/local/share/trussium-mcp-sandbox
}
trap cleanup EXIT

/usr/bin/sudo -n /usr/sbin/installer -pkg "$pkg_path" -target /
test -x "$local_binary"
test -f "$agent"
test -f "$support/node.env"
test "$(/usr/bin/stat -f '%Lp' "$support/node.env")" = 600
/bin/launchctl print "gui/$uid/$label" >/dev/null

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

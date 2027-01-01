#!/usr/bin/env bash
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd -P)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/release" "$tmp/fakebin"
cp "$repo/scripts/install-worker.sh" "$tmp/release/"
cp "$repo/scripts/manage-worker.sh" "$tmp/release/"
cp "$repo/scripts/run-update-job.sh" "$tmp/release/"
printf 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\n' > "$tmp/release/update-public-key.txt"
printf '{"signed":"manifest fixture"}\n' > "$tmp/release/update-manifest.json"
cat > "$tmp/release/trussium-mcp-sandbox-rs" <<'SANDBOX'
#!/bin/sh
case "${1:-}" in
  pair-code) printf 'ABCD-EFGH-JKMP-NPQR\n' ;;
  verify-install) test -f "$2" && test "${TRUSSIUM_UPDATE_PUBLIC_KEY:-}" = AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA || exit 1 ;;
  verify-update) printf 'Verified signed update 1.2.3 for test-target\n' ;;
  apply-update)
    target="$2"
    backup="$(dirname "$target")/.$(basename "$target").backup"
    cp "$target" "$backup"
    cp "$4" "$target"
    ;;
  rollback-update)
    target="$2"
    backup="$(dirname "$target")/.$(basename "$target").backup"
    mv "$backup" "$target"
    ;;
  finalize-update)
    target="$2"
    backup="$(dirname "$target")/.$(basename "$target").backup"
    rm -f "$backup"
    ;;
esac
exit 0
SANDBOX
chmod +x "$tmp/release/trussium-mcp-sandbox-rs"
printf '#!/bin/sh\nprintf "%%s" "$TEST_PLATFORM"\n' > "$tmp/fakebin/uname"
printf '#!/bin/sh\nprintf "worker-test"\n' > "$tmp/fakebin/hostname"
cat > "$tmp/fakebin/launchctl" <<'LAUNCHCTL'
#!/bin/sh
if [ -n "${TEST_LAUNCHCTL_LOG:-}" ]; then printf '%s\n' "$*" >> "$TEST_LAUNCHCTL_LOG"; fi
if [ "${1:-}" = list ]; then printf '123 0 com.trussium.mcp-sandbox\n'; fi
exit 0
LAUNCHCTL
cat > "$tmp/fakebin/systemctl" <<'SYSTEMCTL'
#!/bin/sh
if [ -n "${TEST_SYSTEMCTL_LOG:-}" ]; then printf '%s\n' "$*" >> "$TEST_SYSTEMCTL_LOG"; fi
exit 0
SYSTEMCTL
cat > "$tmp/fakebin/curl" <<'CURL'
#!/bin/sh
if [ "${TEST_HEALTH_FAILURE:-}" = 1 ]; then exit 22; fi
node_id="${SANDBOX_NODE_ID:-unknown}"
version="${TEST_HEALTH_VERSION:-1.2.3}"
if [ "${TEST_HEALTH_MISMATCH:-}" = 1 ]; then node_id=other-node; version=1.2.2; fi
printf '{"node_id":"%s","version":"%s"}\n' "$node_id" "$version"
exit 0
CURL
printf '#!/bin/sh\nexit 0\n' > "$tmp/fakebin/sleep"
chmod +x "$tmp/fakebin"/*

for platform in Darwin Linux; do
  home="$tmp/home-$platform"
  mkdir -p "$home/workspace"
  printf '%s\n\n\n' "worker-$platform" | \
    env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" TRUSSIUM_INSTALL_WORKSPACE="$home/native workspace" \
      bash "$tmp/release/install-worker.sh" >/dev/null

  env_file="$home/.config/trussium-mcp-sandbox/node.env"
  test -f "$env_file"
  test -x "$home/.local/share/trussium-mcp-sandbox/run-update-job.sh"
  test -x "$home/.local/share/trussium-mcp-sandbox/manage-worker.sh"
  test "$(stat -c %a "$env_file" 2>/dev/null || stat -f %Lp "$env_file")" = 600
  grep -Eq '^SANDBOX_NODE_ID=worker-' "$env_file"
  grep -Eq '^SANDBOX_NODE_TOKEN=[0-9a-f]{64}$' "$env_file"
  grep -Eq '^SANDBOX_FLEET_APPROVAL_SECRET=[0-9a-f]{64}$' "$env_file"
  expected_workspace="$(cd "$home/native workspace" && pwd -P)"
  grep -Fqx "WORKSPACE_ROOT=\"$expected_workspace\"" "$env_file"
  grep -Eq '^SANDBOX_ALLOWED_TOOLS=get_workspace_info,read_file,search_files$' "$env_file"
  grep -Eq '^TRUSSIUM_UPDATE_PUBLIC_KEY=A{43}$' "$env_file"
  node_token="$(sed -n 's/^SANDBOX_NODE_TOKEN=//p' "$env_file")"
  printf '{"signed":"manifest fixture"}\n' > "$tmp/update-manifest.json"
  # The installed binary must remain executable after an update: the manager
  # invokes it again to verify each later manifest. Use a valid fake worker
  # executable as the artifact and append a marker for the replacement check.
  cp "$tmp/release/trussium-mcp-sandbox-rs" "$tmp/update-worker.bin"
  printf '\n# new signed worker fixture\n' >> "$tmp/update-worker.bin"
  chmod +x "$tmp/update-worker.bin"
  update_dir="$home/.local/share/trussium-mcp-sandbox/remote-update"
  mkdir -p "$update_dir"
  cp "$tmp/update-manifest.json" "$update_dir/manifest.json"
  cp "$tmp/update-worker.bin" "$update_dir/artifact.bin"
  printf 'queued\n' > "$update_dir/state"
  env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" bash "$home/.local/share/trussium-mcp-sandbox/run-update-job.sh" >/dev/null
  test "$(cat "$update_dir/state")" = succeeded
  installed_binary="$home/.local/share/trussium-mcp-sandbox/trussium-mcp-sandbox-rs"
  cmp -s "$tmp/update-worker.bin" "$installed_binary"
  if [[ "$platform" == Darwin ]]; then
    test -f "$home/Library/LaunchAgents/com.trussium.mcp-sandbox.plist"
    test -f "$home/Library/LaunchAgents/com.trussium.mcp-sandbox.updater.plist"
    test -x "$home/.local/share/trussium-mcp-sandbox/start.sh"
    status_output="$(env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" bash "$tmp/release/manage-worker.sh" status)"
    [[ "$status_output" != *"$node_token"* ]]
    env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" bash "$tmp/release/manage-worker.sh" start >/dev/null
    env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" bash "$tmp/release/manage-worker.sh" stop >/dev/null
    env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" bash "$tmp/release/manage-worker.sh" restart >/dev/null
    pair_output="$(env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" bash "$tmp/release/manage-worker.sh" pair-code)"
    [[ "$pair_output" == "ABCD-EFGH-JKMP-NPQR" && "$pair_output" != *"$node_token"* ]]
    grep -q 'new signed worker fixture' "$home/.local/share/trussium-mcp-sandbox/trussium-mcp-sandbox-rs"
    failed_health_artifact="$tmp/update-worker-health-failure.bin"
    cp "$tmp/update-worker.bin" "$failed_health_artifact"
    printf '\n# health failure candidate\n' >> "$failed_health_artifact"
    cp "$installed_binary" "$tmp/expected-rollback-$platform.bin"
    if env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" TEST_HEALTH_FAILURE=1 bash "$tmp/release/manage-worker.sh" update "$tmp/update-manifest.json" "$failed_health_artifact" >/dev/null 2>&1; then
      echo "Expected failed health check to reject the update." >&2
      exit 1
    fi
    cmp -s "$tmp/expected-rollback-$platform.bin" "$installed_binary"
    mismatched_artifact="$tmp/update-worker-identity-mismatch.bin"
    cp "$tmp/update-worker.bin" "$mismatched_artifact"
    printf '\n# identity mismatch candidate\n' >> "$mismatched_artifact"
    if env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" TEST_HEALTH_MISMATCH=1 bash "$tmp/release/manage-worker.sh" update "$tmp/update-manifest.json" "$mismatched_artifact" >/dev/null 2>&1; then
      echo "Expected wrong node identity/version to reject the update." >&2
      exit 1
    fi
    cmp -s "$tmp/expected-rollback-$platform.bin" "$installed_binary"
    healthy_artifact="$tmp/update-worker-healthy.bin"
    cp "$tmp/update-worker.bin" "$healthy_artifact"
    printf '\n# healthy update candidate\n' >> "$healthy_artifact"
    env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" TEST_HEALTH_VERSION=v1.2.3 bash "$tmp/release/manage-worker.sh" update "$tmp/update-manifest.json" "$healthy_artifact" >/dev/null
    cmp -s "$healthy_artifact" "$installed_binary"
    tls_cert="$tmp/tls cert-$platform.pem"
    tls_key="$tmp/tls key-$platform.pem"
    bad_cert="$tmp/tls\"bad-$platform.pem"
    printf 'cert fixture\n' > "$tls_cert"
    printf 'key fixture\n' > "$tls_key"
    printf 'bad cert fixture\n' > "$bad_cert"
    if env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" bash "$tmp/release/manage-worker.sh" set-tls "$tmp/missing.pem" "$tls_key" >/dev/null 2>&1; then
      echo "Expected missing TLS certificate to fail." >&2
      exit 1
    fi
    if env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" bash "$tmp/release/manage-worker.sh" set-tls "$bad_cert" "$tls_key" >/dev/null 2>&1; then
      echo "Expected TLS certificate path with quote to fail." >&2
      exit 1
    fi
    printf '  export SANDBOX_TLS_CERTFILE=old-cert\nSANDBOX_TLS_KEYFILE=old-key\n' >> "$env_file"
    svc_log="$tmp/launchctl-$platform.log"
    : > "$svc_log"
    env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" TEST_LAUNCHCTL_LOG="$svc_log" \
      bash "$tmp/release/manage-worker.sh" set-tls "$tls_cert" "$tls_key" >/dev/null
    test "$(stat -c %a "$env_file" 2>/dev/null || stat -f %Lp "$env_file")" = 600
    ! grep -q 'old-cert\|old-key' "$env_file"
    grep -Fqx "SANDBOX_TLS_CERTFILE=\"$tls_cert\"" "$env_file"
    grep -Fqx "SANDBOX_TLS_KEYFILE=\"$tls_key\"" "$env_file"
    grep -Fqx "SANDBOX_NODE_TOKEN=$node_token" "$env_file"
    grep -q 'kickstart -k' "$svc_log"
  else
    test -f "$home/.config/systemd/user/trussium-mcp-sandbox.service"
    test -f "$home/.config/systemd/user/trussium-mcp-sandbox-update.service"
    status_output="$(env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" bash "$tmp/release/manage-worker.sh" status)"
    [[ "$status_output" != *"$node_token"* ]]
    env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" bash "$tmp/release/manage-worker.sh" start >/dev/null
    env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" bash "$tmp/release/manage-worker.sh" stop >/dev/null
    env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" bash "$tmp/release/manage-worker.sh" restart >/dev/null
    pair_output="$(env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" bash "$tmp/release/manage-worker.sh" pair-code)"
    [[ "$pair_output" == "ABCD-EFGH-JKMP-NPQR" && "$pair_output" != *"$node_token"* ]]
    grep -q 'new signed worker fixture' "$home/.local/share/trussium-mcp-sandbox/trussium-mcp-sandbox-rs"
    if env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" TEST_HEALTH_FAILURE=1 bash "$tmp/release/manage-worker.sh" update "$tmp/update-manifest.json" "$tmp/update-worker.bin" >/dev/null 2>&1; then
      echo "Expected failed health check to reject the update." >&2
      exit 1
    fi
    if env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" TEST_HEALTH_MISMATCH=1 bash "$tmp/release/manage-worker.sh" update "$tmp/update-manifest.json" "$tmp/update-worker.bin" >/dev/null 2>&1; then
      echo "Expected wrong node identity/version to reject the update." >&2
      exit 1
    fi
    env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" TEST_HEALTH_VERSION=v1.2.3 bash "$tmp/release/manage-worker.sh" update "$tmp/update-manifest.json" "$tmp/update-worker.bin" >/dev/null
    # The failed second update must restore the last healthy (first updated)
    # binary, since the successful first update finalized its older backup.
    grep -q 'new signed worker fixture' "$home/.local/share/trussium-mcp-sandbox/trussium-mcp-sandbox-rs"
    tls_cert="$tmp/tls cert-$platform.pem"
    tls_key="$tmp/tls key-$platform.pem"
    bad_cert="$tmp/tls\"bad-$platform.pem"
    printf 'cert fixture\n' > "$tls_cert"
    printf 'key fixture\n' > "$tls_key"
    printf 'bad cert fixture\n' > "$bad_cert"
    if env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" bash "$tmp/release/manage-worker.sh" set-tls "$tmp/missing.pem" "$tls_key" >/dev/null 2>&1; then
      echo "Expected missing TLS certificate to fail." >&2
      exit 1
    fi
    if env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" bash "$tmp/release/manage-worker.sh" set-tls "$bad_cert" "$tls_key" >/dev/null 2>&1; then
      echo "Expected TLS certificate path with quote to fail." >&2
      exit 1
    fi
    printf '  export SANDBOX_TLS_CERTFILE=old-cert\nSANDBOX_TLS_KEYFILE=old-key\n' >> "$env_file"
    svc_log="$tmp/systemctl-$platform.log"
    : > "$svc_log"
    env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" TEST_SYSTEMCTL_LOG="$svc_log" \
      bash "$tmp/release/manage-worker.sh" set-tls "$tls_cert" "$tls_key" >/dev/null
    test "$(stat -c %a "$env_file" 2>/dev/null || stat -f %Lp "$env_file")" = 600
    ! grep -q 'old-cert\|old-key' "$env_file"
    grep -Fqx "SANDBOX_TLS_CERTFILE=\"$tls_cert\"" "$env_file"
    grep -Fqx "SANDBOX_TLS_KEYFILE=\"$tls_key\"" "$env_file"
    grep -Fqx "SANDBOX_NODE_TOKEN=$node_token" "$env_file"
    grep -q '^--user restart trussium-mcp-sandbox.service$' "$svc_log"
    ! grep -q 'daemon-reload' "$svc_log"
  fi
  env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" bash "$tmp/release/manage-worker.sh" uninstall >/dev/null
  test -f "$env_file" # uninstall preserves credentials unless purge is explicit
  printf '%s\n%s\n' "$home/workspace" "worker-$platform" | \
    env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" TRUSSIUM_INSTALL_LOCAL_ONLY=1 \
      bash "$tmp/release/install-worker.sh" >/dev/null
  grep -q '^HOST=127[.]0[.]0[.]1$' "$env_file"
  grep -q '^SANDBOX_MDNS_ENABLED=false$' "$env_file"
  grep -q ',run_command,' "$env_file" || grep -q ',run_command$' "$env_file"
  ! grep -q '^SANDBOX_NODE_ID=' "$env_file"
  env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" TEST_HEALTH_VERSION=v1.2.3 \
    bash "$tmp/release/manage-worker.sh" update "$tmp/update-manifest.json" "$tmp/update-worker.bin" >/dev/null
  env HOME="$home" PATH="$tmp/fakebin:$PATH" TEST_PLATFORM="$platform" bash "$tmp/release/manage-worker.sh" uninstall --purge >/dev/null
  test ! -f "$env_file"
done
echo "Installer and service lifecycle smoke passed for LaunchAgent and systemd user service."

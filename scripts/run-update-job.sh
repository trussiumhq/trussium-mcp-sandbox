#!/usr/bin/env bash
set -euo pipefail
umask 077

root="$HOME/.local/share/trussium-mcp-sandbox"
job="$root/remote-update"
state_file="$job/state"
lock="$job/.lock"
mkdir -p "$job"
if ! mkdir "$lock" 2>/dev/null; then
  echo "A Sandbox update job is already active." >&2
  exit 1
fi
trap 'rmdir "$lock" 2>/dev/null || true' EXIT

state="$(cat "$state_file" 2>/dev/null || true)"
if [[ "$state" != queued ]]; then
  echo "No queued Sandbox update is available."
  exit 0
fi
if [[ ! -s "$job/manifest.json" || ! -s "$job/artifact.bin" ]]; then
  printf 'failed\n' > "$state_file"
  echo "Queued update is missing its signed manifest or artifact." >&2
  exit 1
fi

printf 'running\n' > "$state_file"
if "$root/manage-worker.sh" update "$job/manifest.json" "$job/artifact.bin"; then
  printf 'succeeded\n' > "$state_file"
  exit 0
fi
printf 'failed\n' > "$state_file"
exit 1

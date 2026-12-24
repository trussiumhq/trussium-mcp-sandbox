#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "Usage: $0 BINARY UPDATE_MANIFEST UPDATE_PUBLIC_KEY VERSION ARCH OUTPUT.deb" >&2
  echo "ARCH is amd64 or arm64." >&2
}
if [[ $# -ne 6 ]]; then usage; exit 2; fi

binary="$1"
manifest_file="$2"
public_key_file="$3"
version="${4#v}"
arch="$5"
output="$6"
repo_root="$(cd "$(dirname "$0")/../.." && pwd -P)"
for required in "$binary" "$manifest_file" "$public_key_file" "$repo_root/scripts/install-worker.sh" \
  "$repo_root/scripts/manage-worker.sh" "$repo_root/scripts/run-update-job.sh"; do
  [[ -f "$required" ]] || { echo "Missing package input: $required" >&2; exit 2; }
done
[[ -x "$binary" ]] || { echo "Worker binary must be executable." >&2; exit 2; }
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][A-Za-z0-9.-]+)?$ ]] || {
  echo "Version must be a stable numeric version with an optional prerelease suffix." >&2; exit 2;
}
[[ "$arch" == amd64 || "$arch" == arm64 ]] || { echo "Unsupported Debian architecture: $arch" >&2; exit 2; }
update_key="$(tr -d '\r\n' < "$public_key_file")"
[[ "$update_key" =~ ^[A-Za-z0-9_-]{43}$ ]] || { echo "Update public key is malformed." >&2; exit 2; }

output_dir="$(dirname "$output")"
mkdir -p "$output_dir"
stage="$(mktemp -d "${TMPDIR:-/tmp}/trussium-deb.XXXXXX")"
trap 'rm -rf "$stage"' EXIT
root="$stage/root"
install -d "$root/DEBIAN" "$root/usr/lib/trussium-mcp-sandbox" \
  "$root/usr/bin" "$root/usr/share/doc/trussium-mcp-sandbox"
install -m 755 "$binary" "$root/usr/lib/trussium-mcp-sandbox/trussium-mcp-sandbox-rs"
install -m 755 "$repo_root/scripts/install-worker.sh" "$repo_root/scripts/manage-worker.sh" \
  "$repo_root/scripts/run-update-job.sh" "$root/usr/lib/trussium-mcp-sandbox/"
install -m 644 "$public_key_file" "$root/usr/lib/trussium-mcp-sandbox/update-public-key.txt"
install -m 644 "$manifest_file" "$root/usr/lib/trussium-mcp-sandbox/update-manifest.json"
install -m 755 "$repo_root/packaging/linux/trussium-mcp-sandbox-install" \
  "$repo_root/packaging/linux/trussium-mcp-sandbox-manage" "$root/usr/bin/"
if [[ -f "$repo_root/README.md" ]]; then install -m 644 "$repo_root/README.md" "$root/usr/share/doc/trussium-mcp-sandbox/"; fi
if [[ -f "$repo_root/docs/FLEET_SETUP.md" ]]; then install -m 644 "$repo_root/docs/FLEET_SETUP.md" "$root/usr/share/doc/trussium-mcp-sandbox/"; fi
cat > "$root/DEBIAN/control" <<EOF
Package: trussium-mcp-sandbox
Version: $version
Section: net
Priority: optional
Architecture: $arch
Maintainer: Trussium <sarrtim@gmail.com>
Depends: systemd, openssl, curl, perl-base
Description: Trussium MCP Sandbox worker
 Rust MCP worker with a guided per-user service installer and signed-update
 verification. Run trussium-mcp-sandbox-install after installation to enroll
 this computer and start its user service.
EOF
chmod 755 "$root/DEBIAN"
dpkg-deb --root-owner-group --build "$root" "$output"
echo "Built $output"

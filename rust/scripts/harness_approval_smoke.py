"""Check Rust preview fleet policy and approval behavior via Harness MCP client."""

from __future__ import annotations

import base64
import hashlib
import hmac
import json
import os
import secrets
import socket
import subprocess
import sys
import tempfile
import time
import types
from pathlib import Path

import httpx

HARNESS_SRC = os.environ.get("TRUSSIUM_HARNESS_SRC")
if HARNESS_SRC:
    sys.path.insert(0, HARNESS_SRC)
try:
    import trussium_sdk  # noqa: F401
except ModuleNotFoundError:
    sdk = types.ModuleType("trussium_sdk")
    sdk.TrussiumClient = object  # type: ignore[attr-defined]
    sys.modules["trussium_sdk"] = sdk
from trussium_agent_harness.loop import MCPSandboxClient  # noqa: E402


def canonical_json(value: object) -> bytes:
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()


def issue(secret: str, node_id: str, run_id: str, tool: str, args: dict[str, object]) -> str:
    now = int(time.time())
    payload = {
        "node_id": node_id,
        "run_id": run_id,
        "tool": tool,
        "arguments_sha256": hashlib.sha256(canonical_json(args)).hexdigest(),
        "issued_at": now,
        "expires_at": now + 30,
        "nonce": secrets.token_urlsafe(24),
    }
    encoded = base64.urlsafe_b64encode(canonical_json(payload)).decode().rstrip("=")
    signature = hmac.new(secret.encode(), f"v1.{encoded}".encode(), hashlib.sha256).digest()
    return f"v1.{encoded}.{base64.urlsafe_b64encode(signature).decode().rstrip('=')}"


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def expect_rpc_error(client: MCPSandboxClient, name: str, args: dict[str, object], **kwargs: str) -> str:
    try:
        client.call_tool(name, args, **kwargs)
    except RuntimeError as exc:
        return str(exc)
    raise AssertionError(f"{name} unexpectedly succeeded")


def main() -> int:
    if len(sys.argv) != 2:
        raise SystemExit("usage: harness_approval_smoke.py PATH_TO_RUST_BINARY")
    binary = str(Path(sys.argv[1]).resolve())
    node, token, secret = "rust-approval-node", "rust-token-v1", "a" * 40
    with tempfile.TemporaryDirectory(prefix="trussium-rust-approval-") as temp:
        root = Path(temp)
        port = free_port()
        env = {
            **os.environ,
            "HOST": "127.0.0.1", "PORT": str(port), "WORKSPACE_ROOT": str(root),
            "SANDBOX_NODE_ID": node, "SANDBOX_NODE_TOKEN": token,
            "MCP_SANDBOX_TOKEN": token, "SANDBOX_FLEET_APPROVAL_SECRET": secret,
            "SANDBOX_ALLOWED_TOOLS": "read_file,write_file,search_files",
            "SANDBOX_APPROVAL_STATE_PATH": str(root / "nonces.sqlite3"),
        }
        process = subprocess.Popen([binary], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        endpoint = f"http://127.0.0.1:{port}"
        try:
            for _ in range(100):
                if process.poll() is not None:
                    raise RuntimeError(f"Rust sandbox exited: {process.stderr.read().decode(errors='replace')}")
                try:
                    if httpx.get(f"{endpoint}/health/live", timeout=0.2).status_code == 200:
                        break
                except httpx.HTTPError:
                    time.sleep(0.1)
            else:
                raise RuntimeError("Rust sandbox did not become healthy")

            client = MCPSandboxClient(f"{endpoint}/v1/mcp", token)
            headers = {"Authorization": f"Bearer {token}"}
            assert httpx.get(f"{endpoint}/node/info", headers=headers).json()["node_id"] == node
            assert httpx.get(f"{endpoint}/node/info", headers={"Authorization": "Bearer wrong"}).status_code == 401
            assert httpx.post(f"{endpoint}/v1/mcp", json={"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}, headers={"Authorization":"Bearer wrong"}).status_code == 401
            names = {tool["name"] for tool in client.list_tools()}
            assert names == {"read_file", "write_file", "search_files"}, names

            args = {"path": "approved.txt", "content": "approved"}
            denied = expect_rpc_error(client, "write_file", args)
            assert "approval permit required" in denied, denied
            assert not (root / "approved.txt").exists()

            permit = issue(secret, node, "run-1", "write_file", args)
            success = client.call_tool("write_file", args, approval_header=permit, run_id="run-1")
            assert success["isError"] is False, success
            assert (root / "approved.txt").read_text(encoding="utf-8") == "approved"
            replay = expect_rpc_error(client, "write_file", args, approval_header=permit, run_id="run-1")
            assert "already used" in replay, replay

            wrong_args = {"path": "tampered.txt", "content": "tampered"}
            bound = expect_rpc_error(client, "write_file", wrong_args, approval_header=issue(secret, node, "run-2", "write_file", args), run_id="run-2")
            assert "arguments mismatch" in bound and not (root / "tampered.txt").exists(), bound
            wrong_run = expect_rpc_error(client, "write_file", args, approval_header=issue(secret, node, "run-3", "write_file", args), run_id="other-run")
            assert "target mismatch" in wrong_run, wrong_run
            wrong_node = expect_rpc_error(client, "write_file", args, approval_header=issue(secret, "other-node", "run-4", "write_file", args), run_id="run-4")
            assert "target mismatch" in wrong_node, wrong_node

            disabled = expect_rpc_error(client, "edit_file", {"path":"approved.txt","target":"approved","replacement":"changed"})
            assert "disabled by node policy" in disabled, disabled
            client.close()
            print("Harness approval/policy/token Rust smoke passed")
            return 0
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)


if __name__ == "__main__":
    raise SystemExit(main())

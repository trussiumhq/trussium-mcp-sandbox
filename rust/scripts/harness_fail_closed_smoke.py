"""Exercise Rust Sandbox bearer-token rotation and offline Harness fail-closed behavior.

Usage: harness_fail_closed_smoke.py PATH_TO_RUST_BINARY PATH_TO_HARNESS_SRC
"""

from __future__ import annotations

import os
import socket
import subprocess
import sys
import tempfile
import time
import types
from pathlib import Path

import httpx

if len(sys.argv) != 3:
    raise SystemExit("usage: harness_fail_closed_smoke.py PATH_TO_RUST_BINARY HARNESS_SRC")

binary = str(Path(sys.argv[1]).resolve())
sys.path.insert(0, str(Path(sys.argv[2]).resolve()))
try:
    import trussium_sdk  # noqa: F401
except ModuleNotFoundError:
    sdk = types.ModuleType("trussium_sdk")
    class APIError(Exception):
        """Minimal SDK error type needed when importing the Harness server."""

    sdk.APIError = APIError  # type: ignore[attr-defined]
    sdk.TrussiumClient = object  # type: ignore[attr-defined]
    sys.modules["trussium_sdk"] = sdk

from fastapi.testclient import TestClient
from trussium_agent_harness.server import create_app


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def start_node(node_id: str, token: str, root: Path, port: int) -> subprocess.Popen[bytes]:
    root.mkdir(parents=True, exist_ok=True)
    env = {
        **os.environ,
        "HOST": "127.0.0.1",
        "PORT": str(port),
        "WORKSPACE_ROOT": str(root),
        "SANDBOX_NODE_ID": node_id,
        "SANDBOX_NODE_TOKEN": token,
        "MCP_SANDBOX_TOKEN": token,
        "SANDBOX_FLEET_APPROVAL_SECRET": (node_id + "-approval-secret-") * 3,
        "SANDBOX_ALLOWED_TOOLS": "read_file,search_files",
        "SANDBOX_APPROVAL_STATE_PATH": str(root / "approval.sqlite3"),
        "SANDBOX_MDNS_ENABLED": "false",
    }
    process = subprocess.Popen([binary], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    endpoint = f"http://127.0.0.1:{port}"
    for _ in range(150):
        if process.poll() is not None:
            raise RuntimeError(f"Rust Sandbox {node_id} exited during startup")
        try:
            if httpx.get(f"{endpoint}/health/live", timeout=0.2).status_code == 200:
                return process
        except httpx.HTTPError:
            time.sleep(0.1)
    process.terminate()
    process.wait(timeout=5)
    raise RuntimeError(f"Rust Sandbox {node_id} did not become healthy")


def stop_node(process: subprocess.Popen[bytes]) -> None:
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=5)


def connect(client: TestClient, node_id: str, port: int, token: str) -> None:
    response = client.post(
        "/api/nodes/connect",
        json={
            "node_id": node_id,
            "mcp_url": f"http://127.0.0.1:{port}/v1/mcp",
            "mcp_token": token,
            "approval_secret": (node_id + "-approval-secret-") * 3,
            "allow_insecure_http": True,
            "confirm_insecure_http": True,
        },
    )
    assert response.status_code == 200, response.text
    assert response.json()["node"]["online"] is True


def main() -> int:
    with tempfile.TemporaryDirectory(prefix="trussium-rust-fail-closed-") as temp:
        root = Path(temp)
        node_a, node_b = "rust-rotation-a", "rust-online-peer-b"
        port_a, port_b = free_port(), free_port()
        token_a_v1, token_a_v2, token_b = "node-a-token-v1", "node-a-token-v2", "node-b-token"
        process_a = start_node(node_a, token_a_v1, root / "node-a", port_a)
        process_b = start_node(node_b, token_b, root / "node-b", port_b)
        try:
            os.environ["TRUSSIUM_HARNESS_DB"] = str(root / "harness.sqlite3")
            os.environ["TRUSSIUM_HARNESS_FLEET_FILE"] = str(root / "fleet.json")
            with TestClient(create_app()) as client:
                connect(client, node_a, port_a, token_a_v1)
                connect(client, node_b, port_b, token_b)

                endpoint_a = f"http://127.0.0.1:{port_a}"
                assert (
                    httpx.get(
                        f"{endpoint_a}/node/info",
                        headers={"Authorization": f"Bearer {token_a_v1}"},
                    ).status_code
                    == 200
                )

                stop_node(process_a)
                process_a = start_node(node_a, token_a_v2, root / "node-a", port_a)
                assert (
                    httpx.get(
                        f"{endpoint_a}/node/info",
                        headers={"Authorization": f"Bearer {token_a_v1}"},
                    ).status_code
                    == 401
                )
                assert (
                    httpx.get(
                        f"{endpoint_a}/node/info",
                        headers={"Authorization": f"Bearer {token_a_v2}"},
                    ).status_code
                    == 200
                )
                old_registration = client.post(f"/api/nodes/{node_a}/test")
                assert old_registration.status_code == 200, old_registration.text
                assert (
                    old_registration.json()["node"]["connection_state"] == "authentication_failed"
                )

                stop_node(process_a)
                process_a = None  # type: ignore[assignment]
                peer_test = client.post(f"/api/nodes/{node_b}/test")
                assert peer_test.status_code == 200 and peer_test.json()["node"]["online"] is True
                offline_run = client.post(
                    "/api/runs", json={"goal": "Must stay on offline node", "node_id": node_a}
                )
                assert offline_run.status_code == 409, offline_run.text
                assert offline_run.json()["detail"] == "fleet_node_offline"
                assert not client.get("/api/runs").json()
            print("Rust Sandbox bearer rotation and Harness offline fail-closed smoke passed")
            return 0
        finally:
            if process_a is not None:
                stop_node(process_a)
            stop_node(process_b)


if __name__ == "__main__":
    raise SystemExit(main())

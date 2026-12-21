"""Exercise the Rust MCP HTTPS/TLS server using the real Trussium Harness client."""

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

HARNESS_SRC = os.environ.get("TRUSSIUM_HARNESS_SRC")
if HARNESS_SRC:
    sys.path.insert(0, HARNESS_SRC)

try:
    import trussium_sdk  # noqa: F401
except ModuleNotFoundError:
    sdk = types.ModuleType("trussium_sdk")
    sdk.TrussiumClient = object  # type: ignore[attr-defined]
    sys.modules["trussium_sdk"] = sdk

from trussium_agent_harness.loop import MCPSandboxClient


def _generate_self_signed_cert(cert_path: Path, key_path: Path) -> None:
    subprocess.run(
        [
            "openssl",
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-keyout",
            str(key_path),
            "-out",
            str(cert_path),
            "-days",
            "1",
            "-nodes",
            "-subj",
            "/CN=127.0.0.1",
            "-addext",
            "subjectAltName=IP:127.0.0.1,DNS:localhost",
        ],
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
    )


def _free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def main() -> int:
    if len(sys.argv) != 2:
        raise SystemExit("usage: harness_tls_smoke.py PATH_TO_RUST_BINARY")
    binary = str(Path(sys.argv[1]).resolve())
    with tempfile.TemporaryDirectory(prefix="trussium-rust-tls-harness-") as temp:
        temp_dir = Path(temp)
        workspace = temp_dir / "workspace"
        workspace.mkdir()
        (workspace / "fixture.txt").write_text("rust tls sandbox smoke\n", encoding="utf-8")

        cert_path = temp_dir / "cert.pem"
        key_path = temp_dir / "key.pem"
        _generate_self_signed_cert(cert_path, key_path)

        port = _free_port()
        token = "rust-tls-smoke-token"
        env = {
            **os.environ,
            "HOST": "127.0.0.1",
            "PORT": str(port),
            "WORKSPACE_ROOT": str(workspace),
            "MCP_SANDBOX_TOKEN": token,
            "SANDBOX_NODE_ID": "rust-tls-smoke-node",
            "SANDBOX_ALLOWED_TOOLS": "read_file,search_files",
            "SANDBOX_TLS_CERTFILE": str(cert_path),
            "SANDBOX_TLS_KEYFILE": str(key_path),
        }
        process = subprocess.Popen(
            [binary], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE
        )
        endpoint = f"https://127.0.0.1:{port}"
        try:
            with httpx.Client(verify=str(cert_path), timeout=5.0) as http_client:
                for _ in range(100):
                    if process.poll() is not None:
                        stderr = (
                            process.stderr.read().decode(errors="replace") if process.stderr else ""
                        )
                        raise RuntimeError(f"Rust TLS sandbox exited: {stderr}")
                    try:
                        health = http_client.get(f"{endpoint}/health/live", timeout=0.5)
                        if health.status_code == 200:
                            break
                    except httpx.HTTPError:
                        time.sleep(0.1)
                else:
                    raise RuntimeError("Rust TLS sandbox did not become healthy")

                identity = http_client.get(
                    f"{endpoint}/node/info",
                    headers={"Authorization": f"Bearer {token}"},
                )
                identity.raise_for_status()
                assert identity.json()["node_id"] == "rust-tls-smoke-node"
                assert "workspace_root" not in identity.json()

                client = MCPSandboxClient(f"{endpoint}/v1/mcp", token, http_client=http_client)
                tools = {tool["name"] for tool in client.list_tools()}
                assert tools == {"read_file", "search_files"}
                result = client.call_tool("read_file", {"path": "fixture.txt"})
                assert result["structuredContent"]["content"] == "rust tls sandbox smoke"
                client.close()

            print("Harness MCPSandboxClient Rust HTTPS/TLS smoke passed")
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

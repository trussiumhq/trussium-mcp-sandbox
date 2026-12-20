"""Exercise the Rust MCP subset using the real Trussium Harness client."""

from __future__ import annotations

import os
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

# TrussiumClient is imported by the module that also defines
# MCPSandboxClient, but the MCP client itself only needs httpx. Keep this
# smoke test focused on the real Harness MCP client and avoid installing the
# full model SDK just to test an HTTP contract.
try:
    import trussium_sdk  # noqa: F401
except ModuleNotFoundError:
    sdk = types.ModuleType("trussium_sdk")
    sdk.TrussiumClient = object  # type: ignore[attr-defined]
    sys.modules["trussium_sdk"] = sdk

from trussium_agent_harness.loop import MCPSandboxClient


def main() -> int:
    if len(sys.argv) != 2:
        raise SystemExit("usage: harness_smoke.py PATH_TO_RUST_BINARY")
    binary = str(Path(sys.argv[1]).resolve())
    with tempfile.TemporaryDirectory(prefix="trussium-rust-harness-") as temp:
        root = Path(temp)
        (root / "fixture.txt").write_text("rust sandbox smoke\n", encoding="utf-8")
        port = next(_free_port() for _ in range(10))
        env = {
            **os.environ,
            "HOST": "127.0.0.1",
            "PORT": str(port),
            "WORKSPACE_ROOT": str(root),
            "MCP_SANDBOX_TOKEN": "rust-smoke-token",
            "SANDBOX_NODE_ID": "rust-smoke-node",
            "SANDBOX_ALLOWED_TOOLS": "read_file,search_files",
        }
        process = subprocess.Popen(
            [binary], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE
        )
        endpoint = f"http://127.0.0.1:{port}"
        try:
            for _ in range(100):
                if process.poll() is not None:
                    raise RuntimeError(
                        f"Rust sandbox exited: {process.stderr.read().decode(errors='replace')}"
                    )
                try:
                    health = httpx.get(f"{endpoint}/health/live", timeout=0.2)
                    if health.status_code == 200:
                        break
                except httpx.HTTPError:
                    time.sleep(0.1)
            else:
                raise RuntimeError("Rust sandbox did not become healthy")

            client = MCPSandboxClient(f"{endpoint}/v1/mcp", "rust-smoke-token")
            identity = httpx.get(
                f"{endpoint}/node/info",
                headers={"Authorization": "Bearer rust-smoke-token"},
                timeout=2,
            )
            identity.raise_for_status()
            assert identity.json()["node_id"] == "rust-smoke-node"
            assert "workspace_root" not in identity.json()
            assert identity.json()["memory_total_bytes"] > 0
            metrics = httpx.get(f"{endpoint}/metrics", timeout=2)
            assert metrics.status_code == 200
            assert "text/plain" in metrics.headers["content-type"]
            assert "trussium_sandbox_memory_total_bytes" in metrics.text
            tools = {tool["name"] for tool in client.list_tools()}
            assert tools == {"read_file", "search_files"}
            result = client.call_tool("read_file", {"path": "fixture.txt"})
            assert result["structuredContent"]["content"] == "rust sandbox smoke"
            try:
                client.call_tool("write_file", {"path": "new.txt", "content": "blocked"})
            except RuntimeError as error:
                assert "tool disabled by node policy" in str(error)
            else:
                raise AssertionError("Harness client unexpectedly executed a policy-denied write")
            assert not (root / "new.txt").exists()
            client.close()
            print("Harness MCPSandboxClient Rust smoke passed")
            return 0
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)


def _free_port() -> int:
    import socket

    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


if __name__ == "__main__":
    raise SystemExit(main())

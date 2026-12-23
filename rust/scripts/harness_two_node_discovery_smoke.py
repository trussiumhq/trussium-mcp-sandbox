"""Exercise two opt-in Rust Sandbox nodes through the Harness fleet APIs.

Live mDNS is attempted first. Shared CI networks often block multicast, so the
default mode can fall back to service-shaped records and a loopback-only HTTP
resolver shim. Set TRUSSIUM_REQUIRE_LIVE_MDNS=1 to require live discovery and
native .local hostname resolution; that mode must not use either fallback.
"""

from __future__ import annotations

import os
import socket
import subprocess
import sys
import tempfile
import threading
import time
import types
from pathlib import Path
from types import SimpleNamespace
from urllib.parse import urlparse

import httpx

if len(sys.argv) != 3:
    raise SystemExit("usage: harness_two_node_discovery_smoke.py PATH_TO_RUST_BINARY HARNESS_SRC")

binary = str(Path(sys.argv[1]).resolve())
sys.path.insert(0, str(Path(sys.argv[2]).resolve()))

# The server imports the production Harness client module, whose model SDK is
# not needed for this deterministic discovery/connect/approved-action smoke.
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
from trussium_agent_harness import server as harness_server
from trussium_agent_harness.server import create_app


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def start_node(
    node_id: str, port: int, workspace: Path, token: str, approval_secret: str, log: Path
) -> subprocess.Popen[bytes]:
    workspace.mkdir(parents=True, exist_ok=True)
    env = {
        **os.environ,
        "HOST": "0.0.0.0",
        "PORT": str(port),
        "WORKSPACE_ROOT": str(workspace),
        "SANDBOX_NODE_ID": node_id,
        "SANDBOX_MDNS_ENABLED": "true",
        "SANDBOX_MDNS_HOSTNAME": f"{node_id}.local",
        "SANDBOX_DISCOVERY_HOSTNAME": f"{node_id}.local",
        "SANDBOX_NODE_POLICY": "ask-first",
        "SANDBOX_ALLOWED_TOOLS": "read_file,search_files,write_file",
        "SANDBOX_NODE_TOKEN": token,
        "MCP_SANDBOX_TOKEN": token,
        "SANDBOX_FLEET_APPROVAL_SECRET": approval_secret,
        "SANDBOX_APPROVAL_STATE_PATH": str(workspace / "approval.sqlite3"),
    }
    stream = log.open("wb")
    process = subprocess.Popen([binary], env=env, stdout=stream, stderr=subprocess.STDOUT)
    # Keep the parent stream open for process lifetime; attach for cleanup.
    process._trussium_log_stream = stream  # type: ignore[attr-defined]
    endpoint = f"http://127.0.0.1:{port}"
    for _ in range(150):
        if process.poll() is not None:
            raise RuntimeError(f"Rust node {node_id} exited:\n{log.read_text(errors='replace')}")
        try:
            if httpx.get(f"{endpoint}/health/live", timeout=0.2).status_code == 200:
                return process
        except httpx.HTTPError:
            time.sleep(0.1)
    stop_node(process)
    raise RuntimeError(
        f"Rust node {node_id} did not become healthy:\n{log.read_text(errors='replace')}"
    )


def stop_node(process: subprocess.Popen[bytes]) -> None:
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=5)
    stream = getattr(process, "_trussium_log_stream", None)
    if stream is not None:
        stream.close()


def fixture_records(nodes: list[dict[str, object]]) -> list[dict[str, object]]:
    return [
        {
            "node_id": node["node_id"],
            "hostname": f"{node['node_id']}.local",
            "endpoint_hostname": f"{node['node_id']}-fixture.local",
            "port": node["port"],
            "scheme": "http",
            "endpoint": f"http://{node['node_id']}-fixture.local:{node['port']}/v1/mcp",
            "addresses": ["127.0.0.1"],
            "capabilities": ["files"],
            "service_name": f"Trussium-{node['node_id']}._trussium-mcp._tcp.local.",
            "status": "discovered",
            "authenticated": False,
        }
        for node in nodes
    ]


def wait_for_run(client: TestClient, run_id: str) -> dict[str, object]:
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        run = next((item for item in client.get("/api/runs").json() if item["id"] == run_id), None)
        if run is not None and run["status"] != "running":
            return run
        time.sleep(0.05)
    raise AssertionError(f"Harness run {run_id} did not finish")


def run_events(client: TestClient, run_id: str) -> list[dict[str, object]]:
    response = client.get(f"/api/runs/{run_id}/events")
    assert response.status_code == 200, response.text
    import json

    return [
        json.loads(line.removeprefix("data: "))
        for line in response.text.splitlines()
        if line.startswith("data: {")
    ]


def main() -> int:
    strict = os.environ.get("TRUSSIUM_REQUIRE_LIVE_MDNS") == "1"
    with tempfile.TemporaryDirectory(prefix="trussium-rust-two-node-") as temp:
        root = Path(temp)
        nodes = [
            {
                "node_id": "rust-discovery-a",
                "port": free_port(),
                "workspace": root / "workspace-a",
                "token": "rust-node-a-token",
                "approval_secret": "a" * 40,
                "log": root / "node-a.log",
            },
            {
                "node_id": "rust-discovery-b",
                "port": free_port(),
                "workspace": root / "workspace-b",
                "token": "rust-node-b-token",
                "approval_secret": "b" * 40,
                "log": root / "node-b.log",
            },
        ]
        for node, fixture in zip(nodes, ("selected-node-only", "unselected-node-only")):
            Path(node["workspace"]).mkdir(parents=True)
            Path(node["workspace"], "marker.txt").write_text(fixture, encoding="utf-8")

        processes: list[subprocess.Popen[bytes]] = []
        old_get = httpx.AsyncClient.get
        old_post = httpx.Client.post
        try:
            for node in nodes:
                processes.append(
                    start_node(
                        str(node["node_id"]),
                        int(node["port"]),
                        Path(node["workspace"]),
                        str(node["token"]),
                        str(node["approval_secret"]),
                        Path(node["log"]),
                    )
                )

            os.environ["TRUSSIUM_HARNESS_DB"] = str(root / "harness.sqlite3")
            os.environ["TRUSSIUM_HARNESS_FLEET_FILE"] = str(root / "fleet.json")
            approval_seen = threading.Event()

            class DeterministicHarness:
                def __init__(self, config, prompt, on_event):
                    from trussium_agent_harness.loop import MCPSandboxClient

                    self.sandbox = MCPSandboxClient(
                        config.mcp_sandbox_url, config.mcp_sandbox_token
                    )
                    self.prompt = prompt
                    self.on_event = on_event

                def set_pause_hook(self, _hook):
                    pass

                def set_cancel_checker(self, _checker):
                    pass

                def set_subagent_cancel_checker(self, _checker):
                    pass

                def set_approval_header_provider(self, provider):
                    self.approval_header_provider = provider

                def set_approval_run_id_provider(self, provider):
                    self.approval_run_id_provider = provider

                def run(self, _goal, **_kwargs):
                    args = {"path": "approved-action.txt", "content": "created on selected node"}
                    if not self.prompt("write_file", args):
                        return SimpleNamespace(status="complete", steps=1, final_answer="denied")
                    result = self.sandbox.call_tool(
                        "write_file",
                        args,
                        approval_header=self.approval_header_provider("write_file", args),
                        run_id=self.approval_run_id_provider(),
                    )
                    self.on_event(
                        {
                            "type": "tool_executed",
                            "tool": "write_file",
                            "result": result.get("structuredContent"),
                        }
                    )
                    return SimpleNamespace(status="complete", steps=1, final_answer="written")

                def close(self):
                    self.sandbox.close()

            def harness_factory(config, prompt, on_event):
                def request_approval(tool, arguments):
                    approval_seen.set()
                    return prompt(tool, arguments)

                return DeterministicHarness(config, request_approval, on_event)

            app = create_app(harness_factory=harness_factory)
            with TestClient(app) as client:
                discovery = client.get("/api/nodes/discovered?timeout_seconds=2")
                hints = (
                    {item["node_id"]: item for item in discovery.json()["nodes"]}
                    if discovery.status_code == 200
                    else {}
                )
                live = {str(node["node_id"]) for node in nodes} <= set(hints)
                if strict and (discovery.status_code != 200 or not live):
                    raise AssertionError(
                        "TRUSSIUM_REQUIRE_LIVE_MDNS=1, but live Rust mDNS records were not observed "
                        f"(HTTP {discovery.status_code}: {discovery.text})"
                    )
                if not live:
                    # A real discovery attempt has already happened. Keep the
                    # subsequent integration useful on multicast-restricted CI,
                    # while reporting clearly that only the fixture path ran.
                    harness_server.discover_sandbox_nodes = lambda **_kwargs: fixture_records(nodes)
                    discovery = client.get("/api/nodes/discovered?timeout_seconds=2")
                    if discovery.status_code != 200:
                        raise RuntimeError(f"Harness fixture discovery failed: {discovery.text}")
                    hints = {item["node_id"]: item for item in discovery.json()["nodes"]}

                if live and strict:
                    mode = "live mDNS with native .local resolution"
                elif live:
                    mode = "live mDNS records with loopback endpoint shim"
                else:
                    mode = "service-record fixture (multicast unavailable)"
                print(f"Rust fleet discovery mode: {mode}")
                summary = os.environ.get("GITHUB_STEP_SUMMARY")
                if summary:
                    with Path(summary).open("a", encoding="utf-8") as stream:
                        stream.write(f"Rust two-node Harness smoke: **{mode}**.\n")

                assert {str(node["node_id"]) for node in nodes} <= set(hints)
                assert client.get("/api/nodes").json() == {"nodes": []}, (
                    "discovery must not auto-connect"
                )

                # Shared CI runners may receive actual mDNS records but lack an
                # OS .local resolver. Strict mode intentionally does not shim it.
                if not strict:
                    endpoint_hosts = {
                        str(hints[str(node["node_id"])]["endpoint_hostname"]): "127.0.0.1"
                        for node in nodes
                    }

                    async def loopback_resolved_get(
                        instance: httpx.AsyncClient, url: object, *args: object, **kwargs: object
                    ):
                        parsed = urlparse(str(url))
                        if parsed.hostname in endpoint_hosts and parsed.port is not None:
                            url = parsed._replace(netloc=f"127.0.0.1:{parsed.port}").geturl()
                        return await old_get(instance, url, *args, **kwargs)

                    def loopback_resolved_post(
                        instance: httpx.Client, url: object, *args: object, **kwargs: object
                    ):
                        parsed = urlparse(str(url))
                        if parsed.hostname in endpoint_hosts and parsed.port is not None:
                            url = parsed._replace(netloc=f"127.0.0.1:{parsed.port}").geturl()
                        return old_post(instance, url, *args, **kwargs)

                    httpx.AsyncClient.get = loopback_resolved_get  # type: ignore[method-assign]
                    httpx.Client.post = loopback_resolved_post  # type: ignore[method-assign]

                selected = nodes[0]
                hint = hints[str(selected["node_id"])]
                connected = client.post(
                    "/api/nodes/discovered/connect",
                    json={
                        "node_id": selected["node_id"],
                        "hostname": hint["hostname"],
                        "mcp_url": hint["endpoint"],
                        "mcp_token": selected["token"],
                        "approval_secret": selected["approval_secret"],
                        "allow_insecure_http": True,
                        "confirm_insecure_http": True,
                    },
                )
                assert connected.status_code == 200, connected.text
                assert connected.json()["node"]["online"] is True
                registered = client.get("/api/nodes").json()["nodes"]
                assert [node["node_id"] for node in registered] == [selected["node_id"]]
                assert registered[0]["connection_state"] == "connected"

                # Confirm authenticated reads are routed to the connected node.
                read = client.post(
                    "/api/files/read",
                    json={"node_id": selected["node_id"], "path": "marker.txt"},
                )
                assert read.status_code == 200, read.text
                assert read.json()["content"] == "selected-node-only"

                # Run a deterministic Harness action and explicitly approve it.
                # This exercises target selection, Harness-issued single-use
                # credentials, and the Rust node's approval verification.
                started = client.post(
                    "/api/runs",
                    json={
                        "goal": "Create the approved marker on the selected node",
                        "node_id": selected["node_id"],
                    },
                )
                assert started.status_code == 201, started.text
                run_id = started.json()["id"]
                assert started.json()["node_id"] == selected["node_id"]
                assert approval_seen.wait(timeout=10), "Harness did not request approval"
                approval = None
                deadline = time.monotonic() + 10
                while time.monotonic() < deadline:
                    approval = client.post(f"/api/runs/{run_id}/approve", json={"approved": True})
                    if approval.status_code == 200:
                        break
                    assert approval.status_code == 409, approval.text
                    time.sleep(0.05)
                assert approval is not None and approval.status_code == 200
                finished = wait_for_run(client, run_id)
                assert finished["status"] == "complete", finished
                events = run_events(client, run_id)
                approval_event = next(
                    event for event in events if event["type"] == "approval_required"
                )
                decision_event = next(
                    event for event in events if event["type"] == "approval_decision"
                )
                tool_event = next(event for event in events if event["type"] == "tool_executed")
                assert approval_event["node_id"] == selected["node_id"]
                assert decision_event["node_id"] == selected["node_id"]
                assert decision_event["approved"] is True
                assert tool_event["node_id"] == selected["node_id"]
                assert tool_event["tool"] == "write_file"
                selected_file = Path(selected["workspace"], "approved-action.txt")
                assert selected_file.read_text(encoding="utf-8") == "created on selected node"
                peer_marker = Path(nodes[1]["workspace"], "marker.txt").read_text(encoding="utf-8")
                assert peer_marker == "unselected-node-only"
                assert not Path(nodes[1]["workspace"], "approved-action.txt").exists()
                print(
                    "Two-node Rust Harness discovery/connect/approved selected-node "
                    "action smoke passed"
                )
                return 0
        finally:
            httpx.AsyncClient.get = old_get  # type: ignore[method-assign]
            httpx.Client.post = old_post  # type: ignore[method-assign]
            for process in reversed(processes):
                stop_node(process)


if __name__ == "__main__":
    raise SystemExit(main())

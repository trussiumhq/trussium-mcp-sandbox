from __future__ import annotations

import sys
from pathlib import Path
from types import SimpleNamespace
from typing import Any, Self

from fastapi.testclient import TestClient

from trussium_mcp_sandbox.app import create_app


def test_node_info_and_metrics(tmp_path: Path, monkeypatch: Any) -> None:
    monkeypatch.setenv("SANDBOX_NODE_ID", "gpu-workstation-1")
    monkeypatch.setenv("SANDBOX_NODE_TAGS", "gpu,linux")
    monkeypatch.setenv("SANDBOX_NODE_POLICY", "ask-first")
    monkeypatch.delenv("SANDBOX_NODE_TOKEN", raising=False)

    app = create_app(workspace_root=tmp_path, auth_token="")
    client = TestClient(app)

    info_res = client.get("/node/info")
    assert info_res.status_code == 503
    assert "authentication is not configured" in info_res.json()["detail"]

    metrics_res = client.get("/metrics")
    assert metrics_res.status_code == 200
    assert 'trussium_sandbox_up{node_id="gpu-workstation-1"} 1' in metrics_res.text


def test_node_info_requires_token_when_configured(tmp_path: Path, monkeypatch: Any) -> None:
    monkeypatch.setenv("SANDBOX_NODE_TOKEN", "secret-node-token")
    app = create_app(workspace_root=tmp_path)
    client = TestClient(app)

    assert client.get("/node/info").status_code == 401
    assert client.get("/node/info", headers={"Authorization": "Bearer wrong"}).status_code == 401
    assert (
        client.get("/node/info", headers={"Authorization": "Bearer secret-node-token"}).status_code
        == 200
    )


def test_node_info_exposes_capabilities_without_workspace_path(
    tmp_path: Path, monkeypatch: Any
) -> None:
    monkeypatch.setattr("trussium_mcp_sandbox.app._browser_runtime_available", lambda: True)
    monkeypatch.setenv("SANDBOX_NODE_TOKEN", "secret-node-token")
    monkeypatch.setenv("SANDBOX_DESKTOP_ENABLED", "true")
    app = create_app(workspace_root=tmp_path)
    client = TestClient(app)

    response = client.get("/node/info", headers={"Authorization": "Bearer secret-node-token"})
    assert response.status_code == 200
    data = response.json()
    assert data["capabilities"] == ["files", "browser", "desktop"]
    assert data["hostname"]
    assert "workspace_root" not in data


def test_node_info_uses_discovery_hostname_when_configured(
    tmp_path: Path, monkeypatch: Any
) -> None:
    monkeypatch.setenv("SANDBOX_NODE_TOKEN", "secret-node-token")
    monkeypatch.setenv("SANDBOX_MDNS_HOSTNAME", "sandbox-host.local")
    monkeypatch.setenv("SANDBOX_DISCOVERY_HOSTNAME", "legacy-name.local")
    client = TestClient(create_app(workspace_root=tmp_path))
    response = client.get("/node/info", headers={"Authorization": "Bearer secret-node-token"})
    assert response.status_code == 200
    assert response.json()["hostname"] == "sandbox-host.local"


def test_node_info_uses_legacy_discovery_hostname_as_fallback(
    tmp_path: Path, monkeypatch: Any
) -> None:
    monkeypatch.setenv("SANDBOX_NODE_TOKEN", "secret-node-token")
    monkeypatch.delenv("SANDBOX_MDNS_HOSTNAME", raising=False)
    monkeypatch.setenv("SANDBOX_DISCOVERY_HOSTNAME", "legacy-name")
    client = TestClient(create_app(workspace_root=tmp_path))
    response = client.get("/node/info", headers={"Authorization": "Bearer secret-node-token"})
    assert response.status_code == 200
    assert response.json()["hostname"] == "legacy-name.local"


def test_node_tool_allowlist_is_enforced_and_reported(tmp_path: Path, monkeypatch: Any) -> None:
    monkeypatch.setattr("trussium_mcp_sandbox.app._browser_runtime_available", lambda: True)
    monkeypatch.setenv("MCP_SANDBOX_TOKEN", "secret-node-token")
    monkeypatch.setenv("SANDBOX_ALLOWED_TOOLS", "read_file,browser_screenshot")
    app = create_app(workspace_root=tmp_path)
    client = TestClient(app)
    headers = {"Authorization": "Bearer secret-node-token"}

    listed = client.post(
        "/v1/mcp",
        headers=headers,
        json={
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/list",
            "params": {},
        },
    )
    assert {tool["name"] for tool in listed.json()["result"]["tools"]} == {
        "read_file",
        "browser_screenshot",
    }

    denied = client.post(
        "/v1/mcp",
        headers=headers,
        json={
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": "run_command", "arguments": {"command": "echo unsafe"}},
        },
    )
    assert denied.json()["error"]["code"] == -32003


def test_named_fleet_node_starts_with_restricted_tool_set(tmp_path: Path, monkeypatch: Any) -> None:
    monkeypatch.setenv("SANDBOX_NODE_ID", "remote-workstation")
    monkeypatch.setenv("MCP_SANDBOX_TOKEN", "node-secret")
    monkeypatch.delenv("SANDBOX_ALLOWED_TOOLS", raising=False)
    app = create_app(workspace_root=tmp_path)
    client = TestClient(app)
    headers = {"Authorization": "Bearer node-secret"}

    info = client.get("/node/info", headers=headers).json()
    assert "read_file" in info["allowed_tools"]
    assert "get_workspace_info" in info["allowed_tools"]
    assert "run_command" not in info["allowed_tools"]
    denied = client.post(
        "/v1/mcp",
        headers=headers,
        json={
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {"name": "run_command", "arguments": {"command": "echo no"}},
        },
    )
    assert denied.json()["error"]["code"] == -32003


def test_browser_tools_are_not_advertised_without_playwright(
    tmp_path: Path, monkeypatch: Any
) -> None:
    monkeypatch.setenv("SANDBOX_NODE_ID", "worker-without-browser")
    monkeypatch.setenv("MCP_SANDBOX_TOKEN", "node-secret")
    monkeypatch.delenv("SANDBOX_ALLOWED_TOOLS", raising=False)
    monkeypatch.setattr("trussium_mcp_sandbox.app._browser_runtime_available", lambda: False)
    client = TestClient(create_app(workspace_root=tmp_path))
    headers = {"Authorization": "Bearer node-secret"}

    info = client.get("/node/info", headers=headers).json()
    assert "browser" not in info["capabilities"]
    assert not any(name.startswith("browser_") for name in info["allowed_tools"])

    listed = client.post(
        "/v1/mcp",
        headers=headers,
        json={"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}},
    )
    assert not any(tool["name"].startswith("browser_") for tool in listed.json()["result"]["tools"])


def test_explicit_browser_allowlist_does_not_expand_when_dependency_missing(
    tmp_path: Path, monkeypatch: Any
) -> None:
    monkeypatch.setenv("SANDBOX_NODE_ID", "worker-without-browser")
    monkeypatch.setenv("MCP_SANDBOX_TOKEN", "node-secret")
    monkeypatch.setenv("SANDBOX_ALLOWED_TOOLS", "browser_screenshot")
    monkeypatch.setattr("trussium_mcp_sandbox.app._browser_runtime_available", lambda: False)
    client = TestClient(create_app(workspace_root=tmp_path))

    info = client.get("/node/info", headers={"Authorization": "Bearer node-secret"}).json()
    assert info["allowed_tools"] == []


def test_browser_capability_probe_rejects_unlaunchable_chromium(
    monkeypatch: Any,
) -> None:
    import trussium_mcp_sandbox.app as app_module

    class Chromium:
        def launch(self, **_kwargs: object) -> None:
            raise RuntimeError("browser executable is unavailable")

    class PlaywrightContext:
        chromium = Chromium()

        def __enter__(self) -> Self:
            return self

        def __exit__(self, *_args: object) -> None:
            return None

    fake_module = SimpleNamespace(
        Error=RuntimeError,
        sync_playwright=lambda: PlaywrightContext(),
    )
    monkeypatch.setattr(app_module.importlib.util, "find_spec", lambda _name: object())
    monkeypatch.setitem(sys.modules, "playwright.sync_api", fake_module)
    app_module._browser_runtime_available.cache_clear()
    try:
        assert not app_module._browser_runtime_available()
    finally:
        app_module._browser_runtime_available.cache_clear()


def test_browser_capability_probe_does_not_block_on_driver_startup_failure(
    monkeypatch: Any,
) -> None:
    import trussium_mcp_sandbox.app as app_module

    class BrokenPlaywrightContext:
        def __enter__(self) -> Self:
            raise OSError("Playwright driver cannot start on this operating system")

        def __exit__(self, *_args: object) -> None:
            return None

    fake_module = SimpleNamespace(
        sync_playwright=lambda: BrokenPlaywrightContext(),
    )
    monkeypatch.setattr(app_module.importlib.util, "find_spec", lambda _name: object())
    monkeypatch.setitem(sys.modules, "playwright.sync_api", fake_module)
    app_module._browser_runtime_available.cache_clear()
    try:
        assert not app_module._browser_runtime_available()
    finally:
        app_module._browser_runtime_available.cache_clear()


def test_desktop_tools_require_explicit_desktop_enablement(
    tmp_path: Path, monkeypatch: Any
) -> None:
    monkeypatch.setenv("SANDBOX_NODE_ID", "remote-workstation")
    monkeypatch.setenv("MCP_SANDBOX_TOKEN", "node-secret")
    monkeypatch.setenv("SANDBOX_DESKTOP_ENABLED", "true")
    monkeypatch.delenv("SANDBOX_ALLOWED_TOOLS", raising=False)
    client = TestClient(create_app(workspace_root=tmp_path))
    response = client.get("/node/info", headers={"Authorization": "Bearer node-secret"})
    assert "desktop" in response.json()["capabilities"]
    assert "desktop_click" in response.json()["allowed_tools"]


def test_metrics_escapes_node_id_label(tmp_path: Path, monkeypatch: Any) -> None:
    monkeypatch.setenv("SANDBOX_NODE_ID", 'worker"\\one\nnext')
    client = TestClient(create_app(workspace_root=tmp_path))

    response = client.get("/metrics")

    assert response.status_code == 200
    assert 'node_id="worker\\"\\\\one\\nnext"' in response.text

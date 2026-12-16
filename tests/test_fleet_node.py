from __future__ import annotations

from pathlib import Path

from fastapi.testclient import TestClient

from trussium_mcp_sandbox.app import create_app


def test_node_info_and_metrics(tmp_path: Path, monkeypatch) -> None:
    monkeypatch.setenv("SANDBOX_NODE_ID", "gpu-workstation-1")
    monkeypatch.setenv("SANDBOX_NODE_TAGS", "gpu,linux")
    monkeypatch.setenv("SANDBOX_NODE_POLICY", "ask-first")
    monkeypatch.delenv("SANDBOX_NODE_TOKEN", raising=False)

    app = create_app(workspace_root=tmp_path, auth_token="")
    client = TestClient(app)

    info_res = client.get("/node/info")
    assert info_res.status_code == 200
    data = info_res.json()
    assert data["node_id"] == "gpu-workstation-1"
    assert data["tags"] == ["gpu", "linux"]
    assert data["policy"] == "ask-first"
    assert data["cpu_count"] >= 1

    metrics_res = client.get("/metrics")
    assert metrics_res.status_code == 200
    assert 'trussium_sandbox_up{node_id="gpu-workstation-1"} 1' in metrics_res.text


def test_node_info_requires_token_when_configured(tmp_path: Path, monkeypatch) -> None:
    monkeypatch.setenv("SANDBOX_NODE_TOKEN", "secret-node-token")
    app = create_app(workspace_root=tmp_path)
    client = TestClient(app)

    assert client.get("/node/info").status_code == 401
    assert client.get("/node/info", headers={"Authorization": "Bearer wrong"}).status_code == 401
    assert client.get("/node/info", headers={"Authorization": "Bearer secret-node-token"}).status_code == 200

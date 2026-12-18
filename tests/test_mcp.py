"""Tests for the authenticated /v1/mcp JSON-RPC endpoint."""

from __future__ import annotations

from pathlib import Path
from typing import Any, Literal

import pytest
from fastapi.testclient import TestClient
from starlette.websockets import WebSocketDisconnect

from trussium_mcp_sandbox.app import create_app


class FakeDesktopSession:
    """Offline fake desktop session for MCP contract tests."""

    def __init__(self) -> None:
        self.last_max_dim: int | None = None

    async def screenshot(self, *, max_dim: int | None = None) -> dict[str, object]:
        self.last_max_dim = max_dim
        return {"media_type": "image/png", "data": "ZGVza3RvcA==", "os": "macos"}

    async def click(
        self,
        x: int,
        y: int,
        *,
        button: Literal["left", "right", "middle"] = "left",
        clicks: int = 1,
    ) -> dict[str, object]:
        return {"x": x, "y": y, "button": button, "clicks": clicks}

    async def type_text(self, text: str) -> dict[str, object]:
        return {"typed_length": len(text)}

    async def hotkey(self, keys: list[str]) -> dict[str, object]:
        return {"keys": keys}

    async def scroll(self, delta_x: int, delta_y: int) -> dict[str, object]:
        return {"delta_x": delta_x, "delta_y": delta_y}

    async def list_windows(self) -> dict[str, object]:
        return {"windows": ["Finder", "Notes"], "os": "macos"}

    async def focus_app(self, app_name: str) -> dict[str, object]:
        return {"focused": app_name, "os": "macos"}


class FakeBrowserSession:
    """Offline fake browser session for MCP contract tests."""

    async def navigate(self, url: str) -> dict[str, object]:
        return {"url": url, "title": "Example"}

    async def click(self, selector: str) -> dict[str, object]:
        return {"clicked": selector, "url": "https://example.com"}

    async def click_at(self, x: int, y: int) -> dict[str, object]:
        return {"x": x, "y": y, "url": "https://example.com"}

    async def type_text(self, selector: str, text: str) -> dict[str, object]:
        return {"typed": selector, "length": len(text)}

    async def type_active(self, text: str, *, submit: bool = False) -> dict[str, object]:
        return {"length": len(text), "submitted": submit, "url": "https://example.com"}

    async def press_key(self, key: str) -> dict[str, object]:
        return {"key": key, "url": "https://example.com"}

    async def scroll(self, delta_x: int, delta_y: int) -> dict[str, object]:
        return {"delta_x": delta_x, "delta_y": delta_y}

    async def go_back(self) -> dict[str, object]:
        return {"url": "https://example.com/prev"}

    async def go_forward(self) -> dict[str, object]:
        return {"url": "https://example.com/next"}

    async def screenshot(
        self, *, full_page: bool = False, max_dim: int | None = None
    ) -> dict[str, object]:
        return {
            "media_type": "image/png",
            "data": "aGVsbG8=",
            "full_page": full_page,
            "max_dim": max_dim,
        }

    async def aclose(self) -> None:
        return None


def test_mcp_requires_bearer_auth(tmp_path: Path) -> None:
    app = create_app(
        workspace_root=tmp_path,
        browser=FakeBrowserSession(),
        desktop=FakeDesktopSession(),
        auth_token="secret-token",
    )
    client = TestClient(app)

    unauth = client.post("/v1/mcp", json={"jsonrpc": "2.0", "id": 1, "method": "tools/list"})
    assert unauth.status_code == 401


def test_mcp_allows_cloud_run_iam_mode(tmp_path: Path, monkeypatch: Any) -> None:
    monkeypatch.setenv("CLOUD_RUN_IAM_AUTH", "true")
    app = create_app(
        workspace_root=tmp_path,
        browser=FakeBrowserSession(),
        desktop=FakeDesktopSession(),
        auth_token=None,
    )
    # Cloud Run IAM has already authenticated the request before the container.
    response = TestClient(app).post(
        "/v1/mcp", json={"jsonrpc": "2.0", "id": 1, "method": "tools/list"}
    )
    assert response.status_code == 200


def test_mcp_lists_and_executes_coding_and_browser_tools(tmp_path: Path) -> None:
    app = create_app(
        workspace_root=tmp_path,
        browser=FakeBrowserSession(),
        desktop=FakeDesktopSession(),
        auth_token="secret-token",
    )
    client = TestClient(app)
    headers = {"Authorization": "Bearer secret-token"}

    listed = client.post(
        "/v1/mcp",
        headers=headers,
        json={"jsonrpc": "2.0", "id": 1, "method": "tools/list"},
    )
    assert listed.status_code == 200
    names = {t["name"] for t in listed.json()["result"]["tools"]}
    assert {
        "get_workspace_info",
        "read_file",
        "write_file",
        "edit_file",
        "search_files",
        "run_command",
    }.issubset(names)
    assert {
        "browser_navigate",
        "browser_click",
        "browser_type",
        "browser_scroll",
        "browser_screenshot",
    }.issubset(names)
    assert {
        "desktop_screenshot",
        "desktop_click",
        "desktop_type",
        "desktop_hotkey",
        "desktop_scroll",
        "app_list_windows",
        "app_focus",
    }.issubset(names)

    desktop_res = client.post(
        "/v1/mcp",
        headers=headers,
        json={
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {"name": "desktop_screenshot", "arguments": {}},
        },
    )
    assert desktop_res.json()["result"]["structuredContent"] == {
        "media_type": "image/png",
        "data": "ZGVza3RvcA==",
        "os": "macos",
    }

    write_res = client.post(
        "/v1/mcp",
        headers=headers,
        json={
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": "write_file", "arguments": {"path": "a.txt", "content": "hi"}},
        },
    )
    assert write_res.json()["result"]["isError"] is False

    shot_res = client.post(
        "/v1/mcp",
        headers=headers,
        json={
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "browser_screenshot",
                "arguments": {"full_page": True, "max_dim": 512},
            },
        },
    )
    assert shot_res.json()["result"]["structuredContent"] == {
        "media_type": "image/png",
        "data": "aGVsbG8=",
        "full_page": True,
        "max_dim": 512,
    }

    for call_id, name, args, expected in [
        (
            5,
            "browser_click_at",
            {"x": 120, "y": 240},
            {"x": 120, "y": 240, "url": "https://example.com"},
        ),
        (
            6,
            "browser_type_text",
            {"text": "hello", "submit": True},
            {"length": 5, "submitted": True, "url": "https://example.com"},
        ),
        (7, "browser_press_key", {"key": "Enter"}, {"key": "Enter", "url": "https://example.com"}),
        (8, "browser_back", {}, {"url": "https://example.com/prev"}),
        (9, "browser_forward", {}, {"url": "https://example.com/next"}),
    ]:
        res = client.post(
            "/v1/mcp",
            headers=headers,
            json={
                "jsonrpc": "2.0",
                "id": call_id,
                "method": "tools/call",
                "params": {"name": name, "arguments": args},
            },
        )
        assert res.json()["result"]["structuredContent"] == expected


def test_browser_stream_websocket_auth_and_frame(tmp_path: Path) -> None:
    app = create_app(
        workspace_root=tmp_path,
        browser=FakeBrowserSession(),
        desktop=FakeDesktopSession(),
        auth_token="secret-token",
    )
    client = TestClient(app)

    with client.websocket_connect(
        "/v1/browser/stream", headers={"Authorization": "Bearer secret-token"}
    ) as ws:
        frame = ws.receive_json()
        assert frame["media_type"] == "image/png"
        assert frame["data"] == "aGVsbG8="

    with (
        pytest.raises(WebSocketDisconnect),
        client.websocket_connect("/v1/browser/stream?token=secret-token"),
    ):
        pass

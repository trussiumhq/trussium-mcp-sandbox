"""Tests for the authenticated /v1/mcp JSON-RPC endpoint."""

from __future__ import annotations

from pathlib import Path

from fastapi.testclient import TestClient

from trussium_mcp_sandbox.app import create_app


class FakeBrowserSession:
    """Offline fake browser session for MCP contract tests."""

    async def navigate(self, url: str) -> dict[str, object]:
        return {"url": url, "title": "Example"}

    async def click(self, selector: str) -> dict[str, object]:
        return {"clicked": selector, "url": "https://example.com"}

    async def type_text(self, selector: str, text: str) -> dict[str, object]:
        return {"typed": selector, "length": len(text)}

    async def scroll(self, delta_x: int, delta_y: int) -> dict[str, object]:
        return {"delta_x": delta_x, "delta_y": delta_y}

    async def screenshot(self, *, full_page: bool = False) -> dict[str, object]:
        return {"media_type": "image/png", "data": "aGVsbG8=", "full_page": full_page}

    async def aclose(self) -> None:
        return None


def test_mcp_requires_bearer_auth(tmp_path: Path) -> None:
    app = create_app(
        workspace_root=tmp_path,
        browser=FakeBrowserSession(),
        auth_token="secret-token",
    )
    client = TestClient(app)

    unauth = client.post("/v1/mcp", json={"jsonrpc": "2.0", "id": 1, "method": "tools/list"})
    assert unauth.status_code == 401


def test_mcp_lists_and_executes_coding_and_browser_tools(tmp_path: Path) -> None:
    app = create_app(
        workspace_root=tmp_path,
        browser=FakeBrowserSession(),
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
    assert {"read_file", "write_file", "edit_file", "search_files", "run_command"}.issubset(names)
    assert {
        "browser_navigate",
        "browser_click",
        "browser_type",
        "browser_scroll",
        "browser_screenshot",
    }.issubset(names)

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
            "params": {"name": "browser_screenshot", "arguments": {"full_page": True}},
        },
    )
    assert shot_res.json()["result"]["structuredContent"] == {
        "media_type": "image/png",
        "data": "aGVsbG8=",
        "full_page": True,
    }

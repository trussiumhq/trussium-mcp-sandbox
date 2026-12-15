"""FastAPI entrypoint for the Trussium MCP Sandbox server."""

from __future__ import annotations

import hmac
import os
from collections.abc import AsyncIterator
from contextlib import asynccontextmanager
from pathlib import Path

import uvicorn
from fastapi import FastAPI, WebSocket, WebSocketDisconnect

from trussium_mcp_sandbox.browser import BrowserSession, PlaywrightBrowserSession
from trussium_mcp_sandbox.desktop import DesktopSession, create_desktop_session
from trussium_mcp_sandbox.mcp import create_mcp_router
from trussium_mcp_sandbox.workspace import WorkspaceToolbox


def create_app(
    *,
    workspace_root: Path | None = None,
    browser: BrowserSession | None = None,
    desktop: DesktopSession | None = None,
    auth_token: str | None = None,
) -> FastAPI:
    default_root = Path("/workspace") if Path("/workspace").exists() else Path.cwd()
    root = workspace_root or Path(os.environ.get("WORKSPACE_ROOT", str(default_root)))
    token = auth_token if auth_token is not None else os.environ.get("MCP_SANDBOX_TOKEN")
    platform_auth = os.environ.get("CLOUD_RUN_IAM_AUTH", "false").lower() == "true"
    toolbox = WorkspaceToolbox(root)
    browser_session = browser or PlaywrightBrowserSession()
    desktop_session = desktop or create_desktop_session()

    @asynccontextmanager
    async def lifespan(_app: FastAPI) -> AsyncIterator[None]:
        try:
            yield
        finally:
            await browser_session.aclose()

    app = FastAPI(title="Trussium MCP Sandbox", version="0.1.0", lifespan=lifespan)

    @app.get("/health/live")
    async def health_live() -> dict[str, str]:
        return {"status": "ok"}

    @app.websocket("/v1/browser/stream")
    async def browser_stream(websocket: WebSocket) -> None:
        if token:
            header = websocket.headers.get("authorization", "")
            bearer = header.removeprefix("Bearer ").strip() if header.startswith("Bearer ") else ""
            query_token = websocket.query_params.get("token", "")
            candidate = bearer or query_token
            if not candidate or not hmac.compare_digest(candidate, token):
                await websocket.close(code=1008)
                return
        elif not platform_auth:
            await websocket.close(code=1008)
            return
        await websocket.accept()
        try:
            stream_fn = getattr(browser_session, "stream_frames", None)
            if callable(stream_fn):
                async for frame in stream_fn():
                    await websocket.send_json(frame)
            else:
                await websocket.send_json(await browser_session.screenshot())
        except WebSocketDisconnect:
            return

    app.include_router(
        create_mcp_router(
            workspace=toolbox,
            browser=browser_session,
            desktop=desktop_session,
            auth_token=token,
            platform_auth=platform_auth,
        )
    )
    return app


def main() -> None:
    host = os.environ.get("HOST", "0.0.0.0")
    port = int(os.environ.get("PORT", "8080"))
    uvicorn.run(create_app(), host=host, port=port)

"""FastAPI entrypoint for the Trussium MCP Sandbox server."""

from __future__ import annotations

import os
from collections.abc import AsyncIterator
from contextlib import asynccontextmanager
from pathlib import Path

import uvicorn
from fastapi import FastAPI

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
    root = workspace_root or Path(os.environ.get("WORKSPACE_ROOT", "/workspace"))
    token = auth_token if auth_token is not None else os.environ.get("MCP_SANDBOX_TOKEN")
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

    app.include_router(
        create_mcp_router(
            workspace=toolbox,
            browser=browser_session,
            desktop=desktop_session,
            auth_token=token,
        )
    )
    return app


def main() -> None:
    host = os.environ.get("HOST", "0.0.0.0")
    port = int(os.environ.get("PORT", "8080"))
    uvicorn.run(create_app(), host=host, port=port)

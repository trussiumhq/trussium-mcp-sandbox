"""FastAPI entrypoint for the Trussium MCP Sandbox server."""

from __future__ import annotations

import asyncio
import hmac
import importlib.util
import logging
import os
import platform
import shutil
import socket
import subprocess
from collections.abc import AsyncIterator
from contextlib import asynccontextmanager
from functools import lru_cache
from pathlib import Path

import uvicorn
from fastapi import FastAPI, Header, HTTPException, Response, WebSocket, WebSocketDisconnect
from zeroconf import Error as ZeroconfError

from trussium_mcp_sandbox.approval import ApprovalVerifier
from trussium_mcp_sandbox.browser import BrowserSession, PlaywrightBrowserSession
from trussium_mcp_sandbox.desktop import DesktopSession, create_desktop_session
from trussium_mcp_sandbox.discovery import (
    configured_advertiser,
    configured_discovery_hostname,
)
from trussium_mcp_sandbox.mcp import BROWSER_TOOL_NAMES, create_mcp_router
from trussium_mcp_sandbox.workspace import WorkspaceToolbox

logger = logging.getLogger(__name__)
_DISCOVERY_REFRESH_INTERVAL_SECONDS = 30


@lru_cache(maxsize=1)
def _browser_runtime_available() -> bool:
    """Return whether Playwright and Chromium can actually start.

    Browser support is a runtime capability, so merely finding the Python
    package is insufficient. Cache the probe for the process lifetime; an
    install or OS change requires a Sandbox restart anyway.
    """
    try:
        if importlib.util.find_spec("playwright") is None:
            return False
        sync_playwright = importlib.import_module("playwright.sync_api").sync_playwright

        with sync_playwright() as playwright:
            browser = playwright.chromium.launch(headless=True, timeout=10_000)
            browser.close()
        return True
    except Exception as exc:  # noqa: BLE001 - optional capability probes must not block the daemon
        logger.warning(
            "Browser capability disabled: Playwright Chromium startup check failed (%s)",
            type(exc).__name__,
        )
        return False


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
    browser_available = browser is not None or _browser_runtime_available()
    desktop_session = desktop or create_desktop_session()

    @asynccontextmanager
    async def lifespan(_app: FastAPI) -> AsyncIterator[None]:
        advertiser = None
        discovery_enabled = os.environ.get(
            "SANDBOX_MDNS_ENABLED",
            os.environ.get("SANDBOX_DISCOVERY_ENABLED", "false"),
        ).strip().lower() in {"1", "true", "yes", "on"}
        advertiser_started = False
        if discovery_enabled:
            try:
                desktop_enabled = (
                    os.environ.get("SANDBOX_DESKTOP_ENABLED", "false").lower() == "true"
                )
                capabilities = ["mcp", "files"]
                if browser_available:
                    capabilities.append("browser")
                if desktop_enabled:
                    capabilities.append("desktop")
                advertiser = configured_advertiser(
                    port=int(os.environ.get("PORT", "8080")), capabilities=capabilities
                )
                if advertiser is not None:
                    # Zeroconf's synchronous API blocks while setting up its
                    # multicast sockets and rejects calls made on a running
                    # asyncio loop (EventLoopBlocked). Keep it off FastAPI's
                    # lifecycle/event-loop thread.
                    await asyncio.to_thread(advertiser.start)
                    advertiser_started = True
            except (ImportError, OSError, RuntimeError, ValueError, ZeroconfError) as exc:
                # Discovery is optional: blocked multicast or a bad discovery
                # configuration must not disable a usable local Sandbox.
                logger.warning("LAN discovery is unavailable (%s)", type(exc).__name__)
                if advertiser is not None:
                    try:
                        await asyncio.to_thread(advertiser.close)
                    except Exception:
                        logger.debug("Unable to clean up failed LAN advertiser", exc_info=True)
                advertiser = None

        refresh_stop = asyncio.Event()

        async def refresh_advertisement() -> None:
            while not refresh_stop.is_set():
                try:
                    await asyncio.wait_for(
                        refresh_stop.wait(), timeout=_DISCOVERY_REFRESH_INTERVAL_SECONDS
                    )
                except TimeoutError:
                    pass
                if refresh_stop.is_set():
                    return
                if advertiser is not None and advertiser_started:
                    try:
                        await asyncio.to_thread(advertiser.refresh)
                    except (OSError, RuntimeError, ValueError, ZeroconfError) as exc:
                        logger.warning("LAN discovery refresh failed (%s)", type(exc).__name__)

        refresh_task = asyncio.create_task(refresh_advertisement()) if advertiser_started else None
        try:
            yield
        finally:
            if refresh_task is not None:
                # Let any synchronous refresh already running in a worker
                # finish before unregistering and closing the Zeroconf client.
                refresh_stop.set()
                try:
                    await refresh_task
                except asyncio.CancelledError:
                    pass
            if advertiser is not None:
                try:
                    await asyncio.to_thread(advertiser.close)
                except Exception:
                    logger.debug("Unable to close LAN discovery advertiser", exc_info=True)
            await browser_session.aclose()

    app = FastAPI(title="Trussium MCP Sandbox", version="0.1.0", lifespan=lifespan)

    @app.get("/health/live")
    async def health_live() -> dict[str, str]:
        return {"status": "ok"}

    node_token = os.environ.get("SANDBOX_NODE_TOKEN") or token
    # The same per-node credential protects both discovery/health and MCP
    # operations, avoiding a green health check with unusable tool auth.
    token = node_token
    # If configured, this is an explicit node-side capability boundary. An
    # unset value keeps the historical local sandbox tool set unchanged.
    configured_tools_raw = os.environ.get("SANDBOX_ALLOWED_TOOLS", "")
    has_configured_tools = bool(configured_tools_raw.strip())
    configured_tools = {name.strip() for name in configured_tools_raw.split(",") if name.strip()}
    if not browser_available:
        configured_tools.difference_update(BROWSER_TOOL_NAMES)
    if has_configured_tools:
        allowed_tools: set[str] | None = configured_tools
    elif os.environ.get("SANDBOX_NODE_ID"):
        # Fleet nodes begin in a constrained mode. File writes, shell access,
        # and desktop control require an explicit operator allowlist.
        allowed_tools = {
            "get_workspace_info",
            "read_file",
            "search_files",
        }
        if browser_available:
            allowed_tools.update(BROWSER_TOOL_NAMES)
        if os.environ.get("SANDBOX_DESKTOP_ENABLED", "false").lower() == "true":
            allowed_tools.update(
                {
                    "desktop_screenshot",
                    "desktop_click",
                    "desktop_type",
                    "desktop_hotkey",
                    "desktop_scroll",
                }
            )
    else:
        allowed_tools = None
    fleet_mode = bool(os.environ.get("SANDBOX_NODE_ID"))
    if (
        fleet_mode
        and allowed_tools is not None
        and os.environ.get("SANDBOX_UNSAFE_HOST_SHELL", "false").lower() != "true"
    ):
        allowed_tools.discard("run_command")
    approval_secret = os.environ.get("SANDBOX_FLEET_APPROVAL_SECRET")
    approval_verifier = (
        ApprovalVerifier(
            approval_secret,
            os.environ.get("SANDBOX_NODE_ID", socket.gethostname()),
            state_path=os.environ.get("SANDBOX_APPROVAL_STATE_PATH"),
        )
        if fleet_mode and approval_secret
        else None
    )
    request_counter = {"node_info": 0}

    def _detect_gpu() -> str | None:
        if not shutil.which("nvidia-smi"):
            return None
        try:
            out = subprocess.check_output(
                ["nvidia-smi", "--query-gpu=name", "--format=csv,noheader"],
                text=True,
                timeout=2,
            ).strip()
            return out.splitlines()[0] if out else None
        except (OSError, subprocess.SubprocessError):
            return None

    @app.get("/node/info")
    async def node_info(authorization: str | None = Header(default=None)) -> dict[str, object]:
        if os.environ.get("SANDBOX_NODE_ID") and not node_token:
            raise HTTPException(
                status_code=503, detail="Fleet node authentication is not configured"
            )
        if node_token:
            bearer = (
                authorization.removeprefix("Bearer ").strip()
                if authorization and authorization.startswith("Bearer ")
                else ""
            )
            if not bearer or not hmac.compare_digest(bearer, node_token):
                raise HTTPException(status_code=401, detail="Unauthorized node token")
        request_counter["node_info"] += 1
        load_1m = os.getloadavg()[0] if hasattr(os, "getloadavg") else 0.0
        disk = shutil.disk_usage(root)
        raw_tags = os.environ.get("SANDBOX_NODE_TAGS", "")
        tags = [t.strip() for t in raw_tags.split(",") if t.strip()]
        return {
            "node_id": os.environ.get("SANDBOX_NODE_ID") or socket.gethostname(),
            "hostname": configured_discovery_hostname(),
            "os": platform.system().lower(),
            "arch": platform.machine(),
            "cpu_count": os.cpu_count() or 1,
            "load_1m": round(load_1m, 3),
            "disk_free_bytes": disk.free,
            "gpu_name": _detect_gpu(),
            "tags": tags,
            "policy": os.environ.get("SANDBOX_NODE_POLICY", "ask-first"),
            "capabilities": [
                "files",
                *(["browser"] if browser_available else []),
                *(
                    ["desktop"]
                    if os.environ.get("SANDBOX_DESKTOP_ENABLED", "false").lower() == "true"
                    else []
                ),
            ],
            "allowed_tools": sorted(allowed_tools) if allowed_tools is not None else ["all"],
        }

    @app.get("/metrics")
    async def metrics() -> Response:
        load_1m = os.getloadavg()[0] if hasattr(os, "getloadavg") else 0.0
        disk = shutil.disk_usage(root)
        node_id = os.environ.get("SANDBOX_NODE_ID") or socket.gethostname()
        # Prometheus text labels must escape backslashes, quotes, and newlines;
        # the node id is deployment configuration and can still contain them.
        node_label = node_id.replace("\\", "\\\\").replace("\n", "\\n").replace('"', '\\"')
        lines = [
            "# HELP trussium_sandbox_up Sandbox node availability (1 = up).",
            "# TYPE trussium_sandbox_up gauge",
            f'trussium_sandbox_up{{node_id="{node_label}"}} 1',
            "# HELP trussium_sandbox_cpu_count Logical CPU count.",
            "# TYPE trussium_sandbox_cpu_count gauge",
            f'trussium_sandbox_cpu_count{{node_id="{node_label}"}} {os.cpu_count() or 1}',
            "# HELP trussium_sandbox_load_1m 1-minute system load average.",
            "# TYPE trussium_sandbox_load_1m gauge",
            f'trussium_sandbox_load_1m{{node_id="{node_label}"}} {load_1m:.4f}',
            "# HELP trussium_sandbox_disk_free_bytes Free disk bytes in workspace root.",
            "# TYPE trussium_sandbox_disk_free_bytes gauge",
            f'trussium_sandbox_disk_free_bytes{{node_id="{node_label}"}} {disk.free}',
            "# HELP trussium_sandbox_node_info_requests_total Total /node/info requests.",
            "# TYPE trussium_sandbox_node_info_requests_total counter",
            f'trussium_sandbox_node_info_requests_total{{node_id="{node_label}"}} {request_counter["node_info"]}',
        ]
        return Response(content="\n".join(lines) + "\n", media_type="text/plain; version=0.0.4")

    @app.websocket("/v1/browser/stream")
    async def browser_stream(websocket: WebSocket) -> None:
        if token:
            header = websocket.headers.get("authorization", "")
            bearer = header.removeprefix("Bearer ").strip() if header.startswith("Bearer ") else ""
            if not bearer or not hmac.compare_digest(bearer, token):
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
            allowed_tools=allowed_tools,
            approval_verifier=approval_verifier,
            fleet_mode=fleet_mode,
            browser_available=browser_available,
        )
    )
    return app


def main() -> None:
    host = os.environ.get("HOST", "0.0.0.0")
    port = int(os.environ.get("PORT", "8080"))
    tls_cert = os.environ.get("SANDBOX_TLS_CERTFILE")
    tls_key = os.environ.get("SANDBOX_TLS_KEYFILE")
    if bool(tls_cert) != bool(tls_key):
        raise ValueError("Set both SANDBOX_TLS_CERTFILE and SANDBOX_TLS_KEYFILE for HTTPS")
    uvicorn.run(
        create_app(),
        host=host,
        port=port,
        ssl_certfile=tls_cert,
        ssl_keyfile=tls_key,
    )

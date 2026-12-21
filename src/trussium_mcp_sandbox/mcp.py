"""Authenticated JSON-RPC 2.0 MCP router (/v1/mcp) for coding and browser tools."""

from __future__ import annotations

import hmac
from collections.abc import Awaitable, Callable
from typing import Any, Literal

from fastapi import APIRouter, Request
from fastapi.responses import JSONResponse
from pydantic import BaseModel, ConfigDict, Field, ValidationError

from trussium_mcp_sandbox.approval import ApprovalVerifier
from trussium_mcp_sandbox.browser import BrowserError, BrowserSession
from trussium_mcp_sandbox.desktop import DesktopError, DesktopSession
from trussium_mcp_sandbox.workspace import WorkspaceError, WorkspaceToolbox

_MAX_REQUEST_BYTES = 1_048_576
BROWSER_TOOL_NAMES = frozenset(
    {
        "browser_navigate",
        "browser_click",
        "browser_click_at",
        "browser_type",
        "browser_type_text",
        "browser_press_key",
        "browser_scroll",
        "browser_back",
        "browser_forward",
        "browser_screenshot",
    }
)


class MCPRequest(BaseModel):
    """Strict JSON-RPC 2.0 request envelope."""

    model_config = ConfigDict(extra="forbid", frozen=True)

    jsonrpc: str = Field(pattern="^2\\.0$")
    id: int | str | None
    method: str = Field(min_length=1, max_length=64)
    params: dict[str, Any] = Field(default_factory=dict)


class ReadFileArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    path: str = Field(min_length=1, max_length=512)
    start_line: int = Field(default=1, ge=1)
    end_line: int = Field(default=200, ge=1, le=2000)


class WriteFileArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    path: str = Field(min_length=1, max_length=512)
    content: str
    overwrite: bool = False


class EditFileArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    path: str = Field(min_length=1, max_length=512)
    target: str = Field(min_length=1)
    replacement: str


class SearchFilesArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    query: str = Field(min_length=1, max_length=500)
    path: str = Field(default=".", min_length=1, max_length=512)


class RunCommandArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    command: str = Field(min_length=1, max_length=4000)
    timeout_seconds: int = Field(default=30, ge=1, le=120)


class NavigateArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    url: str = Field(min_length=1, max_length=2048)


class ClickArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    selector: str = Field(min_length=1, max_length=512)


class TypeArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    selector: str = Field(min_length=1, max_length=512)
    text: str = Field(max_length=4000)


class ScrollArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    delta_x: int = Field(default=0, ge=-5000, le=5000)
    delta_y: int = Field(default=500, ge=-5000, le=5000)


class ScreenshotArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    full_page: bool = False
    max_dim: int | None = Field(default=None, ge=128, le=4096)


class DesktopScreenshotArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    max_dim: int | None = Field(default=None, ge=64, le=8192)


class EmptyArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)


class DesktopClickArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    x: int = Field(ge=0, le=10000)
    y: int = Field(ge=0, le=10000)
    button: Literal["left", "right", "middle"] = "left"
    clicks: int = Field(default=1, ge=1, le=3)


class DesktopTypeArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    text: str = Field(min_length=1, max_length=4000)


class DesktopHotkeyArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    keys: list[str] = Field(min_length=1, max_length=5)


class AppFocusArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    app_name: str = Field(min_length=1, max_length=256)


class BrowserClickAtArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    x: int = Field(ge=0, le=10000)
    y: int = Field(ge=0, le=10000)


class BrowserTypeTextArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    text: str = Field(min_length=1, max_length=4000)
    submit: bool = False


class BrowserPressKeyArgs(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    key: str = Field(min_length=1, max_length=64)


def _ok(request_id: int | str | None, result: dict[str, Any]) -> dict[str, Any]:
    return {"jsonrpc": "2.0", "id": request_id, "result": result}


def _err(
    request_id: int | str | None,
    code: int,
    message: str,
    *,
    status_code: int = 200,
) -> JSONResponse:
    return JSONResponse(
        status_code=status_code,
        content={"jsonrpc": "2.0", "id": request_id, "error": {"code": code, "message": message}},
    )


def _authorized(request: Request, expected_token: str | None, platform_auth: bool = False) -> bool:
    # In hosted mode Cloud Run IAM authenticates the caller before the request
    # reaches the container.  Keep the static bearer token for local/dev mode.
    if not expected_token:
        return platform_auth
    auth_header = request.headers.get("authorization", "")
    if not auth_header.startswith("Bearer "):
        return False
    provided = auth_header.removeprefix("Bearer ").strip()
    return hmac.compare_digest(provided, expected_token)


def create_mcp_router(
    *,
    workspace: WorkspaceToolbox,
    browser: BrowserSession,
    desktop: DesktopSession,
    auth_token: str | None,
    platform_auth: bool = False,
    allowed_tools: set[str] | None = None,
    approval_verifier: ApprovalVerifier | None = None,
    fleet_mode: bool = False,
    browser_available: bool = True,
) -> APIRouter:
    router = APIRouter()

    tool_specs: list[dict[str, Any]] = [
        {
            "name": "get_workspace_info",
            "description": "Return the configured workspace working directory. Read-only; does not execute a shell command.",
            "inputSchema": EmptyArgs.model_json_schema(),
        },
        {
            "name": "read_file",
            "description": "Read lines from a file inside the workspace.",
            "inputSchema": ReadFileArgs.model_json_schema(),
        },
        {
            "name": "write_file",
            "description": "Write a file inside the workspace.",
            "inputSchema": WriteFileArgs.model_json_schema(),
        },
        {
            "name": "edit_file",
            "description": "Replace target text inside a workspace file.",
            "inputSchema": EditFileArgs.model_json_schema(),
        },
        {
            "name": "search_files",
            "description": "Search for a string across workspace files.",
            "inputSchema": SearchFilesArgs.model_json_schema(),
        },
        {
            "name": "run_command",
            "description": "Execute a shell command inside the workspace root.",
            "inputSchema": RunCommandArgs.model_json_schema(),
        },
        {
            "name": "browser_navigate",
            "description": "Navigate the headless browser to an http(s) URL.",
            "inputSchema": NavigateArgs.model_json_schema(),
        },
        {
            "name": "browser_click",
            "description": "Click an element matching a selector in the browser.",
            "inputSchema": ClickArgs.model_json_schema(),
        },
        {
            "name": "browser_click_at",
            "description": "Click at (x, y) viewport coordinates in the browser.",
            "inputSchema": BrowserClickAtArgs.model_json_schema(),
        },
        {
            "name": "browser_type",
            "description": "Type text into an input matching a selector.",
            "inputSchema": TypeArgs.model_json_schema(),
        },
        {
            "name": "browser_type_text",
            "description": "Type text into the currently focused element in the browser.",
            "inputSchema": BrowserTypeTextArgs.model_json_schema(),
        },
        {
            "name": "browser_press_key",
            "description": "Press a keyboard key (e.g. Enter, Backspace, Tab) in the browser.",
            "inputSchema": BrowserPressKeyArgs.model_json_schema(),
        },
        {
            "name": "browser_scroll",
            "description": "Scroll the browser viewport.",
            "inputSchema": ScrollArgs.model_json_schema(),
        },
        {
            "name": "browser_back",
            "description": "Navigate back in browser history.",
            "inputSchema": EmptyArgs.model_json_schema(),
        },
        {
            "name": "browser_forward",
            "description": "Navigate forward in browser history.",
            "inputSchema": EmptyArgs.model_json_schema(),
        },
        {
            "name": "browser_screenshot",
            "description": "Capture a base64 PNG screenshot of the browser viewport.",
            "inputSchema": ScreenshotArgs.model_json_schema(),
        },
        {
            "name": "desktop_screenshot",
            "description": "Capture a base64 PNG screenshot of the native OS desktop.",
            "inputSchema": DesktopScreenshotArgs.model_json_schema(),
        },
        {
            "name": "desktop_click",
            "description": "Click at (x, y) coordinates on the native OS desktop.",
            "inputSchema": DesktopClickArgs.model_json_schema(),
        },
        {
            "name": "desktop_type",
            "description": "Type text into the currently focused native OS application.",
            "inputSchema": DesktopTypeArgs.model_json_schema(),
        },
        {
            "name": "desktop_hotkey",
            "description": "Press a key combination (e.g. ['cmd', 's']) on the native OS.",
            "inputSchema": DesktopHotkeyArgs.model_json_schema(),
        },
        {
            "name": "desktop_scroll",
            "description": "Scroll vertically or horizontally on the native OS desktop.",
            "inputSchema": ScrollArgs.model_json_schema(),
        },
        {
            "name": "app_list_windows",
            "description": "List visible windows or applications on the native OS.",
            "inputSchema": EmptyArgs.model_json_schema(),
        },
        {
            "name": "app_focus",
            "description": "Launch or bring a native OS application to focus.",
            "inputSchema": AppFocusArgs.model_json_schema(),
        },
    ]

    async def _call_workspace_info(args: dict[str, Any]) -> dict[str, object]:
        EmptyArgs.model_validate(args)
        return workspace.get_workspace_info()

    async def _call_read_file(args: dict[str, Any]) -> dict[str, object]:
        parsed = ReadFileArgs.model_validate(args)
        return workspace.read_file(
            parsed.path,
            start_line=parsed.start_line,
            end_line=parsed.end_line,
        )

    async def _call_write_file(args: dict[str, Any]) -> dict[str, object]:
        parsed = WriteFileArgs.model_validate(args)
        return workspace.write_file(parsed.path, parsed.content, overwrite=parsed.overwrite)

    async def _call_edit_file(args: dict[str, Any]) -> dict[str, object]:
        parsed = EditFileArgs.model_validate(args)
        return workspace.edit_file(parsed.path, parsed.target, parsed.replacement)

    async def _call_search_files(args: dict[str, Any]) -> dict[str, object]:
        parsed = SearchFilesArgs.model_validate(args)
        return workspace.search_files(parsed.query, path=parsed.path)

    async def _call_run_command(args: dict[str, Any]) -> dict[str, object]:
        parsed = RunCommandArgs.model_validate(args)
        return await workspace.run_command(parsed.command, timeout_seconds=parsed.timeout_seconds)

    async def _call_navigate(args: dict[str, Any]) -> dict[str, object]:
        parsed = NavigateArgs.model_validate(args)
        return await browser.navigate(parsed.url)

    async def _call_click(args: dict[str, Any]) -> dict[str, object]:
        parsed = ClickArgs.model_validate(args)
        return await browser.click(parsed.selector)

    async def _call_click_at(args: dict[str, Any]) -> dict[str, object]:
        parsed = BrowserClickAtArgs.model_validate(args)
        return await browser.click_at(parsed.x, parsed.y)

    async def _call_type(args: dict[str, Any]) -> dict[str, object]:
        parsed = TypeArgs.model_validate(args)
        return await browser.type_text(parsed.selector, parsed.text)

    async def _call_type_text(args: dict[str, Any]) -> dict[str, object]:
        parsed = BrowserTypeTextArgs.model_validate(args)
        return await browser.type_active(parsed.text, submit=parsed.submit)

    async def _call_press_key(args: dict[str, Any]) -> dict[str, object]:
        parsed = BrowserPressKeyArgs.model_validate(args)
        return await browser.press_key(parsed.key)

    async def _call_scroll(args: dict[str, Any]) -> dict[str, object]:
        parsed = ScrollArgs.model_validate(args)
        return await browser.scroll(parsed.delta_x, parsed.delta_y)

    async def _call_back(args: dict[str, Any]) -> dict[str, object]:
        EmptyArgs.model_validate(args)
        return await browser.go_back()

    async def _call_forward(args: dict[str, Any]) -> dict[str, object]:
        EmptyArgs.model_validate(args)
        return await browser.go_forward()

    async def _call_screenshot(args: dict[str, Any]) -> dict[str, object]:
        parsed = ScreenshotArgs.model_validate(args)
        return await browser.screenshot(full_page=parsed.full_page, max_dim=parsed.max_dim)

    async def _call_desktop_screenshot(args: dict[str, Any]) -> dict[str, object]:
        parsed = DesktopScreenshotArgs.model_validate(args)
        return await desktop.screenshot(max_dim=parsed.max_dim)

    async def _call_desktop_click(args: dict[str, Any]) -> dict[str, object]:
        parsed = DesktopClickArgs.model_validate(args)
        return await desktop.click(
            parsed.x,
            parsed.y,
            button=parsed.button,
            clicks=parsed.clicks,
        )

    async def _call_desktop_type(args: dict[str, Any]) -> dict[str, object]:
        parsed = DesktopTypeArgs.model_validate(args)
        return await desktop.type_text(parsed.text)

    async def _call_desktop_hotkey(args: dict[str, Any]) -> dict[str, object]:
        parsed = DesktopHotkeyArgs.model_validate(args)
        return await desktop.hotkey(parsed.keys)

    async def _call_desktop_scroll(args: dict[str, Any]) -> dict[str, object]:
        parsed = ScrollArgs.model_validate(args)
        return await desktop.scroll(parsed.delta_x, parsed.delta_y)

    async def _call_app_list_windows(args: dict[str, Any]) -> dict[str, object]:
        EmptyArgs.model_validate(args)
        return await desktop.list_windows()

    async def _call_app_focus(args: dict[str, Any]) -> dict[str, object]:
        parsed = AppFocusArgs.model_validate(args)
        return await desktop.focus_app(parsed.app_name)

    if not browser_available:
        tool_specs = [tool for tool in tool_specs if tool["name"] not in BROWSER_TOOL_NAMES]

    handlers: dict[str, Callable[[dict[str, Any]], Awaitable[dict[str, object]]]] = {
        "get_workspace_info": _call_workspace_info,
        "read_file": _call_read_file,
        "write_file": _call_write_file,
        "edit_file": _call_edit_file,
        "search_files": _call_search_files,
        "run_command": _call_run_command,
        "browser_navigate": _call_navigate,
        "browser_click": _call_click,
        "browser_click_at": _call_click_at,
        "browser_type": _call_type,
        "browser_type_text": _call_type_text,
        "browser_press_key": _call_press_key,
        "browser_scroll": _call_scroll,
        "browser_back": _call_back,
        "browser_forward": _call_forward,
        "browser_screenshot": _call_screenshot,
        "desktop_screenshot": _call_desktop_screenshot,
        "desktop_click": _call_desktop_click,
        "desktop_type": _call_desktop_type,
        "desktop_hotkey": _call_desktop_hotkey,
        "desktop_scroll": _call_desktop_scroll,
        "app_list_windows": _call_app_list_windows,
        "app_focus": _call_app_focus,
    }
    if not browser_available:
        handlers = {
            name: handler for name, handler in handlers.items() if name not in BROWSER_TOOL_NAMES
        }

    @router.post("/v1/mcp")
    async def mcp_endpoint(request: Request) -> Any:
        if not _authorized(request, auth_token, platform_auth):
            return JSONResponse(status_code=401, content={"detail": "unauthorized"})

        raw = await request.body()
        if len(raw) > _MAX_REQUEST_BYTES:
            return _err(None, -32600, "request too large", status_code=413)

        try:
            payload = await request.json()
            rpc = MCPRequest.model_validate(payload)
        except (ValueError, ValidationError):
            return _err(None, -32600, "invalid JSON-RPC request", status_code=400)

        if rpc.method == "ping":
            return _ok(rpc.id, {})
        if rpc.method == "tools/list":
            visible_tools = (
                tool_specs
                if allowed_tools is None
                else [tool for tool in tool_specs if tool["name"] in allowed_tools]
            )
            return _ok(rpc.id, {"tools": visible_tools})
        if rpc.method != "tools/call":
            return _err(rpc.id, -32601, f"method not found: {rpc.method}")

        tool_name = rpc.params.get("name")
        arguments = rpc.params.get("arguments", {})
        if not isinstance(tool_name, str) or tool_name not in handlers:
            return _err(rpc.id, -32602, f"unknown tool: {tool_name}")
        if not isinstance(arguments, dict):
            return _err(rpc.id, -32602, "arguments must be an object")
        if allowed_tools is not None and tool_name not in allowed_tools:
            return _err(rpc.id, -32003, f"tool disabled by node policy: {tool_name}")

        mutating_tools = {
            "write_file",
            "edit_file",
            "run_command",
            "browser_navigate",
            "browser_click",
            "browser_click_at",
            "browser_type",
            "browser_type_text",
            "browser_scroll",
            "browser_back",
            "browser_forward",
            "browser_press_key",
            "desktop_click",
            "desktop_type",
            "desktop_hotkey",
            "desktop_scroll",
            "app_focus",
        }
        if fleet_mode and tool_name in mutating_tools:
            error = (
                approval_verifier.verify(
                    request.headers.get("x-trussium-approval"),
                    tool_name,
                    arguments,
                    run_id=request.headers.get("x-trussium-run-id"),
                )
                if approval_verifier
                else "fleet approval secret is not configured"
            )
            if error:
                return _err(rpc.id, -32003, error)

        try:
            result = await handlers[tool_name](arguments)
        except ValidationError as exc:
            return _err(rpc.id, -32602, f"invalid arguments: {exc.errors()[0]['msg']}")
        except (WorkspaceError, BrowserError, DesktopError) as exc:
            return _ok(
                rpc.id,
                {"isError": True, "structuredContent": {"error": str(exc)}},
            )

        return _ok(rpc.id, {"isError": False, "structuredContent": result})

    return router

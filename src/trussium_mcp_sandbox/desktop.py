"""Cross-OS native desktop UI session protocol and macOS/Linux/Windows drivers."""

from __future__ import annotations

import asyncio
import base64
import io
import os
import sys
import tempfile
from pathlib import Path
from typing import Literal, Protocol, runtime_checkable

from PIL import Image


class DesktopError(Exception):
    """Raised when a native desktop action cannot be executed safely."""


@runtime_checkable
class DesktopSession(Protocol):
    """Unified protocol implemented by OS-specific desktop UI drivers."""

    async def screenshot(self, *, max_dim: int | None = None) -> dict[str, object]: ...

    async def click(
        self,
        x: int,
        y: int,
        *,
        button: Literal["left", "right", "middle"] = "left",
        clicks: int = 1,
    ) -> dict[str, object]: ...

    async def type_text(self, text: str) -> dict[str, object]: ...
    async def hotkey(self, keys: list[str]) -> dict[str, object]: ...
    async def scroll(self, delta_x: int, delta_y: int) -> dict[str, object]: ...
    async def list_windows(self) -> dict[str, object]: ...
    async def focus_app(self, app_name: str) -> dict[str, object]: ...


@runtime_checkable
class CommandRunner(Protocol):
    """Subprocess execution abstraction for unit-testable OS drivers."""

    async def run(
        self,
        args: list[str],
        *,
        env: dict[str, str] | None = None,
    ) -> tuple[int, bytes, bytes]: ...


class SubprocessRunner:
    """Default asyncio subprocess runner using exec (no shell)."""

    async def run(
        self,
        args: list[str],
        *,
        env: dict[str, str] | None = None,
    ) -> tuple[int, bytes, bytes]:
        merged_env = dict(os.environ)
        if env:
            merged_env.update(env)
        try:
            proc = await asyncio.create_subprocess_exec(
                *args,
                stdout=asyncio.subprocess.PIPE,
                stderr=asyncio.subprocess.PIPE,
                env=merged_env,
            )
        except FileNotFoundError as exc:
            raise DesktopError(f"Required OS tool not found: {args[0]}") from exc
        stdout, stderr = await asyncio.wait_for(proc.communicate(), timeout=15.0)
        return proc.returncode or 0, stdout, stderr


async def _run_checked(
    runner: CommandRunner,
    args: list[str],
    *,
    env: dict[str, str] | None = None,
) -> str:
    code, stdout, stderr = await runner.run(args, env=env)
    if code != 0:
        detail = stderr.decode("utf-8", errors="replace").strip() or f"exit code {code}"
        raise DesktopError(f"{args[0]} failed: {detail[:200]}")
    return stdout.decode("utf-8", errors="replace").strip()


def _resolve_max_dim(max_dim: int | None, default_max_dim: int | None = None) -> int | None:
    """Resolve effective max screenshot dimension from explicit arg, default, or SCREENSHOT_MAX_DIM."""
    if max_dim is not None:
        if max_dim <= 0:
            raise DesktopError("max_dim must be a positive integer")
        return max_dim
    if default_max_dim is not None:
        if default_max_dim <= 0:
            raise DesktopError("screenshot_max_dim must be a positive integer")
        return default_max_dim
    raw = os.environ.get("SCREENSHOT_MAX_DIM", "").strip()
    if not raw:
        return None
    try:
        parsed = int(raw)
    except ValueError as exc:
        raise DesktopError("SCREENSHOT_MAX_DIM must be a positive integer") from exc
    if parsed <= 0:
        raise DesktopError("SCREENSHOT_MAX_DIM must be a positive integer")
    return parsed


def _downscale_png_bytes(png_bytes: bytes, max_dim: int | None) -> bytes:
    """Proportionally downscale PNG bytes when max(width, height) exceeds max_dim."""
    if max_dim is None:
        return png_bytes
    with Image.open(io.BytesIO(png_bytes)) as img:
        if max(img.size) <= max_dim:
            return png_bytes
        resized = img.copy()
        resized.thumbnail((max_dim, max_dim), Image.Resampling.LANCZOS)
        out = io.BytesIO()
        resized.save(out, format="PNG")
        return out.getvalue()


def _encode_screenshot(
    tmp_path: Path,
    *,
    max_dim: int | None,
    default_max_dim: int | None = None,
) -> str:
    effective_max_dim = _resolve_max_dim(max_dim, default_max_dim)
    raw = _downscale_png_bytes(tmp_path.read_bytes(), effective_max_dim)
    return base64.b64encode(raw).decode("ascii")


class MacOSDesktopSession:
    """Host-native macOS driver (screencapture, cliclick, osascript/Accessibility)."""

    def __init__(
        self,
        *,
        runner: CommandRunner | None = None,
        screenshot_max_dim: int | None = None,
    ) -> None:
        self._runner = runner or SubprocessRunner()
        self._screenshot_max_dim = screenshot_max_dim

    async def screenshot(self, *, max_dim: int | None = None) -> dict[str, object]:
        with tempfile.NamedTemporaryFile(suffix=".png", delete=False) as tmp:
            tmp_path = Path(tmp.name)
        try:
            await _run_checked(self._runner, ["screencapture", "-x", "-t", "png", str(tmp_path)])
            encoded = _encode_screenshot(
                tmp_path,
                max_dim=max_dim,
                default_max_dim=self._screenshot_max_dim,
            )
        finally:
            tmp_path.unlink(missing_ok=True)
        return {"media_type": "image/png", "data": encoded, "os": "macos"}

    async def click(
        self,
        x: int,
        y: int,
        *,
        button: Literal["left", "right", "middle"] = "left",
        clicks: int = 1,
    ) -> dict[str, object]:
        prefix = "rc" if button == "right" else ("dc" if clicks >= 2 else "c")
        await _run_checked(self._runner, ["cliclick", f"{prefix}:{x},{y}"])
        return {"x": x, "y": y, "button": button, "clicks": clicks}

    async def type_text(self, text: str) -> dict[str, object]:
        await _run_checked(
            self._runner,
            [
                "osascript",
                "-e",
                "on run argv",
                "-e",
                'tell application "System Events" to keystroke (item 1 of argv)',
                "-e",
                "end run",
                text,
            ],
        )
        return {"typed_length": len(text)}

    async def hotkey(self, keys: list[str]) -> dict[str, object]:
        if not keys:
            raise DesktopError("At least one key is required")
        modifier_map = {
            "cmd": "command down",
            "command": "command down",
            "ctrl": "control down",
            "control": "control down",
            "alt": "option down",
            "option": "option down",
            "shift": "shift down",
        }
        modifiers = [modifier_map[k.lower()] for k in keys[:-1] if k.lower() in modifier_map]
        main_key = keys[-1]
        using = f" using {{{', '.join(modifiers)}}}" if modifiers else ""
        await _run_checked(
            self._runner,
            [
                "osascript",
                "-e",
                "on run argv",
                "-e",
                f'tell application "System Events" to keystroke (item 1 of argv){using}',
                "-e",
                "end run",
                main_key,
            ],
        )
        return {"keys": keys}

    async def scroll(self, delta_x: int, delta_y: int) -> dict[str, object]:
        direction = "up" if delta_y < 0 else "down"
        steps = max(1, min(20, abs(delta_y) // 100 or 1))
        key_code = "126" if direction == "up" else "125"
        await _run_checked(
            self._runner,
            [
                "osascript",
                "-e",
                (
                    f'tell application "System Events" to repeat {steps} times\n'
                    f"key code {key_code}\nend repeat"
                ),
            ],
        )
        return {"delta_x": delta_x, "delta_y": delta_y}

    async def list_windows(self) -> dict[str, object]:
        out = await _run_checked(
            self._runner,
            [
                "osascript",
                "-e",
                'tell application "System Events" to get name of every process whose visible is true',
            ],
        )
        windows = [item.strip() for item in out.split(",") if item.strip()]
        return {"windows": windows, "os": "macos"}

    async def focus_app(self, app_name: str) -> dict[str, object]:
        await _run_checked(self._runner, ["open", "-a", app_name])
        return {"focused": app_name, "os": "macos"}


class LinuxDesktopSession:
    """Linux desktop driver supporting X11, Wayland, and headless Xvfb containers."""

    def __init__(
        self,
        *,
        mode: Literal["x11", "wayland", "xvfb"] = "x11",
        display: str | None = None,
        runner: CommandRunner | None = None,
        screenshot_max_dim: int | None = None,
    ) -> None:
        self._mode = mode
        self._display = display or os.environ.get("DISPLAY", ":99" if mode == "xvfb" else ":0")
        self._runner = runner or SubprocessRunner()
        self._screenshot_max_dim = screenshot_max_dim

    def _env(self) -> dict[str, str] | None:
        if self._mode == "wayland":
            return None
        return {"DISPLAY": self._display}

    async def screenshot(self, *, max_dim: int | None = None) -> dict[str, object]:
        with tempfile.NamedTemporaryFile(suffix=".png", delete=False) as tmp:
            tmp_path = Path(tmp.name)
        try:
            cmd = (
                ["grim", str(tmp_path)]
                if self._mode == "wayland"
                else ["scrot", "-o", str(tmp_path)]
            )
            await _run_checked(self._runner, cmd, env=self._env())
            encoded = _encode_screenshot(
                tmp_path,
                max_dim=max_dim,
                default_max_dim=self._screenshot_max_dim,
            )
        finally:
            tmp_path.unlink(missing_ok=True)
        return {"media_type": "image/png", "data": encoded, "os": f"linux-{self._mode}"}

    async def click(
        self,
        x: int,
        y: int,
        *,
        button: Literal["left", "right", "middle"] = "left",
        clicks: int = 1,
    ) -> dict[str, object]:
        if self._mode == "wayland":
            await _run_checked(self._runner, ["ydotool", "mousemove", "--absolute", str(x), str(y)])
            await _run_checked(self._runner, ["ydotool", "click", "0xC0"])
        else:
            btn = {"left": "1", "middle": "2", "right": "3"}[button]
            await _run_checked(
                self._runner,
                ["xdotool", "mousemove", str(x), str(y), "click", "--repeat", str(clicks), btn],
                env=self._env(),
            )
        return {"x": x, "y": y, "button": button, "clicks": clicks}

    async def type_text(self, text: str) -> dict[str, object]:
        if self._mode == "wayland":
            await _run_checked(self._runner, ["wtype", "--", text])
        else:
            await _run_checked(
                self._runner,
                ["xdotool", "type", "--clearmodifiers", "--", text],
                env=self._env(),
            )
        return {"typed_length": len(text)}

    async def hotkey(self, keys: list[str]) -> dict[str, object]:
        if not keys:
            raise DesktopError("At least one key is required")
        combo = "+".join(keys)
        if self._mode == "wayland":
            await _run_checked(self._runner, ["ydotool", "key", *keys])
        else:
            await _run_checked(self._runner, ["xdotool", "key", combo], env=self._env())
        return {"keys": keys}

    async def scroll(self, delta_x: int, delta_y: int) -> dict[str, object]:
        if self._mode == "wayland":
            await _run_checked(self._runner, ["ydotool", "mousemove", "--wheel", "0", str(delta_y)])
        else:
            btn = "4" if delta_y < 0 else "5"
            steps = max(1, min(20, abs(delta_y) // 100 or 1))
            await _run_checked(
                self._runner,
                ["xdotool", "click", "--repeat", str(steps), btn],
                env=self._env(),
            )
        return {"delta_x": delta_x, "delta_y": delta_y}

    async def list_windows(self) -> dict[str, object]:
        if self._mode == "wayland":
            out = await _run_checked(self._runner, ["swaymsg", "-t", "get_tree"])
            return {"windows_raw": out[:4000], "os": "linux-wayland"}
        out = await _run_checked(self._runner, ["wmctrl", "-l"], env=self._env())
        windows = [line.strip() for line in out.splitlines() if line.strip()]
        return {"windows": windows, "os": f"linux-{self._mode}"}

    async def focus_app(self, app_name: str) -> dict[str, object]:
        if self._mode == "wayland":
            await _run_checked(self._runner, ["swaymsg", f"[app_id={app_name}]", "focus"])
        else:
            await _run_checked(self._runner, ["wmctrl", "-a", app_name], env=self._env())
        return {"focused": app_name, "os": f"linux-{self._mode}"}


class WindowsDesktopSession:
    """Host-native Windows driver using PowerShell + Win32 / .NET UI Automation."""

    def __init__(
        self,
        *,
        runner: CommandRunner | None = None,
        screenshot_max_dim: int | None = None,
    ) -> None:
        self._runner = runner or SubprocessRunner()
        self._screenshot_max_dim = screenshot_max_dim

    async def screenshot(self, *, max_dim: int | None = None) -> dict[str, object]:
        with tempfile.NamedTemporaryFile(suffix=".png", delete=False) as tmp:
            tmp_path = Path(tmp.name)
        try:
            script = (
                "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; "
                "$b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; "
                "$bmp=New-Object System.Drawing.Bitmap $b.Width,$b.Height; "
                "$g=[System.Drawing.Graphics]::FromImage($bmp); "
                "$g.CopyFromScreen($b.Location,[System.Drawing.Point]::Empty,$b.Size); "
                f"$bmp.Save('{tmp_path}',[System.Drawing.Imaging.ImageFormat]::Png)"
            )
            await _run_checked(self._runner, ["powershell", "-NoProfile", "-Command", script])
            encoded = _encode_screenshot(
                tmp_path,
                max_dim=max_dim,
                default_max_dim=self._screenshot_max_dim,
            )
        finally:
            tmp_path.unlink(missing_ok=True)
        return {"media_type": "image/png", "data": encoded, "os": "windows"}

    async def click(
        self,
        x: int,
        y: int,
        *,
        button: Literal["left", "right", "middle"] = "left",
        clicks: int = 1,
    ) -> dict[str, object]:
        flags = {"left": (2, 4), "right": (8, 16), "middle": (32, 64)}[button]
        script = (
            'Add-Type -MemberDefinition \'[DllImport("user32.dll")] public static extern bool '
            'SetCursorPos(int X, int Y); [DllImport("user32.dll")] public static extern void '
            "mouse_event(int f, int dx, int dy, int d, int i);' -Name U -Namespace W; "
            f"[W.U]::SetCursorPos({x},{y}); "
            f"1..{clicks} | ForEach-Object {{ [W.U]::mouse_event({flags[0]},0,0,0,0); "
            f"[W.U]::mouse_event({flags[1]},0,0,0,0) }}"
        )
        await _run_checked(self._runner, ["powershell", "-NoProfile", "-Command", script])
        return {"x": x, "y": y, "button": button, "clicks": clicks}

    async def type_text(self, text: str) -> dict[str, object]:
        await _run_checked(
            self._runner,
            [
                "powershell",
                "-NoProfile",
                "-Command",
                (
                    "Add-Type -AssemblyName System.Windows.Forms; "
                    "[System.Windows.Forms.SendKeys]::SendWait($env:TRUSSIUM_TYPE_TEXT)"
                ),
            ],
            env={"TRUSSIUM_TYPE_TEXT": text},
        )
        return {"typed_length": len(text)}

    async def hotkey(self, keys: list[str]) -> dict[str, object]:
        if not keys:
            raise DesktopError("At least one key is required")
        mod_map = {"ctrl": "^", "control": "^", "alt": "%", "shift": "+"}
        prefix = "".join(mod_map.get(k.lower(), "") for k in keys[:-1])
        combo = f"{prefix}{keys[-1]}"
        await _run_checked(
            self._runner,
            [
                "powershell",
                "-NoProfile",
                "-Command",
                (
                    "Add-Type -AssemblyName System.Windows.Forms; "
                    "[System.Windows.Forms.SendKeys]::SendWait($env:TRUSSIUM_HOTKEY)"
                ),
            ],
            env={"TRUSSIUM_HOTKEY": combo},
        )
        return {"keys": keys}

    async def scroll(self, delta_x: int, delta_y: int) -> dict[str, object]:
        wheel = -delta_y
        script = (
            'Add-Type -MemberDefinition \'[DllImport("user32.dll")] public static extern void '
            "mouse_event(int f, int dx, int dy, int d, int i);' -Name U -Namespace W; "
            f"[W.U]::mouse_event(0x0800,0,0,{wheel},0)"
        )
        await _run_checked(self._runner, ["powershell", "-NoProfile", "-Command", script])
        return {"delta_x": delta_x, "delta_y": delta_y}

    async def list_windows(self) -> dict[str, object]:
        out = await _run_checked(
            self._runner,
            [
                "powershell",
                "-NoProfile",
                "-Command",
                (
                    "Get-Process | Where-Object {$_.MainWindowTitle} | "
                    "Select-Object -ExpandProperty MainWindowTitle"
                ),
            ],
        )
        windows = [line.strip() for line in out.splitlines() if line.strip()]
        return {"windows": windows, "os": "windows"}

    async def focus_app(self, app_name: str) -> dict[str, object]:
        await _run_checked(
            self._runner,
            [
                "powershell",
                "-NoProfile",
                "-Command",
                (
                    "$ws = New-Object -ComObject WScript.Shell; "
                    "[void]$ws.AppActivate($env:TRUSSIUM_APP_NAME)"
                ),
            ],
            env={"TRUSSIUM_APP_NAME": app_name},
        )
        return {"focused": app_name, "os": "windows"}


def create_desktop_session(backend: str | None = None) -> DesktopSession:
    """Create an OS-appropriate DesktopSession from DESKTOP_BACKEND or sys.platform."""
    selected = (backend or os.environ.get("DESKTOP_BACKEND") or "").strip().lower()
    if not selected:
        if sys.platform == "darwin":
            selected = "macos"
        elif sys.platform == "win32":
            selected = "windows"
        elif os.environ.get("WAYLAND_DISPLAY"):
            selected = "linux-wayland"
        else:
            selected = "linux-x11"

    if selected == "macos":
        return MacOSDesktopSession()
    if selected == "linux-x11":
        return LinuxDesktopSession(mode="x11")
    if selected == "linux-wayland":
        return LinuxDesktopSession(mode="wayland")
    if selected == "linux-xvfb":
        return LinuxDesktopSession(mode="xvfb")
    if selected == "windows":
        return WindowsDesktopSession()
    raise DesktopError(f"Unsupported desktop backend: {selected}")

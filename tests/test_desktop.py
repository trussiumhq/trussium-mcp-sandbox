"""Offline unit tests for macOS, Linux, and Windows DesktopSession drivers."""

from __future__ import annotations

import asyncio
import base64
import io
from pathlib import Path
from typing import Literal

import pytest
from PIL import Image

from trussium_mcp_sandbox.desktop import (
    DesktopError,
    LinuxDesktopSession,
    MacOSDesktopSession,
    WindowsDesktopSession,
    create_desktop_session,
)


class RecordingRunner:
    """Fake CommandRunner that records executed OS commands and returns stubbed output."""

    def __init__(self, *, stdout: bytes = b"", returncode: int = 0) -> None:
        self.calls: list[tuple[list[str], dict[str, str] | None]] = []
        self.stdout = stdout
        self.returncode = returncode

    async def run(
        self,
        args: list[str],
        *,
        env: dict[str, str] | None = None,
    ) -> tuple[int, bytes, bytes]:
        self.calls.append((args, env))
        # Write dummy PNG bytes when a screenshot command targets a temp file.
        if args[0] in {"screencapture", "scrot", "grim"}:
            Path(args[-1]).write_bytes(b"png-bytes")
        return self.returncode, self.stdout, b""


def test_macos_driver_commands() -> None:
    runner = RecordingRunner(stdout=b"Finder, Notes\n")
    session = MacOSDesktopSession(runner=runner)

    shot = asyncio.run(session.screenshot())
    assert shot["media_type"] == "image/png"
    assert shot["os"] == "macos"
    assert runner.calls[-1][0][:3] == ["screencapture", "-x", "-t"]

    asyncio.run(session.click(120, 340, button="right"))
    assert runner.calls[-1][0] == ["cliclick", "rc:120,340"]

    asyncio.run(session.hotkey(["cmd", "s"]))
    assert runner.calls[-1][0][0] == "osascript"
    assert runner.calls[-1][0][-1] == "s"

    windows = asyncio.run(session.list_windows())
    assert windows["windows"] == ["Finder", "Notes"]

    asyncio.run(session.focus_app("Notes"))
    assert runner.calls[-1][0] == ["open", "-a", "Notes"]


@pytest.mark.parametrize("mode", ["x11", "wayland", "xvfb"])
def test_linux_driver_modes(mode: Literal["x11", "wayland", "xvfb"]) -> None:
    runner = RecordingRunner(stdout=b"0x001 Terminal\n")
    session = LinuxDesktopSession(mode=mode, runner=runner)

    shot = asyncio.run(session.screenshot())
    assert shot["os"] == f"linux-{mode}"
    expected_tool = "grim" if mode == "wayland" else "scrot"
    assert runner.calls[-1][0][0] == expected_tool

    asyncio.run(session.type_text("hello"))
    expected_type_tool = "wtype" if mode == "wayland" else "xdotool"
    assert runner.calls[-1][0][0] == expected_type_tool


def test_windows_driver_commands() -> None:
    runner = RecordingRunner(stdout=b"Notepad\r\nCode\r\n")
    session = WindowsDesktopSession(runner=runner)

    asyncio.run(session.type_text("hello"))
    assert runner.calls[-1][0][0] == "powershell"
    assert runner.calls[-1][1] == {"TRUSSIUM_TYPE_TEXT": "hello"}

    windows = asyncio.run(session.list_windows())
    assert windows["windows"] == ["Notepad", "Code"]


def test_create_desktop_session_selects_backends() -> None:
    assert isinstance(create_desktop_session("macos"), MacOSDesktopSession)
    assert isinstance(create_desktop_session("linux-xvfb"), LinuxDesktopSession)
    assert isinstance(create_desktop_session("windows"), WindowsDesktopSession)
    with pytest.raises(DesktopError, match="Unsupported desktop backend"):
        create_desktop_session("unknown-os")


def test_screenshot_downscales_with_env_and_explicit_max_dim(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    buf = io.BytesIO()
    Image.new("RGB", (1600, 800), color="navy").save(buf, format="PNG")
    large_png = buf.getvalue()

    class LargePngRunner(RecordingRunner):
        async def run(
            self,
            args: list[str],
            *,
            env: dict[str, str] | None = None,
        ) -> tuple[int, bytes, bytes]:
            self.calls.append((args, env))
            Path(args[-1]).write_bytes(large_png)
            return 0, b"", b""

    session = MacOSDesktopSession(runner=LargePngRunner())

    monkeypatch.setenv("SCREENSHOT_MAX_DIM", "800")
    env_shot = asyncio.run(session.screenshot())
    with Image.open(io.BytesIO(base64.b64decode(str(env_shot["data"])))) as img:
        assert img.size == (800, 400)

    explicit_shot = asyncio.run(session.screenshot(max_dim=400))
    with Image.open(io.BytesIO(base64.b64decode(str(explicit_shot["data"])))) as img:
        assert img.size == (400, 200)

    monkeypatch.setenv("SCREENSHOT_MAX_DIM", "bad")
    with pytest.raises(DesktopError, match="SCREENSHOT_MAX_DIM"):
        asyncio.run(session.screenshot())

#!/usr/bin/env python3
"""Black-box smoke test for the optional Rust Chromium/CDP browser backend."""

from __future__ import annotations

import asyncio
import base64
import json
import os
import socket
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.error import HTTPError
from urllib.request import Request, urlopen

from websockets.asyncio.client import connect
from websockets.exceptions import InvalidStatus


TOKEN = "browser-smoke-token"
PAGE = b"""<!doctype html><title>Rust CDP smoke</title>
<input id='entry'><button id='action' onclick="document.querySelector('#result').textContent='clicked'; history.replaceState(null, '', '#' + encodeURIComponent(document.querySelector('#entry').value))">Click</button>
<p id='result'>ready</p><div style='height:3000px'></div>"""


class Handler(BaseHTTPRequestHandler):
    def do_GET(self) -> None:  # noqa: N802
        body = PAGE if self.path == "/" else b"<!doctype html><title>Second page</title>second"
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_: object) -> None:
        pass


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def rpc(base: str, method: str, params: dict, auth: bool = True) -> dict:
    body = json.dumps(
        {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
    ).encode()
    headers = {"Content-Type": "application/json"}
    if auth:
        headers["Authorization"] = f"Bearer {TOKEN}"
    request = Request(f"{base}/v1/mcp", data=body, headers=headers)
    with urlopen(request, timeout=10) as response:
        return json.loads(response.read())


def tool(base: str, name: str, args: dict | None = None) -> dict:
    result = rpc(base, "tools/call", {"name": name, "arguments": args or {}})["result"]
    if result.get("isError"):
        raise AssertionError(f"{name} failed: {result['structuredContent']}")
    return result["structuredContent"]


async def check_stream(base: str) -> None:
    ws_url = base.replace("http://", "ws://") + "/v1/browser/stream"
    try:
        async with connect(ws_url, open_timeout=5):
            raise AssertionError("browser stream accepted missing authorization")
    except InvalidStatus as error:
        assert error.response.status_code == 401, error.response.status_code
    async with connect(
        ws_url,
        additional_headers={"Authorization": f"Bearer {TOKEN}"},
        open_timeout=5,
    ) as websocket:
        frame = json.loads(await asyncio.wait_for(websocket.recv(), timeout=5))
        assert frame["media_type"] == "image/png", frame.keys()
        assert len(base64.b64decode(frame["data"])) > 100


def main() -> None:
    if len(sys.argv) != 2:
        raise SystemExit("usage: browser_smoke.py PATH_TO_RUST_BINARY")
    binary = Path(sys.argv[1]).resolve()
    chrome = os.environ.get("SANDBOX_CHROME_PATH")
    if not chrome or not Path(chrome).is_file():
        raise SystemExit("SANDBOX_CHROME_PATH must point to an installed Chrome/Chromium executable")

    page_server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=page_server.serve_forever, daemon=True).start()
    page_base = f"http://127.0.0.1:{page_server.server_port}"
    service_port = free_port()
    service_base = f"http://127.0.0.1:{service_port}"
    with tempfile.TemporaryDirectory(prefix="trussium-browser-smoke-") as workspace:
        env = os.environ | {
            "HOST": "127.0.0.1",
            "PORT": str(service_port),
            "SANDBOX_NODE_TOKEN": TOKEN,
            "WORKSPACE_ROOT": workspace,
            "SANDBOX_CHROME_PATH": chrome,
        }
        process = subprocess.Popen(
            [str(binary)], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
        )
        try:
            for _ in range(60):
                if process.poll() is not None:
                    out, err = process.communicate()
                    raise AssertionError(f"Rust browser service exited: {out}\n{err}")
                try:
                    with urlopen(f"{service_base}/health/live", timeout=1):
                        break
                except Exception:
                    time.sleep(0.5)
            else:
                raise AssertionError("Rust browser service did not become healthy")

            # The browser stream and node metadata both require the configured token.
            try:
                with urlopen(f"{service_base}/node/info", timeout=2):
                    raise AssertionError("node info accepted missing authorization")
            except HTTPError as error:
                assert error.code == 401
            request = Request(
                f"{service_base}/node/info",
                headers={"Authorization": f"Bearer {TOKEN}"},
            )
            with urlopen(request, timeout=2) as response:
                info = json.loads(response.read())
            if "browser" not in info["capabilities"]:
                # The Rust service keeps running when Chromium is unavailable,
                # but captures stderr in this smoke test. Stop it here so the
                # CI log includes the actual browser startup failure instead
                # of only reporting the missing capability.
                process.terminate()
                try:
                    out, err = process.communicate(timeout=10)
                except subprocess.TimeoutExpired:
                    process.kill()
                    out, err = process.communicate(timeout=5)
                raise AssertionError(
                    f"browser capability unavailable: {info}\n"
                    f"Rust service stdout:\n{out}\nRust service stderr:\n{err}"
                )

            listed = rpc(service_base, "tools/list", {})["result"]["tools"]
            names = {entry["name"] for entry in listed}
            expected = {
                "browser_navigate", "browser_click", "browser_click_at", "browser_type",
                "browser_type_text", "browser_press_key", "browser_scroll", "browser_back",
                "browser_forward", "browser_screenshot",
            }
            assert expected <= names, names

            first = tool(service_base, "browser_navigate", {"url": page_base + "/"})
            assert first["title"] == "Rust CDP smoke", first
            tool(service_base, "browser_type", {"selector": "#entry", "text": "typed"})
            tool(service_base, "browser_type_text", {"text": " more"})
            tool(service_base, "browser_press_key", {"key": "Tab"})
            clicked = tool(service_base, "browser_click", {"selector": "#action"})
            assert clicked["url"].endswith("#typed%20more"), clicked
            tool(service_base, "browser_click_at", {"x": 10, "y": 10})
            tool(service_base, "browser_scroll", {"delta_y": 500})
            screenshot = tool(service_base, "browser_screenshot", {"max_dim": 512})
            png = base64.b64decode(screenshot["data"])
            assert screenshot["media_type"] == "image/png" and png[:8] == b"\x89PNG\r\n\x1a\n"
            width = int.from_bytes(png[16:20], "big")
            height = int.from_bytes(png[20:24], "big")
            assert max(width, height) <= 512, (width, height)
            tool(service_base, "browser_navigate", {"url": page_base + "/two"})
            assert tool(service_base, "browser_back")["url"] == page_base + "/#typed%20more"
            assert tool(service_base, "browser_forward")["url"] == page_base + "/two"
            asyncio.run(check_stream(service_base))
            print("Rust Chromium tools and authenticated WebSocket screenshot stream passed")
        finally:
            process.terminate()
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)
            page_server.shutdown()


if __name__ == "__main__":
    main()

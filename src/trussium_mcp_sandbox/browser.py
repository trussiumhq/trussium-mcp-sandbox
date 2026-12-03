"""Playwright browser computer-use session abstraction."""

from __future__ import annotations

import asyncio
import base64
import importlib
from collections.abc import AsyncIterator
from typing import Any, Protocol, runtime_checkable

from trussium_mcp_sandbox.desktop import _downscale_png_bytes, _resolve_max_dim


class BrowserError(Exception):
    """Raised when a browser action cannot be executed safely."""


@runtime_checkable
class BrowserSession(Protocol):
    """Protocol implemented by browser automation backends."""

    async def navigate(self, url: str) -> dict[str, object]: ...
    async def click(self, selector: str) -> dict[str, object]: ...
    async def click_at(self, x: int, y: int) -> dict[str, object]: ...
    async def type_text(self, selector: str, text: str) -> dict[str, object]: ...
    async def type_active(self, text: str, *, submit: bool = False) -> dict[str, object]: ...
    async def press_key(self, key: str) -> dict[str, object]: ...
    async def scroll(self, delta_x: int, delta_y: int) -> dict[str, object]: ...
    async def go_back(self) -> dict[str, object]: ...
    async def go_forward(self) -> dict[str, object]: ...
    async def screenshot(
        self, *, full_page: bool = False, max_dim: int | None = None
    ) -> dict[str, object]: ...
    async def aclose(self) -> None: ...


class PlaywrightBrowserSession:
    """Lazy-initialized headless Chromium session via Playwright."""

    def __init__(self, *, headless: bool = True) -> None:
        self._headless = headless
        self._playwright: Any = None
        self._browser: Any = None
        self._page: Any = None

    async def _ensure_page(self) -> Any:
        if self._page is not None:
            return self._page
        try:
            async_playwright = importlib.import_module("playwright.async_api").async_playwright
        except ImportError as exc:
            raise BrowserError(
                "Playwright is not installed; install trussium-mcp-sandbox[browser]"
            ) from exc
        self._playwright = await async_playwright().start()
        self._browser = await self._playwright.chromium.launch(headless=self._headless)
        self._page = await self._browser.new_page(viewport={"width": 1280, "height": 800})
        return self._page

    async def navigate(self, url: str) -> dict[str, object]:
        if not url.startswith(("https://", "http://")):
            raise BrowserError("Only http:// and https:// URLs are allowed")
        page = await self._ensure_page()
        await page.goto(url, wait_until="domcontentloaded", timeout=15_000)
        return {"url": str(page.url), "title": str(await page.title())}

    async def click(self, selector: str) -> dict[str, object]:
        page = await self._ensure_page()
        await page.click(selector, timeout=10_000)
        return {"clicked": selector, "url": str(page.url)}

    async def click_at(self, x: int, y: int) -> dict[str, object]:
        page = await self._ensure_page()
        await page.mouse.click(x, y)
        return {"x": x, "y": y, "url": str(page.url)}

    async def type_text(self, selector: str, text: str) -> dict[str, object]:
        page = await self._ensure_page()
        await page.fill(selector, text, timeout=10_000)
        return {"typed": selector, "length": len(text)}

    async def type_active(self, text: str, *, submit: bool = False) -> dict[str, object]:
        page = await self._ensure_page()
        await page.keyboard.type(text)
        if submit:
            await page.keyboard.press("Enter")
        return {"length": len(text), "submitted": submit, "url": str(page.url)}

    async def press_key(self, key: str) -> dict[str, object]:
        page = await self._ensure_page()
        await page.keyboard.press(key)
        return {"key": key, "url": str(page.url)}

    async def scroll(self, delta_x: int, delta_y: int) -> dict[str, object]:
        page = await self._ensure_page()
        await page.mouse.wheel(delta_x, delta_y)
        return {"delta_x": delta_x, "delta_y": delta_y}

    async def go_back(self) -> dict[str, object]:
        page = await self._ensure_page()
        await page.go_back(wait_until="domcontentloaded", timeout=15_000)
        return {"url": str(page.url)}

    async def go_forward(self) -> dict[str, object]:
        page = await self._ensure_page()
        await page.go_forward(wait_until="domcontentloaded", timeout=15_000)
        return {"url": str(page.url)}

    async def screenshot(
        self, *, full_page: bool = False, max_dim: int | None = None
    ) -> dict[str, object]:
        page = await self._ensure_page()
        effective_max_dim = _resolve_max_dim(max_dim)
        raw = _downscale_png_bytes(
            await page.screenshot(type="png", full_page=full_page),
            effective_max_dim,
        )
        encoded = base64.b64encode(raw).decode("ascii")
        return {
            "media_type": "image/png",
            "data": encoded,
            "url": str(page.url),
        }

    async def stream_frames(self, *, quality: int = 65) -> AsyncIterator[dict[str, object]]:
        """Yield live CDP screencast JPEG frames while the caller consumes them."""
        page = await self._ensure_page()
        cdp = await page.context.new_cdp_session(page)
        frames: asyncio.Queue[dict[str, object]] = asyncio.Queue(maxsize=4)

        def on_frame(params: dict[str, Any]) -> None:
            session_id = params.get("sessionId")
            data = params.get("data")
            if session_id is not None:
                asyncio.create_task(cdp.send("Page.screencastFrameAck", {"sessionId": session_id}))
            if isinstance(data, str):
                if frames.full():
                    try:
                        frames.get_nowait()
                    except asyncio.QueueEmpty:
                        pass
                frames.put_nowait(
                    {
                        "media_type": "image/jpeg",
                        "data": data,
                        "url": str(page.url),
                    }
                )

        cdp.on("Page.screencastFrame", on_frame)
        await cdp.send(
            "Page.startScreencast",
            {"format": "jpeg", "quality": quality, "maxWidth": 1280, "maxHeight": 800},
        )
        try:
            yield await self.screenshot()
            while True:
                yield await frames.get()
        finally:
            try:
                await cdp.send("Page.stopScreencast")
            finally:
                await cdp.detach()

    async def aclose(self) -> None:
        if self._browser is not None:
            await self._browser.close()
            self._browser = None
        if self._playwright is not None:
            await self._playwright.stop()
            self._playwright = None
        self._page = None

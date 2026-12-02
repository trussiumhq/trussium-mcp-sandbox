"""Playwright browser computer-use session abstraction."""

from __future__ import annotations

import base64
from typing import Any, Protocol, runtime_checkable


class BrowserError(Exception):
    """Raised when a browser action cannot be executed safely."""


@runtime_checkable
class BrowserSession(Protocol):
    """Protocol implemented by browser automation backends."""

    async def navigate(self, url: str) -> dict[str, object]: ...
    async def click(self, selector: str) -> dict[str, object]: ...
    async def type_text(self, selector: str, text: str) -> dict[str, object]: ...
    async def scroll(self, delta_x: int, delta_y: int) -> dict[str, object]: ...
    async def screenshot(self, *, full_page: bool = False) -> dict[str, object]: ...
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
            from playwright.async_api import async_playwright  # type: ignore[import-not-found]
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

    async def type_text(self, selector: str, text: str) -> dict[str, object]:
        page = await self._ensure_page()
        await page.fill(selector, text, timeout=10_000)
        return {"typed": selector, "length": len(text)}

    async def scroll(self, delta_x: int, delta_y: int) -> dict[str, object]:
        page = await self._ensure_page()
        await page.mouse.wheel(delta_x, delta_y)
        return {"delta_x": delta_x, "delta_y": delta_y}

    async def screenshot(self, *, full_page: bool = False) -> dict[str, object]:
        page = await self._ensure_page()
        raw = await page.screenshot(type="png", full_page=full_page)
        encoded = base64.b64encode(raw).decode("ascii")
        return {
            "media_type": "image/png",
            "data": encoded,
            "url": str(page.url),
        }

    async def aclose(self) -> None:
        if self._browser is not None:
            await self._browser.close()
            self._browser = None
        if self._playwright is not None:
            await self._playwright.stop()
            self._playwright = None
        self._page = None

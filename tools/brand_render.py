"""Rasterize an SVG to a transparent RGBA image with an installed headless Chromium."""
import base64
import io
import os
from contextlib import contextmanager
from pathlib import Path

from PIL import Image
from playwright.sync_api import sync_playwright


def _chromium() -> str:
    if os.environ.get("CHROMIUM"):
        return os.environ["CHROMIUM"]
    cache = Path.home() / ".cache/ms-playwright"
    found = sorted(cache.glob("chromium_headless_shell-*/*/chrome-headless-shell"))
    if not found:
        raise SystemExit("no headless Chromium found; set CHROMIUM to its path")
    return str(found[-1])


@contextmanager
def renderer():
    with sync_playwright() as p:
        browser = p.chromium.launch(executable_path=_chromium())
        page = browser.new_page()

        def render(svg: str, width: int, height: int) -> Image.Image:
            page.set_viewport_size({"width": width, "height": height})
            data = base64.b64encode(svg.encode()).decode()
            page.set_content(
                f'<body style="margin:0"><img src="data:image/svg+xml;base64,{data}" '
                f'style="display:block;width:{width}px;height:{height}px">'
            )
            page.wait_for_function("document.images[0].complete")
            shot = page.screenshot(omit_background=True)
            return Image.open(io.BytesIO(shot)).convert("RGBA")

        yield render
        browser.close()

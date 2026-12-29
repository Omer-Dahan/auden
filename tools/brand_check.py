#!/usr/bin/env python3
"""Check the brand SVGs against their sources.

Usage: python3 tools/brand_check.py <branding-dir> [preview-dir]
The mark is compared with the clean icon source on white at half size; the wordmark letters
with the wordmark PNGs, leaving out the columns of the d, where the PNGs still
show the old outlined art. A pixel is "off" when any premultiplied RGBA channel
differs by more than PIXEL_LIMIT (of 255). The source art has soft edges a few
pixels wide while the vectors are crisp, so thin off rims are expected: at most
MAX_OFF % of pixels may be off, and at most MAX_SOLID % may sit in a solid
BLOCK x BLOCK off patch, which is what a missing shape or wrong colour would
produce.

The light PNG carries an opaque white rim around its letters, invisible on white
but a halo on any off-white page. The SVG leaves it out, so the light pair is
compared as it looks on a white page.
"""
import re
import sys
from pathlib import Path

import numpy as np
from numpy.lib.stride_tricks import sliding_window_view
from PIL import Image

from brand_render import renderer

PIXEL_LIMIT = 48
MAX_OFF = 2.0
BLOCK = 5
MAX_SOLID = 0.01
SIZE = (2348, 848)
D_SPAN = (925, 1445)  # columns of the d in the wordmarks
BRAND = Path(__file__).resolve().parent.parent / "assets/brand"


def premultiplied(im):
    a = np.asarray(im.convert("RGBA"), dtype=float)
    a[..., :3] *= a[..., 3:] / 255
    return a


def compare(name, got, want, keep=slice(None)):
    """Print the error of got against want and return whether it passes."""
    diff = np.abs(premultiplied(got) - premultiplied(want))[:, keep]
    mask = diff.max(-1) > PIXEL_LIMIT
    off = mask.mean() * 100
    solid = sliding_window_view(mask, (BLOCK, BLOCK)).all((-1, -2)).mean() * 100
    ok = off <= MAX_OFF and solid <= MAX_SOLID
    print(f"{name}: pixel threshold {PIXEL_LIMIT}/255, allowed off {MAX_OFF}%, "
          f"measured {off:.3f}%; solid {BLOCK}x{BLOCK} patches allowed {MAX_SOLID}%, "
          f"measured {solid:.4f}% (mean diff {diff.mean():.2f}/255) "
          f"{'MATCH' if ok else 'MISMATCH'}")
    return ok


def main():
    src = Path(sys.argv[1])
    preview = Path(sys.argv[2]) if len(sys.argv) > 2 else None
    results = []
    with renderer() as render:
        def show(name, im, background):
            if preview:
                canvas = Image.new("RGBA", im.size, background)
                canvas.alpha_composite(im)
                canvas.save(preview / f"{name}.png")

        mark = (BRAND / "auden-mark.svg").read_text()
        x, y, side, _ = map(int, re.search(r'viewBox="([^"]+)"', mark)[1].split())
        source = Image.open(src / "auden-icon-clean-source.jpg").convert("RGBA")
        placed = Image.new("RGBA", source.size, "white")
        got = render(mark, side, side)
        placed.alpha_composite(got, (x, y))
        # at half size: the soft edge of the 3464 px source is wider than a BLOCK
        results.append(compare("auden-mark", placed.reduce(2), source.reduce(2)))
        for suffix, background in [("light", "#f3f3f3"), ("dark", "#1c1c1c")]:
            show(f"auden-mark-{suffix}", got, background)

        columns = np.r_[0:D_SPAN[0], D_SPAN[1]:SIZE[0]]
        for name, background in [("auden-wordmark", "#1c1c1c"), ("auden-wordmark-light", "#f3f3f3")]:
            got = render((BRAND / f"{name}.svg").read_text(), *SIZE)
            want = Image.open(src / f"{name}.png")
            assert want.size == SIZE, want.size
            seen = [got, want.convert("RGBA")]
            if name.endswith("-light"):
                white = Image.new("RGBA", SIZE, "white")
                seen = [Image.alpha_composite(white, im) for im in seen]
            results.append(compare(f"{name} letters", *seen, keep=columns))
            show(name, got, background)

        for size in (16, 32):
            icon = Image.open(BRAND / f"icons/auden-{size}.png").convert("RGBA")
            for suffix, background in [("light", "#f3f3f3"), ("dark", "#1c1c1c")]:
                show(f"icon-{size}-{suffix}", icon.resize((size * 8, size * 8), Image.NEAREST),
                     background)
    sys.exit(not all(results))


if __name__ == "__main__":
    main()

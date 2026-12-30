#!/usr/bin/env python3
"""One-off: trace the Auden logo art into SVG paths and render the icon set.

The mark (the d with three bars) comes from the clean icon source and has no
outline. The wordmark letters come from the logo PNGs, whose outlined d is
replaced by the mark.

Usage: python3 -B tools/brand_trace.py <branding-dir>   (needs numpy, Pillow, playwright)
"""
import io
import struct
import sys
from pathlib import Path

import numpy as np
from PIL import Image

from brand_render import renderer

OUT = Path(__file__).resolve().parent.parent / "assets/brand"
CROP = (558, 1142, 2906, 1990)  # wordmark area inside the 3464 px original
ICON_SIZES = [16, 24, 32, 48, 64, 128, 256, 512]
ICO_SIZES = [16, 24, 32, 48, 64, 128, 256]
MIN_AREA = 150  # smaller loops are specks left in the source art
FIT_ERROR = 1.0

# Marching squares: cell corners are bits 1,2,4,8 (clockwise from top left),
# edges are 0 top, 1 right, 2 bottom, 3 left.
CASES = {1: [(3, 0)], 2: [(0, 1)], 3: [(3, 1)], 4: [(1, 2)], 5: [(3, 0), (1, 2)],
         6: [(0, 2)], 7: [(3, 2)], 8: [(2, 3)], 9: [(0, 2)], 10: [(0, 1), (2, 3)],
         11: [(1, 2)], 12: [(1, 3)], 13: [(0, 1)], 14: [(3, 0)]}


def contours(field, level=0.5):
    f = np.pad(field, 1)
    b = (f > level).astype(np.uint8)
    code = b[:-1, :-1] | b[:-1, 1:] << 1 | b[1:, 1:] << 2 | b[1:, :-1] << 3
    links, points = {}, {}

    def edge(y, x, e):
        key = [(y, x, 0), (y, x + 1, 1), (y + 1, x, 0), (y, x, 1)][e]
        if key not in points:
            ky, kx, vertical = key
            y2, x2 = ky + vertical, kx + 1 - vertical
            t = (level - f[ky, kx]) / (f[y2, x2] - f[ky, kx])
            # -1 for the padding, +0.5 to move from pixel index to pixel centre
            points[key] = (kx + (x2 - kx) * t - 0.5, ky + (y2 - ky) * t - 0.5)
        return key

    for y, x in zip(*np.nonzero((code > 0) & (code < 15))):
        for a, c in CASES[int(code[y, x])]:
            ka, kc = edge(int(y), int(x), a), edge(int(y), int(x), c)
            links.setdefault(ka, []).append(kc)
            links.setdefault(kc, []).append(ka)

    seen, loops = set(), []
    for start in links:
        if start in seen:
            continue
        loop, prev, cur = [], None, start
        while cur not in seen:
            seen.add(cur)
            loop.append(points[cur])
            a, c = links[cur]
            prev, cur = cur, c if a == prev else a
        p = np.array(loop)
        x, y = p[:, 0], p[:, 1]
        if abs(x @ np.roll(y, -1) - y @ np.roll(x, -1)) / 2 >= MIN_AREA:
            loops.append(p)
    return loops


def unit(v):
    return v / (np.linalg.norm(v) or 1)


def bezier(c, t):
    s = 1 - t
    return (np.outer(s**3, c[0]) + np.outer(3 * s * s * t, c[1])
            + np.outer(3 * s * t * t, c[2]) + np.outer(t**3, c[3]))


def fit(p, t1, t2):
    """Schneider's least-squares cubic fit, splitting at the worst point."""
    a, d = p[0], p[-1]
    chord = d - a
    length = np.linalg.norm(chord)
    if length and len(p) > 2:
        off = np.abs(chord[0] * (p[:, 1] - a[1]) - chord[1] * (p[:, 0] - a[0])) / length
        if off.max() < FIT_ERROR * 0.8:
            return [("L", d)]
    if len(p) < 4:
        return [("L", q) for q in p[1:]]
    t = np.r_[0, np.cumsum(np.linalg.norm(np.diff(p, axis=0), axis=1))]
    t /= t[-1]
    s = 1 - t
    a1, a2 = np.outer(3 * s * s * t, t1), np.outer(3 * s * t * t, t2)
    rest = p - bezier([a, a, d, d], t)
    m = np.array([[(a1 * a1).sum(), (a1 * a2).sum()], [(a1 * a2).sum(), (a2 * a2).sum()]])
    alpha = np.linalg.lstsq(m, [(a1 * rest).sum(), (a2 * rest).sum()], rcond=None)[0]
    if (alpha <= 0).any() or (alpha > length * 1.5).any():
        alpha = [length / 3, length / 3]
    c = [a, a + t1 * alpha[0], d + t2 * alpha[1], d]
    err = np.linalg.norm(bezier(c, t) - p, axis=1)
    worst = int(err.argmax())
    if err[worst] <= FIT_ERROR:
        return [("C", *c[1:])]
    k = min(max(worst, 2), len(p) - 3)
    mid = unit(p[k - 1] - p[k + 1])
    return fit(p[: k + 1], t1, mid) + fit(p[k:], -mid, t2)


def smooth(p, sigma=1.5):
    k = np.exp(-0.5 * (np.arange(-4, 5) / sigma) ** 2)
    k /= k.sum()
    if len(p) < 9:
        return p
    # point reflection at both ends keeps the end points (the corners) fixed
    q = np.vstack([2 * p[0] - p[4:0:-1], p, 2 * p[-1] - p[-2:-6:-1]])
    return np.stack([np.convolve(q[:, i], k, "valid") for i in (0, 1)], axis=1)


def corners(p, k=8, min_angle=32):
    a, b = p - np.roll(p, k, axis=0), np.roll(p, -k, axis=0) - p
    cos = (a * b).sum(1) / (np.linalg.norm(a, axis=1) * np.linalg.norm(b, axis=1) + 1e-9)
    angle = np.degrees(np.arccos(np.clip(cos, -1, 1)))
    found = []
    for i in np.argsort(-angle):
        if angle[i] < min_angle:
            break
        if all(min(abs(i - j), len(p) - abs(i - j)) > k for j in found):
            found.append(int(i))
    return sorted(found)


def loop_path(p):
    cut = corners(p) or [0]
    p = np.roll(p, -cut[0], axis=0)
    cut = [c - cut[0] for c in cut] + [len(p)]
    p = np.vstack([p, p[:1]])
    fmt = lambda q: f"{q[0]:.1f} {q[1]:.1f}"
    out = [f"M{fmt(p[0])}"]
    for i, j in zip(cut, cut[1:]):
        seg = smooth(p[i : j + 1])
        n = min(5, len(seg) - 1)
        for op, *q in fit(seg, unit(seg[n] - seg[0]), unit(seg[-1 - n] - seg[-1])):
            out.append(op + " ".join(map(fmt, q)))
    return "".join(out) + "Z"


def path(loops, fill, extra=""):
    d = "".join(map(loop_path, loops))
    return f'<path fill="{fill}" fill-rule="evenodd"{extra} d="{d}"/>'


def load(src, name, crop=None):
    im = Image.open(src / name).convert("RGBA")
    return np.asarray(im.crop(crop) if crop else im, dtype=float) / 255


def gradient(px, mask):
    """Fit a linear gradient to the d: direction by least squares, stops by median."""
    core = mask.copy()
    for _ in range(4):
        core &= (np.roll(core, 1, 0) & np.roll(core, -1, 0)
                 & np.roll(core, 1, 1) & np.roll(core, -1, 1))
    ys, xs = np.nonzero(core)
    rgb = px[ys, xs, :3]
    xy = np.stack([xs + 0.5, ys + 0.5], axis=1)
    design = np.c_[xy, np.ones(len(xy))]
    slope = np.linalg.lstsq(design, rgb, rcond=None)[0][:2]
    direction = np.linalg.svd(slope)[0][:, 0]
    t = xy @ direction
    lo, hi = t.min(), t.max()
    centre = xy.mean(0)
    start = centre + direction * (lo - centre @ direction)
    end = centre + direction * (hi - centre @ direction)
    stops = []
    for offset in np.linspace(0, 1, 11):
        near = np.abs((t - lo) / (hi - lo) - offset) < 0.03
        colour = np.round(np.median(rgb[near], axis=0) * 255).astype(int)
        stops.append(f'<stop offset="{offset:.1f}" stop-color="#{bytes(colour.tolist()).hex()}"/>')
    return (f'<linearGradient id="d" gradientUnits="userSpaceOnUse" x1="{start[0]:.1f}" '
            f'y1="{start[1]:.1f}" x2="{end[0]:.1f}" y2="{end[1]:.1f}">{"".join(stops)}'
            "</linearGradient>")


def svg(view, grad, *paths):
    x, y, w, h = view
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" '
            f'viewBox="{x} {y} {w} {h}">\n<title>auden</title>\n<defs>{grad}</defs>\n'
            + "\n".join(paths) + "\n</svg>\n")


def write_ico(path_, images):
    blobs = []
    for im in images:
        buf = io.BytesIO()
        im.save(buf, "PNG", optimize=True)
        blobs.append(buf.getvalue())
    offset = 6 + 16 * len(blobs)
    head = struct.pack("<HHH", 0, 1, len(blobs))
    for im, blob in zip(images, blobs):
        head += struct.pack("<BBBBHHII", im.width % 256, im.height % 256, 0, 0, 1, 32,
                            len(blob), offset)
        offset += len(blob)
    path_.write_bytes(head + b"".join(blobs))


def bounds(loops):
    points = np.concatenate(loops)
    return points.min(0), points.max(0)


def clean_mark(src):
    """Loops and gradient of the clean mark, in source pixel coordinates."""
    px = load(src, "auden-icon-clean-source.jpg")
    # coverage on a white background: the red channel of the art is close to 0
    coverage = np.clip((1 - px[..., :3].min(-1)) / 0.92, 0, 1)
    return contours(coverage), gradient(px, coverage > 0.8)


def main():
    src = Path(sys.argv[1])
    dark = load(src, "auden-logo-original.png", CROP)
    light = load(src, "auden-wordmark-light.png")
    height, width = dark.shape[:2]

    def layers(px):
        rgb, alpha = px[..., :3], px[..., 3]
        chroma = (rgb.max(-1) - rgb.min(-1)) * alpha
        return alpha, rgb.min(-1) * alpha, (1 - rgb.max(-1)) * alpha, chroma / 0.92

    alpha, white, _, colour = layers(dark)
    _, _, black, _ = layers(light)
    mark_loops, grad = clean_mark(src)

    # Where the outlined d sat: the mark takes its height and centre.
    (ox0, oy0), (ox1, oy1) = bounds(contours(colour))
    (x0, y0), (x1, y1) = bounds(mark_loops)
    scale = (oy1 - oy0) / (y1 - y0)
    dx = (ox0 + ox1) / 2 - scale * (x0 + x1) / 2
    dy = oy0 - scale * y0
    placed = path(mark_loops, "url(#d)",
                  f' transform="translate({dx:.2f} {dy:.2f}) scale({scale:.5f})"')

    def letters(loops):
        """Drop every loop of the old d: those inside its horizontal span."""
        return [p for p in loops
                if not (p[:, 0].min() > ox0 - 30 and p[:, 0].max() < ox1 + 30)]

    view = (0, 0, width, height)
    OUT.joinpath("auden-wordmark.svg").write_text(svg(
        view, grad, path(letters(contours(alpha)), "#000"),
        path(letters(contours(white)), "#fff"), placed))
    OUT.joinpath("auden-wordmark-light.svg").write_text(svg(
        view, grad, path(letters(contours(black)), "#000"), placed))

    side = int(np.ceil(max(x1 - x0, y1 - y0) * 1.005))
    mark = svg((round((x0 + x1 - side) / 2), round((y0 + y1 - side) / 2), side, side), grad,
               path(mark_loops, "url(#d)"))
    OUT.joinpath("auden-mark.svg").write_text(mark)

    with renderer() as render:
        # small sizes have a hand-hinted drawing on the pixel grid next to the icons
        icons = {}
        for s in ICON_SIZES:
            hinted = OUT / f"icons/auden-{s}.svg"
            icons[s] = render(hinted.read_text() if hinted.exists() else mark, s, s)
    for size, im in icons.items():
        im.save(OUT / f"icons/auden-{size}.png", optimize=True)
    write_ico(OUT / "icons/auden.ico", [icons[s] for s in ICO_SIZES])


if __name__ == "__main__":
    main()

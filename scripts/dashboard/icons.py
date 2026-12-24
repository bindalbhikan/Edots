"""Draws the eDots mark (dashboard/web/public/favicon.svg) as the PNG icons of the dashboard and its Chrome add-on.

    python scripts/dashboard/icons.py

Run it again after a change of the mark; the numbers below are the ones in favicon.svg.
"""
from pathlib import Path

from PIL import Image, ImageDraw

PUBLIC = Path(__file__).resolve().parents[2] / "dashboard" / "web" / "public"
BACK, INK = "#e8f7f0", "#007b57"
BOX, CORNER, STROKE, TURN = 64, 15, 6, 32
LINKS, LINK_CORNER = ((14, 11, 38, 53), (27, 11, 51, 53)), 11
FINE = 16                               # drawn this many times larger, then made small: smooth edges


def icon(size: int, full: bool = False) -> Image.Image:
    """The mark at size x size. full: the background to the edges and the mark smaller (Android cuts its own shape)."""
    s = max(size * 4, BOX * FINE) / BOX
    side, half = round(BOX * s), STROKE / 2
    ink = Image.new("L", (side, side), 0)
    for x0, y0, x1, y1 in LINKS:
        ring = Image.new("L", (side, side), 0)
        draw = ImageDraw.Draw(ring)
        draw.rounded_rectangle([(x0 - half) * s, (y0 - half) * s, (x1 + half) * s, (y1 + half) * s], (LINK_CORNER + half) * s, fill=255)
        draw.rounded_rectangle([(x0 + half) * s, (y0 + half) * s, (x1 - half) * s, (y1 - half) * s], (LINK_CORNER - half) * s, fill=0)
        ink.paste(255, mask=ring)
    ink = ink.rotate(-TURN, Image.Resampling.BICUBIC)
    if full:
        small = round(side * 0.8)
        smaller, ink = ink.resize((small, small), Image.Resampling.LANCZOS), Image.new("L", (side, side), 0)
        ink.paste(smaller, ((side - small) // 2, (side - small) // 2))
    shape = Image.new("L", (side, side), 255 if full else 0)
    if not full:
        ImageDraw.Draw(shape).rounded_rectangle([0, 0, side - 1, side - 1], CORNER * s, fill=255)
    out = Image.new("RGBA", (side, side), BACK)
    out.paste(INK, mask=ink)
    out.putalpha(shape)
    return out.resize((size, size), Image.Resampling.LANCZOS)


def main() -> None:
    for size in (16, 48, 128):
        icon(size).save(PUBLIC / "connect" / f"icon-{size}.png", optimize=True)
    for size in (192, 512):
        icon(size).save(PUBLIC / f"icon-{size}.png", optimize=True)
        icon(size, full=True).save(PUBLIC / f"icon-maskable-{size}.png", optimize=True)


if __name__ == "__main__":
    main()

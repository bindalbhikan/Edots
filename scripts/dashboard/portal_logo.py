"""Puts a portal's mark on its tile, so that the logo of every portal on the dashboard is one family: the same square, one
flat colour, only the mark (no words), in the middle, and the same size to the eye.

    python scripts/dashboard/portal_logo.py <mark.png, see-through around the mark> "#rrggbb" <portal id>

Writes dashboard/web/portals/<portal id>.png. The page rounds the corners (`.tile` in styles/kit.css).
"""
import sys
from pathlib import Path

from PIL import Image

OUT = Path(__file__).resolve().parents[2] / "dashboard" / "web" / "portals"
SIDE = 512
AREA, MOST = 0.36, 0.74                 # the box around the mark: its share of the tile, and its longest side


def tile(mark: Image.Image, ground: str) -> Image.Image:
    """Marks of any shape look equally large when the boxes around them cover the same area."""
    mark = mark.convert("RGBA")
    mark = mark.crop(mark.getchannel("A").point(lambda a: 255 if a > 8 else 0).getbbox())
    w, h = mark.size
    k = min((AREA * SIDE * SIDE / (w * h)) ** 0.5, MOST * SIDE / w, MOST * SIDE / h)
    mark = mark.resize((round(w * k), round(h * k)), Image.Resampling.LANCZOS)
    out = Image.new("RGBA", (SIDE, SIDE), ground)
    out.alpha_composite(mark, ((SIDE - mark.width) // 2, (SIDE - mark.height) // 2))
    return out.convert("RGB")


if __name__ == "__main__":
    source, colour, portal = sys.argv[1:]
    tile(Image.open(source), colour).save(OUT / f"{portal}.png", optimize=True)

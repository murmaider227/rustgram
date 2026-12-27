#!/usr/bin/env python3
"""Puts the raw showcase pictures into a frame for the repository page.

    python3 tools/showcase/frame.py [raw folder] [output folder]

Every `<name>.png` of the raw folder (`target/showcase`) becomes `<name>.webp` in `assets/screenshots`: rounded
corners, a hairline border and a soft shadow on a transparent ground, so it looks right on GitHub's light and dark
page. `main` and `night` together become `hero.webp`, the wide picture for the top of the page.

Needs Pillow, no network. The same input gives the same picture.
"""

import sys
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent.parent
# The page shows a picture about 860 px wide; twice that stays sharp on dense screens.
WINDOW_WIDTH = 1720
MARGIN = 60
SHADOW_BLUR = 22
SHADOW_DROP = 14
SHADOW_ALPHA = 105
CORNER = 20
MAX_BYTES = 700_000
WINDOWS = ["main", "night", "channel", "media_viewer", "panel", "call", "settings"]


def rounded_mask(size, radius):
    """An antialiased rounded rectangle, drawn four times larger and scaled down."""
    big = Image.new("L", (size[0] * 4, size[1] * 4), 0)
    ImageDraw.Draw(big).rounded_rectangle((0, 0, big.width - 1, big.height - 1), radius * 4, fill=255)
    return big.resize(size, Image.LANCZOS)


def window(path, width):
    """The picture scaled to `width`, with rounded corners and a hairline that shows on both pages."""
    picture = Image.open(path).convert("RGB")
    size = (width, round(picture.height * width / picture.width))
    picture = picture.resize(size, Image.LANCZOS)
    mask = rounded_mask(size, CORNER)
    inner = Image.new("L", size, 0)
    inner.paste(rounded_mask((size[0] - 4, size[1] - 4), CORNER - 2), (2, 2))
    line = ImageChops.subtract(mask, inner).point(lambda v: v * 2 // 5)
    picture.paste((128, 134, 142), (0, 0), line)
    picture.putalpha(mask)
    return picture


def place(canvas, picture, position):
    """Lays `picture` with its shadow on `canvas`."""
    shadow = Image.new("L", canvas.size, 0)
    shadow.paste(picture.getchannel("A"), (position[0], position[1] + SHADOW_DROP))
    shadow = shadow.filter(ImageFilter.GaussianBlur(SHADOW_BLUR)).point(lambda v: v * SHADOW_ALPHA // 255)
    dark = Image.new("RGBA", canvas.size, (10, 14, 20, 0))
    dark.putalpha(shadow)
    canvas.alpha_composite(dark)
    canvas.alpha_composite(picture, position)


def framed(path):
    picture = window(path, WINDOW_WIDTH)
    canvas = Image.new("RGBA", (picture.width + 2 * MARGIN, picture.height + 2 * MARGIN), (0, 0, 0, 0))
    place(canvas, picture, (MARGIN, MARGIN - SHADOW_DROP // 2))
    return canvas


def hero(day, night):
    """The day window in front, the night window behind it, up and to the right."""
    front, back = window(day, WINDOW_WIDTH), window(night, WINDOW_WIDTH)
    shift_x, shift_y = 620, 150
    canvas = Image.new(
        "RGBA", (front.width + shift_x + 2 * MARGIN, front.height + shift_y + 2 * MARGIN), (0, 0, 0, 0)
    )
    place(canvas, back, (MARGIN + shift_x, MARGIN - SHADOW_DROP // 2))
    place(canvas, front, (MARGIN, MARGIN + shift_y - SHADOW_DROP // 2))
    return canvas


def save(picture, path):
    """WebP as good as fits into `MAX_BYTES`."""
    for quality in (92, 88, 84, 80, 75, 70):
        picture.save(path, "WEBP", quality=quality, method=6, use_sharp_yuv=True)
        if path.stat().st_size <= MAX_BYTES:
            print(f"{path.name}: {picture.width}x{picture.height}, {path.stat().st_size // 1000} KB, quality {quality}")
            return
    sys.exit(f"{path} stays over {MAX_BYTES} bytes")


def main():
    raw = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "target" / "showcase"
    out = Path(sys.argv[2]) if len(sys.argv) > 2 else ROOT / "assets" / "screenshots"
    out.mkdir(parents=True, exist_ok=True)
    for name in WINDOWS:
        source = raw / f"{name}.png"
        if source.exists():
            save(framed(source), out / f"{name}.webp")
        else:
            sys.exit(f"{source} is missing: run tools/showcase/make.py")
    save(hero(raw / "main.png", raw / "night.png"), out / "hero.webp")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Draws next-term.svg's design as PNGs (no SVG renderer needed): the
1024 px master the macOS app bundle is made from, and a 256 px one for
Linux desktops that don't read SVG icons. Needs Pillow.

    python3 assets/icons/make-png.py
"""
from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent
SCALE = 2  # Drawn 2x larger, then shrunk: smooth edges.


def draw(size: int) -> Image.Image:
    big = 1024 * SCALE
    s = lambda v: int(v * SCALE)
    # Background: a vertical gradient, in a rounded square.
    top, bottom = (0x2A, 0x2F, 0x45), (0x14, 0x15, 0x1D)
    column = Image.new("RGBA", (1, 256))
    for y in range(256):
        t = y / 255
        column.putpixel((0, y), tuple(round(a + (b - a) * t) for a, b in zip(top, bottom)) + (255,))
    gradient = column.resize((big, big), Image.BILINEAR)
    mask = Image.new("L", (big, big), 0)
    ImageDraw.Draw(mask).rounded_rectangle([s(64), s(64), s(960), s(960)], radius=s(200), fill=255)
    image = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    image.paste(gradient, (0, 0), mask)
    pen = ImageDraw.Draw(image)
    pen.rounded_rectangle([s(64), s(64), s(960), s(960)], radius=s(200), outline="#3b4261", width=s(12))
    # The prompt: a chevron with round ends and joint.
    points = [(s(300), s(360)), (s(470), s(512)), (s(300), s(664))]
    width = s(90)
    pen.line(points, fill="#7aa2f7", width=width, joint="curve")
    for x, y in points:
        pen.ellipse([x - width / 2, y - width / 2, x + width / 2, y + width / 2], fill="#7aa2f7")
    # The cursor.
    pen.rounded_rectangle([s(540), s(620), s(760), s(700)], radius=s(24), fill="#9ece6a")
    return image.resize((size, size), Image.LANCZOS)


if __name__ == "__main__":
    for size in (1024, 256):
        draw(size).save(HERE / f"next-term-{size}.png")
        print(f"wrote next-term-{size}.png")

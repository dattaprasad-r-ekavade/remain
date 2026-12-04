"""Draw the remain gauge icon as PNG + ICO. No external artwork."""
from __future__ import annotations

import math
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent
SIZE = 512
TEAL = (62, 224, 176, 255)
TRACK = (42, 51, 64, 255)
TILE = (20, 24, 32, 255)
HIGHLIGHT = (48, 56, 70, 255)


def rounded_mask(size: int, radius: int, pad: int) -> Image.Image:
    m = Image.new("L", (size, size), 0)
    d = ImageDraw.Draw(m)
    d.rounded_rectangle(
        [pad, pad, size - 1 - pad, size - 1 - pad],
        radius=radius,
        fill=255,
    )
    return m


def main() -> None:
    im = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    pad = 18
    radius = int(SIZE * 0.22)
    body = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    d = ImageDraw.Draw(body)
    d.rounded_rectangle(
        [pad, pad, SIZE - 1 - pad, SIZE - 1 - pad],
        radius=radius,
        fill=TILE,
    )
    # soft top highlight
    hi = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    hd = ImageDraw.Draw(hi)
    hd.rounded_rectangle(
        [pad + 8, pad + 8, SIZE - 1 - pad - 8, pad + SIZE * 0.42],
        radius=int(radius * 0.7),
        fill=HIGHLIGHT,
    )
    hi = hi.filter(ImageFilter.GaussianBlur(18))
    body = Image.alpha_composite(body, hi)

    cx = cy = SIZE / 2
    outer_r = SIZE * 0.31
    width = SIZE * 0.09
    inner_r = outer_r - width
    bbox = [cx - outer_r, cy - outer_r, cx + outer_r, cy + outer_r]
    ring = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    rd = ImageDraw.Draw(ring)
    rd.ellipse(bbox, outline=TRACK, width=int(width))
    leftover = 0.72
    start = -90.0
    end = start + leftover * 360.0
    rd.arc(bbox, start=start, end=end, fill=TEAL, width=int(width))

    def cap(angle_deg: float) -> None:
        a = math.radians(angle_deg)
        x = cx + math.cos(a) * (outer_r - width / 2)
        y = cy + math.sin(a) * (outer_r - width / 2)
        r = width / 2
        rd.ellipse([x - r, y - r, x + r, y + r], fill=TEAL)

    cap(start)
    cap(end)
    body = Image.alpha_composite(body, ring)

    mask = rounded_mask(SIZE, radius, pad)
    out = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    out.paste(body, (0, 0))
    out.putalpha(mask)

    png = ROOT / "icon.png"
    ico = ROOT / "icon.ico"
    small = out.resize((256, 256), Image.Resampling.LANCZOS)
    small.save(png, "PNG")
    small.save(
        ico,
        sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (256, 256)],
    )
    print("wrote", png, png.stat().st_size)
    print("wrote", ico, ico.stat().st_size)


if __name__ == "__main__":
    main()

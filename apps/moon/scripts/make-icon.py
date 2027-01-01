"""Moon's app icon: the earthrise of its backdrop, a lit crescent over the moon's own horizon.

Writes, in apps/moon/assets/icon/: moon-1024.png and moon.ico.

    python apps/moon/scripts/make-icon.py

The tile, the dot print and the sizes are the kit's (kit/scripts/app_icon.py).
Needs Pillow and NumPy.
"""

import sys
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "kit" / "scripts"))
from app_icon import bell, fbm, mix, smooth, stars, write  # noqa: E402

OUT = Path(__file__).resolve().parents[1] / "assets" / "icon"

TEAL, SILVER = (112, 176, 168), (236, 248, 245)
STARS = stars(11, 9, lambda x, y: y > 0.2 or np.hypot(x, y + 0.2) < 0.64)
CRATERS = [
    (-0.52, 0.66, 0.17), (0.12, 0.60, 0.12), (0.55, 0.74, 0.20),
    (-0.08, 0.84, 0.17), (-0.24, 0.50, 0.07), (0.38, 0.50, 0.06), (-0.75, 0.84, 0.10),
]  # fmt: skip


def art(x, y, small):
    # Earth, lit from the upper left.
    ex, ey, r = (0.05, -0.20, 0.56) if small else (0.05, -0.21, 0.52)
    dx, dy = (x - ex) / r, (y - ey) / r
    d = np.hypot(dx, dy)
    edge = 0.02 if small else 0.008
    disc = smooth(1 + edge, 1 - edge, d)
    z = np.sqrt(np.clip(1 - d * d, 0, 1))
    sun = -0.70 * dx - 0.56 * dy - 0.42 * z
    day = smooth(-0.04, 0.22 if small else 0.34, sun)
    warp = fbm(dx * 2 + 3, dy * 2, 21) - 0.5
    cloud = smooth(0.42, 0.62, fbm(dx * 2.1 + warp * 1.6, dy * 4.2 + warp + dx, 25, 5))
    face = day * (0.96 if small else 0.58 + 0.50 * cloud)
    earth = disc * np.maximum(face, 0.05)
    air = 0.42 * np.exp(-np.clip(d - 1, 0, 9) * 8) * (d > 1) * smooth(-0.1, 0.9, (-dx - dy) / 1.4)
    # The ground: a curved horizon, its craters flattened by the low view.
    top = 0.36 + 0.22 * x * x + (0 if small else 0.018 * (fbm(x * 7, x * 0 + 1.0, 31) - 0.5))
    down = y - top
    soft = 0.03 if small else 0.006
    ground = smooth(-soft, soft, down)
    soil = 0.86 * np.exp(-np.clip(down, 0, 9) * (1.9 if small else 2.3))
    if not small:
        soil = soil * (0.62 + 0.62 * fbm(x * 9, y * 17, 41))
        for cx, cy, cr in CRATERS:
            q = np.hypot((x - cx) / cr, (y - cy) / (cr * 0.36))
            tilt = np.clip(((x - cx) + (y - cy) * 1.4) / cr, -1, 1)
            soil = np.where(q < 1, soil * (0.46 + 0.55 * tilt), soil)
            soil = np.maximum(soil, 0.95 * bell(q - 1.0, 0.13) * smooth(-0.7, 0.8, -tilt) * (down > 0.02))
    light = np.where(ground > 0.5, soil * ground, np.maximum(earth, air) * (1 - ground))
    if not small:
        for sx, sy, p in STARS:
            light = np.maximum(light, p * (np.hypot(x - sx, y - sy) < 0.010))
    hue = mix(TEAL, SILVER, np.clip(light * 1.15 - 0.30, 0, 1))
    shade = 1 - 0.55 * np.maximum(disc * (1 - ground), ground)
    return light, hue, shade, np.zeros_like(x)


if __name__ == "__main__":
    write(art, OUT, "moon")

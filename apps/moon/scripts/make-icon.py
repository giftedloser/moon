"""Moon's app icon, drawn in Orbit's style: the same rounded tile, and a
dithered crescent where Orbit has its dithered planet, under a few stars.

Writes apps/moon/assets/icon/moon-1024.png and apps/moon/assets/icon/moon.ico (16 to 256 px).

    python apps/moon/scripts/make-icon.py

Needs Pillow and NumPy.
"""

from pathlib import Path

import numpy as np
from PIL import Image, ImageFilter

OUT = Path(__file__).resolve().parent.parent / "assets" / "icon"
S = 2048  # drawn at twice the size, then reduced for clean edges
K = S / 1024  # 1024-pixel units to drawing pixels

# Moon's palette: the accent teal, a pale silver for the brightest light.
TEAL = np.array([0x8A, 0xBE, 0xB9], float)
SILVER = np.array([0xE8, 0xF3, 0xF1], float)
DEEP_TEAL = np.array([0x3E, 0x6E, 0x6A], float)

BAYER = np.array(
    [
        [0, 32, 8, 40, 2, 34, 10, 42],
        [48, 16, 56, 24, 50, 18, 58, 26],
        [12, 44, 4, 36, 14, 46, 6, 38],
        [60, 28, 52, 20, 62, 30, 54, 22],
        [3, 35, 11, 43, 1, 33, 9, 41],
        [51, 19, 59, 27, 49, 17, 57, 25],
        [15, 47, 7, 39, 13, 45, 5, 37],
        [63, 31, 55, 23, 61, 29, 53, 21],
    ],
    float,
) / 64.0


def smooth(e0, e1, x):
    t = np.clip((x - e0) / (e1 - e0), 0.0, 1.0)
    return t * t * (3 - 2 * t)


def value_noise(x, y, seed):
    """Smooth noise in 0..1 from a hashed lattice (deterministic)."""
    ix, iy = np.floor(x).astype(np.int64), np.floor(y).astype(np.int64)
    fx, fy = x - ix, y - iy
    fx, fy = fx * fx * (3 - 2 * fx), fy * fy * (3 - 2 * fy)

    def h(a, b):
        v = (a * 374761393 + b * 668265263 + seed * 1442695041) & 0xFFFFFFFF
        v = ((v ^ (v >> 13)) * 1274126177) & 0xFFFFFFFF
        return (v & 0xFFFF) / 65535.0

    a, b = h(ix, iy), h(ix + 1, iy)
    c, d = h(ix, iy + 1), h(ix + 1, iy + 1)
    return (a * (1 - fx) + b * fx) * (1 - fy) + (c * (1 - fx) + d * fx) * fy


def fbm(x, y, seed, octaves=4):
    total, amp, norm, f = 0.0, 1.0, 0.0, 1.0
    for o in range(octaves):
        total = total + amp * value_noise(x * f, y * f, seed + o)
        norm += amp
        amp *= 0.5
        f *= 2.0
    return total / norm


def tile_mask(xx, yy):
    """Orbit's tile: a superellipse (n = 4) from 100 to 923 px, antialiased."""
    c, half = 511.5 * K, 412.0 * K
    nx, ny = np.abs(xx - c) / half, np.abs(yy - c) / half
    r = (nx**4 + ny**4) ** 0.25
    # About one drawing pixel of soft edge.
    return np.clip((1.0 - r) * half / 1.5, 0.0, 1.0)


# Windows shows .ico files edge to edge, so the tile fills them as it fills
# Orbit's: about 94% of the frame (8 px of margin at 256), not the 80% of
# the 1024 master, which looked a size smaller beside Orbit on the desktop.
ICO_CROP = (72, 72, 951, 951)


def save_ico(icon, path):
    framed = icon.crop(ICO_CROP)
    sizes = [16, 24, 32, 48, 64, 128, 256]
    framed.save(path, sizes=[(s, s) for s in sizes])


def main():
    yy, xx = np.mgrid[0:S, 0:S].astype(float)
    tile = tile_mask(xx, yy)

    # Tile: Orbit's soft dark gradient, a touch cooler, with a faint top light.
    t = (yy / S - 0.1) / 0.8
    top, bottom = np.array([27, 28, 32], float), np.array([11, 12, 15], float)
    rgb = top[None, None] * (1 - t[..., None]) + bottom[None, None] * t[..., None]
    rgb += 6 * np.exp(-(((yy - 140 * K) / (140 * K)) ** 2))[..., None]

    # The moon: cropped by the tile's right edge, as Orbit's planet is by its
    # left; sunlight from the upper left makes a crescent facing the open side.
    mcx, mcy, mr = 660 * K, 540 * K, 400 * K
    dx, dy = (xx - mcx) / mr, (yy - mcy) / mr
    r2 = dx * dx + dy * dy
    disc = r2 < 1.0
    z = np.sqrt(np.clip(1 - r2, 0, 1))
    sun = np.array([-0.82, -0.40, -0.28])
    sun /= np.linalg.norm(sun)
    lam = np.clip(dx * sun[0] + dy * sun[1] + z * sun[2], 0, 1)

    terrain = fbm(dx * 3.2 + 4.0, dy * 3.2, 7)
    albedo = 0.82 + 0.20 * terrain
    seas = smooth(0.50, 0.64, fbm(dx * 1.5 + 9.0, dy * 1.5 - 2.0, 21, 3))
    albedo -= 0.32 * seas
    for cx, cy, size in [
        (-0.62, -0.36, 0.17),
        (-0.78, 0.14, 0.12),
        (-0.46, -0.68, 0.10),
        (-0.58, 0.48, 0.085),
    ]:
        u, v = (dx - cx) / (size * 0.82), (dy - cy) / size
        d = np.sqrt(u * u + v * v)
        basin = smooth(1.0, 0.55, d)
        rim = smooth(0.72, 0.96, d) * smooth(1.18, 0.98, d)
        catch = np.clip(u * sun[0] + v * sun[1], 0, None)
        albedo += rim * (0.06 + 0.30 * catch) - 0.30 * basin
    light = np.where(disc, np.clip(lam**0.55 * albedo * 1.5, 0, 1), 0.0)

    # The night side: the whole disc a shade darker than the tile (the lit
    # dots go on top), with a faint rim.
    rgb = np.where(disc[..., None], rgb * 0.70, rgb)
    rim_glow = np.exp(-((np.sqrt(r2) - 1.0) / 0.012) ** 2) * (dx > -0.2)
    rgb += (rim_glow * 10)[..., None] * (TEAL / 255)[None, None]

    # Dots: Orbit's square print, on its fine 7.5 px grid (in 1024 units).
    pitch, dot = 7.5 * K, 5.6 * K
    gx, gy = np.floor(xx / pitch), np.floor(yy / pitch)
    cxs, cys = (gx + 0.5) * pitch, (gy + 0.5) * pitch
    inside_dot = (np.abs(xx - cxs) < dot / 2) & (np.abs(yy - cys) < dot / 2)
    # Light sampled at each dot's centre so a dot is all on or all off.
    sdx, sdy = (cxs - mcx) / mr, (cys - mcy) / mr
    cell_disc = sdx * sdx + sdy * sdy < 1.0
    cell_light = np.zeros_like(light)
    # Map each pixel to the light at its cell centre (nearest pixel).
    ci = np.clip(cys.astype(int), 0, S - 1)
    cj = np.clip(cxs.astype(int), 0, S - 1)
    cell_light = light[ci, cj]
    th = BAYER[(gy % 8).astype(int), (gx % 8).astype(int)]
    on = inside_dot & cell_disc & (cell_light > th * 0.92 + 0.02)
    tone = np.clip(cell_light, 0, 1)[..., None]
    dot_col = DEEP_TEAL * (1 - tone) + (TEAL * 0.55 + SILVER * 0.45) * tone
    dot_col = np.where(tone > 0.75, dot_col * 0.6 + SILVER * 0.4, dot_col)
    rgb = np.where(on[..., None], dot_col, rgb)

    # A few faint stars in the open sky, printed as single dots, as the
    # backdrop has them. The moon alone: no orbit line, so it reads as the
    # moon and not as Orbit's planet.
    for sx, sy, tone in [
        (205, 230, 0.75),
        (318, 168, 0.5),
        (176, 452, 0.6),
        (262, 705, 0.45),
        (405, 300, 0.4),
        (150, 820, 0.55),
        (470, 140, 0.35),
    ]:
        cxp = (np.floor(sx * K / pitch) + 0.5) * pitch
        cyp = (np.floor(sy * K / pitch) + 0.5) * pitch
        star = (np.abs(xx - cxp) < dot / 2) & (np.abs(yy - cyp) < dot / 2)
        rgb = np.where(star[..., None], (TEAL * 0.6 + SILVER * 0.4) * tone, rgb)
    rgb = np.clip(rgb, 0, 255)
    alpha = tile * 255

    # Orbit's soft shadow just outside the tile.
    shadow = Image.fromarray((tile * 255).astype(np.uint8)).filter(
        ImageFilter.GaussianBlur(18 * K)
    )
    sh = np.array(shadow, float) / 255 * 70
    out_a = np.maximum(alpha, sh)
    out_rgb = np.where(alpha[..., None] > 0, rgb, 0)

    img = np.dstack([out_rgb, out_a]).astype(np.uint8)
    big = Image.fromarray(img, "RGBA")
    icon = big.resize((1024, 1024), Image.LANCZOS)
    icon.save(OUT / "moon-1024.png")
    save_ico(icon, OUT / "moon.ico")
    print(f"wrote {OUT / 'moon-1024.png'} and {OUT / 'moon.ico'}")


if __name__ == "__main__":
    main()

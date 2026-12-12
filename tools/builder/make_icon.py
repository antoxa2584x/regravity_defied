#!/usr/bin/env python3
"""Generate regravity-builder's app icon from the game artwork (assets/icon.jpg).

The pixel-art wheelie bike is cropped to its bounding box, snapped back to its
pixel grid, scaled with nearest-neighbour (crisp pixels), and placed on a rounded
tile in the game's track green. Writes assets/app_icon.ico (embedded in the .exe)
and assets/app_icon.png (window icon + header logo). Needs Pillow; the outputs
are committed, so this only runs when the artwork changes.
"""
import os
from PIL import Image, ImageDraw

HERE = os.path.dirname(os.path.abspath(__file__))
SRC = os.path.join(HERE, "..", "..", "assets", "icon.jpg")
OUT = os.path.join(HERE, "assets")

TILE_GREEN = (32, 176, 64)      # close to the game's COLOR(4, 22, 8) track green
TILE_EDGE = (16, 112, 40)
SIZE = 256


def bike_sprite():
    src = Image.open(SRC).convert("L")
    # Crop to the non-white area, then recover the original pixel grid: the
    # source is upscaled (and JPEG-blurred) pixel art. Try each cell size, sample
    # the cell centres, scale back up, and keep the size that reproduces the
    # source best.
    bbox = src.point(lambda v: 255 if v < 235 else 0).getbbox()
    art = src.crop(bbox)
    w, h = art.size
    best = None
    for cell in [c / 4 for c in range(24, 160)]:      # 6.0 .. 39.75 px
        gw, gh = round(w / cell), round(h / cell)
        if gw < 4 or gh < 4:
            continue
        small = Image.new("L", (gw, gh))
        for y in range(gh):
            for x in range(gw):
                small.putpixel((x, y), art.getpixel((min(w - 1, int((x + 0.5) * w / gw)),
                                                     min(h - 1, int((y + 0.5) * h / gh)))))
        back = small.resize((w, h), Image.NEAREST)
        err = sum(abs(a - b) for a, b in zip(art.getdata(), back.getdata()))
        # Mild preference for coarser grids, so near-ties don't pick a finer one.
        score = err * (1 + 0.002 * gw)
        if best is None or score < best[0]:
            best = (score, small)
    small = best[1]
    gw, gh = small.size
    # Dark pixels -> opaque ink, light -> transparent; keep the mid-greys as a
    # lighter ink so the art's shading survives.
    rgba = Image.new("RGBA", small.size)
    for y in range(gh):
        for x in range(gw):
            v = small.getpixel((x, y))
            if v < 70:
                rgba.putpixel((x, y), (16, 16, 16, 255))
            elif v < 200:
                rgba.putpixel((x, y), (235, 245, 235, 255))
    return rgba


def tile(size):
    im = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    r = size // 5
    d.rounded_rectangle((0, 0, size - 1, size - 1), radius=r, fill=TILE_EDGE)
    inset = max(1, size // 32)
    d.rounded_rectangle((inset, inset, size - 1 - inset, size - 1 - inset), radius=r - inset, fill=TILE_GREEN)
    return im


def compose(size, sprite):
    im = tile(size)
    # Integer scale so every art pixel stays a crisp square, ~70% of the tile.
    scale = max(1, int(size * 0.72 / max(sprite.size)))
    s = sprite.resize((sprite.width * scale, sprite.height * scale), Image.NEAREST)
    im.alpha_composite(s, ((size - s.width) // 2, (size - s.height) // 2))
    return im


def main():
    os.makedirs(OUT, exist_ok=True)
    sprite = bike_sprite()
    big = compose(SIZE, sprite)
    big.save(os.path.join(OUT, "app_icon.png"))
    sizes = [16, 24, 32, 48, 64, 128, 256]
    frames = [compose(s, sprite) for s in sizes]
    frames[-1].save(os.path.join(OUT, "app_icon.ico"), sizes=[(s, s) for s in sizes],
                    append_images=frames[:-1])
    print("wrote", os.path.join(OUT, "app_icon.png"), "and app_icon.ico; art grid",
          sprite.size)


if __name__ == "__main__":
    main()

"""Generate original deterministic synthetic artwork and independent GI masks (stdlib only)."""
import json
import math
import struct
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent
DATA = json.loads((ROOT / "registration.json").read_text(encoding="utf-8-sig"))
W, H = DATA["raster"]["width"], DATA["raster"]["height"]


def png(path, rows, color_type):
    def chunk(kind, payload):
        return struct.pack(">I", len(payload)) + kind + payload + struct.pack(">I", zlib.crc32(kind + payload) & 0xffffffff)
    raw = b"".join(b"\0" + bytes(row) for row in rows)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", W, H, 8, color_type, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def inside(x, y, center, radius):
    return (x-center[0])**2 + (y-center[1])**2 <= radius**2


def generate():
    artwork, masks = [], {key: [] for key in DATA["gi_zones"]}
    for j in range(H):
        row = bytearray()
        mask_rows = {key: bytearray() for key in masks}
        y = (j + .5) * 1976 / H
        for i in range(W):
            x = (i + .5) * 953 / W
            # Original geometric artwork, independent of fixture lighting state.
            stripe = abs(x - (476.5 + 180 * math.sin(y / 240))) < 8
            ring = any(abs(math.hypot(x - 476.5, y - cy) - radius) < 3 for cy, radius in [(510, 110), (1080, 160), (1480, 110)])
            grid = (int(x // 80) + int(y // 80)) % 2
            row.extend((107, 188, 170) if ring else (44, 105, 115) if stripe else ((22, 55, 65) if grid else (26, 63, 72)))
            for key, zone in DATA["gi_zones"].items():
                mask_rows[key].append(255 if any(inside(x, y, c, zone["radius"]) for c in zone["centers"]) else 0)
        artwork.append(row)
        for key in masks:
            masks[key].append(mask_rows[key])
    png(ROOT / "playfield.png", artwork, 2)
    for key, rows in masks.items():
        png(ROOT / (key + "-mask.png"), rows, 0)


if __name__ == "__main__":
    generate()

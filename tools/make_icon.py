"""Generate assets/twinkle.ico: a warm sun with a quiet dark outline.

Pure standard library. Run from the repository root:
    python tools/make_icon.py
"""

import math
import os
import struct
import zlib

SIZES = [16, 20, 24, 32, 40, 48, 64, 256]
OUT = os.path.join("assets", "twinkle.ico")

INNER = (255, 200, 61)      # #FFC83D
OUTER = (126, 82, 0)        # dark amber outline


def in_ray(r, angle, start, end, half_width):
    """Distance from the ray axis for one of eight rays."""
    for index in range(8):
        center = index * math.pi / 4.0
        delta = angle - center
        delta = (delta + math.pi) % (2.0 * math.pi) - math.pi
        along = r * math.cos(delta)
        across = abs(r * math.sin(delta))
        if start <= along <= end and across <= half_width:
            return True
    return False


def sample(x, y, inner_scale):
    """Return True if a sample at normalised coordinates is inside the sun."""
    r = math.hypot(x, y)
    angle = math.atan2(y, x)
    disk = 0.30 * inner_scale
    ray_start = 0.43 * inner_scale
    ray_end = 0.74 * inner_scale
    half_width = 0.075 * inner_scale
    return r <= disk or (ray_start <= r <= ray_end and in_ray(r, angle, ray_start, ray_end, half_width))


def render(size):
    rows = []
    ss = 4
    for py in range(size):
        row = bytearray()
        for px in range(size):
            inner_hits = 0
            outer_hits = 0
            for sy in range(ss):
                for sx in range(ss):
                    x = ((px + (sx + 0.5) / ss) / size) * 2.0 - 1.0
                    y = ((py + (sy + 0.5) / ss) / size) * 2.0 - 1.0
                    if sample(x, y, 0.90):
                        inner_hits += 1
                        outer_hits += 1
                    elif sample(x, y, 1.0):
                        outer_hits += 1
            total = ss * ss
            if outer_hits == 0:
                row.extend((0, 0, 0, 0))
                continue
            # Composite inner over outer by sample coverage.
            mix = inner_hits / outer_hits if outer_hits else 0.0
            r = round(OUTER[0] * (1 - mix) + INNER[0] * mix)
            g = round(OUTER[1] * (1 - mix) + INNER[1] * mix)
            b = round(OUTER[2] * (1 - mix) + INNER[2] * mix)
            a = round(255 * outer_hits / total)
            row.extend((r, g, b, a))
        rows.append(bytes(row))
    return rows


def png(rows, size):
    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)

    raw = b"".join(b"\x00" + row for row in rows)
    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def main():
    images = [(size, png(render(size), size)) for size in SIZES]
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries = []
    blobs = []
    for size, data in images:
        dim = 0 if size >= 256 else size
        entries.append(struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data), offset))
        blobs.append(data)
        offset += len(data)
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    with open(OUT, "wb") as f:
        f.write(header + b"".join(entries) + b"".join(blobs))
    print(f"Wrote {OUT} ({os.path.getsize(OUT)} bytes, sizes {SIZES})")


if __name__ == "__main__":
    main()

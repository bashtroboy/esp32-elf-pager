#!/usr/bin/env python3
"""Generate the 64x64 one-bit emoji bitmaps in src/emoji_art.rs.

Each emoji is built from simple shapes. A shape either lights pixels (ON) or clears
them (OFF), and shapes are applied in order. Every pixel is 4x4 supersampled and lit
if at least half of it is covered.

    python3 tools/gen_emoji.py              # rewrite src/emoji_art.rs
    python3 tools/gen_emoji.py --preview    # also print ASCII and write emoji_preview.png
"""

import math
import struct
import sys
import zlib
from pathlib import Path

SIZE = 64
SS = 4  # supersampling per axis

ON, OFF = True, False


# ---------- shapes: functions (x, y) -> bool ----------

def disc(cx, cy, r):
    return lambda x, y: (x - cx) ** 2 + (y - cy) ** 2 <= r * r


def ellipse(cx, cy, rx, ry):
    return lambda x, y: ((x - cx) / rx) ** 2 + ((y - cy) / ry) ** 2 <= 1


def ring(cx, cy, r_in, r_out, pred=lambda x, y: True):
    return lambda x, y: r_in ** 2 <= (x - cx) ** 2 + (y - cy) ** 2 <= r_out ** 2 and pred(x, y)


def rrect(x0, y0, x1, y1, r):
    def f(x, y):
        if not (x0 <= x <= x1 and y0 <= y <= y1):
            return False
        nx = min(max(x, x0 + r), x1 - r)
        ny = min(max(y, y0 + r), y1 - r)
        return (x - nx) ** 2 + (y - ny) ** 2 <= r * r
    return f


def poly(*pts):
    def f(x, y):
        inside = False
        n = len(pts)
        for i in range(n):
            (xa, ya), (xb, yb) = pts[i], pts[(i + 1) % n]
            if (ya > y) != (yb > y) and x < (xb - xa) * (y - ya) / (yb - ya) + xa:
                inside = not inside
        return inside
    return f


def line(xa, ya, xb, yb, w):
    """Capsule of half-width w around the segment."""
    def f(x, y):
        dx, dy = xb - xa, yb - ya
        t = max(0.0, min(1.0, ((x - xa) * dx + (y - ya) * dy) / (dx * dx + dy * dy)))
        px, py = xa + t * dx, ya + t * dy
        return (x - px) ** 2 + (y - py) ** 2 <= w * w
    return f


def rotated(shape, cx, cy, deg):
    """Rotate a shape clockwise by deg around (cx, cy)."""
    a = math.radians(deg)
    c, s = math.cos(a), math.sin(a)
    def f(x, y):
        dx, dy = x - cx, y - cy
        return shape(cx + dx * c + dy * s, cy - dx * s + dy * c)
    return f


def translated(shape, ox, oy):
    return lambda x, y: shape(x - ox, y - oy)


# ---------- the emojis ----------

def smiley():
    return [
        (ON, disc(32, 32, 30)),
        (OFF, ellipse(22, 23, 4, 6.5)),
        (OFF, ellipse(42, 23, 4, 6.5)),
        (OFF, ring(32, 30, 17, 21.5, lambda x, y: y > 37)),
        # rounded ends on the smile
        (OFF, disc(15.2, 38.5, 2.2)),
        (OFF, disc(48.8, 38.5, 2.2)),
    ]


def thumbs_up():
    return [
        # sleeve cuff
        (ON, rrect(2, 31, 11, 61, 2)),
        # fist
        (ON, rrect(15, 29, 52, 61, 7)),
        # thumb, leaning slightly right
        (ON, rotated(rrect(16, 3, 30, 36, 7), 23, 36, -10)),
        # gap between thumb and the top finger
        (OFF, line(30, 29, 53, 29, 1.2)),
        # finger creases
        (OFF, line(33, 37, 53, 37, 1.1)),
        (OFF, line(33, 45, 53, 45, 1.1)),
        (OFF, line(33, 53, 53, 53, 1.1)),
        # knuckle edge where the fingers curl under
        (OFF, line(32, 31, 32, 58, 1.1)),
    ]


def rocket():
    cx, cy, tilt = 32, 32, 45
    upright = [
        # flame
        (ON, poly((-6, 20), (6, 20), (0, 40))),
        (OFF, poly((-2.5, 22), (2.5, 22), (0, 32))),
        # fins
        (ON, poly((-8, 4), (-17, 20), (-17, 25), (-7, 17))),
        (ON, poly((8, 4), (17, 20), (17, 25), (7, 17))),
        # body: a pointed ellipse
        (ON, ellipse(0, 0, 9, 24)),
        (OFF, line(-10, 17, 10, 17, 1.0)),  # nozzle seam
        # porthole
        (OFF, disc(0, -6, 5.5)),
        (ON, disc(0, -6, 3.2)),
    ]
    shapes = [(mode, rotated(translated(s, cx, cy), cx, cy, tilt)) for mode, s in upright]
    stars = [(ON, disc(8, 10, 1.6)), (ON, disc(54, 52, 1.6)), (ON, disc(12, 50, 1.2)),
             (ON, line(52, 6, 52, 14, 0.8)), (ON, line(48, 10, 56, 10, 0.8))]
    return shapes + stars


def party_parrot():
    return [
        # tail feathers
        (ON, poly((38, 50), (58, 63), (54, 54), (46, 48))),
        # body
        (ON, ellipse(36, 42, 14, 17)),
        # head
        (ON, disc(27, 24, 12)),
        # hooked beak, with a gap from the head
        (OFF, line(16, 18, 16.5, 31, 0.9)),
        (ON, poly((15.5, 16), (7, 19), (4, 27), (9, 34), (12, 27), (15, 31))),
        # eye
        (OFF, disc(24, 21, 3.2)),
        (ON, disc(24.6, 20.4, 1.2)),
        # wing lines
        (OFF, ring(26, 46, 13, 14.4, lambda x, y: x > 30 and y > 32)),
        (OFF, ring(26, 46, 18, 19.4, lambda x, y: x > 36 and y > 34)),
        # feet
        (ON, line(31, 58, 28, 63, 1.4)),
        (ON, line(38, 59, 37, 63, 1.4)),
        # party hat, separated from the head
        (OFF, poly((19, 15), (38, 18), (39, 12), (20, 9))),
        (ON, poly((21, 13), (37, 16), (34, 1))),
        (OFF, line(24, 9, 35, 11, 0.8)),
        (OFF, line(28, 4, 35, 6, 0.8)),
        (ON, disc(34, 2, 2.4)),
        # music notes: it's a party
        (ON, ellipse(52, 18, 2.6, 2)),
        (ON, line(54.2, 18, 54.2, 8, 0.7)),
        (ON, line(54.2, 8, 58, 10, 0.9)),
        (ON, ellipse(8, 46, 2.2, 1.8)),
        (ON, line(10, 46, 10, 38, 0.7)),
    ]


def celebrate():
    return [
        # popper cone, pointing down-left
        (ON, poly((3, 61), (14, 27), (37, 50))),
        (OFF, line(9, 44, 21, 56, 1.0)),
        (OFF, line(12, 35, 29, 52, 1.0)),
        # rim of the opening
        (ON, line(13, 25, 39, 51, 2.2)),
        # streamers
        (ON, line(26, 26, 30, 14, 1.3)),
        (ON, line(30, 14, 26, 4, 1.3)),
        (ON, line(38, 36, 50, 30, 1.3)),
        (ON, line(50, 30, 61, 34, 1.3)),
        (ON, line(33, 30, 44, 16, 1.3)),
        (ON, line(44, 16, 52, 14, 1.3)),
        # confetti
        (ON, disc(18, 12, 2)),
        (ON, disc(40, 6, 2)),
        (ON, disc(58, 22, 2)),
        (ON, disc(54, 48, 2)),
        (ON, disc(44, 44, 1.6)),
        (ON, rotated(rrect(55, 5, 60, 9, 0.5), 57, 7, 30)),
        (ON, rotated(rrect(34, 11, 38, 15, 0.5), 36, 13, 20)),
        (ON, rotated(rrect(5, 15, 9, 19, 0.5), 7, 17, 45)),
        (ON, rotated(rrect(48, 56, 53, 60, 0.5), 50, 58, 15)),
    ]


def drone():
    """Quadcopter seen from the side. Kept clear of the top and bottom edges so it can
    bob up and down on screen without clipping."""
    return [
        # rotors spinning above each motor
        (ON, ellipse(12, 15, 10.5, 2.2)),
        (ON, ellipse(52, 15, 10.5, 2.2)),
        # rotor shafts and motors
        (ON, line(12, 15, 12, 22, 1.1)),
        (ON, rrect(8, 20, 16, 29, 2)),
        (ON, line(52, 15, 52, 22, 1.1)),
        (ON, rrect(48, 20, 56, 29, 2)),
        # arms
        (ON, line(14, 25, 50, 25, 2)),
        # body, with a status light
        (ON, rrect(20, 20, 44, 37, 6)),
        (OFF, disc(32, 26, 2.2)),
        # camera gimbal underneath, with its lens
        (OFF, disc(32, 42, 6.5)),
        (ON, disc(32, 42, 5)),
        (OFF, disc(32, 42.5, 2)),
        # landing legs and skids
        (ON, line(24, 36, 18, 50, 1.3)),
        (ON, line(40, 36, 46, 50, 1.3)),
        (ON, line(11, 50, 24, 50, 1.4)),
        (ON, line(40, 50, 53, 50, 1.4)),
        # downwash under the rotors
        (ON, line(5, 33, 5, 39, 0.75)),
        (ON, line(11, 34, 11, 42, 0.75)),
        (ON, line(59, 33, 59, 39, 0.75)),
        (ON, line(53, 34, 53, 42, 0.75)),
    ]


EMOJI = [
    ("THUMBS_UP", thumbs_up),
    ("SMILEY", smiley),
    ("ROCKET", rocket),
    ("PARTY_PARROT", party_parrot),
    ("CELEBRATE", celebrate),
    ("DRONE", drone),
]


# ---------- rendering ----------

def render(shapes):
    rows = []
    for py in range(SIZE):
        row = []
        for px in range(SIZE):
            lit = 0
            for sy in range(SS):
                for sx in range(SS):
                    x = px + (sx + 0.5) / SS
                    y = py + (sy + 0.5) / SS
                    on = False
                    for mode, shape in shapes:
                        if shape(x, y):
                            on = mode
                    lit += on
            row.append(lit * 2 >= SS * SS)
        rows.append(row)
    return rows


def pack(rows):
    """Row-major, 1 bit per pixel, MSB first: the layout of embedded-graphics' ImageRaw."""
    out = []
    for row in rows:
        for i in range(0, SIZE, 8):
            byte = 0
            for bit in range(8):
                byte = (byte << 1) | row[i + bit]
            out.append(byte)
    return out


def write_rust(images, path):
    lines = [
        "//! 64x64 one-bit emoji bitmaps. Generated by tools/gen_emoji.py: edit that, not this.",
        "",
        "pub const SIZE: u32 = 64;",
        "",
    ]
    for name, rows in images:
        data = pack(rows)
        lines.append(f"pub const {name}: [u8; {len(data)}] = [")
        for i in range(0, len(data), 16):
            lines.append("    " + ", ".join(f"0x{b:02x}" for b in data[i:i + 16]) + ",")
        lines.append("];")
        lines.append("")
    path.write_text("\n".join(lines))


def write_png(images, path, scale=4, gap=8):
    w = len(images) * (SIZE + gap) * scale - gap * scale
    h = SIZE * scale
    raw = bytearray()
    for y in range(h):
        raw.append(0)
        for x in range(w):
            cell = x // ((SIZE + gap) * scale)
            ix = (x % ((SIZE + gap) * scale)) // scale
            iy = y // scale
            lit = ix < SIZE and images[cell][1][iy][ix]
            raw.append(255 if lit else (0 if ix < SIZE else 60))

    def chunk(tag, data):
        c = struct.pack(">I", len(data)) + tag + data
        return c + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 0, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")
    path.write_bytes(png)


def main():
    root = Path(__file__).resolve().parent.parent
    images = [(name, render(fn())) for name, fn in EMOJI]
    write_rust(images, root / "src" / "emoji_art.rs")
    if "--preview" in sys.argv:
        for name, rows in images:
            print(name)
            for row in rows:
                print("".join("#" if p else "." for p in row))
            print()
        out = Path(sys.argv[sys.argv.index("--preview") + 1]) if len(sys.argv) > sys.argv.index("--preview") + 1 else root / "emoji_preview.png"
        write_png(images, out)
        print(f"wrote {out}")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Generate the 64x64 one-bit emoji bitmaps in src/emoji_art.rs.

Each emoji is built from simple shapes. A shape either lights pixels (ON) or clears
them (OFF), and shapes are applied in order. Every pixel is 4x4 supersampled and lit
if at least half of it is covered.

    python3 tools/gen_emoji.py              # rewrite src/emoji_art.rs
    python3 tools/gen_emoji.py --preview [PNG]   # also print ASCII and write the first frames
    python3 tools/gen_emoji.py --frames [PNG]    # also write every frame, one emoji per row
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


def scaled_pt(p, centre, k):
    return (centre[0] + (p[0] - centre[0]) * k, centre[1] + (p[1] - centre[1]) * k)


def moved(shapes, dx, dy):
    """Translate a list of (mode, shape) pairs."""
    return [(mode, translated(s, dx, dy)) for mode, s in shapes]


# ---------- the emojis ----------
#
# Each emoji function returns (frames, sequence). A frame is a list of shapes, or a ready
# 64x64 bitmap (a list of rows of bools). The screen steps through `sequence`, a list of
# frame indices, one step per animation tick (FRAME_MS in src/display.rs), and loops.

def smiley():
    def frame(wink):
        shapes = [
            (ON, disc(32, 32, 30)),
            (OFF, ellipse(22, 23, 4, 6.5)),
            (OFF, ring(32, 30, 17, 21.5, lambda x, y: y > 37)),
            # rounded ends on the smile
            (OFF, disc(15.2, 38.5, 2.2)),
            (OFF, disc(48.8, 38.5, 2.2)),
        ]
        if wink:
            # right eye closed in a happy arc
            shapes.append((OFF, ring(42, 27, 4, 6.5, lambda x, y: y < 26)))
        else:
            shapes.append((OFF, ellipse(42, 23, 4, 6.5)))
        return shapes
    # Wink every couple of seconds.
    return [frame(False), frame(True)], [0] * 12 + [1] * 3


def thumbs_up():
    hand = [
        # sleeve cuff
        (ON, rrect(1, 31, 10, 62, 2.5)),
        # back of the hand
        (ON, rrect(12, 28, 36, 62, 8)),
        # curled fingers, staggered like a real fist: index longest, pinky shortest,
        # each with a rounded knuckle end
        (ON, rrect(30, 29, 54, 38, 4.5)),
        (ON, rrect(30, 38.5, 57, 47, 4.3)),
        (ON, rrect(30, 47.5, 56, 55.5, 4)),
        (ON, rrect(28, 56, 52, 62.5, 3.3)),
        # gaps between the fingers
        (OFF, line(37, 38.2, 63, 38.2, 0.7)),
        (OFF, line(37, 47.2, 63, 47.2, 0.7)),
        (OFF, line(37, 55.7, 63, 55.7, 0.7)),
        # where the fingers fold in from the back of the hand
        (OFF, line(35.5, 31, 35.5, 61, 0.75)),
        # thumb, leaning a little right and kept clear of the index finger, flaring
        # smoothly into the hand at its base
        (OFF, line(23.5, 26, 27, 9, 8.2)),
        (ON, line(23.5, 27, 27, 9, 6.6)),
        (ON, ellipse(20.5, 33, 8.8, 11)),
    ]
    # Rests 1 px low, and pumps up twice, then rests.
    frames = [moved(hand, 0, 1), moved(hand, 0, 0), moved(hand, 0, -1)]
    return frames, [0, 1, 2, 1, 0, 1, 2, 1] + [0] * 6


def rocket():
    cx, cy, tilt = 32, 32, 45

    def frame(t):
        long_flame = t % 2 == 0
        upright = [
            # flame, flickering between long and short
            (ON, poly((-6, 20), (6, 20), (0, 40 if long_flame else 33))),
            (OFF, poly((-2.5, 22), (2.5, 22), (0, 32 if long_flame else 27))),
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
        # A little shake along the line of flight.
        shake = [0, 1, 0, -1][t % 4]
        ox, oy = cx + shake, cy - shake
        ship = [(mode, rotated(translated(s, ox, oy), ox, oy, tilt)) for mode, s in upright]

        # Stars stream past the other way, 8 px a frame, wrapping round the edges.
        # Eight frames move them 64 px, a full wrap, so the loop is seamless.
        d = 8 * t
        stars = []
        for x, y, r in [(8, 10, 1.6), (54, 52, 1.6), (12, 50, 1.2), (40, 30, 1.0), (26, 58, 1.0)]:
            sx, sy = (x - d) % SIZE, (y + d) % SIZE
            stars.append((ON, disc(sx, sy, r)))
        sx, sy = (52 - d) % SIZE, (10 + d) % SIZE
        stars.append((ON, line(sx, sy - 4, sx, sy + 4, 0.8)))
        stars.append((ON, line(sx - 4, sy, sx + 4, sy, 0.8)))
        return stars + ship
    return [frame(t) for t in range(8)], list(range(8))


def party_parrot():
    def frame(t):
        # The head bobs round a small circle; the body follows by half as much.
        hx, hy = [(0, 0), (-1.5, -1.5), (0, -3), (1.5, -1.5)][t]
        bx, by = hx / 2, hy / 2
        note = -2 if t % 2 else 0
        body = moved([
            # tail feathers
            (ON, poly((38, 50), (58, 63), (54, 54), (46, 48))),
            # body
            (ON, ellipse(36, 42, 14, 17)),
        ], bx, by)
        head = moved([
            (ON, disc(27, 24, 12)),
            # hooked beak, with a gap from the head
            (OFF, line(16, 18, 16.5, 31, 0.9)),
            (ON, poly((15.5, 16), (7, 19), (4, 27), (9, 34), (12, 27), (15, 31))),
            # eye
            (OFF, disc(24, 21, 3.2)),
            (ON, disc(24.6, 20.4, 1.2)),
        ], hx, hy)
        wings = moved([
            (OFF, ring(26, 46, 13, 14.4, lambda x, y: x > 30 and y > 32)),
            (OFF, ring(26, 46, 18, 19.4, lambda x, y: x > 36 and y > 34)),
        ], bx, by)
        feet = [
            (ON, line(31, 58, 28, 63, 1.4)),
            (ON, line(38, 59, 37, 63, 1.4)),
        ]
        hat = moved([
            # party hat, separated from the head
            (OFF, poly((19, 15), (38, 18), (39, 12), (20, 9))),
            (ON, poly((21, 13), (37, 16), (34, 1))),
            (OFF, line(24, 9, 35, 11, 0.8)),
            (OFF, line(28, 4, 35, 6, 0.8)),
            (ON, disc(34, 2.5, 2.4)),
        ], hx, hy + 0.5)
        notes = [
            # music notes, bouncing in turn
            (ON, ellipse(52, 18 + note, 2.6, 2)),
            (ON, line(54.2, 18 + note, 54.2, 8 + note, 0.7)),
            (ON, line(54.2, 8 + note, 58, 10 + note, 0.9)),
            (ON, ellipse(8, 46 - 2 - note, 2.2, 1.8)),
            (ON, line(10, 46 - 2 - note, 10, 38 - 2 - note, 0.7)),
        ]
        return body + head + wings + feet + hat + notes
    return [frame(t) for t in range(4)], [0, 1, 2, 3]


def celebrate():
    mouth = (26, 38)  # centre of the popper's opening
    streamers = [
        [(26, 26), (30, 14), (26, 4)],
        [(38, 36), (50, 30), (61, 34)],
        [(33, 30), (44, 16), (52, 14)],
    ]
    confetti = [
        # (centre, shape centred on the origin)
        ((18, 12), disc(0, 0, 2)),
        ((40, 6), disc(0, 0, 2)),
        ((58, 22), disc(0, 0, 2)),
        ((54, 48), disc(0, 0, 2)),
        ((44, 44), disc(0, 0, 1.6)),
        ((57, 7), rotated(rrect(-2.5, -2, 2.5, 2, 0.5), 0, 0, 30)),
        ((36, 13), rotated(rrect(-2, -2, 2, 2, 0.5), 0, 0, 20)),
        ((7, 17), rotated(rrect(-2, -2, 2, 2, 0.5), 0, 0, 45)),
        ((50, 58), rotated(rrect(-2.5, -2, 2.5, 2, 0.5), 0, 0, 15)),
    ]

    def frame(k, fall):
        shapes = [
            # popper cone, pointing down-left
            (ON, poly((3, 61), (14, 27), (37, 50))),
            (OFF, line(9, 44, 21, 56, 1.0)),
            (OFF, line(12, 35, 29, 52, 1.0)),
            # rim of the opening
            (ON, line(13, 25, 39, 51, 2.2)),
        ]
        # Streamers and confetti burst out from the mouth: k is how far they've got.
        for pts in streamers:
            pts = [scaled_pt(p, mouth, k) for p in pts]
            for a, b in zip(pts, pts[1:]):
                shapes.append((ON, line(a[0], a[1], b[0], b[1], 1.3)))
        for i, (c, shape) in enumerate(confetti):
            x, y = scaled_pt(c, mouth, k)
            # Once out, the confetti drifts down, some pieces faster than others.
            shapes.append((ON, translated(shape, x, y + fall * (1 + i % 3) / 2)))
        return shapes
    frames = [frame(0.45, 0), frame(0.65, 0), frame(0.85, 0), frame(1, 0), frame(1, 2), frame(1, 4)]
    # Pop, settle, drift, and pop again.
    return frames, [0, 1, 2, 3, 3, 4, 4, 5, 5, 5, 5, 5]


def drone():
    """Quadcopter seen from the side. Kept clear of the top and bottom edges so it can
    hover up and down without clipping."""
    def frame(t):
        # Rotors alternate between a wide and a narrow blur, so they look like they spin.
        rotor = 10.5 if t % 2 == 0 else 6.5
        # Downwash dashes stream down.
        w = 2 * (t % 2)
        shapes = [
            # rotors spinning above each motor
            (ON, ellipse(12, 15, rotor, 2.2)),
            (ON, ellipse(52, 15, rotor, 2.2)),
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
            (ON, line(5, 33 + w, 5, 38 + w, 0.75)),
            (ON, line(11, 34 + w, 11, 41 + w, 0.75)),
            (ON, line(59, 33 + w, 59, 38 + w, 0.75)),
            (ON, line(53, 34 + w, 53, 41 + w, 0.75)),
        ]
        # Hover: drift up and back down.
        return moved(shapes, 0, [0, -1, -2, -1][t])
    return [frame(t) for t in range(4)], [0, 1, 2, 3]


# ---------- QR code ----------
#
# A small QR encoder, enough for a short URL: byte mode, version 2 (25x25 modules),
# error correction level L (up to 32 bytes). It follows ISO/IEC 18004.

QR_URL = "https://www.darrenhodder.ca/"
QR_VERSION_SIZE = 25
QR_DATA_CODEWORDS = 34
QR_EC_CODEWORDS = 10
QR_MODULE_PX = 2


def gf_mul(x, y):
    z = 0
    for i in reversed(range(8)):
        z = (z << 1) ^ ((z >> 7) * 0x11D)
        z ^= ((y >> i) & 1) * x
    return z


def rs_ecc(data, degree):
    """Reed-Solomon error correction codewords for `data`."""
    divisor = [0] * (degree - 1) + [1]
    root = 1
    for _ in range(degree):
        for j in range(degree):
            divisor[j] = gf_mul(divisor[j], root)
            if j + 1 < degree:
                divisor[j] ^= divisor[j + 1]
        root = gf_mul(root, 2)
    result = [0] * degree
    for b in data:
        factor = b ^ result.pop(0)
        result.append(0)
        for i, coef in enumerate(divisor):
            result[i] ^= gf_mul(coef, factor)
    return result


QR_MASKS = [
    lambda x, y: (x + y) % 2 == 0,
    lambda x, y: y % 2 == 0,
    lambda x, y: x % 3 == 0,
    lambda x, y: (x + y) % 3 == 0,
    lambda x, y: (x // 3 + y // 2) % 2 == 0,
    lambda x, y: x * y % 2 + x * y % 3 == 0,
    lambda x, y: (x * y % 2 + x * y % 3) % 2 == 0,
    lambda x, y: ((x + y) % 2 + x * y % 3) % 2 == 0,
]


def qr_penalty(m):
    n = len(m)
    score = 0
    cols = [list(c) for c in zip(*m)]
    for lines in (m, cols):
        for row in lines:
            # runs of five or more modules of one colour
            run = 1
            for a, b in zip(row, row[1:]):
                if a == b:
                    run += 1
                else:
                    if run >= 5:
                        score += run - 2
                    run = 1
            if run >= 5:
                score += run - 2
            # patterns that look like a finder
            r = tuple(int(v) for v in row)
            for i in range(n - 10):
                if r[i:i + 11] in ((1, 0, 1, 1, 1, 0, 1, 0, 0, 0, 0), (0, 0, 0, 0, 1, 0, 1, 1, 1, 0, 1)):
                    score += 40
    # 2x2 blocks of one colour
    for y in range(n - 1):
        for x in range(n - 1):
            if m[y][x] == m[y][x + 1] == m[y + 1][x] == m[y + 1][x + 1]:
                score += 3
    # balance of dark and light
    dark = sum(map(sum, m))
    score += 10 * (abs(dark * 20 - n * n * 10) // (n * n))
    return score


def qr_matrix(text):
    """The QR code for `text` as rows of bools, True = dark module."""
    data = text.encode()
    assert len(data) <= 32, "too long for a version 2-L QR code"
    n = QR_VERSION_SIZE

    # Codewords: byte mode, length, data, terminator, padding, then error correction.
    bits = []

    def put(value, count):
        bits.extend((value >> i) & 1 for i in reversed(range(count)))
    put(0b0100, 4)
    put(len(data), 8)
    for b in data:
        put(b, 8)
    put(0, min(4, QR_DATA_CODEWORDS * 8 - len(bits)))
    put(0, -len(bits) % 8)
    codewords = [int("".join(map(str, bits[i:i + 8])), 2) for i in range(0, len(bits), 8)]
    pad = 0xEC
    while len(codewords) < QR_DATA_CODEWORDS:
        codewords.append(pad)
        pad ^= 0xEC ^ 0x11
    codewords += rs_ecc(codewords, QR_EC_CODEWORDS)

    # Function patterns.
    modules = [[False] * n for _ in range(n)]
    is_function = [[False] * n for _ in range(n)]

    def set_function(x, y, dark):
        modules[y][x] = dark
        is_function[y][x] = True

    for i in range(n):
        set_function(6, i, i % 2 == 0)
        set_function(i, 6, i % 2 == 0)
    for fx, fy in ((3, 3), (n - 4, 3), (3, n - 4)):
        for dy in range(-4, 5):
            for dx in range(-4, 5):
                x, y = fx + dx, fy + dy
                if 0 <= x < n and 0 <= y < n:
                    set_function(x, y, max(abs(dx), abs(dy)) not in (2, 4))
    for dy in range(-2, 3):
        for dx in range(-2, 3):
            set_function(18 + dx, 18 + dy, max(abs(dx), abs(dy)) != 1)

    def draw_format(mask):
        ec_level_l = 1
        value = ec_level_l << 3 | mask
        rem = value
        for _ in range(10):
            rem = (rem << 1) ^ ((rem >> 9) * 0x537)
        bits = (value << 10 | rem) ^ 0x5412

        def bit(i):
            return (bits >> i) & 1 == 1
        for i in range(6):
            set_function(8, i, bit(i))
        set_function(8, 7, bit(6))
        set_function(8, 8, bit(7))
        set_function(7, 8, bit(8))
        for i in range(9, 15):
            set_function(14 - i, 8, bit(i))
        for i in range(8):
            set_function(n - 1 - i, 8, bit(i))
        for i in range(8, 15):
            set_function(8, n - 15 + i, bit(i))
        set_function(8, n - 8, True)  # the dark module

    draw_format(0)  # reserve the format areas

    # Data, in the zigzag order: column pairs from the right, alternating up and down.
    i = 0
    right = n - 1
    while right >= 1:
        if right == 6:
            right = 5
        for vert in range(n):
            for j in range(2):
                x = right - j
                upward = (right + 1) & 2 == 0
                y = n - 1 - vert if upward else vert
                if not is_function[y][x] and i < len(codewords) * 8:
                    modules[y][x] = (codewords[i >> 3] >> (7 - (i & 7))) & 1 == 1
                    i += 1
        right -= 2

    # Try each mask and keep the one with the lowest penalty.
    best = None
    base = [row[:] for row in modules]
    for mask, cond in enumerate(QR_MASKS):
        for y in range(n):
            for x in range(n):
                modules[y][x] = base[y][x] ^ (not is_function[y][x] and cond(x, y))
        draw_format(mask)
        score = qr_penalty(modules)
        if best is None or score < best[0]:
            best = (score, [row[:] for row in modules])
    return best[1]


def qr_code():
    """The QR code, dark modules unlit on a lit background, so it reads the right way
    round on the OLED. The lit margin is the quiet zone. It doesn't move, so it scans."""
    m = qr_matrix(QR_URL)
    side = QR_VERSION_SIZE * QR_MODULE_PX
    off = (SIZE - side) // 2
    rows = []
    for py in range(SIZE):
        row = []
        for px in range(SIZE):
            mx, my = (px - off) // QR_MODULE_PX, (py - off) // QR_MODULE_PX
            inside = 0 <= px - off < side and 0 <= py - off < side
            row.append(not (inside and m[my][mx]))
        rows.append(row)
    return [rows], [0]


EMOJI = [
    ("THUMBS_UP", thumbs_up),
    ("SMILEY", smiley),
    ("ROCKET", rocket),
    ("PARTY_PARROT", party_parrot),
    ("CELEBRATE", celebrate),
    ("DRONE", drone),
    ("QR_CODE", qr_code),
]


# ---------- rendering ----------

def render(frame):
    if frame and isinstance(frame[0], list):
        return frame  # already a bitmap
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
                    for mode, shape in frame:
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


def write_rust(emoji, path):
    lines = [
        "//! 64x64 one-bit emoji bitmaps. Generated by tools/gen_emoji.py: edit that, not this.",
        "",
        "pub const SIZE: u32 = 64;",
        "",
        "/// An emoji's animation: its frames (row-major, 1 bit per pixel, MSB first), and the",
        "/// order to show them in, one step per animation tick, looping.",
        "pub struct Animation {",
        "    pub frames: &'static [[u8; 512]],",
        "    pub sequence: &'static [u8],",
        "}",
        "",
    ]
    for name, frames, sequence in emoji:
        lines.append(f"pub static {name}: Animation = Animation {{")
        lines.append("    frames: &[")
        for rows in frames:
            data = pack(rows)
            lines.append("        [")
            for i in range(0, len(data), 16):
                lines.append("            " + ", ".join(f"0x{b:02x}" for b in data[i:i + 16]) + ",")
            lines.append("        ],")
        lines.append("    ],")
        lines.append(f"    sequence: &[{', '.join(map(str, sequence))}],")
        lines.append("};")
        lines.append("")
    path.write_text("\n".join(lines))


def write_png(grid, path, scale=4, gap=8):
    """`grid` is a list of rows of bitmaps; rows may differ in length."""
    cols = max(len(r) for r in grid)
    w = cols * (SIZE + gap) * scale - gap * scale
    h = len(grid) * (SIZE + gap) * scale - gap * scale
    cell = (SIZE + gap) * scale
    raw = bytearray()
    for y in range(h):
        raw.append(0)
        gy, iy = y // cell, (y % cell) // scale
        for x in range(w):
            gx, ix = x // cell, (x % cell) // scale
            if ix >= SIZE or iy >= SIZE:
                raw.append(60)
            elif gx >= len(grid[gy]):
                raw.append(30)
            else:
                raw.append(255 if grid[gy][gx][iy][ix] else 0)

    def chunk(tag, data):
        c = struct.pack(">I", len(data)) + tag + data
        return c + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 0, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")
    path.write_bytes(png)


def arg_after(flag, default):
    if flag not in sys.argv:
        return None
    i = sys.argv.index(flag) + 1
    return Path(sys.argv[i]) if i < len(sys.argv) and not sys.argv[i].startswith("--") else default


def main():
    root = Path(__file__).resolve().parent.parent
    emoji = []
    for name, fn in EMOJI:
        frames, sequence = fn()
        assert all(0 <= s < len(frames) for s in sequence), name
        emoji.append((name, [render(f) for f in frames], sequence))
    write_rust(emoji, root / "src" / "emoji_art.rs")

    preview = arg_after("--preview", root / "emoji_preview.png")
    if preview:
        for name, frames, _ in emoji:
            print(name)
            for row in frames[0]:
                print("".join("#" if p else "." for p in row))
            print()
        write_png([[frames[0] for _, frames, _ in emoji]], preview)
        print(f"wrote {preview}")
    frames_png = arg_after("--frames", root / "emoji_frames.png")
    if frames_png:
        write_png([frames for _, frames, _ in emoji], frames_png)
        print(f"wrote {frames_png}")


if __name__ == "__main__":
    main()

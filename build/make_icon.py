"""Gera build/icon.png (512 px) do logo N do Neural V2, sem dependências: polígonos com supersampling 4x."""
import struct
import zlib
from pathlib import Path

S, SS = 512, 4
BG, MARK, FOLD = (23, 24, 29), (170, 175, 255), (133, 141, 221)


def inside(px, py, poly):
    hit = False
    for (x1, y1), (x2, y2) in zip(poly, poly[1:] + poly[:1]):
        if (y1 > py) != (y2 > py) and px < x1 + (py - y1) * (x2 - x1) / (y2 - y1):
            hit = not hit
    return hit


def shapes():
    k, ox, oy = 5.0, (S - 64 * 5.0) / 2, (S - 56 * 5.0) / 2   # o N de 64x56 do SVG, centrado
    p = lambda pts: [(ox + x * k, oy + y * k) for x, y in pts]
    return [(p([(0, 0), (15, 0), (15, 56), (0, 56)]), MARK), (p([(49, 0), (64, 0), (64, 56), (49, 56)]), MARK),
            (p([(0, 0), (16, 0), (64, 56), (48, 56)]), FOLD)]


def in_round_rect(x, y, r=112):
    cx, cy = min(max(x, r), S - r), min(max(y, r), S - r)
    return (x - cx) ** 2 + (y - cy) ** 2 <= r * r


def render():
    sh, rows = shapes(), []
    for y in range(S):
        row = bytearray([0])
        for x in range(S):
            acc, alpha = [0, 0, 0], 0
            for sy in range(SS):
                for sx in range(SS):
                    px, py = x + (sx + 0.5) / SS, y + (sy + 0.5) / SS
                    if not in_round_rect(px, py):
                        continue
                    c = BG
                    for poly, col in sh:
                        if inside(px, py, poly):
                            c = col
                    acc = [a + b for a, b in zip(acc, c)]
                    alpha += 1
            n = SS * SS
            row += bytes([a // alpha if alpha else 0 for a in acc] + [255 * alpha // n])
        rows.append(bytes(row))
    return b"".join(rows)


def png(raw):
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", S, S, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


if __name__ == "__main__":
    out = Path(__file__).with_name("icon.png")
    out.write_bytes(png(render()))
    print(out, out.stat().st_size)

#!/usr/bin/env python3
"""Genera los iconos PNG/ICO de Monitex a partir del logo (sin dependencias).

Dibuja el mismo motivo que `assets/branding/logo.svg` con supersampling y
escribe PNG (RGBA) e ICO con zlib de la stdlib. Uso:

    python3 scripts/make-icon.py

Salida en assets/branding/:
    icon-1024.png, icons/{128,256,512}x*.png, icon.ico
"""

from __future__ import annotations

import struct
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "assets" / "branding"

BLUE = (0x3B, 0x82, 0xF6)
WHITE = (0xFF, 0xFF, 0xFF)

# Puntos del pulso, en un lienzo de 256 (igual que el SVG).
PULSE = [
    (46, 132),
    (84, 132),
    (100, 92),
    (124, 172),
    (146, 116),
    (160, 132),
    (210, 132),
]


def draw(size: int, supersample: int = 4) -> list[list[tuple[int, int, int, int]]]:
    n = size * supersample
    scale = n / 256.0
    pixels = [[(0, 0, 0, 0) for _ in range(n)] for _ in range(n)]

    radius = 56 * scale
    background = BLUE
    margin = 8 * scale
    for y in range(n):
        for x in range(n):
            # Rounded rectangle (SDF).
            px = min(max(x + 0.5, margin + radius), n - margin - radius)
            py = min(max(y + 0.5, margin + radius), n - margin - radius)
            dx = x + 0.5 - px
            dy = y + 0.5 - py
            if dx * dx + dy * dy <= radius * radius:
                pixels[y][x] = (*background, 255)

    # Pulso blanco con grosor y extremos redondeados.
    thickness = 14 * scale / 2.0
    for (x1, y1), (x2, y2) in zip(PULSE, PULSE[1:]):
        ax, ay = x1 * scale, y1 * scale
        bx, by = x2 * scale, y2 * scale
        vx, vy = bx - ax, by - ay
        length2 = max(vx * vx + vy * vy, 1e-6)
        minx = max(int(min(ax, bx) - thickness - 2), 0)
        maxx = min(int(max(ax, bx) + thickness + 2), n - 1)
        miny = max(int(min(ay, by) - thickness - 2), 0)
        maxy = min(int(max(ay, by) + thickness + 2), n - 1)
        for y in range(miny, maxy + 1):
            for x in range(minx, maxx + 1):
                cx, cy = x + 0.5, y + 0.5
                t = ((cx - ax) * vx + (cy - ay) * vy) / length2
                t = 0.0 if t < 0.0 else 1.0 if t > 1.0 else t
                dx = cx - (ax + t * vx)
                dy = cy - (ay + t * vy)
                if dx * dx + dy * dy <= thickness * thickness:
                    pixels[y][x] = (*WHITE, 255)

    # Punto inferior.
    dot_r = 9 * scale
    cx, cy = 128 * scale, 196 * scale
    for y in range(max(int(cy - dot_r) - 1, 0), min(int(cy + dot_r) + 2, n)):
        for x in range(max(int(cx - dot_r) - 1, 0), min(int(cx + dot_r) + 2, n)):
            dx = x + 0.5 - cx
            dy = y + 0.5 - cy
            if dx * dx + dy * dy <= dot_r * dot_r:
                pixels[y][x] = (*WHITE, 255)

    # Downsample.
    out: list[list[tuple[int, int, int, int]]] = []
    for y in range(size):
        row = []
        for x in range(size):
            r = g = b = a = 0
            for sy in range(supersample):
                for sx in range(supersample):
                    pr, pg, pb, pa = pixels[y * supersample + sy][x * supersample + sx]
                    r += pr * pa
                    g += pg * pa
                    b += pb * pa
                    a += pa
            if a == 0:
                row.append((0, 0, 0, 0))
            else:
                row.append((r // a, g // a, b // a, a // (supersample * supersample)))
        out.append(row)
    return out


def png_bytes(pixels: list[list[tuple[int, int, int, int]]]) -> bytes:
    height = len(pixels)
    width = len(pixels[0])
    raw = bytearray()
    for row in pixels:
        raw.append(0)  # filtro None
        for r, g, b, a in row:
            raw.extend((r, g, b, a))

    def chunk(tag: bytes, data: bytes) -> bytes:
        return (
            struct.pack(">I", len(data))
            + tag
            + data
            + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
        )

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
        + chunk(b"IEND", b"")
    )


def ico_bytes(png: bytes, size: int) -> bytes:
    header = struct.pack("<HHH", 0, 1, 1)
    entry = struct.pack(
        "<BBBBHHII",
        size % 256,
        size % 256,
        0,
        0,
        1,
        32,
        len(png),
        6 + 16,
    )
    return header + entry + png


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "icons").mkdir(exist_ok=True)
    raster = {}
    for size in (128, 256, 512, 1024):
        supersample = 4 if size <= 128 else 2 if size <= 256 else 1
        pixels = draw(size, supersample)
        raster[size] = png_bytes(pixels)
        target = OUT / "icon-1024.png" if size == 1024 else OUT / "icons" / f"{size}x{size}.png"
        target.write_bytes(raster[size])
        print("png:", target)
    (OUT / "icon.ico").write_bytes(ico_bytes(raster[256], 256))
    print("ico:", OUT / "icon.ico")


if __name__ == "__main__":
    main()

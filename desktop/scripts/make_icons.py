"""生成应用图标（纯标准库，不依赖 PIL）。

标志：圆角方块、青绿→紫的渐变底，中间是一个被一道剪切开来的白色播放键——
“直播切片”的直白表达。以 3x 超采样绘制后降采样得到抗锯齿边缘。

用法：
    python desktop/scripts/make_icons.py
输出：
    desktop/src-tauri/icons/{icon.ico, 32x32.png, 128x128.png, 128x128@2x.png}
"""

from __future__ import annotations

import struct
import zlib
from pathlib import Path

SS = 3  # 超采样倍数
BASE = 256
SIZE = BASE * SS

TEAL = (0x22, 0xD3, 0xC5)
VIOLET = (0x7C, 0x6C, 0xFF)
WHITE = (0xFF, 0xFF, 0xFF)
RADIUS = 58 * SS

# 播放键轮廓（以 256 画布为基准），沿 x=CUT 剪开，左半上移、右半下移。
TRIANGLE = [(92, 74), (92, 182), (190, 128)]
CUT = 134
SHIFT = 7 * SS
GAP = 5 * SS


def _lerp(a: int, b: int, t: float) -> int:
    return round(a + (b - a) * t)


def _inside_rounded_square(x: int, y: int) -> bool:
    cx = min(max(x, RADIUS), SIZE - RADIUS)
    cy = min(max(y, RADIUS), SIZE - RADIUS)
    return (x - cx) ** 2 + (y - cy) ** 2 <= RADIUS**2


def _sign(ax: float, ay: float, bx: float, by: float, px: float, py: float) -> float:
    return (bx - ax) * (py - ay) - (by - ay) * (px - ax)


def _inside_triangle(px: float, py: float, tri: list[tuple[float, float]]) -> bool:
    (ax, ay), (bx, by), (cx, cy) = tri
    d1, d2, d3 = _sign(ax, ay, bx, by, px, py), _sign(bx, by, cx, cy, px, py), _sign(cx, cy, ax, ay, px, py)
    has_neg = d1 < 0 or d2 < 0 or d3 < 0
    has_pos = d1 > 0 or d2 > 0 or d3 > 0
    return not (has_neg and has_pos)


def _glyph(x: int, y: int) -> bool:
    left = [(p[0] * SS, p[1] * SS - SHIFT) for p in TRIANGLE]
    right = [(p[0] * SS, p[1] * SS + SHIFT) for p in TRIANGLE]
    cut = CUT * SS
    if x < cut - GAP // 2:
        return _inside_triangle(x, y, left)
    if x > cut + GAP // 2:
        return _inside_triangle(x, y, right)
    return False


def _background(x: int, y: int) -> tuple[int, int, int]:
    t = (x + y) / (2 * SIZE)
    return tuple(_lerp(a, b, t) for a, b in zip(TEAL, VIOLET, strict=True))  # type: ignore[return-value]


def render(size: int) -> list[list[tuple[int, int, int, int]]]:
    """渲染指定尺寸的 RGBA 位图（先在 SIZE 画布上绘制，再盒式降采样）。"""
    step = SIZE // size
    rows = []
    for row in range(size):
        line = []
        for col in range(size):
            r = g = b = a = 0
            for yy in range(row * step, (row + 1) * step):
                for xx in range(col * step, (col + 1) * step):
                    if not _inside_rounded_square(xx, yy):
                        continue
                    if _glyph(xx, yy):
                        pr, pg, pb = WHITE
                    else:
                        pr, pg, pb = _background(xx, yy)
                    r += pr
                    g += pg
                    b += pb
                    a += 255
            n = step * step
            line.append((r // n, g // n, b // n, a // n))
        rows.append(line)
    return rows


def _png(rows: list[list[tuple[int, int, int, int]]]) -> bytes:
    height = len(rows)
    width = len(rows[0])

    def chunk(tag: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    raw = b"".join(b"\x00" + bytes(v for px in row for v in px) for row in rows)
    header = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


def _ico(png: bytes, size: int) -> bytes:
    # Windows Vista+ 支持在 ICO 中直接嵌入 PNG。
    header = struct.pack("<HHH", 0, 1, 1)
    entry = struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(png), 22)
    return header + entry + png


def main() -> None:
    out = Path(__file__).resolve().parent.parent / "src-tauri" / "icons"
    out.mkdir(parents=True, exist_ok=True)
    big = render(BASE)
    (out / "icon.ico").write_bytes(_ico(_png(big), BASE))
    (out / "128x128@2x.png").write_bytes(_png(big))
    for size in (32, 128):
        (out / f"{size}x{size}.png").write_bytes(_png(render(size)))
    print("icons written to", out)


if __name__ == "__main__":
    main()

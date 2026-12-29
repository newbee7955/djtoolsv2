"""Generate DPI-aware 24-bit BMP brand assets for the Inno Setup wizard.

Uses only the Python standard library so installer builds require no Pillow
or other external imaging packages.
"""

from __future__ import annotations

import math
import struct
import zlib
from pathlib import Path

SIDE_SIZES = {
    100: (164, 314),
    150: (246, 471),
    200: (328, 628),
}
SMALL_SIZES = {
    100: (55, 58),
    150: (83, 87),
    200: (110, 116),
}

SIDE_TOP = (0x14, 0x78, 0x55)  # #147855
SIDE_BOTTOM = (0x0F, 0x5E, 0x43)  # #0F5E43
SIDE_EDGE = (0x0B, 0x47, 0x33)
SMALL_BG = (0xF3, 0xF7, 0xF5)  # #F3F7F5
SMALL_BORDER = (0xDE, 0xE7, 0xE3)


def _paeth(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa = abs(p - a)
    pb = abs(p - b)
    pc = abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def _decode_png(data: bytes) -> tuple[int, int, bytearray]:
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("ICO frame is not a valid PNG image")

    offset = 8
    width = height = 0
    color_type = 0
    idat = bytearray()
    seen_ihdr = False
    seen_iend = False

    while offset + 8 <= len(data):
        length, kind = struct.unpack_from(">I4s", data, offset)
        offset += 8
        if offset + length + 4 > len(data):
            raise ValueError("Truncated PNG chunk")
        payload = data[offset : offset + length]
        offset += length + 4

        if kind == b"IHDR":
            width, height, bit_depth, color_type, comp, filt, interlace = (
                struct.unpack(">IIBBBBB", payload)
            )
            if (
                width <= 0
                or height <= 0
                or bit_depth != 8
                or color_type not in (2, 6)
                or comp != 0
                or filt != 0
                or interlace != 0
            ):
                raise ValueError(
                    "Unsupported PNG format (expected non-interlaced 8-bit RGB/RGBA)"
                )
            seen_ihdr = True
        elif kind == b"IDAT":
            idat.extend(payload)
        elif kind == b"IEND":
            seen_iend = True
            break

    if not seen_ihdr or not seen_iend or not idat:
        raise ValueError("Incomplete PNG image stream")

    bpp = 4 if color_type == 6 else 3
    stride = width * bpp
    raw = zlib.decompress(bytes(idat))
    expected = height * (1 + stride)
    if len(raw) != expected:
        raise ValueError(f"Unexpected PNG payload size: {len(raw)} != {expected}")

    prev = bytearray(stride)
    rgba = bytearray(width * height * 4)
    pos = 0
    out_pos = 0

    for _ in range(height):
        ftype = raw[pos]
        pos += 1
        row = bytearray(raw[pos : pos + stride])
        pos += stride

        if ftype == 0:
            pass
        elif ftype == 1:
            for i in range(bpp, stride):
                row[i] = (row[i] + row[i - bpp]) & 0xFF
        elif ftype == 2:
            for i in range(stride):
                row[i] = (row[i] + prev[i]) & 0xFF
        elif ftype == 3:
            for i in range(stride):
                left = row[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + ((left + prev[i]) >> 1)) & 0xFF
        elif ftype == 4:
            for i in range(stride):
                left = row[i - bpp] if i >= bpp else 0
                up = prev[i]
                up_left = prev[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + _paeth(left, up, up_left)) & 0xFF
        else:
            raise ValueError(f"Unsupported PNG filter type: {ftype}")

        prev = row
        if bpp == 4:
            rgba[out_pos : out_pos + stride] = row
            out_pos += stride
        else:
            for i in range(0, stride, 3):
                rgba[out_pos] = row[i]
                rgba[out_pos + 1] = row[i + 1]
                rgba[out_pos + 2] = row[i + 2]
                rgba[out_pos + 3] = 255
                out_pos += 4

    return width, height, rgba


def _extract_largest_png(icon_path: Path) -> tuple[int, int, bytearray]:
    data = icon_path.read_bytes()
    if len(data) < 6:
        raise ValueError("ICO file is too short")
    reserved, ico_type, count = struct.unpack_from("<HHH", data, 0)
    if reserved != 0 or ico_type != 1 or count == 0:
        raise ValueError("Invalid ICO header")
    if len(data) < 6 + count * 16:
        raise ValueError("Truncated ICO directory")

    best_score = (-1, -1)
    best_frame = b""
    for index in range(count):
        entry_off = 6 + index * 16
        w_b, h_b, _colors, _res, _planes, _bpp, size, offset = struct.unpack_from(
            "<BBBBHHII", data, entry_off
        )
        if offset + size > len(data):
            raise ValueError("ICO entry points outside file bounds")
        frame = data[offset : offset + size]
        if frame[:8] != b"\x89PNG\r\n\x1a\n":
            continue
        width = w_b or 256
        height = h_b or 256
        score = (width * height, size)
        if score > best_score:
            best_score = score
            best_frame = frame

    if not best_frame:
        raise ValueError("No PNG frame found inside ICO file")
    return _decode_png(best_frame)


def _resize_rgba(
    src_w: int, src_h: int, src: bytearray, dst_w: int, dst_h: int
) -> bytearray:
    """Resize RGBA image using premultiplied-alpha bilinear filtering."""
    dst = bytearray(dst_w * dst_h * 4)
    scale_x = src_w / dst_w
    scale_y = src_h / dst_h
    max_x = src_w - 1
    max_y = src_h - 1

    out_idx = 0
    for dy in range(dst_h):
        sy = (dy + 0.5) * scale_y - 0.5
        if sy < 0.0:
            sy = 0.0
        elif sy > max_y:
            sy = float(max_y)
        y0 = int(sy)
        y1 = y0 + 1 if y0 < max_y else y0
        fy = sy - y0
        wy0 = 1.0 - fy
        row0 = y0 * src_w * 4
        row1 = y1 * src_w * 4

        for dx in range(dst_w):
            sx = (dx + 0.5) * scale_x - 0.5
            if sx < 0.0:
                sx = 0.0
            elif sx > max_x:
                sx = float(max_x)
            x0 = int(sx)
            x1 = x0 + 1 if x0 < max_x else x0
            fx = sx - x0
            wx0 = 1.0 - fx

            i00 = row0 + x0 * 4
            i10 = row0 + x1 * 4
            i01 = row1 + x0 * 4
            i11 = row1 + x1 * 4

            w00 = wx0 * wy0
            w10 = fx * wy0
            w01 = wx0 * fy
            w11 = fx * fy

            a00 = src[i00 + 3] / 255.0
            a10 = src[i10 + 3] / 255.0
            a01 = src[i01 + 3] / 255.0
            a11 = src[i11 + 3] / 255.0

            wa00 = w00 * a00
            wa10 = w10 * a10
            wa01 = w01 * a01
            wa11 = w11 * a11
            alpha = wa00 + wa10 + wa01 + wa11

            if alpha > 1e-6:
                inv = 1.0 / alpha
                r = (
                    src[i00] * wa00
                    + src[i10] * wa10
                    + src[i01] * wa01
                    + src[i11] * wa11
                ) * inv
                g = (
                    src[i00 + 1] * wa00
                    + src[i10 + 1] * wa10
                    + src[i01 + 1] * wa01
                    + src[i11 + 1] * wa11
                ) * inv
                b = (
                    src[i00 + 2] * wa00
                    + src[i10 + 2] * wa10
                    + src[i01 + 2] * wa01
                    + src[i11 + 2] * wa11
                ) * inv
                dst[out_idx] = min(255, max(0, round(r)))
                dst[out_idx + 1] = min(255, max(0, round(g)))
                dst[out_idx + 2] = min(255, max(0, round(b)))
                dst[out_idx + 3] = min(255, max(0, round(alpha * 255.0)))
            out_idx += 4

    return dst


def _clamp_byte(value: float) -> int:
    if value <= 0.0:
        return 0
    if value >= 255.0:
        return 255
    return int(round(value))


def _smoothstep(edge0: float, edge1: float, x: float) -> float:
    t = (x - edge0) / (edge1 - edge0)
    if t <= 0.0:
        return 0.0
    if t >= 1.0:
        return 1.0
    return t * t * (3.0 - 2.0 * t)


def _blend_over(
    canvas: bytearray,
    width: int,
    x: int,
    y: int,
    r: float,
    g: float,
    b: float,
    alpha: float,
) -> None:
    if alpha <= 0.0:
        return
    if alpha > 1.0:
        alpha = 1.0
    inv = 1.0 - alpha
    idx = (y * width + x) * 3
    canvas[idx] = _clamp_byte(canvas[idx] * inv + r * alpha)
    canvas[idx + 1] = _clamp_byte(canvas[idx + 1] * inv + g * alpha)
    canvas[idx + 2] = _clamp_byte(canvas[idx + 2] * inv + b * alpha)


def _blit_icon(
    canvas: bytearray,
    canvas_w: int,
    canvas_h: int,
    icon_w: int,
    icon_h: int,
    icon: bytearray,
    left: int,
    top: int,
) -> None:
    for iy in range(icon_h):
        dy = top + iy
        if dy < 0 or dy >= canvas_h:
            continue
        for ix in range(icon_w):
            dx = left + ix
            if dx < 0 or dx >= canvas_w:
                continue
            sidx = (iy * icon_w + ix) * 4
            a = icon[sidx + 3] / 255.0
            if a > 0.0:
                _blend_over(
                    canvas,
                    canvas_w,
                    dx,
                    dy,
                    icon[sidx],
                    icon[sidx + 1],
                    icon[sidx + 2],
                    a,
                )


def _write_bmp24(path: Path, width: int, height: int, rgb: bytearray) -> None:
    row_bytes = width * 3
    pad = (4 - (row_bytes % 4)) % 4
    stride = row_bytes + pad
    pixel_size = stride * height
    file_size = 54 + pixel_size
    file_header = struct.pack("<2sIHHI", b"BM", file_size, 0, 0, 54)
    info_header = struct.pack(
        "<IiiHHIIIIII", 40, width, height, 1, 24, 0, pixel_size, 2835, 2835, 0, 0
    )
    padding = b"\x00" * pad
    out = bytearray(file_size)
    out[0:14] = file_header
    out[14:54] = info_header
    pos = 54
    for y in range(height - 1, -1, -1):
        row_start = y * row_bytes
        for x in range(width):
            p = row_start + x * 3
            out[pos] = rgb[p + 2]  # B
            out[pos + 1] = rgb[p + 1]  # G
            out[pos + 2] = rgb[p]  # R
            pos += 3
        if pad:
            out[pos : pos + pad] = padding
            pos += pad
    path.write_bytes(out)


def _render_side(
    width: int,
    height: int,
    src_w: int,
    src_h: int,
    src_rgba: bytearray,
) -> bytearray:
    canvas = bytearray(width * height * 3)
    inv_h = 1.0 / max(1, height - 1)
    cx = width * 0.5
    icon_cy = height * 0.37

    # Subtle ambient circle centers (relative coordinates for DPI invariance).
    glow_x, glow_y, glow_r = width * 0.12, height * 0.08, width * 0.92
    ring_x, ring_y, ring_r = width * 0.88, height * 0.86, width * 0.62
    badge_r = width * 0.33

    for y in range(height):
        t = y * inv_h
        base_r = SIDE_TOP[0] + (SIDE_BOTTOM[0] - SIDE_TOP[0]) * t
        base_g = SIDE_TOP[1] + (SIDE_BOTTOM[1] - SIDE_TOP[1]) * t
        base_b = SIDE_TOP[2] + (SIDE_BOTTOM[2] - SIDE_TOP[2]) * t
        row = y * width * 3

        for x in range(width):
            r, g, b = base_r, base_g, base_b

            # Soft top-left radial highlight.
            gd = math.hypot(x - glow_x, y - glow_y) / glow_r
            if gd < 1.0:
                gl = (1.0 - gd) ** 2 * 0.11
                r = r * (1.0 - gl) + 255.0 * gl
                g = g * (1.0 - gl) + 255.0 * gl
                b = b * (1.0 - gl) + 255.0 * gl

            # Subtle geometric ring in the lower corner.
            rd = math.hypot(x - ring_x, y - ring_y)
            ring_edge = abs(rd - ring_r)
            if ring_edge < 2.2:
                ra = (1.0 - _smoothstep(0.5, 2.2, ring_edge)) * 0.14
                r = r * (1.0 - ra) + 230.0 * ra
                g = g * (1.0 - ra) + 249.0 * ra
                b = b * (1.0 - ra) + 240.0 * ra

            # Filled translucent circle behind the centered logo.
            bd = math.hypot(x - cx, y - icon_cy)
            if bd < badge_r + 1.5:
                ba = (1.0 - _smoothstep(badge_r - 1.0, badge_r + 1.0, bd)) * 0.12
                r = r * (1.0 - ba) + 255.0 * ba
                g = g * (1.0 - ba) + 255.0 * ba
                b = b * (1.0 - ba) + 255.0 * ba

            idx = row + x * 3
            canvas[idx] = _clamp_byte(r)
            canvas[idx + 1] = _clamp_byte(g)
            canvas[idx + 2] = _clamp_byte(b)

    # Crisp 1px accent edge on the right side bordering the wizard page.
    for y in range(height):
        idx = (y * width + (width - 1)) * 3
        canvas[idx] = SIDE_EDGE[0]
        canvas[idx + 1] = SIDE_EDGE[1]
        canvas[idx + 2] = SIDE_EDGE[2]

    # Subtle horizontal divider accent bar below the icon badge.
    bar_w = max(24, round(width * 0.24))
    bar_h = max(2, round(width / 82.0))
    bar_x0 = (width - bar_w) // 2
    bar_y0 = round(icon_cy + badge_r + height * 0.055)
    for y in range(bar_y0, min(height, bar_y0 + bar_h)):
        for x in range(bar_x0, min(width, bar_x0 + bar_w)):
            _blend_over(canvas, width, x, y, 200.0, 244.0, 224.0, 0.55)

    # Three minimal decorative dots near the bottom edge.
    dot_y = round(height * 0.90)
    dot_r = max(1.6, width * 0.015)
    dot_gap = width * 0.075
    for offset in (-1, 0, 1):
        dot_x = cx + offset * dot_gap
        alpha_max = 0.50 if offset == 0 else 0.24
        for y in range(max(0, int(dot_y - dot_r - 2)), min(height, int(dot_y + dot_r + 3))):
            for x in range(
                max(0, int(dot_x - dot_r - 2)), min(width, int(dot_x + dot_r + 3))
            ):
                d = math.hypot(x - dot_x, y - dot_y)
                if d < dot_r + 1.0:
                    da = (1.0 - _smoothstep(dot_r - 0.6, dot_r + 0.8, d)) * alpha_max
                    _blend_over(canvas, width, x, y, 214.0, 248.0, 232.0, da)

    icon_size = round(width * 0.50)
    icon = _resize_rgba(src_w, src_h, src_rgba, icon_size, icon_size)
    icon_left = (width - icon_size) // 2
    icon_top = round(icon_cy - icon_size * 0.5)
    _blit_icon(canvas, width, height, icon_size, icon_size, icon, icon_left, icon_top)
    return canvas


def _render_small(
    width: int,
    height: int,
    src_w: int,
    src_h: int,
    src_rgba: bytearray,
) -> bytearray:
    canvas = bytearray(width * height * 3)
    for y in range(height):
        row = y * width * 3
        for x in range(width):
            idx = row + x * 3
            canvas[idx] = SMALL_BG[0]
            canvas[idx + 1] = SMALL_BG[1]
            canvas[idx + 2] = SMALL_BG[2]

    # Subtle 1px hairline border along bottom/left/right edge for definition.
    for x in range(width):
        idx = ((height - 1) * width + x) * 3
        canvas[idx] = SMALL_BORDER[0]
        canvas[idx + 1] = SMALL_BORDER[1]
        canvas[idx + 2] = SMALL_BORDER[2]

    icon_size = max(16, round(min(width, height) * 0.78))
    icon = _resize_rgba(src_w, src_h, src_rgba, icon_size, icon_size)
    left = (width - icon_size) // 2
    top = (height - icon_size) // 2
    _blit_icon(canvas, width, height, icon_size, icon_size, icon, left, top)
    return canvas


def generate(
    icon_path: Path, out_dir: Path, label: str = "豆角 2.0"
) -> dict[str, str]:
    """Generate side and small wizard BMPs for 100%, 150%, and 200% DPI scales.

    Returns a mapping from BMP filename to its output path string.
    ``label`` is accepted for caller metadata compatibility; no font assets are bundled.
    """
    _ = label
    icon_path = Path(icon_path)
    out_dir = Path(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    src_w, src_h, src_rgba = _extract_largest_png(icon_path)
    outputs: dict[str, str] = {}

    for scale, (w, h) in SIDE_SIZES.items():
        name = f"wizard-side-{scale}.bmp"
        target = out_dir / name
        _write_bmp24(target, w, h, _render_side(w, h, src_w, src_h, src_rgba))
        outputs[name] = str(target)

    for scale, (w, h) in SMALL_SIZES.items():
        name = f"wizard-small-{scale}.bmp"
        target = out_dir / name
        _write_bmp24(target, w, h, _render_small(w, h, src_w, src_h, src_rgba))
        outputs[name] = str(target)

    return outputs

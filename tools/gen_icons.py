#!/usr/bin/env python3
"""Deterministic icon and logo generator for the LRD desktop GUI.

Pure standard library: rasterizes simple SDF shapes into RGBA PNG files and
packs the application icons into a PNG-compressed Windows ICO. Run from the
repository root:  python3 tools/gen_icons.py
"""
import math
import os
import struct
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
GUI = os.path.join(ROOT, "crates", "lrd-gui")
ICONS = os.path.join(GUI, "icons")
ASSETS = os.path.join(GUI, "assets")

VARIANTS = {
    "dark": (0xCB, 0xD5, 0xE1, 255),   # for dark theme
    "light": (0x47, 0x55, 0x69, 255),  # for light theme
    "white": (0xFF, 0xFF, 0xFF, 255),  # for accent buttons
}


def clamp(v, lo=0.0, hi=1.0):
    return lo if v < lo else hi if v > hi else v


def write_png(path, width, height, rgba):
    def chunk(tag, data):
        c = struct.pack(">I", len(data)) + tag + data
        return c + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    raw = bytearray()
    for y in range(height):
        raw.append(0)
        raw.extend(rgba[y * width * 4:(y + 1) * width * 4])
    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(raw), 9))
    png += chunk(b"IEND", b"")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(png)


class Mask:
    """Coverage mask in a 24x24 design grid, stored at `scale` px per unit."""

    def __init__(self, scale=4, size=24):
        self.s = scale
        self.n = int(size * scale)
        self.a = [0.0] * (self.n * self.n)

    def _blend(self, x, y, cov, erase=False):
        if x < 0 or y < 0 or x >= self.n or y >= self.n:
            return
        i = y * self.n + x
        if erase:
            self.a[i] *= (1.0 - cov)
        else:
            if cov > self.a[i]:
                self.a[i] = cov

    def _bbox(self, x0, y0, x1, y1):
        p = self.s / 4.0  # pixel footprint in design units
        return (
            max(0, int(math.floor((x0 - p) * self.s))),
            max(0, int(math.floor((y0 - p) * self.s))),
            min(self.n, int(math.ceil((x1 + p) * self.s)) + 1),
            min(self.n, int(math.ceil((y1 + p) * self.s)) + 1),
        )

    def _sdf(self, sdf, x0, y0, x1, y1, erase=False):
        px0, py0, px1, py1 = self._bbox(x0, y0, x1, y1)
        s = self.s
        for py in range(py0, py1):
            cy = (py + 0.5) / s
            for px in range(px0, px1):
                cx = (px + 0.5) / s
                d = sdf(cx, cy)
                cov = clamp(0.5 - d * s)
                if cov > 0:
                    self._blend(px, py, cov, erase)

    # -- primitives -------------------------------------------------------
    def line(self, p, q, w=2.0, erase=False):
        (x1, y1), (x2, y2) = p, q
        dx, dy = x2 - x1, y2 - y1
        l2 = dx * dx + dy * dy or 1e-9
        r = w / 2.0

        def sdf(x, y):
            t = clamp(((x - x1) * dx + (y - y1) * dy) / l2)
            px, py = x1 + t * dx, y1 + t * dy
            return math.hypot(x - px, y - py) - r

        self._sdf(sdf, min(x1, x2) - r, min(y1, y2) - r, max(x1, x2) + r, max(y1, y2) + r, erase)

    def poly(self, pts, w=2.0, closed=False, erase=False):
        seq = list(pts) + ([pts[0]] if closed else [])
        for a, b in zip(seq, seq[1:]):
            self.line(a, b, w, erase)

    def circle(self, c, r, w=2.0, erase=False):
        cx, cy = c
        rr = r
        h = w / 2.0

        def sdf(x, y):
            return abs(math.hypot(x - cx, y - cy) - rr) - h

        self._sdf(sdf, cx - rr - h, cy - rr - h, cx + rr + h, cy + rr + h, erase)

    def disc(self, c, r, erase=False):
        cx, cy = c

        def sdf(x, y):
            return math.hypot(x - cx, y - cy) - r

        self._sdf(sdf, cx - r, cy - r, cx + r, cy + r, erase)

    def rrect(self, x, y, w, h, rad, stroke=2.0, erase=False):
        """Rounded rectangle: filled when stroke is None, else stroked."""
        cx, cy = x + w / 2.0, y + h / 2.0
        hw, hh = w / 2.0 - rad, h / 2.0 - rad

        def sdf(xx, yy):
            qx = abs(xx - cx) - hw
            qy = abs(yy - cy) - hh
            d = math.hypot(max(qx, 0.0), max(qy, 0.0)) + min(max(qx, qy), 0.0) - rad
            return d if stroke is None else abs(d) - stroke / 2.0

        self._sdf(sdf, x - 1, y - 1, x + w + 1, y + h + 1, erase)

    def fill_poly(self, pts, erase=False):
        n = len(pts)
        ys = [p[1] for p in pts]
        xs = [p[0] for p in pts]
        px0, py0, px1, py1 = self._bbox(min(xs), min(ys), max(xs), max(ys))
        s = self.s
        sub = 3
        for py in range(py0, py1):
            for px in range(px0, px1):
                hits = 0
                for sy in range(sub):
                    yy = (py + (sy + 0.5) / sub) / s
                    for sx in range(sub):
                        xx = (px + (sx + 0.5) / sub) / s
                        inside = False
                        j = n - 1
                        for i in range(n):
                            xi, yi = pts[i]
                            xj, yj = pts[j]
                            if (yi > yy) != (yj > yy):
                                xint = (xj - xi) * (yy - yi) / (yj - yi + 1e-12) + xi
                                if xx < xint:
                                    inside = not inside
                            j = i
                        if inside:
                            hits += 1
                if hits:
                    self._blend(px, py, hits / (sub * sub), erase)

    def arc(self, c, r, a0, a1, w=2.0, erase=False, steps=18):
        pts = []
        for i in range(steps + 1):
            t = a0 + (a1 - a0) * i / steps
            pts.append((c[0] + r * math.cos(t), c[1] + r * math.sin(t)))
        self.poly(pts, w, erase=erase)

    # -- output -----------------------------------------------------------
    def downsample(self, out_size=48):
        """Return an out_size x out_size list of alpha values (0..1)."""
        n = self.n
        k = n // out_size
        out = []
        for y in range(out_size):
            for x in range(out_size):
                acc = 0.0
                for dy in range(k):
                    row = (y * k + dy) * n + x * k
                    for dx in range(k):
                        acc += self.a[row + dx]
                out.append(acc / (k * k))
        return out


def star_points(c=(12, 12), outer=9.0, inner=4.0):
    pts = []
    for i in range(10):
        ang = -math.pi / 2 + i * math.pi / 5
        r = outer if i % 2 == 0 else inner
        pts.append((c[0] + r * math.cos(ang), c[1] + r * math.sin(ang)))
    return pts


def icon_mask(name):
    m = Mask()
    if name == "dashboard":
        for (x, y) in [(3, 3), (14, 3), (3, 14), (14, 14)]:
            m.rrect(x, y, 7, 7, 1.6, stroke=2.0)
    elif name == "devices":
        m.rrect(3, 4, 18, 12, 2.0, stroke=2.0)
        m.line((9, 20), (15, 20), 2.0)
        m.line((12, 16), (12, 20), 2.0)
    elif name == "host":
        m.disc((12, 10), 2.2)
        m.arc((12, 10), 5.5, math.radians(200), math.radians(340), 2.0, steps=10)
        m.arc((12, 10), 5.5, math.radians(20), math.radians(160), 2.0, steps=10)
        m.arc((12, 10), 9.0, math.radians(205), math.radians(335), 2.0, steps=12)
        m.arc((12, 10), 9.0, math.radians(25), math.radians(155), 2.0, steps=12)
        m.line((12, 13), (12, 21), 2.0)
    elif name == "settings":
        m.circle((12, 12), 3.2, 2.0)
        for i in range(8):
            a = i * math.pi / 4
            m.line((12 + 6.5 * math.cos(a), 12 + 6.5 * math.sin(a)),
                   (12 + 9.3 * math.cos(a), 12 + 9.3 * math.sin(a)), 2.4)
    elif name == "diagnostics":
        m.poly([(2.5, 12), (7, 12), (9.5, 5), (13, 19), (15.5, 12), (21.5, 12)], 2.0)
    elif name == "search":
        m.circle((10.5, 10.5), 6.2, 2.0)
        m.line((15.2, 15.2), (20.8, 20.8), 2.2)
    elif name == "refresh":
        m.arc((12, 12), 7.5, math.radians(-50), math.radians(250), 2.0, steps=22)
        m.poly([(15.5, 3.6), (18.2, 7.5), (13.5, 8.6)], 2.0)
    elif name == "plus":
        m.line((12, 5), (12, 19), 2.2)
        m.line((5, 12), (19, 12), 2.2)
    elif name == "close":
        m.line((6, 6), (18, 18), 2.2)
        m.line((18, 6), (6, 18), 2.2)
    elif name == "check":
        m.poly([(4.5, 12.5), (9.5, 17.5), (19.5, 6.5)], 2.4)
    elif name == "star":
        m.poly(star_points(), 1.8, closed=True)
    elif name == "star_filled":
        m.fill_poly(star_points())
    elif name == "trash":
        m.rrect(6, 7, 12, 13.5, 2.0, stroke=2.0)
        m.line((3.5, 7), (20.5, 7), 2.0)
        m.poly([(9, 7), (9, 4.5), (15, 4.5), (15, 7)], 2.0)
        m.line((10, 11), (10, 16.5), 2.0)
        m.line((14, 11), (14, 16.5), 2.0)
    elif name == "ban":
        m.circle((12, 12), 8.5, 2.0)
        m.line((6.2, 6.2), (17.8, 17.8), 2.0)
    elif name == "lock":
        m.rrect(5, 10.5, 14, 10, 2.2, stroke=2.0)
        m.poly([(8, 10.5), (8, 8), (9.3, 5.8), (12, 4.5), (14.7, 5.8), (16, 8), (16, 10.5)], 2.0)
        m.disc((12, 15.2), 1.4)
        m.line((12, 15.8), (12, 17.6), 2.0)
    elif name == "shield":
        m.poly([(12, 3), (20, 6), (20, 12), (16.5, 17.5), (12, 21), (7.5, 17.5), (4, 12), (4, 6)],
               2.0, closed=True)
        m.poly([(8.5, 12), (11, 14.5), (15.5, 9.5)], 2.0)
    elif name == "globe":
        m.circle((12, 12), 8.5, 2.0)
        pts = []
        for i in range(25):
            t = 2 * math.pi * i / 24
            pts.append((12 + 3.8 * math.cos(t), 12 + 8.4 * math.sin(t)))
        m.poly(pts, 1.9)
        m.line((3.7, 12), (20.3, 12), 1.9)
        m.poly([(5.5, 7.5), (18.5, 7.5)], 1.9)
        m.poly([(5.5, 16.5), (18.5, 16.5)], 1.9)
    elif name == "moon":
        m.disc((12, 12), 8.2)
        m.disc((16.8, 8.8), 7.2, erase=True)
    elif name == "sun":
        m.circle((12, 12), 4.0, 2.0)
        for i in range(8):
            a = i * math.pi / 4
            m.line((12 + 7.0 * math.cos(a), 12 + 7.0 * math.sin(a)),
                   (12 + 9.4 * math.cos(a), 12 + 9.4 * math.sin(a)), 2.2)
    elif name == "info":
        m.circle((12, 12), 9, 2.0)
        m.line((12, 11), (12, 16.5), 2.2)
        m.disc((12, 7.6), 1.2)
    elif name == "download":
        m.line((12, 3.5), (12, 15), 2.2)
        m.poly([(7, 10.5), (12, 15.5), (17, 10.5)], 2.2)
        m.line((4, 19.5), (20, 19.5), 2.2)
    elif name == "upload":
        m.line((12, 16), (12, 4), 2.2)
        m.poly([(7, 8.5), (12, 3.5), (17, 8.5)], 2.2)
        m.line((4, 19.5), (20, 19.5), 2.2)
    elif name == "folder":
        m.poly([(3, 19), (3, 6), (9.5, 6), (11.5, 8.5), (21, 8.5), (21, 19)], 2.0, closed=True)
    elif name == "chat":
        m.rrect(3, 4, 18, 12.5, 3.0, stroke=2.0)
        m.poly([(8, 16.5), (7, 21), (12.5, 16.5)], 2.0)
    elif name == "clipboard":
        m.rrect(5, 4.5, 14, 16.5, 2.2, stroke=2.0)
        m.rrect(9, 2.8, 6, 3.4, 1.2, stroke=1.8)
        m.line((9, 10.5), (15, 10.5), 1.8)
        m.line((9, 14), (13.5, 14), 1.8)
    elif name == "record":
        m.circle((12, 12), 8.5, 2.0)
        m.disc((12, 12), 4.2)
    elif name == "stop":
        m.rrect(6, 6, 12, 12, 2.0, stroke=None)
    elif name == "play":
        m.fill_poly([(8, 4.8), (19, 12), (8, 19.2)])
    elif name == "fullscreen":
        m.poly([(4, 9), (4, 4), (9, 4)], 2.2)
        m.poly([(15, 4), (20, 4), (20, 9)], 2.2)
        m.poly([(20, 15), (20, 20), (15, 20)], 2.2)
        m.poly([(9, 20), (4, 20), (4, 15)], 2.2)
    elif name == "link":
        m.circle((5.5, 12), 2.6, 2.0)
        m.circle((18.5, 12), 2.6, 2.0)
        m.line((8.1, 12), (15.9, 12), 2.0)
    elif name == "power":
        m.line((12, 3), (12, 11), 2.2)
        m.arc((12, 13), 7.5, math.radians(-55), math.radians(235), 2.2, steps=24)
    elif name == "eye":
        m.poly([(2, 12), (6, 8), (12, 6), (18, 8), (22, 12), (18, 16), (12, 18), (6, 16)],
               2.0, closed=True)
        m.disc((12, 12), 2.6)
    elif name == "pencil":
        m.poly([(4, 20), (5, 15), (15.5, 4.5), (19.5, 8.5), (9, 19)], 2.0, closed=True)
        m.line((14, 6), (18, 10), 1.9)
    elif name == "wifi":
        m.arc((12, 19), 9.5, math.radians(-140), math.radians(-40), 2.0, steps=16)
        m.arc((12, 19), 6.0, math.radians(-140), math.radians(-40), 2.0, steps=14)
        m.arc((12, 19), 2.7, math.radians(-140), math.radians(-40), 2.0, steps=10)
        m.disc((12, 19), 1.3)
    elif name == "warning":
        m.poly([(12, 3), (22, 20), (2, 20)], 2.0, closed=True)
        m.line((12, 9), (12, 14.2), 2.2)
        m.disc((12, 17), 1.2)
    elif name == "arrow_right":
        m.line((4, 12), (19, 12), 2.2)
        m.poly([(13.5, 6.5), (19.5, 12), (13.5, 17.5)], 2.2)
    else:
        raise SystemExit(f"unknown icon {name}")
    return m


ICON_NAMES = [
    "dashboard", "devices", "host", "settings", "diagnostics", "search", "refresh",
    "plus", "close", "check", "star", "star_filled", "trash", "ban", "lock", "shield",
    "globe", "moon", "sun", "info", "download", "upload", "folder", "chat", "clipboard",
    "record", "stop", "play", "fullscreen", "link", "power", "eye", "pencil", "wifi",
    "warning", "arrow_right",
]


def save_icon(name, alpha, color):
    out = bytearray(len(alpha) * 4)
    r, g, b, a = color
    for i, cov in enumerate(alpha):
        out[i * 4] = r
        out[i * 4 + 1] = g
        out[i * 4 + 2] = b
        out[i * 4 + 3] = int(round(clamp(cov) * a))
    return bytes(out)


def make_app_icon(size):
    """Application icon: indigo-to-cyan rounded square with a white monitor
    and link arcs."""
    scale = size / 24.0
    buf = bytearray(size * size * 4)
    r_out = 5.2
    for y in range(size):
        for x in range(size):
            px = (x + 0.5) / scale
            py = (y + 0.5) / scale
            qx = abs(px - 12) - (12 - r_out)
            qy = abs(py - 12) - (12 - r_out)
            d = math.hypot(max(qx, 0), max(qy, 0)) + min(max(qx, qy), 0) - r_out
            cov = clamp(0.5 - d * scale)
            if cov <= 0:
                continue
            t = clamp((px + py) / 48.0)
            # indigo (#4f46e5) -> cyan (#0ea5e9)
            r = 0x4F + (0x0E - 0x4F) * t
            g = 0x46 + (0xA5 - 0x46) * t
            b = 0xE5 + (0xE9 - 0xE5) * t
            # subtle top-left highlight
            hl = clamp(1.0 - math.hypot(px - 5, py - 4) / 14.0) * 0.14
            r = r + (255 - r) * hl
            g = g + (255 - g) * hl
            b = b + (255 - b) * hl
            i = (y * size + x) * 4
            buf[i:i + 4] = bytes((int(r), int(g), int(b), int(cov * 255)))
    m = Mask(scale=size / 24.0)
    # Monitor outline
    m.rrect(4.2, 5.2, 15.6, 10.6, 1.8, stroke=1.5)
    # Stand
    m.line((12, 15.8), (12, 18.6), 1.5)
    m.line((8.2, 19.0), (15.8, 19.0), 1.5)
    # Signal arcs inside the screen
    m.disc((12, 10.6), 1.25)
    m.arc((12, 10.6), 3.0, math.radians(215), math.radians(325), 1.3, steps=12)
    m.arc((12, 10.6), 3.0, math.radians(35), math.radians(145), 1.3, steps=12)
    alpha = m.downsample(size)
    for i, cov in enumerate(alpha):
        if cov <= 0:
            continue
        x = i % size
        y = i // size
        j = (y * size + x) * 4
        a = cov
        for c in range(3):
            buf[j + c] = int(buf[j + c] * (1 - a) + 255 * a)
        buf[j + 3] = max(buf[j + 3], int(cov * 255))
    return bytes(buf)


def write_ico(path, pngs):
    """Pack (size, png_bytes) entries into a PNG-compressed ICO."""
    n = len(pngs)
    header = struct.pack("<HHH", 0, 1, n)
    entries = b""
    offset = 6 + 16 * n
    data = b""
    for size, png in pngs:
        w = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", w, w, 0, 0, 1, 32, len(png), offset)
        offset += len(png)
        data += png
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(header + entries + data)


def read_png_bytes(path):
    with open(path, "rb") as f:
        return f.read()


def main():
    os.makedirs(ASSETS, exist_ok=True)
    for name in ICON_NAMES:
        mask = icon_mask(name)
        alpha = mask.downsample(48)
        for variant, color in VARIANTS.items():
            rgba = save_icon(name, alpha, color)
            write_png(os.path.join(ICONS, variant, name + ".png"), 48, 48, rgba)
    # Application icon set
    for size in (32, 64, 128, 256):
        rgba = make_app_icon(size)
        write_png(os.path.join(ASSETS, f"icon-{size}.png"), size, size, rgba)
    ico_entries = []
    for size in (16, 32, 48, 64, 128, 256):
        rgba = make_app_icon(size)
        tmp = os.path.join(ASSETS, f".ico-{size}.png")
        write_png(tmp, size, size, rgba)
        ico_entries.append((size, read_png_bytes(tmp)))
        os.remove(tmp)
    write_ico(os.path.join(ASSETS, "lrd.ico"), ico_entries)
    # Tray icon: the app icon on transparent background, small
    tray = make_app_icon(64)
    write_png(os.path.join(ASSETS, "tray.png"), 64, 64, tray)
    print(f"generated {len(ICON_NAMES)} icons x {len(VARIANTS)} variants and app assets")


if __name__ == "__main__":
    main()

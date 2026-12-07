#!/usr/bin/env python3
"""AiClient's icons: the app's own icon with a red "CLIENT" ribbon across its bottom-right corner, so a client build
never looks like the editor's own app. The same file is in filmcraft-adzim and vektorkraf-adzim.

  python3 -I adzim/brand/make_client_icon.py adzim/brand/VectorAI.icns "VectorAI (Client)"

writes beside the source icon:
  <Name>-Client.icns        the Mac app's icon (make_app.sh --client)
  <name>-client-512.png     the Dock icon while it runs (macOS grid, with Apple's margin)
  <name>-client-256.png     the window and taskbar icon on Windows (the tile alone, no margin)
  <name>-client.ico         the Start menu shortcut's icon (AiClient's installer)
Rendering: Google Chrome headless (SVG -> PNG), sips, iconutil; all on macOS already. The outputs are committed, so a
Windows build needs none of this."""
import base64, struct, subprocess, sys, tempfile, zlib
from pathlib import Path

CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
RED, INK = "#E5262E", "#FFFFFF"


def png_alpha_box(data):
    """the box (x0, y0, x1, y1) of a PNG's visible pixels (8-bit RGBA, as iconutil writes them)"""
    w, h = struct.unpack(">II", data[16:24])
    assert data[24] == 8 and data[25] == 6, "8-bit RGBA expected"
    idat, i = b"", 8
    while i < len(data):
        n, kind = struct.unpack(">I4s", data[i:i + 8])
        if kind == b"IDAT": idat += data[i + 8:i + 8 + n]
        i += 12 + n
    raw, bpp, stride = zlib.decompress(idat), 4, w * 4
    rows, prev, pos = [], bytearray(stride), 0
    for _ in range(h):
        f, line = raw[pos], bytearray(raw[pos + 1:pos + 1 + stride]); pos += 1 + stride
        for x in range(stride):
            a = line[x - bpp] if x >= bpp else 0
            b, c = prev[x], prev[x - bpp] if x >= bpp else 0
            if f == 1: line[x] = (line[x] + a) & 255
            elif f == 2: line[x] = (line[x] + b) & 255
            elif f == 3: line[x] = (line[x] + (a + b) // 2) & 255
            elif f == 4:
                p = a + b - c; pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[x] = (line[x] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        rows.append(line); prev = line
    ys = [y for y, r in enumerate(rows) if any(r[3::4][k] > 200 for k in range(w))]
    xs = [x for x in range(w) if any(rows[y][x * 4 + 3] > 200 for y in ys[::4])]
    return xs[0], ys[0], xs[-1] + 1, ys[-1] + 1


def svg(png, box, crop):
    """the icon with the ribbon, 1024 px; `crop` = the tile alone (box) instead of the whole macOS grid"""
    x0, y0, x1, y1 = box
    size = x1 - x0
    r = size * 0.225                                   # the tile's corner radius (macOS's squircle, closely)
    d = size * 0.20                                    # the ribbon's centre, this far from the corner on each axis
    cx, cy, band, font = x1 - d, y1 - d, size * 0.125, size * 0.075
    view = f"{x0} {y0} {size} {size}" if crop else "0 0 1024 1024"
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="{view}">'
            f'<defs><clipPath id="t"><rect x="{x0}" y="{y0}" width="{size}" height="{size}" rx="{r}"/></clipPath>'
            f'<filter id="s" x="-10%" y="-50%" width="120%" height="200%"><feDropShadow dx="0" dy="{size * 0.006}" '
            f'stdDeviation="{size * 0.008}" flood-color="#000" flood-opacity="0.35"/></filter></defs>'
            f'<image href="data:image/png;base64,{base64.b64encode(png).decode()}" x="0" y="0" width="1024" height="1024"/>'
            f'<g clip-path="url(#t)"><g transform="translate({cx} {cy}) rotate(-45)" filter="url(#s)">'
            f'<rect x="{-size}" y="{-band / 2}" width="{2 * size}" height="{band}" fill="{RED}"/>'
            f'<text x="0" y="0" text-anchor="middle" dominant-baseline="central" fill="{INK}" '
            f'font-family="-apple-system, Helvetica Neue, Arial, sans-serif" font-weight="800" font-size="{font}" '
            f'letter-spacing="{font * 0.12}">CLIENT</text></g></g></svg>')


def render(svg_text, out, tmp):
    f = Path(tmp) / "icon.svg"
    f.write_text(svg_text)
    subprocess.run([CHROME, "--headless=new", "--disable-gpu", "--hide-scrollbars", f"--user-data-dir={tmp}/profile",
                    "--default-background-color=00000000", "--window-size=1024,1024", f"--screenshot={out}", f.as_uri()],
                   check=True, capture_output=True)


def sized(src, px, out):
    subprocess.run(["sips", "-z", str(px), str(px), str(src), "--out", str(out)], check=True, capture_output=True)


def ico(pngs, out):
    """an .ico holding PNG images (Windows Vista and later read them)"""
    head = struct.pack("<HHH", 0, 1, len(pngs))
    entries, blobs, at = b"", b"", 6 + 16 * len(pngs)
    for px, data in pngs:
        entries += struct.pack("<BBBBHHII", px % 256, px % 256, 0, 0, 1, 32, len(data), at)
        blobs += data; at += len(data)
    Path(out).write_bytes(head + entries + blobs)


def main():
    src, name = Path(sys.argv[1]).resolve(), sys.argv[2]               # VectorAI.icns, "VectorAI (Client)"
    base = name.replace(" (Client)", "")
    out = src.parent
    with tempfile.TemporaryDirectory() as tmp:
        subprocess.run(["iconutil", "-c", "iconset", "-o", f"{tmp}/src.iconset", str(src)], check=True)
        png = Path(f"{tmp}/src.iconset/icon_512x512@2x.png").read_bytes()
        box = png_alpha_box(png)
        mac, tile = Path(tmp) / "mac.png", Path(tmp) / "tile.png"
        render(svg(png, box, False), mac, tmp)
        render(svg(png, box, True), tile, tmp)
        iconset = Path(tmp) / "client.iconset"; iconset.mkdir()
        for px in (16, 32, 128, 256, 512):
            sized(mac, px, iconset / f"icon_{px}x{px}.png")
            sized(mac, px * 2, iconset / f"icon_{px}x{px}@2x.png")
        subprocess.run(["iconutil", "-c", "icns", "-o", str(out / f"{base}-Client.icns"), str(iconset)], check=True)
        sized(mac, 512, out / f"{base.lower()}-client-512.png")
        sized(tile, 256, out / f"{base.lower()}-client-256.png")
        parts = []
        for px in (16, 32, 48, 256):
            p = Path(tmp) / f"ico{px}.png"; sized(tile, px, p); parts.append((px, p.read_bytes()))
        ico(parts, out / f"{base.lower()}-client.ico")
    print(f"{name}: tile {box}, wrote {base}-Client.icns, {base.lower()}-client-512.png, -256.png, .ico in {out}")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""AdzimKraf icons, palette B "Malam neon": one dark rounded square per app, a neon symbol, and the family's corner fold.
  python3 -I adzim/brand/make_icons.py            -> adzim/brand/<app>.svg, <app>-1024.png, and VideoKraf's app icons
                                                     (assets/app-icon: PNG sizes, .icns, .svg) for this fork
Rendering: Google Chrome headless (SVG -> PNG), sips (sizes), iconutil (.icns); all on macOS already."""
import shutil, subprocess, tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"

BG = "#15151C"                       # the body of every icon
EDGE = "#FFFFFF"                     # a faint rim, so the dark icon still reads on a dark Dock
APPS = {                             # id: (name, neon colour)
    "videokraf": ("VideoKraf", "#FF5470"),
    "fotokraf": ("FotoKraf", "#FFC233"),
    "vektorkraf": ("VektorKraf", "#4D8DFF"),
    "audiokraf": ("AudioKraf", "#A066FF"),
    "efekkraf": ("EfekKraf", "#2EE6B0"),
}
GLYPH = {                            # drawn on a 100 x 100 grid
    # a film strip (holes along both edges) with a play mark: a film frame, not a video-site logo
    "videokraf": lambda c: f'<rect x="20" y="27" width="60" height="46" rx="5" fill="none" stroke="{c}" stroke-width="5"/>'
                           + "".join(f'<rect x="{x}" y="{y}" width="5" height="5" rx="1" fill="{c}"/>'
                                     for x in (27, 38, 49, 60, 70) for y in (32, 63))
                           + f'<path d="M45 42 L58 50 L45 58 Z" fill="{c}"/>',
    "fotokraf": lambda c: f'<circle cx="64" cy="37" r="7" fill="{c}"/><path d="M22 70 L42 45 L54 59 L62 50 L78 70 Z" fill="{c}"/>',
    "vektorkraf": lambda c: f'<path d="M26 70 C34 30 66 30 74 70" fill="none" stroke="{c}" stroke-width="6" stroke-linecap="round"/>'
                            f'<rect x="21" y="65" width="10" height="10" rx="2" fill="{c}"/><rect x="69" y="65" width="10" height="10" rx="2" fill="{c}"/>'
                            f'<circle cx="50" cy="30" r="5" fill="{c}"/>',
    "audiokraf": lambda c: "".join(f'<rect x="{x}" y="{y}" width="6" height="{h}" rx="3" fill="{c}"/>'
                                   for x, y, h in ((26, 44, 12), (37, 34, 32), (48, 24, 52), (59, 36, 28), (70, 46, 8))),
    "efekkraf": lambda c: f'<path d="M48 22 C51 42 56 47 76 50 C56 53 51 58 48 78 C45 58 40 53 20 50 C40 47 45 42 48 22 Z" fill="{c}"/>'
                          f'<path d="M73 22 C74 28 76 30 82 31 C76 32 74 34 73 40 C72 34 70 32 64 31 C70 30 72 28 73 22 Z" fill="{c}"/>',
}


def svg(app, mac=True):
    """the icon at 1024 px: on the macOS grid (824 px body, 100 px margin, soft shadow) or full-bleed (other systems)"""
    _, c = APPS[app]
    x, size, r = (100, 824, 185) if mac else (0, 1024, 230)
    k = size / 100
    shadow = ('<filter id="s" x="-20%" y="-20%" width="140%" height="140%"><feDropShadow dx="0" dy="12" stdDeviation="14" '
              'flood-color="#000" flood-opacity="0.35"/></filter>') if mac else ""
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">'
            f'<defs>{shadow}<clipPath id="b"><rect x="{x}" y="{x}" width="{size}" height="{size}" rx="{r}"/></clipPath></defs>'
            f'<rect x="{x}" y="{x}" width="{size}" height="{size}" rx="{r}" fill="{BG}"{" filter=\"url(#s)\"" if mac else ""}/>'
            # the AdzimKraf fold: the top-right corner, a shade of the app's colour
            f'<g clip-path="url(#b)"><path d="M{x + size * 0.74} {x} H{x + size} V{x + size * 0.26} Z" fill="{c}" opacity="0.22"/></g>'
            f'<rect x="{x + 2}" y="{x + 2}" width="{size - 4}" height="{size - 4}" rx="{r - 2}" fill="none" stroke="{EDGE}" stroke-opacity="0.09" stroke-width="4"/>'
            f'<g transform="translate({x} {x}) scale({k})">{GLYPH[app](c)}</g></svg>')


def render(svg_file, png_file):
    with tempfile.TemporaryDirectory() as profile:
        subprocess.run([CHROME, "--headless=new", "--disable-gpu", "--hide-scrollbars", f"--user-data-dir={profile}",
                        "--default-background-color=00000000", "--window-size=1024,1024", f"--screenshot={png_file}",
                        svg_file.as_uri()], check=True, capture_output=True)


def size(src, dst, px):
    subprocess.run(["sips", "-z", str(px), str(px), str(src), "--out", str(dst)], check=True, capture_output=True)


def main():
    for app in APPS:
        (HERE / f"{app}.svg").write_text(svg(app))
        render(HERE / f"{app}.svg", HERE / f"{app}-1024.png")
        print("ikon:", app)
    # VideoKraf is this fork: its app icons replace FilmCraft's (same file names, so every reference keeps working)
    icons = ROOT / "assets" / "app-icon"
    mac, flat = HERE / "videokraf-1024.png", HERE / "videokraf-flat-1024.png"
    flat_svg = HERE / "videokraf-flat.svg"; flat_svg.write_text(svg("videokraf", mac=False)); render(flat_svg, flat)
    shutil.copyfile(flat, icons / "filmcraft-1024.png")
    size(mac, icons / "filmcraft-macos-512.png", 512)
    for px in (16, 24, 32, 48, 64, 128, 256, 512):
        size(flat, icons / "hicolor" / f"{px}x{px}" / "apps" / "ai.storyteller.filmcraft.png", px)
    for name in ("filmcraft.svg", "filmcraft-small.svg"):
        (icons / name).write_text(svg("videokraf", mac=False))
    for p in (icons / "hicolor" / "scalable" / "apps").glob("*.svg"):
        p.write_text(svg("videokraf", mac=False))
    with tempfile.TemporaryDirectory() as d:
        iconset = Path(d) / "VideoKraf.iconset"; iconset.mkdir()
        for px in (16, 32, 128, 256, 512):
            size(mac, iconset / f"icon_{px}x{px}.png", px)
            size(mac, iconset / f"icon_{px}x{px}@2x.png", px * 2)
        subprocess.run(["iconutil", "-c", "icns", str(iconset), "-o", str(icons / "filmcraft.icns")], check=True)
    flat_svg.unlink(); flat.unlink()
    print("VideoKraf: ikon app dikemas kini dalam assets/app-icon")


if __name__ == "__main__":
    main()

"""AiClient Monitor's icon: the Adzim robot over a pulse line, on a dark tile.
uv run --no-project --with pillow python make_monitor_icon.py"""
from PIL import Image, ImageDraw

S = 1024
ACCENT, BG, WHITE, GREEN = (232, 68, 95), (30, 30, 34), (255, 255, 255), (63, 208, 138)
img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
m = 100
d.rounded_rectangle([m, m, S - m, S - m], radius=185, fill=BG)
# robot head
cx, cy = S // 2, 430
d.line([cx, cy - 210, cx, cy - 150], fill=WHITE, width=22)
d.ellipse([cx - 30, cy - 250, cx + 30, cy - 190], fill=ACCENT)
d.rounded_rectangle([cx - 270, cy - 40, cx - 215, cy + 80], radius=22, fill=WHITE)
d.rounded_rectangle([cx + 215, cy - 40, cx + 270, cy + 80], radius=22, fill=WHITE)
d.rounded_rectangle([cx - 215, cy - 150, cx + 215, cy + 170], radius=80, fill=WHITE)
d.ellipse([cx - 125, cy - 45, cx - 55, cy + 25], fill=ACCENT)
d.ellipse([cx + 55, cy - 45, cx + 125, cy + 25], fill=ACCENT)
d.rounded_rectangle([cx - 80, cy + 75, cx + 80, cy + 100], radius=12, fill=ACCENT)
# pulse line
y = 760
pts = [(190, y), (380, y), (430, y - 70), (490, y + 80), (545, y - 120), (600, y), (834, y)]
d.line(pts, fill=GREEN, width=30, joint="curve")
for p in (pts[0], pts[-1]):
    d.ellipse([p[0] - 15, p[1] - 15, p[0] + 15, p[1] + 15], fill=GREEN)
img.save("aiclient-monitor-1024.png")
img.resize((256, 256), Image.LANCZOS).save("aiclient-monitor-256.png")
ico = "AiClientMonitor.iconset"
import os
os.makedirs(ico, exist_ok=True)
for s in (16, 32, 128, 256, 512):
    img.resize((s, s), Image.LANCZOS).save(f"{ico}/icon_{s}x{s}.png")
    img.resize((s * 2, s * 2), Image.LANCZOS).save(f"{ico}/icon_{s}x{s}@2x.png")

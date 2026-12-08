"""Generates assets/icon.ico (run: python tools/make_icon.py)."""
from PIL import Image, ImageDraw

S = 1024
ACCENT = (187, 134, 252)

# Rounded-square background with a vertical gradient (app theme colours).
grad = Image.new("RGBA", (S, S))
gd = ImageDraw.Draw(grad)
top, bottom = (58, 32, 110), (18, 18, 18)
for y in range(S):
    t = y / (S - 1)
    gd.line([(0, y), (S, y)], fill=tuple(round(a + (b - a) * t) for a, b in zip(top, bottom)) + (255,))
mask = Image.new("L", (S, S), 0)
ImageDraw.Draw(mask).rounded_rectangle([24, 24, S - 24, S - 24], radius=210, fill=255)
img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
img.paste(grad, (0, 0), mask)
d = ImageDraw.Draw(img)

cx = S // 2
# Book cover peeking out below the pages.
d.polygon([(150, 330), (cx, 400), (cx, 830), (150, 760)], fill=ACCENT)
d.polygon([(S - 150, 330), (cx, 400), (cx, 830), (S - 150, 760)], fill=(150, 100, 225))
# Pages.
PAGE = (245, 242, 250)
d.polygon([(185, 270), (cx - 8, 345), (cx - 8, 775), (185, 700)], fill=PAGE)
d.polygon([(S - 185, 270), (cx + 8, 345), (cx + 8, 775), (S - 185, 700)], fill=(228, 222, 240))

INK = (24, 20, 34)

def panel(x0, x1, v0, v1, left, fill=None):
    """Draw a manga panel on a slanted page. x in px, v in 0..1 down the page."""
    def y(x, v):
        slope = 75 / (cx - 8 - 185)
        off = (x - 185) * slope if left else (S - 185 - x) * slope
        return 270 + off + v * 430
    pts = [(x0, y(x0, v0)), (x1, y(x1, v0)), (x1, y(x1, v1)), (x0, y(x0, v1))]
    d.polygon(pts, fill=fill, outline=INK)
    d.line(pts + [pts[0]], fill=INK, width=14, joint="curve")

# Left page: one tall panel + two small ones.
panel(225, 345, 0.08, 0.92, True, fill=ACCENT)
panel(375, 470, 0.08, 0.46, True)
panel(375, 470, 0.54, 0.92, True, fill=INK)
# Right page: wide panel on top, two below.
panel(554, 799, 0.08, 0.40, False, fill=INK)
panel(554, 660, 0.48, 0.92, False)
panel(690, 799, 0.48, 0.92, False, fill=ACCENT)

sizes = [256, 128, 64, 48, 32, 24, 16]
img.resize((256, 256), Image.LANCZOS).save(
    "assets/icon.ico", format="ICO", sizes=[(s, s) for s in sizes])
img.resize((256, 256), Image.LANCZOS).save("assets/icon.png")
print("wrote assets/icon.ico")

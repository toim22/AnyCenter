"""Regenerate assets/ from the source artwork. Run: python scripts/make_assets.py <source.png>"""
import sys, pathlib
from PIL import Image, ImageDraw

root = pathlib.Path(__file__).resolve().parent.parent
src = Image.open(sys.argv[1]).convert("RGBA")
# Rounded-square body measured on the 1254 px artwork: x 95..1157, y 84..1142.
box = (95, 84, 1158, 1143)
tile = src.crop(box)
w, h = tile.size
scale = 4
mask = Image.new("L", (w * scale, h * scale), 0)
ImageDraw.Draw(mask).rounded_rectangle((0, 0, w * scale - 1, h * scale - 1), radius=int(w * 0.215) * scale, fill=255)
mask = mask.resize((w, h), Image.LANCZOS)
tile.putalpha(mask)
size = max(w, h)
canvas = Image.new("RGBA", (size, size), (0, 0, 0, 0))
canvas.paste(tile, ((size - w) // 2, (size - h) // 2), tile)
logo = canvas.resize((512, 512), Image.LANCZOS)
logo.save(root / "assets/logo.png")
logo.resize((256, 256), Image.LANCZOS).save(root / "assets/logo-256.png")
logo.resize((64, 64), Image.LANCZOS).save(root / "assets/logo-64.png")
logo.save(root / "assets/anycenter.ico", sizes=[(s, s) for s in (16, 20, 24, 32, 40, 48, 64, 128, 256)])
print("ok", logo.size)

apps = {
    "anyvector": r"C:\Users\anton\Documents\GitHub\AnyVector\crates\anyvector\assets\icon-256.png",
    "anyfont": r"C:\Users\anton\Documents\GitHub\AnyFont\crates\anyfont\assets\icon-256.png",
    "anycapture": r"C:\Users\anton\Documents\GitHub\AnyCapture\rust\resources\AnyCapture.ico",
}
for slug, path in apps.items():
    p = pathlib.Path(path)
    if not p.exists():
        continue
    im = Image.open(p)
    if p.suffix == ".ico":
        im.size = max(im.info.get("sizes", [im.size]))
    im.convert("RGBA").resize((128, 128), Image.LANCZOS).save(root / f"assets/apps/{slug}.png")
    print("app", slug)

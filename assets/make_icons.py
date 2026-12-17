"""Builds app.ico, ducking.ico and wizard.bmp. Needs Pillow: python assets/make_icons.py

headphones.png and starfighter.png are the SVGs beside them, rendered at 1024px
without their black background square.
"""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter

HERE = Path(__file__).parent
SIZES = [16, 20, 24, 32, 48, 64, 256]
TILE, GREEN, GREY, ORANGE = (20, 24, 33), (48, 214, 110), (84, 94, 112), (255, 138, 28)
S = 1024
SHAPES = {}
for n in ("headphones", "starfighter"):
    alpha = Image.open(HERE / f"{n}.png").convert("RGBA").getchannel("A")
    SHAPES[n] = alpha.crop(alpha.getbbox())


def place(img, shape, color, width, cx, cy, thicken=1):
    """Paint a shape centred at (cx, cy); all measures are fractions of the tile."""
    mask = SHAPES[shape]
    w = round(width * S)
    mask = mask.resize((w, round(mask.height * w / mask.width)), Image.LANCZOS).filter(ImageFilter.MaxFilter(thicken))
    img.paste(color, (round(cx * S - w / 2), round(cy * S - mask.height / 2)), mask)


def draw(size, ducking):
    tile = Image.new("L", (S, S))
    ImageDraw.Draw(tile).rounded_rectangle((0, 0, S - 1, S - 1), 0.2 * S, fill=255)
    img = Image.new("RGB", (S, S), TILE)
    if size <= 24:  # tray sizes: one shape, as large as it goes
        if ducking:
            place(img, "starfighter", ORANGE, 0.92, 0.5, 0.5)
        else:
            place(img, "headphones", GREEN, 0.9, 0.5, 0.5, thicken=41)
    else:
        place(img, "headphones", GREY if ducking else GREEN, 0.86, 0.5, 0.48)
        place(img, "starfighter", ORANGE, 0.42 if ducking else 0.36, 0.5, 0.6)
    img.putalpha(tile)
    return img.resize((size, size), Image.LANCZOS)


for name, ducking in [("app", False), ("ducking", True)]:
    images = [draw(n, ducking) for n in SIZES]
    images[-1].save(HERE / f"{name}.ico", append_images=images[:-1], sizes=[(n, n) for n in SIZES])

# The installer's corner picture; BMP has no transparency to rely on.
logo = draw(256, False)
page = Image.new("RGB", logo.size, "white")
page.paste(logo, mask=logo)
page.resize((138, 138), Image.LANCZOS).save(HERE / "wizard.bmp")

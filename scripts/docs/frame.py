# Оформляет сырые кадры для README и рисует баннеры.
#   python scripts/docs/frame.py <папка с сырыми PNG> <docs> <значок.png>
# Кадры: скруглённые углы, тонкая рамка, мягкая тень, WebP → docs/screenshots.
# Баннеры: docs/banner-ru.png и docs/banner-en.png (1280×640, годятся и для Social preview).
# Сырые кадры снимаются сценарием (POMETKA_SCRIPT) на синтетической картинке
# из demo_desktop.py — настоящий экран не захватывается.
import os
import sys

from PIL import Image, ImageDraw, ImageFilter, ImageFont

RAW, DOCS, ICON = sys.argv[1], sys.argv[2], sys.argv[3]
OUT = os.path.join(DOCS, "screenshots")
os.makedirs(OUT, exist_ok=True)


def rounded_mask(size, r):
    m = Image.new("L", size, 0)
    ImageDraw.Draw(m).rounded_rectangle((0, 0, size[0] - 1, size[1] - 1), r, fill=255)
    return m


def framed(img, width=1600, radius=14, pad=36, shadow=0.45):
    img = img.convert("RGB")
    h = round(img.height * width / img.width)
    img = img.resize((width, h), Image.LANCZOS)
    canvas = Image.new("RGBA", (width + 2 * pad, h + 2 * pad), (0, 0, 0, 0))
    sh = Image.new("RGBA", canvas.size, (0, 0, 0, 0))
    ImageDraw.Draw(sh).rounded_rectangle((pad, pad + 10, pad + width, pad + h + 10), radius, fill=(0, 0, 0, int(255 * shadow)))
    canvas = Image.alpha_composite(canvas, sh.filter(ImageFilter.GaussianBlur(18)))
    win = img.convert("RGBA")
    win.putalpha(rounded_mask(win.size, radius))
    canvas.alpha_composite(win, (pad, pad))
    ImageDraw.Draw(canvas).rounded_rectangle((pad, pad, pad + width - 1, pad + h - 1), radius, outline=(128, 128, 140, 90), width=2)
    return canvas


overlay = Image.open(os.path.join(RAW, "overlay.png"))
editor = Image.open(os.path.join(RAW, "editor.png"))
# Крупный план выделения: панели и пометки читаются без увеличения.
detail = overlay.crop((0, 0, 2000, 1250))
# Новые функции: лупа, правка готовой пометки, окно настроек (в исходном размере).
magnifier = Image.open(os.path.join(RAW, "magnifier.png")).crop((160, 420, 1760, 1420))
edit = Image.open(os.path.join(RAW, "edit.png")).crop((80, 80, 1960, 1400))
settings = Image.open(os.path.join(RAW, "settings.png"))
private = Image.open(os.path.join(RAW, "private.png")).crop((1200, 40, 2320, 900))
for name, img, width in [
    ("overlay", overlay, 1600),
    ("detail", detail, 1600),
    ("editor", editor, 1600),
    ("magnifier", magnifier, 1600),
    ("edit", edit, 1600),
    ("settings", settings, settings.width),
    ("private", private, 1120),
]:
    out = os.path.join(OUT, name + ".webp")
    framed(img, width=width).save(out, "WEBP", quality=88, method=6)
    print("  " + os.path.basename(out), os.path.getsize(out) // 1024, "КБ")


def font(names, size):
    for n in names:
        for d in (os.path.join(os.environ.get("WINDIR", "C:/Windows"), "Fonts"), "/usr/share/fonts/truetype/dejavu"):
            p = os.path.join(d, n)
            if os.path.exists(p):
                return ImageFont.truetype(p, size)
    return ImageFont.load_default(size)


def banner(lang):
    W, H = 1280, 640
    bg = Image.new("RGB", (W, H))
    px = bg.load()
    for y in range(H):
        for x in range(W):
            t = x / W * 0.6 + y / H * 0.4
            px[x, y] = (int(14 + 22 * t), int(20 + 26 * t), int(40 + 50 * t))
    bg = bg.convert("RGBA")
    glow = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    gd = ImageDraw.Draw(glow)
    gd.ellipse((760, -120, 1480, 560), fill=(236, 72, 153, 70))
    gd.ellipse((-200, 360, 500, 900), fill=(56, 189, 248, 60))
    bg = Image.alpha_composite(bg, glow.filter(ImageFilter.GaussianBlur(120)))

    shot = framed(detail, width=820, radius=16, pad=40, shadow=0.6)
    bg.alpha_composite(shot, (W - 820 - 40 + 150, 120))

    icon = Image.open(ICON).convert("RGBA").resize((112, 112), Image.LANCZOS)
    bg.alpha_composite(icon, (72, 140))
    d = ImageDraw.Draw(bg)
    title = font(["segoeuib.ttf", "DejaVuSans-Bold.ttf"], 100)
    body = font(["segoeui.ttf", "DejaVuSans.ttf"], 34)
    small = font(["segoeuisl.ttf", "segoeui.ttf", "DejaVuSans.ttf"], 26)
    d.text((68, 262), "Pometka", font=title, fill=(255, 255, 255))
    lines = {
        "ru": ["Снимки экрана в 4K", "с выделением и пометками"],
        "en": ["Crisp 4K screenshots", "with selection and markup"],
    }[lang]
    for i, line in enumerate(lines):
        d.text((74, 400 + i * 44), line, font=body, fill=(226, 230, 240))
    d.text((76, 530), "Windows  ·  macOS  ·  Linux", font=small, fill=(160, 170, 196))
    path = os.path.join(DOCS, f"banner-{lang}.png")
    bg.convert("RGB").save(path, optimize=True)
    print("  " + os.path.basename(path), os.path.getsize(path) // 1024, "КБ")


banner("ru")
banner("en")

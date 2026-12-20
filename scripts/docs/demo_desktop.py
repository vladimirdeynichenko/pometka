# Рисует синтетический «рабочий стол» для скриншотов README — без захвата реального экрана.
#   python scripts/docs/demo_desktop.py <out.png> [ширина высота]
import math
import os
import sys

from PIL import Image, ImageDraw, ImageFilter, ImageFont

OUT = sys.argv[1]
W, H = (int(sys.argv[2]), int(sys.argv[3])) if len(sys.argv) > 3 else (2400, 1200)
S = H / 1200


def font(name, size):
    p = os.path.join(os.environ.get("WINDIR", "C:/Windows"), "Fonts", name)
    return ImageFont.truetype(p, round(size * S)) if os.path.exists(p) else ImageFont.load_default(round(size * S))


def z(*v):
    return tuple(round(x * S) for x in v)


img = Image.new("RGB", (W, H))
px = img.load()
for y in range(H):
    for x in range(W):
        t = x / W * 0.55 + y / H * 0.45
        px[x, y] = (int(30 + 70 * t), int(60 + 40 * t), int(110 + 60 * t))
img = img.convert("RGBA")
glow = Image.new("RGBA", (W, H), (0, 0, 0, 0))
g = ImageDraw.Draw(glow)
g.ellipse((W * 0.55, -H * 0.3, W * 1.2, H * 0.7), fill=(255, 150, 120, 90))
g.ellipse((-W * 0.2, H * 0.5, W * 0.4, H * 1.4), fill=(90, 200, 220, 80))
img = Image.alpha_composite(img, glow.filter(ImageFilter.GaussianBlur(160 * S)))


def window(x, y, w, h, title, dark=False):
    global img
    sh = Image.new("RGBA", img.size, (0, 0, 0, 0))
    ImageDraw.Draw(sh).rounded_rectangle(z(x, y + 14, x + w, y + h + 14), round(12 * S), fill=(0, 0, 0, 110))
    img = Image.alpha_composite(img, sh.filter(ImageFilter.GaussianBlur(24 * S)))
    d = ImageDraw.Draw(img)
    bg = (32, 34, 40) if dark else (250, 250, 252)
    d.rounded_rectangle(z(x, y, x + w, y + h), round(12 * S), fill=bg)
    bar = (44, 46, 54) if dark else (238, 239, 243)
    d.rounded_rectangle(z(x, y, x + w, y + 44), round(12 * S), fill=bar)
    d.rectangle(z(x, y + 30, x + w, y + 44), fill=bar)
    d.text(z(x + 18, y + 11), title, font=font("segoeui.ttf", 17), fill=(220, 222, 230) if dark else (60, 62, 70))
    for i, c in enumerate([(120, 120, 130)] * 3):
        cx = x + w - 30 - i * 40
        d.line(z(cx - 6, y + 22, cx + 6, y + 22), fill=c, width=max(1, round(2 * S)))
    return d


# Окно отчёта с графиком (левая половина)
d = window(120, 120, 980, 860, "Отчёт — продажи за квартал")
d.text(z(160, 190), "Выручка по месяцам", font=font("segoeuib.ttf", 30), fill=(30, 32, 40))
d.text(z(160, 236), "тыс. ₽, все регионы", font=font("segoeui.ttf", 18), fill=(120, 122, 130))
vals = [42, 55, 48, 63, 71, 58, 80, 92, 76, 88, 97, 110]
mon = ["янв", "фев", "мар", "апр", "май", "июн", "июл", "авг", "сен", "окт", "ноя", "дек"]
bx, by, bh = 170, 700, 380
for i in range(5):
    yy = by - i * bh / 4
    d.line(z(bx, yy, bx + 880, yy), fill=(230, 231, 236), width=max(1, round(S)))
for i, v in enumerate(vals):
    x0 = bx + 20 + i * 72
    top = by - v / 110 * bh
    col = (99, 102, 241) if i != 7 else (236, 72, 153)
    d.rounded_rectangle(z(x0, top, x0 + 46, by), round(6 * S), fill=col)
    d.text(z(x0 + 4, by + 12), mon[i], font=font("segoeui.ttf", 16), fill=(120, 122, 130))
rows = [("Север", "312", "+12 %"), ("Юг", "287", "+4 %"), ("Центр", "401", "+19 %")]
for i, (a, b, c) in enumerate(rows):
    yy = 770 + i * 58
    d.line(z(160, yy - 10, 1060, yy - 10), fill=(232, 233, 238), width=max(1, round(S)))
    d.text(z(170, yy), a, font=font("segoeui.ttf", 20), fill=(40, 42, 50))
    d.text(z(620, yy), b, font=font("segoeuib.ttf", 20), fill=(40, 42, 50))
    d.text(z(900, yy), c, font=font("segoeui.ttf", 20), fill=(22, 163, 74))

# Окно кода (правая половина)
d = window(1320, 160, 960, 760, "main.rs — редактор", dark=True)
code = [
    ("fn ", (198, 120, 221)), ("main", (97, 175, 239)), ("() {", (220, 222, 230)),
]
lines = [
    [("use ", (198, 120, 221)), ("std::fs;", (220, 222, 230))],
    [],
    [("fn ", (198, 120, 221)), ("main", (97, 175, 239)), ("() {", (220, 222, 230))],
    [("    let ", (198, 120, 221)), ("path ", (224, 108, 117)), ("= ", (220, 222, 230)), ("\"report.csv\"", (152, 195, 121)), (";", (220, 222, 230))],
    [("    let ", (198, 120, 221)), ("text ", (224, 108, 117)), ("= fs::", (220, 222, 230)), ("read_to_string", (97, 175, 239)), ("(path)?;", (220, 222, 230))],
    [("    for ", (198, 120, 221)), ("line ", (224, 108, 117)), ("in ", (198, 120, 221)), ("text.", (220, 222, 230)), ("lines", (97, 175, 239)), ("() {", (220, 222, 230))],
    [("        let ", (198, 120, 221)), ("cols", (224, 108, 117)), (": Vec<&str> = line.", (220, 222, 230)), ("split", (97, 175, 239)), ("(',').", (220, 222, 230)), ("collect", (97, 175, 239)), ("();", (220, 222, 230))],
    [("        // TODO: проверить пустые строки", (110, 116, 130))],
    [("        total ", (224, 108, 117)), ("+= cols[", (220, 222, 230)), ("2", (209, 154, 102)), ("].", (220, 222, 230)), ("parse", (97, 175, 239)), ("::<f64>()?;", (220, 222, 230))],
    [("    }", (220, 222, 230))],
    [("    println!", (97, 175, 239)), ("(", (220, 222, 230)), ("\"Итого: {total}\"", (152, 195, 121)), (");", (220, 222, 230))],
    [("}", (220, 222, 230))],
]
mono = font("consola.ttf", 21)
for i, segs in enumerate(lines):
    yy = 230 + i * 40
    d.text(z(1345, yy), f"{i + 1:>2}", font=mono, fill=(90, 94, 106))
    xx = 1400
    for t, c in segs:
        d.text(z(xx, yy), t, font=mono, fill=c)
        xx += mono.getlength(t) / S
# панель задач
d = ImageDraw.Draw(img)
d.rectangle((0, H - round(48 * S), W, H), fill=(24, 26, 34, 235))
img.convert("RGB").save(OUT)
print(OUT, img.size)

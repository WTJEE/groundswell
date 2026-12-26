"""Draws assets/icon.ico and assets/icon.png: a swell of blue points on black."""
import math, pathlib
from PIL import Image, ImageChops, ImageDraw, ImageFilter

N = 1024
out = pathlib.Path(__file__).parent.parent / "assets"


def draw(rows, step, dot):
    p = Image.new("RGB", (N, N), (9, 11, 15))
    d = ImageDraw.Draw(p)
    for y in range(N):
        k = 1 - y / N
        d.line([(0, y), (N, y)], fill=(int(9 + 13 * k), int(11 + 16 * k), int(15 + 24 * k)))
    light = Image.new("RGB", (N, N))
    d = ImageDraw.Draw(light)
    for r in range(rows):
        f = r / max(rows - 1, 1)
        x = N * 0.14
        while x <= N * 0.86:
            u = (x / N - 0.5) / 0.36
            # One large wave that rises in the middle, with calmer ones below it.
            high = math.exp(-(u * 1.9 - 0.12) ** 2) * (1 - f) ** 0.8
            y = N * (0.40 + 0.34 * f - 0.25 * high + 0.030 * math.sin(u * 4.2 + f * 3.0))
            edge = max(0.0, 1 - abs(u) ** 5)
            v = edge * (1 - 0.62 * f) * (0.62 + 0.38 * high)
            pale = high ** 1.4
            c = (int((46 + 170 * pale) * v), int((135 + 95 * pale) * v), int(255 * v))
            s = dot * (0.8 + 0.5 * high) * (1 - 0.25 * f)
            d.ellipse([x - s, y - s, x + s, y + s], fill=c)
            x += step
    glow = light.filter(ImageFilter.GaussianBlur(34)).point(lambda v: int(v * 0.85))
    p = ImageChops.add(ImageChops.add(p, glow), light)
    mask = Image.new("L", (N, N))
    ImageDraw.Draw(mask).rounded_rectangle([40, 40, N - 40, N - 40], 226, fill=255)
    edge = Image.new("L", (N, N))
    ImageDraw.Draw(edge).rounded_rectangle([43, 43, N - 43, N - 43], 223, outline=46, width=6)
    p.paste((255, 255, 255), mask=edge)
    p.putalpha(mask)
    return p


large, small = draw(9, 25, 7.5), draw(3, 80, 34)
sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
pictures = [(small if s < 48 else large).resize((s, s), Image.LANCZOS) for s in sizes]
pictures[-1].save(out / "icon.ico", sizes=[(s, s) for s in sizes], append_images=pictures[:-1])
large.resize((512, 512), Image.LANCZOS).save(out / "icon.png")

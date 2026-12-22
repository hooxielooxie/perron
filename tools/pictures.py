"""Takes the pictures of the readme from a debug build, in the made-up world of tools/look.py,
and sets each into a window on a quiet sheet with the tracks behind it.

    cargo build
    python tools/pictures.py [--exe PERRON] [hero quick limits reader settings]

Each picture is taken in the dark and in the light theme and written to docs/images.
Needs Windows, for its title bar's typeface, and Pillow.
"""
import argparse
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont, ImageOps

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "docs" / "images"
FONTS = Path("C:/Windows/Fonts")
LOOK = {
    "dark": {"board": "#15171a", "dim": "#9aa2ac", "edge": "#33383f", "sheet": "#0c0d0f", "shadow": 190},
    "light": {"board": "#f2f3f5", "dim": "#5b636d", "edge": "#d5d9de", "sheet": "#dfe3e8", "shadow": 70},
}
TRACKS = ["#e8825f", "#f5b800", "#12a594", "#8e5bd0"]
# What to do before each picture, once the window has settled.
SCENES = {
    "hero": [],
    "quick": ["key Ctrl+K", "wait 300", "type st", "wait 500"],
    "limits": ["key Ctrl+K", "wait 300", "type limits", "wait 300", "key Enter", "wait 900", "press Studio#1", "wait 900"],
    "reader": ["right-press Fix the login redirect", "wait 300", "press Read here", "wait 900"],
    "settings": ["press Settings", "wait 600", "press Appearance", "wait 600"],
}
SCALE = 2  # pixels for each point, so that the pictures stay sharp on dense screens
SIZE = f"{860 * SCALE}x{700 * SCALE}"


def font(size: int, name: str = "SegUIVar.ttf") -> ImageFont.FreeTypeFont:
    return ImageFont.truetype(str(FONTS / name), size)


def window(content: Image.Image, look: dict) -> Image.Image:
    """The picture with Windows' title bar above it and round corners."""
    s = SCALE
    bar = 32 * s
    framed = Image.new("RGB", (content.width, content.height + bar), look["board"])
    framed.paste(content.convert("RGB"), (0, bar))
    draw = ImageDraw.Draw(framed)
    icon = Image.open(ROOT / "assets" / "perron.png").convert("RGBA").resize((16 * s, 16 * s), Image.LANCZOS)
    framed.paste(icon, (9 * s, 8 * s), icon)
    draw.text((32 * s, bar / 2), "Perron", font=font(12 * s), fill=look["dim"], anchor="lm")
    for i, glyph in enumerate("\ue921\ue922\ue8bb"):
        place = (content.width - (115 - 46 * i) * s, bar / 2)
        draw.text(place, glyph, font=font(10 * s, "SegoeIcons.ttf"), fill=look["dim"], anchor="mm")
    big = Image.new("L", (framed.width * 4, framed.height * 4))
    ImageDraw.Draw(big).rounded_rectangle((0, 0, big.width - 1, big.height - 1), 32 * s, fill=255)
    out = framed.convert("RGBA")
    out.putalpha(big.resize(framed.size, Image.LANCZOS))
    edge = Image.new("RGBA", (framed.width * 4, framed.height * 4))
    ImageDraw.Draw(edge).rounded_rectangle((2, 2, edge.width - 3, edge.height - 3), 32 * s, outline=look["edge"], width=4 * s)
    out.alpha_composite(edge.resize(framed.size, Image.LANCZOS))
    return out


def sheet(shown: Image.Image, look: dict, margin: int = 60 * SCALE) -> Image.Image:
    """The window on a plain sheet; the tracks come in from the left and pass behind it."""
    size = (shown.width + 2 * margin, shown.height + 2 * margin)
    lines = Image.new("RGB", (size[0] * 2, size[1] * 2), look["sheet"])
    draw = ImageDraw.Draw(lines)
    middle = size[1]
    for i, color in enumerate(TRACKS[1:]):
        end = middle + (i - 1) * 150 * SCALE
        points = []
        for n in range(101):
            t = n / 100
            ease = t * t * (3 - 2 * t)
            points.append((t * size[0] * 2, middle + (end - middle) * min(1, max(0, (ease - 0.02) * 1.05))))
        draw.line(points, fill=color, width=7 * SCALE, joint="curve")
    lines = lines.resize(size, Image.LANCZOS)
    lines = Image.blend(Image.new("RGB", size, look["sheet"]), lines, 0.5)
    shadow = Image.new("L", size)
    shape = Image.new("L", shown.size, look["shadow"])
    shadow.paste(shape, (margin, margin + 18 * SCALE), shown.getchannel("A"))
    shadow = shadow.filter(ImageFilter.GaussianBlur(28 * SCALE))
    lines.paste(Image.new("RGB", size, "#000000"), (0, 0), shadow)
    lines.paste(shown, (margin, margin), shown)
    return lines


def take(name: str, theme: str, exe: str | None) -> None:
    file = f"{name}{'' if theme == 'dark' else '-light'}.png"
    raw = Path(tempfile.mkdtemp(prefix="perron-picture-")) / file
    steps = ["loaded", "move 5,400", "wait 1500", *SCENES[name], f"shot {raw}"]
    look = [sys.executable, str(ROOT / "tools" / "look.py"), "--theme", theme, "--size", SIZE, "--scale", str(SCALE)]
    if exe:
        look += ["--exe", exe]
    done = subprocess.run([*look, *steps], capture_output=True, text=True, encoding="utf-8")
    if not raw.exists():
        raise SystemExit(f"{file}: no picture\n{done.stdout}{done.stderr}")
    OUT.mkdir(parents=True, exist_ok=True)
    # Without the lowest bit of each color, which nobody can see, the file is a fifth smaller.
    ImageOps.posterize(sheet(window(Image.open(raw), LOOK[theme]), LOOK[theme]), 7).save(OUT / file, optimize=True)
    print(file)


if __name__ == "__main__":
    args = argparse.ArgumentParser()
    args.add_argument("names", nargs="*", metavar="NAME", help=f"which ones; all by default: {', '.join(SCENES)}")
    args.add_argument("--exe", help="another debug build than the one in target")
    got = args.parse_args()
    names = got.names or list(SCENES)
    if unknown := set(names) - set(SCENES):
        sys.exit(f"no picture called {', '.join(sorted(unknown))}; there are: {', '.join(SCENES)}")
    with ThreadPoolExecutor(4) as pool:
        for one in [pool.submit(take, name, theme, got.exe) for name in names for theme in LOOK]:
            one.result()

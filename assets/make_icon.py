"""Draws Perron's icon: one spark that branches into three, each in a color of its own.

Run from the project folder after changing a drawing: `python assets/make_icon.py` (needs Pillow
and NumPy). It writes every image the program embeds.

The drawing follows what Apple and Microsoft ask of app icons: a few filled shapes with clear edges
on a plain dark sheet; depth from soft shadows, a gradient within each shape and light from the
upper left; and separate drawings for small sizes, where thin rays would blur into a blot.
"""

from dataclasses import dataclass
from math import cos, hypot, radians, sin, tau

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

# Drawn large and scaled down, which is all the smoothing the edges need. Every other length here
# is a share of the icon's side.
SIDE = 1536
ROWS, COLUMNS = np.mgrid[0:SIDE, 0:SIDE].astype(np.float32) / SIDE
WHITE, BLACK = (255, 255, 255), (0, 0, 0)

# Each color runs from its lit side to its shaded one.
SHEET = ((46, 51, 66), (14, 16, 23))
CORAL = ((255, 152, 112), (222, 82, 54))
AMBER = ((255, 216, 96), (245, 152, 22))
TEAL = ((104, 240, 204), (12, 162, 156))
VIOLET = ((208, 166, 255), (124, 84, 238))

# Rays of uneven length look drawn by hand.
RAY_LENGTHS = [1, 0.84, 0.96, 0.8, 1, 0.86, 0.93, 0.82, 1, 0.85, 0.95, 0.81]


@dataclass
class Spark:
    x: float
    y: float
    radius: float
    rays: int
    """No rays makes a plain dot."""
    ray_width: float
    turn: float = 0
    """In degrees."""
    is_uneven: bool = True


@dataclass
class Drawing:
    root: Spark
    tips: list
    branch_width: float
    gap: float
    """Between a branch and the sparks at its ends."""
    glow: float
    """How strongly the shapes light the sheet around them."""


LARGE = Drawing(
    root=Spark(0.268, 0.5, 0.188, 12, 0.042, 9),
    tips=[
        Spark(0.735, 0.225, 0.133, 10, 0.033, -8),
        Spark(0.778, 0.5, 0.133, 10, 0.033, 14),
        Spark(0.735, 0.775, 0.133, 10, 0.033, 4),
    ],
    branch_width=0.044,
    gap=0.034,
    glow=0.3,
)
MEDIUM = Drawing(
    root=Spark(0.265, 0.5, 0.2, 8, 0.07, 0, False),
    tips=[Spark(x, y, 0.142, 8, 0.05, 0, False) for x, y in ((0.74, 0.215), (0.785, 0.5), (0.74, 0.785))],
    branch_width=0.06,
    gap=0.025,
    glow=0.15,
)
SMALL = Drawing(
    root=Spark(0.27, 0.5, 0.215, 6, 0.115, 0, False),
    tips=[Spark(x, y, 0.118, 0, 0) for x, y in ((0.75, 0.2), (0.8, 0.5), (0.75, 0.8))],
    branch_width=0.09,
    gap=0.015,
    glow=0,
)


def mask(paint):
    image = Image.new("L", (SIDE, SIDE), 0)
    paint(ImageDraw.Draw(image))
    return image


def blurred(image, radius):
    return image.filter(ImageFilter.GaussianBlur(radius * SIDE))


def shifted(image, dx, dy):
    moved = Image.new("L", (SIDE, SIDE), 0)
    moved.paste(image, (round(dx * SIDE), round(dy * SIDE)))
    return moved


def share(image):
    return np.asarray(image, np.float32)[..., None] / 255


def gradient(colors, left, top, right, bottom):
    """From the upper left corner of a box to its lower right, steeper than the diagonal."""
    along, down = 0.5, 0.866
    reach = ((right - left) * along + (bottom - top) * down) / 2
    place = (COLUMNS - (left + right) / 2) * along + (ROWS - (top + bottom) / 2) * down
    t = np.clip((place / reach + 1) / 2, 0, 1)[..., None]
    return np.array(colors[0], np.float32) * (1 - t) + np.array(colors[1], np.float32) * t


def blend(picture, color, amount):
    return picture * (1 - amount) + np.asarray(color, np.float32) * amount


def add_shape(picture, shape, colors, box, glow):
    """Lays one shape on the sheet, with its glow, shadow, gradient and lit edge."""
    if glow:
        picture = blend(picture, colors[1], share(blurred(shape, 0.045)) * glow)
    picture = blend(picture, BLACK, share(blurred(shifted(shape, 0, 0.01), 0.012)) * 0.4)
    body = share(shape)
    picture = blend(picture, gradient(colors, *box), body)
    edge = np.clip(body - share(blurred(shifted(shape, 0.003, 0.005), 0.002)), 0, 1)
    return blend(picture, WHITE, edge * body * 0.45)


def dot(draw, x, y, radius):
    draw.ellipse([(v + r) * SIDE for r in (-radius, radius) for v in (x, y)], fill=255)


def draw_spark(draw, spark):
    if spark.rays == 0:
        dot(draw, spark.x, spark.y, spark.radius)
    for i in range(spark.rays):
        angle = tau * i / spark.rays - tau / 4 + radians(spark.turn)
        length = spark.radius * (RAY_LENGTHS[i % len(RAY_LENGTHS)] if spark.is_uneven else 1)
        steps = 120
        for step in range(steps + 1):
            reach = (length - spark.ray_width / 2) * step / steps
            dot(draw, spark.x + cos(angle) * reach, spark.y + sin(angle) * reach, spark.ray_width / 2)


def branch(root, tip, clear):
    """The part of the way from the root to a tip that lies `clear` of both."""
    side = (tip.y > root.y) - (tip.y < root.y)
    points = [(root.x, root.y), (root.x + 0.28, root.y + 0.12 * side), (root.x + 0.2, tip.y), (tip.x, tip.y)]
    steps = 500
    for step in range(steps + 1):
        t = step / steps
        weights = ((1 - t) ** 3, 3 * (1 - t) ** 2 * t, 3 * (1 - t) * t * t, t**3)
        x, y = (sum(w * p[axis] for w, p in zip(weights, points)) for axis in (0, 1))
        if all(hypot(x - s.x, y - s.y) > s.radius + clear for s in (root, tip)):
            yield x, y


def render(drawing):
    picture = gradient(SHEET, 0, 0, 1, 1)
    clear = drawing.gap + drawing.branch_width / 2
    for tip, colors in zip(drawing.tips, (AMBER, TEAL, VIOLET)):
        path = list(branch(drawing.root, tip, clear))
        if path:
            half = drawing.branch_width / 2
            shape = mask(lambda draw: [dot(draw, x, y, half) for x, y in path])
            xs, ys = zip(*path)
            box = (min(xs) - half, min(ys) - half, max(xs) + half, max(ys) + half)
            picture = add_shape(picture, shape, colors, box, drawing.glow * 0.6)
    for spark, colors in zip([drawing.root, *drawing.tips], (CORAL, AMBER, TEAL, VIOLET)):
        r = spark.radius
        box = (spark.x - r, spark.y - r, spark.x + r, spark.y + r)
        picture = add_shape(picture, mask(lambda draw: draw_spark(draw, spark)), colors, box, drawing.glow)

    ends = (0.02 * SIDE, 0.02 * SIDE, 0.98 * SIDE, 0.98 * SIDE)
    sheet = mask(lambda draw: draw.rounded_rectangle(ends, radius=0.225 * SIDE, fill=255))
    rim = np.clip(share(sheet) - share(shifted(sheet, 0, 0.005)), 0, 1)
    picture = blend(picture, WHITE, rim * 0.3)
    layers = [np.clip(picture, 0, 255), share(sheet) * 255]
    return Image.fromarray(np.concatenate(layers, 2).astype(np.uint8), "RGBA")


def main():
    drawings = [(render(SMALL), 24), (render(MEDIUM), 48), (render(LARGE), 1024)]

    def at(size):
        image = next(image for image, largest in drawings if size <= largest)
        return image.resize((size, size), Image.LANCZOS)

    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    frames = [at(size) for size in sizes]
    frames[-1].save("assets/perron.ico", sizes=[(n, n) for n in sizes], append_images=frames[:-1])
    at(256).save("assets/perron.png")
    at(1024).save("assets/perron-1024.png")
    at(32).save("assets/tray.png")


if __name__ == "__main__":
    main()

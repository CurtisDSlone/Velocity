"""The logo's letters and their motion blur, for the guides' banners and for Terminal Velocity.

A picture is rows of the screen, each a pair of equally long strings. A cell of the screen is one
character of the first over one of the second: two square pixels, a space for the ground or 1 to f
for how bright, or a line character with how bright it is under it.
"""
import random

# Solid letters with a shadow of lines, in the manner of the "ANSI Shadow" banner font.
LETTERS = dict(
    T="████████╗/╚══██╔══╝/   ██║   /   ██║   /   ██║   /   ╚═╝   ",
    E="███████╗/██╔════╝/█████╗  /██╔══╝  /███████╗/╚══════╝",
    R="██████╗ /██╔══██╗/██████╔╝/██╔══██╗/██║  ██║/╚═╝  ╚═╝",
    M="███╗   ███╗/████╗ ████║/██╔████╔██║/██║╚██╔╝██║/██║ ╚═╝ ██║/╚═╝     ╚═╝",
    I="██╗/██║/██║/██║/██║/╚═╝",
    N="███╗   ██╗/████╗  ██║/██╔██╗ ██║/██║╚██╗██║/██║ ╚████║/╚═╝  ╚═══╝",
    A=" █████╗ /██╔══██╗/███████║/██╔══██║/██║  ██║/╚═╝  ╚═╝",
    L="██╗     /██║     /██║     /██║     /███████╗/╚══════╝",
    V="██╗   ██╗/██║   ██║/██║   ██║/╚██╗ ██╔╝/ ╚████╔╝ /  ╚═══╝  ",
    O=" ██████╗ /██╔═══██╗/██║   ██║/██║   ██║/╚██████╔╝/ ╚═════╝ ",
    C=" ██████╗/██╔════╝/██║     /██║     /╚██████╗/ ╚═════╝",
    Y="██╗   ██╗/╚██╗ ██╔╝/ ╚████╔╝ /  ╚██╔╝  /   ██║   /   ╚═╝   ",
)
# For a narrow window: pixels only, five wide and seven high.
THIN = dict(
    T="11111 00100 00100 00100 00100 00100 00100", E="11111 10000 10000 11110 10000 10000 11111",
    R="11110 10001 10001 11110 10100 10010 10001", M="10001 11011 10101 10101 10001 10001 10001",
    I="11111 00100 00100 00100 00100 00100 11111", N="10001 11001 10101 10011 10001 10001 10001",
    A="01110 10001 10001 11111 10001 10001 10001", L="10000 10000 10000 10000 10000 10000 11111",
    V="10001 10001 10001 10001 10001 01010 00100", O="01110 10001 10001 10001 10001 10001 01110",
    C="01110 10001 10000 10000 10000 10001 01110", Y="10001 10001 01010 00100 00100 00100 00100",
)
LINE = 5  # how bright the shadow is
DIM, LIT = 10, 15  # the letters, from the left to the right
BLUR = 6  # a streak where it leaves its letter: well under the letter, which keeps its edge


def streaks(rows, room, chance):
    """What a word moving right leaves behind it: a streak to each row of pixels, fading away."""
    for y, row in enumerate(rows):
        solid = [x for x, v in enumerate(row) if isinstance(v, int) and v >= DIM]
        if not solid:
            continue
        # A long one, then a short one: that reads as speed, and equal ones as a block.
        long = round(room * (chance.uniform(0.62, 1) if y % 2 == 0 else chance.uniform(0.1, 0.5)))
        behind = solid[0]
        for x in range(behind):
            row[x] = 0
        # Each starts where the word does, so a stem that stands back has a longer one.
        begins = max(0, room - long)
        for x in range(begins, behind):
            row[x] = max(1, round(BLUR * (x - begins + 1) / (behind - begins)))


def solid(words, room=11, seed=6):
    """The words under each other in the solid letters, with room for the streaks at the left."""
    chance = random.Random(seed)
    wide = room + max(sum(len(LETTERS[l].split("/")[0]) for l in word) for word in words)
    picture = []
    for word in words:
        pixels = []
        for y in range(6):
            text = (" " * room + "".join(LETTERS[l].split("/")[y] for l in word)).ljust(wide)
            lit = [DIM + round((LIT - DIM) * (x - room) / (wide - room)) for x in range(wide)]
            pixels.append([lit[x] if c == "█" else 0 if c == " " else c for x, c in enumerate(text)])
            pixels.append([lit[x] if c == "█" else 0 if c == " " else LINE for x, c in enumerate(text)])
        streaks(pixels, room, chance)
        picture += pixels
    return picture


def thin(words, room=7, seed=6):
    """The same in the small letters, which have no shadow."""
    chance = random.Random(seed)
    wide = room + max(6 * len(word) - 1 for word in words)
    picture = []
    for word in words:
        pixels = []
        for y in range(7):
            dots = "0" * room + "0".join(THIN[l].split()[y] for l in word)
            lit = [DIM + round((LIT - DIM) * (x - room) / (wide - room)) for x in range(wide)]
            pixels.append([lit[x] if dot == "1" else 0 for x, dot in enumerate(dots.ljust(wide, "0"))])
        streaks(pixels, room, chance)
        picture += pixels + [[0] * wide]
    return picture


def text(picture):
    """The picture as a file: two lines to a row of the screen."""
    shown = lambda v: v if isinstance(v, str) else "%x" % v if v else " "
    return "".join("".join(map(shown, row)).rstrip() + "\n" for row in picture)


def colour(level):
    """A level as a colour of the theme: from the ground over lines, dim and text to what is hot."""
    ramp, steps = ("--bg", "--line", "--dim", "--ink", "--hot"), (0, 4, 8, 12, 15)
    part = next(i for i in range(4) if level <= steps[i + 1])
    share = round(100 * (level - steps[part]) / (steps[part + 1] - steps[part]))
    if share == 100:
        return f"var({ramp[part + 1]})"
    return f"color-mix(in srgb,var({ramp[part + 1]}) {share}%,var({ramp[part]}))"


SIDES = {"═": "lr", "║": "ud", "╔": "dr", "╗": "dl", "╚": "ur", "╝": "ul"}


def paths(picture, size=10, left=0, top=0):
    """The picture as SVG paths, a pixel `size` wide and high."""
    wide = len(picture[0])
    out = []
    for level in range(1, 16):
        d = ""
        for y, row in enumerate(picture):
            x = 0
            while x < wide:
                end = x
                # Under a line character is its level, not a pixel.
                while end < wide and row[end] == level and not (y % 2 and isinstance(picture[y - 1][end], str)):
                    end += 1
                if end > x:
                    d += f"M{left + x * size:g} {top + y * size:g}h{(end - x) * size:g}v{size:g}h-{(end - x) * size:g}z"
                x = max(end, x + 1)
        if d:
            out.append(f'<path style="fill:{colour(level)}" d="{d}"/>')
    d, near, far = "", size * 0.3, size * 0.7
    for y, row in enumerate(picture):
        for x, c in enumerate(row):
            if not isinstance(c, str):
                continue
            X, Y, sides = left + x * size, top + y * size, SIDES[c]
            if sides == "lr":
                d += f"M{X:g} {Y + near * 2:g}h{size:g}M{X:g} {Y + far * 2:g}h{size:g}"
            elif sides == "ud":
                d += f"M{X + near:g} {Y:g}v{size * 2:g}M{X + far:g} {Y:g}v{size * 2:g}"
            else:
                right, down = "r" in sides, "d" in sides
                for outer in (True, False):
                    cx = near if right == outer else far
                    cy = near if down == outer else far
                    d += f"M{X + (size if right else 0):g} {Y + cy * 2:g}H{X + cx:g}V{Y + (size * 2 if down else 0):g}"
    if d:
        out.append(f'<path style="fill:none;stroke:{colour(LINE)};stroke-width:{size * 0.15:g}" d="{d}"/>')
    return "\n".join(out)


def banner(words):
    """A guide's title."""
    picture = solid(words)
    return f'<svg viewBox="0 0 {len(picture[0]) * 10} {len(picture) * 10}" shape-rendering="crispEdges" aria-hidden="true">{paths(picture)}</svg>'

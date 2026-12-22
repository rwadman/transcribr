"""Draws marks the corpus has too few of (trills, turns, falls, glissandos,
breaths, …) onto training pages, at notes that are really there, from the
glyphs of SMuFL fonts and with the shapes MuseScore gives them.

The fonts are the ones MuseScore is installed with; without them only the
drawn lines and curves are made."""

import math
import os
import random
import sys
from functools import lru_cache
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont

FONTS = ["Leland.otf", "BravuraText.otf", "PetalumaText.otf", "MuseJazzText.otf"]

# Over or under a note: the glyphs it can be, whether it can stand under
# it, and how often to pick it.
AT_NOTE = {
    "trill": ([0xE566], False, 3.0),
    "turn": ([0xE567], False, 1.5),
    "invertedTurn": ([0xE568], False, 1.0),
    "shortTrill": ([0xE56C], False, 1.5),
    "mordent": ([0xE56D], False, 1.5),
    "stopped": ([0xE5E5], True, 1.5),
    "open": ([0xE5E7], True, 1.5),
}
# After a note, at the top of the staff.
AFTER_NOTE = {
    "breath": ([0xE4CE, 0xE4CE, 0xE4CF], 1.0),
    "caesura": ([0xE4D1, 0xE4D1, 0xE4D2, 0xE4D4], 1.0),
}
SLIDES = 3.0
GLISSANDOS = 2.0
TRILL_WAVE = 0xEAA4
WAVE = 0xEAAF
# Glyphs are drawn this many times larger than they are used.
OVER = 4

NOTEHEADS = ("noteheadBlack", "noteheadHalf", "noteheadWhole", "noteheadXBlack")
# Symbols a mark may lie over; it keeps clear of the others.
UNDER = {"tie", "hairpin", "ledger", "beam", "tuplet", "volta"}


def fonts_dir() -> Path | None:
    """Where MuseScore's fonts are: `MUSESCORE_FONTS`, or its usual place."""
    places = [os.environ.get("MUSESCORE_FONTS")]
    if sys.platform == "darwin":
        places.append("/Applications/MuseScore 4.app/Contents/Resources/fonts")
    elif sys.platform == "win32":
        places.append(r"C:\Program Files\MuseScore 4\fonts")
    else:
        places.append("/usr/share/mscore-4.0/fonts")
    return next((Path(p) for p in places if p and Path(p).is_dir()), None)


@lru_cache(maxsize=512)
def glyph(font: str, code: int, sp: float) -> np.ndarray | None:
    """A glyph's ink, 0..1, cut to its box, on a page whose staff lines are
    `sp` pixels apart; `None` if the font hasn't got it."""
    face = ImageFont.truetype(font, round(4 * sp * OVER))
    ch = chr(code)
    box = face.getbbox(ch)
    missing = face.getmask(chr(0xF8FE))
    mask = face.getmask(ch)
    if box[2] <= box[0] or box[3] <= box[1]:
        return None
    if mask.size == missing.size and bytes(mask) == bytes(missing):
        return None
    w, h = box[2] - box[0], box[3] - box[1]
    big = Image.new("L", (math.ceil(w / OVER) * OVER, math.ceil(h / OVER) * OVER))
    ImageDraw.Draw(big).text((-box[0], -box[1]), ch, font=face, fill=255)
    small = np.asarray(big.resize((big.width // OVER, big.height // OVER), Image.BOX), np.float32) / 255.0
    # Some fonts' boxes are taller than what they draw.
    ys, xs = np.nonzero(small > 0.1)
    return small[ys.min() : ys.max() + 1, xs.min() : xs.max() + 1] if len(xs) else None


class Painter:
    """A page being drawn on."""

    def __init__(self, img: Image.Image, boxes: np.ndarray, names: list[str], sp: float,
                 rng: random.Random, font: str | None):
        self.a = np.asarray(img, np.float32).copy()
        self.boxes, self.names, self.sp, self.rng, self.font = boxes, names, sp, rng, font
        # The page's own ink and paper, for marks no darker than its notes.
        self.ink, self.paper = np.percentile(self.a, [1, 80])
        self.new: list[tuple[int, float, float, float, float]] = []
        solid = [n not in UNDER for n in names]
        self.solid = boxes[[solid[int(c)] for c in boxes[:, 0]]] if len(boxes) else boxes
        self.staves = [b[1:] for b in boxes if names[int(b[0])] == "barline"
                       and 3.6 * sp <= b[4] - b[2] <= 4.6 * sp]

    def blank(self, x0: float, y0: float, x1: float, y1: float) -> bool:
        """Whether nothing is printed there, on the page."""
        h, w = self.a.shape
        if x0 < 0 or y0 < 0 or x1 >= w or y1 >= h:
            return False
        part = self.a[int(y0) : int(y1) + 1, int(x0) : int(x1) + 1]
        return bool(part.min() > self.ink + 0.6 * (self.paper - self.ink))

    def clear(self, x0: float, y0: float, x1: float, y1: float) -> bool:
        """Whether no symbol is there, on the page; staff lines may be."""
        h, w = self.a.shape
        if x0 < 0 or y0 < 0 or x1 >= w or y1 >= h:
            return False
        taken = self.solid
        if self.new:
            taken = np.concatenate([taken, np.array(self.new, np.float32)])
        return not ((taken[:, 1] < x1) & (taken[:, 3] > x0) & (taken[:, 2] < y1) & (taken[:, 4] > y0)).any()

    def paste(self, mask: np.ndarray, x: float, y: float) -> tuple[float, float, float, float]:
        """Inks `mask` with its top left corner at `x`, `y`; its box."""
        x, y = round(x), round(y)
        h, w = mask.shape
        part = self.a[y : y + h, x : x + w]
        m = mask[: part.shape[0], : part.shape[1]]
        part[...] = np.minimum(part, part * (1 - m) + self.ink * m)
        return x, y, x + w, y + h

    def add(self, name: str, box) -> None:
        self.new.append((self.names.index(name), *box))

    def draw(self, points: list[tuple[float, float]], width: float) -> tuple[float, float, float, float]:
        """A line through `points`; its box."""
        xs, ys = [p[0] for p in points], [p[1] for p in points]
        half = width / 2
        box = min(xs) - half, min(ys) - half, max(xs) + half, max(ys) + half
        x0, y0 = math.floor(box[0]) - 1, math.floor(box[1]) - 1
        size = math.ceil(box[2]) - x0 + 2, math.ceil(box[3]) - y0 + 2
        big = Image.new("L", (size[0] * OVER, size[1] * OVER))
        ImageDraw.Draw(big).line(
            [((x - x0) * OVER, (y - y0) * OVER) for x, y in points],
            fill=255, width=max(1, round(width * OVER)), joint="curve",
        )
        self.paste(np.asarray(big.resize(size, Image.BOX), np.float32) / 255.0, x0, y0)
        return box

    def waves(self, x0: float, y0: float, x1: float, y1: float) -> tuple[float, float, float, float] | None:
        """A row of small waves from one place to another; its box."""
        piece = self.glyph(WAVE)
        if piece is None:
            return None
        long, angle = math.hypot(x1 - x0, y1 - y0), math.atan2(y1 - y0, x1 - x0)
        # The pieces overlap a little, as their ends are drawn to.
        step = max(1, round(piece.shape[1] * 0.86))
        n = max(2, round(long / step))
        h, w = piece.shape
        row = np.zeros((h, step * (n - 1) + w), np.float32)
        for i in range(n):
            at = row[:, i * step : i * step + w]
            np.maximum(at, piece, out=at)
        turned = Image.fromarray((row * 255).astype(np.uint8)).rotate(
            -math.degrees(angle), Image.BICUBIC, expand=True)
        m = np.asarray(turned, np.float32) / 255.0
        ys, xs = np.nonzero(m > 0.2)
        if not len(xs):
            return None
        m = m[ys.min() : ys.max() + 1, xs.min() : xs.max() + 1]
        left, top = (x0 + x1 - m.shape[1]) / 2, (y0 + y1 - m.shape[0]) / 2
        if left < 0 or top < 0:
            return None
        return self.paste(m, left, top)

    def glyph(self, code: int) -> np.ndarray | None:
        if self.font is None:
            return None
        # A few sizes, so the cache is of use.
        return glyph(self.font, code, round(self.sp * 2) / 2)

    # The marks. `head` is a notehead's box; each says whether it was drawn.

    def at_note(self, name: str, head) -> bool:
        codes, below, _ = AT_NOTE[name]
        m = self.glyph(self.rng.choice(codes))
        if m is None:
            return False
        sp, (h, w) = self.sp, m.shape
        x = (head[0] + head[2]) / 2 - w / 2 + self.rng.uniform(-0.2, 0.2) * sp
        up = not below or self.rng.random() < 0.7
        pad = self.rng.uniform(0.15, 0.5) * sp
        y = head[1] - h - pad if up else head[3] + pad
        for _ in range(28):
            if self.blank(x - 0.1 * sp, y - 0.1 * sp, x + w + 0.1 * sp, y + h + 0.1 * sp):
                break
            y += -0.25 * sp if up else 0.25 * sp
        else:
            return False
        self.add(name, self.paste(m, x, y))
        if name == "trill" and self.rng.random() < 0.6:
            self.trill_line(x + w + 0.2 * sp, y + h)
        return True

    def trill_line(self, x: float, bottom: float) -> None:
        piece = self.glyph(TRILL_WAVE)
        if piece is None:
            return
        h, w = piece.shape
        step = max(1, round(w * 0.88))
        y = bottom - h - self.rng.uniform(0.2, 0.8) * self.sp
        n = 0
        for _ in range(self.rng.randint(2, 24)):
            left = x + n * step
            # Past the piece before.
            if not self.blank(left + (0.2 * w if n else 0), y, left + w, y + h):
                break
            n += 1
        if n < 2:
            return
        for i in range(n):
            self.paste(piece, x + i * step, y)
        self.add("trillLine", (round(x), round(y), round(x) + (n - 1) * step + w, round(y) + h))

    def after_note(self, name: str, head) -> bool:
        m = self.glyph(self.rng.choice(AFTER_NOTE[name][0]))
        middle = (head[1] + head[3]) / 2
        sp = self.sp
        staff = next((s for s in self.staves if s[1] - 4 * sp < middle < s[3] + 4 * sp), None)
        if m is None or staff is None:
            return False
        h, w = m.shape
        x = head[2] + self.rng.uniform(0.4, 2.0) * sp
        over = 0.5 if name == "breath" else 0.7
        y = staff[1] - over * h + self.rng.uniform(-0.3, 0.2) * sp
        if not self.clear(x - 0.2 * sp, y, x + w + 0.2 * sp, y + h):
            return False
        self.add(name, self.paste(m, x, y))
        return True

    def slide(self, head) -> bool:
        """A fall, doit, scoop or plop: into or out of a note, from or to
        a place above or below."""
        sp, rng = self.sp, self.rng
        after, high = rng.random() < 0.65, rng.random() < 0.35
        w, h = rng.uniform(0.9, 2.2) * sp, rng.uniform(0.8, 2.4) * sp
        gap = rng.uniform(0.1, 0.4) * sp
        x, y = (head[2] + gap if after else head[0] - gap), (head[1] + head[3]) / 2
        dx, dy = (w if after else -w), (-h if high else h)
        if not self.clear(min(x, x + dx), min(y, y + dy), max(x, x + dx), max(y, y + dy)):
            return False
        # Off a note, the pen leaves along the line and bends away; into
        # one, it comes along and bends to the note.
        up = high == after
        shape = rng.random()
        if shape < 0.35:
            box = self.waves(*((x, y, x + dx, y + dy) if after else (x + dx, y + dy, x, y)))
            if box is None:
                return False
            self.add("slideUpWavy" if up else "slideDownWavy", box)
            return True
        if shape < 0.9:
            p = [(x, y), (x + dx / 2, y), (x + dx, y + dy / 2), (x + dx, y + dy)]
            if not after:
                p = [(x, y), (x, y + dy / 2), (x + dx / 2, y + dy), (x + dx, y + dy)]
            points = [bezier(p, t / 16) for t in range(17)]
        else:
            points = [(x, y), (x + dx, y + dy)]
        self.add("slideUp" if up else "slideDown", self.draw(points, rng.uniform(0.1, 0.18) * sp))
        return True

    def glissando(self, head, following, start: float) -> bool:
        """A line from `head` on to the next note, which starts at `start`,
        its accidental included."""
        sp, rng = self.sp, self.rng
        x0, x1 = head[2] + rng.uniform(0.2, 0.5) * sp, start - rng.uniform(0.2, 0.5) * sp
        y0, y1 = (head[1] + head[3]) / 2, (following[1] + following[3]) / 2
        if x1 - x0 < 1.2 * sp or abs(y1 - y0) > 1.5 * (x1 - x0):
            return False
        if not self.clear(x0, min(y0, y1), x1, max(y0, y1) + 1):
            return False
        if rng.random() < 0.6:
            box = self.waves(x0, y0, x1, y1)
            if box is None:
                return False
            self.add("glissandoWavy", box)
            return True
        # A flat line would be lost in the staff's own.
        if abs(y1 - y0) < 0.4 * sp:
            return False
        self.add("glissando", self.draw([(x0, y0), (x1, y1)], rng.uniform(0.1, 0.18) * sp))
        return True


def bezier(p, t: float) -> tuple[float, float]:
    s = 1 - t
    k = (s**3, 3 * s * s * t, 3 * s * t * t, t**3)
    return sum(a * q[0] for a, q in zip(k, p)), sum(a * q[1] for a, q in zip(k, p))


def add_marks(img: Image.Image, boxes: np.ndarray, names: list[str], sp: float,
              rng: random.Random, count: int) -> tuple[Image.Image, np.ndarray]:
    """`img` with up to `count` marks more, and `boxes` with theirs."""
    here = fonts_dir()
    font = str(here / rng.choice(FONTS)) if here else None
    kinds = {names.index(n) for n in NOTEHEADS}
    heads = [tuple(map(float, b[1:])) for b in boxes if int(b[0]) in kinds]
    if len(heads) < 3:
        return img, boxes
    heads.sort()
    marks = [b for b in boxes if names[int(b[0])].startswith("accidental")]
    page = Painter(img, boxes, names, sp, rng, font)
    choices = [(n, v[2]) for n, v in AT_NOTE.items()] + [(n, v[1]) for n, v in AFTER_NOTE.items()]
    choices += [("slide", SLIDES), ("glissando", GLISSANDOS)]
    what, weights = zip(*choices)
    for _ in range(3 * count):
        if len(page.new) >= count:
            break
        i = rng.randrange(len(heads))
        head, name = heads[i], rng.choices(what, weights)[0]
        if name == "slide":
            page.slide(head)
        elif name == "glissando":
            y = (head[1] + head[3]) / 2
            on = next((h for h in heads[i + 1 :]
                       if h[0] > head[2] + 0.5 * sp and abs((h[1] + h[3]) / 2 - y) < 5 * sp), None)
            if on is not None and on[0] - head[2] < 14 * sp:
                start = min([on[0]] + [float(m[1]) for m in marks
                                       if -0.3 * sp < on[0] - m[3] < sp and m[2] < on[3] and m[4] > on[1]])
                page.glissando(head, on, start)
        elif name in AFTER_NOTE:
            page.after_note(name, head)
        else:
            page.at_note(name, head)
    if not page.new:
        return img, boxes
    out = Image.fromarray(np.clip(page.a, 0, 255).astype(np.uint8))
    return out, np.concatenate([boxes, np.array(page.new, np.float32)])

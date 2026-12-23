"""Makes a printed page look engraved or copied by hand and photocopied, as
old band parts are: rests and rhythm slashes drawn with a pen in place of
the font's, strokes that waver, staves that aren't level, and toner that is
black, grainy or missing. The boxes stay true, as only what is at a known place is
redrawn or moved.

The corpus has only what MuseScore draws. On real parts from the 1950s and
60s the detector missed most quarter rests, and a rest missed spoils its
measure's rhythm."""

import math
import random

import numpy as np
import torch
import torch.nn.functional as F
from PIL import Image, ImageFilter

from .synth import Painter, bezier

# Symbols redrawn: a hook's worth of ink more for each flag of a rest.
RESTS = {"rest8th": 1, "rest16th": 2}
REDRAWN = {"restQuarter", "noteheadSlash", *RESTS}


def redraw(img: Image.Image, boxes: np.ndarray, names: list[str], sp: float,
           rng: random.Random) -> tuple[Image.Image, np.ndarray]:
    """`img` with its rests and slashes in one person's hand, and `boxes`
    with theirs."""
    page = Painter(img, boxes, names, sp, rng, None)
    hand = Hand(rng, sp)
    out = boxes.copy()
    # All are wiped out before any is drawn: a moved one can come to stand
    # where another was.
    wiped = []
    for i, b in enumerate(boxes):
        if names[int(b[0])] not in REDRAWN:
            continue
        # Something else in its place would be wiped out too.
        others = np.delete(boxes, i, 0)
        near = (others[:, 1] < b[3]) & (others[:, 3] > b[1]) & (others[:, 2] < b[4]) & (others[:, 4] > b[2])
        if not near.any() and wipe(page.a, b[1:], sp):
            wiped.append(i)
    places = in_pairs(boxes, names, sp, rng) if rng.random() < 0.5 else {}
    for i in wiped:
        b = boxes[i]
        x, y = places.get(i, (b[1] + b[3]) / 2), (b[2] + b[4]) / 2
        strokes = hand.strokes(names[int(b[0])])
        drawn = [page.draw([(x + px * sp, y + py * sp) for px, py in line], w * sp) for line, w in strokes]
        d = np.array(drawn)
        out[i, 1:] = (*d[:, :2].min(axis=0), *d[:, 2:].max(axis=0))
    return Image.fromarray(np.clip(page.a, 0, 255).astype(np.uint8)), out


def in_pairs(boxes: np.ndarray, names: list[str], sp: float, rng: random.Random) -> dict[int, float]:
    """Where across the page to draw the slashes of bars that have only
    those, written two and two: `// //`."""
    kind = np.array([names[int(c)] for c in boxes[:, 0]])
    x, y = (boxes[:, 1] + boxes[:, 3]) / 2, (boxes[:, 2] + boxes[:, 4]) / 2
    apart = rng.uniform(0.9, 1.8) * sp
    out: dict[int, float] = {}
    lines = np.flatnonzero(kind == "barline")
    bars: dict[tuple, list[int]] = {}
    for i in np.flatnonzero(kind == "noteheadSlash"):
        row = lines[(boxes[lines, 2] < y[i]) & (boxes[lines, 4] > y[i])]
        bars.setdefault((round(y[i] / sp), int((x[row] < x[i]).sum())), []).append(int(i))
    for bar in bars.values():
        bar.sort(key=lambda i: x[i])
        if len(bar) != 4:
            continue
        for first, second in (bar[:2], bar[2:]):
            if x[second] - x[first] > apart:
                out[second] = float(x[first] + apart * rng.uniform(0.9, 1.1))
    return out


def wipe(a: np.ndarray, box, sp: float) -> bool:
    """Puts bare staff in place of what is in `box`: what is beside it, on
    the side with less ink."""
    x0, y0, x1, y1 = (int(box[0]) - 2, int(box[1]) - 2, int(box[2]) + 3, int(box[3]) + 3)
    n = max(2, round(0.25 * sp))
    if x0 - n < 0 or y0 < 0 or x1 + n > a.shape[1] or y1 > a.shape[0]:
        return False
    left, right = a[y0:y1, x0 - n : x0].mean(axis=1), a[y0:y1, x1 : x1 + n].mean(axis=1)
    side = left if left.mean() > right.mean() else right
    a[y0:y1, x0:x1] = side[:, None]
    return True


class Hand:
    """How one person draws: the same shapes over the page, never quite
    alike. Lines are in staff spaces from the symbol's middle."""

    def __init__(self, rng: random.Random, sp: float):
        self.rng = rng
        self.pen = rng.uniform(0.1, 0.24)
        self.size = rng.uniform(0.85, 1.15)
        self.lean = rng.uniform(-0.1, 0.3)
        self.quarter = rng.random()
        self.eighth = rng.random()
        self.slash = (rng.uniform(0.3, 1.0), rng.uniform(0.35, 1.0), rng.choice([rng.uniform(0.1, 0.2), rng.uniform(0.12, 0.42)]))

    def strokes(self, name: str) -> list[tuple[list[tuple[float, float]], float]]:
        if name == "noteheadSlash":
            w, h, thick = self.slash
            w, h = w * self.rng.uniform(0.9, 1.1), h * self.rng.uniform(0.9, 1.1)
            return [([(-w, h), (w, -h)], thick)]
        lines = self.rest_quarter() if name == "restQuarter" else self.rest_flagged(RESTS[name])
        j = 0.05
        return [
            ([self.place(x + self.rng.uniform(-j, j), y + self.rng.uniform(-j, j)) for x, y in line], w)
            for line, w in lines
        ]

    def place(self, x: float, y: float) -> tuple[float, float]:
        return (x - self.lean * y * 0.5) * self.size, y * self.size

    def rest_quarter(self):
        pen = self.pen
        if self.quarter < 0.55:
            # Down, back, down, and a hook at the foot.
            hook = curve((0.45, 0.62), (-0.35, 0.3), (-0.5, 0.75), (0.15, 1.35))
            return [
                ([(-0.3, -1.4), (0.35, -0.65)], pen),
                ([(0.35, -0.65), (-0.2, -0.1)], 2.2 * pen),
                ([(-0.2, -0.1), (0.45, 0.62)], pen),
                (hook, pen),
            ]
        if self.quarter < 0.8:
            # A zigzag that ends in a tail.
            tail = curve((0.4, 0.5), (0.0, 0.35), (-0.35, 0.6), (-0.2, 1.2))
            return [([(-0.25, -1.3), (0.35, -0.55), (-0.3, -0.05), (0.4, 0.5)], 1.3 * pen), (tail, pen)]
        if self.quarter < 0.92:
            # Quick: like a z, or a 3 with a flat top.
            return [([(-0.3, -1.1), (0.35, -0.9), (-0.3, 0.05), (0.35, 0.2)], pen),
                    (curve((0.35, 0.2), (0.5, 0.9), (0.0, 1.2), (-0.35, 0.9)), pen)]
        # The old form, an eighth rest turned about.
        return [(curve((0.45, -0.55), (0.2, -0.3), (-0.2, -0.4), (-0.35, -0.8)), 1.3 * pen),
                ([(-0.35, -0.8), (0.15, 0.9)], pen)]

    def rest_flagged(self, flags: int):
        pen, lines = self.pen, []
        top, foot = -0.75 - 0.5 * (flags - 1), 0.95
        for k in range(flags):
            y = top + k
            x = 0.5 - 0.22 * k
            if self.eighth < 0.7:
                lines.append((curve((x - 0.8, y - 0.05), (x - 0.75, y + 0.4), (x - 0.3, y + 0.35), (x, y)), pen))
                lines.append(([(x - 0.8, y - 0.02), (x - 0.72, y + 0.08)], 2.5 * pen))
            else:
                # Like a 7.
                lines.append(([(x - 0.75, y + 0.05), (x, y)], 1.2 * pen))
        lines.append(([(0.5, top), (0.5 - 0.22 * (foot - top), foot)], pen))
        return lines


def curve(*p) -> list[tuple[float, float]]:
    return [bezier(p, t / 10) for t in range(11)]


def waver(crop: Image.Image, boxes: np.ndarray, sp: float, rng: random.Random) -> tuple[Image.Image, np.ndarray]:
    """`crop` with every line a little uneven, on paper that isn't flat."""
    size = crop.height
    seed = torch.Generator().manual_seed(rng.getrandbits(32))

    def field(cell: float, amount: float) -> torch.Tensor:
        n = max(2, math.ceil(size / cell)) + 3
        noise = torch.randn(1, 2, n, n, generator=seed).clamp(-2, 2) * amount
        return F.interpolate(noise, size=(size, size), mode="bicubic", align_corners=True)[0]

    move = field(rng.uniform(1.0, 3.0) * sp, rng.uniform(0.02, 0.09) * sp)
    bend = field(rng.uniform(10, 25) * sp, rng.uniform(0.0, 0.35) * sp)
    move += bend
    line = torch.arange(size, dtype=torch.float32)
    yy, xx = torch.meshgrid(line, line, indexing="ij")
    grid = torch.stack([xx + move[0], yy + move[1]], -1) / (size - 1) * 2 - 1
    x = torch.from_numpy(np.asarray(crop, np.float32).copy())[None, None]
    moved = F.grid_sample(x, grid[None], mode="bilinear", padding_mode="border", align_corners=True)[0, 0]
    out = boxes.copy()
    if len(out):
        # What is drawn at p comes from p + move(p).
        cx = np.clip((out[:, 1] + out[:, 3]) / 2, 0, size - 1).astype(int)
        cy = np.clip((out[:, 2] + out[:, 4]) / 2, 0, size - 1).astype(int)
        shift = move.numpy()[:, cy, cx]
        out[:, [1, 3]] -= shift[0][:, None]
        out[:, [2, 4]] -= shift[1][:, None]
    return Image.fromarray(moved.clamp(0, 255).byte().numpy()), out


def speckle(crop: Image.Image, sp: float, rng: random.Random) -> Image.Image:
    """`crop` with its solid ink grainy and grey inside a dark rim, as
    copiers leave it and scans in black and white show it: a filled head
    is then told from a hollow one by its grain."""
    a = np.asarray(crop, np.float32)
    paper, black = np.percentile(a, 90), a.min()
    if paper - black < 20:
        return crop
    ink = np.clip((paper - a) / (paper - black), 0, 1)
    solid = Image.fromarray((ink * 255).astype(np.uint8))
    # What is still ink with a rim taken off all round.
    rim = rng.uniform(0.06, 0.13) * sp
    solid = np.asarray(solid.filter(ImageFilter.GaussianBlur(rim)), np.float32) / 255
    inside = np.clip((solid - rng.uniform(0.7, 0.85)) / 0.12, 0, 1)
    noise = np.random.default_rng(rng.getrandbits(32))
    fine = Image.fromarray(np.clip(noise.normal(128, 40, a.shape), 0, 255).astype(np.uint8))
    grain = np.asarray(fine.filter(ImageFilter.GaussianBlur(rng.uniform(0.0, 0.7))), np.float32)
    grain = (grain - 128) / max(grain.std(), 1e-6)
    left = np.clip(rng.uniform(0.4, 0.85) + rng.uniform(0.05, 0.3) * grain, 0, 1)
    ink *= 1 - inside * (1 - left)
    return Image.fromarray(np.clip(paper - ink * (paper - black) + (a - np.minimum(a, paper)), 0, 255).astype(np.uint8))


def photocopy(crop: Image.Image, rng: random.Random) -> Image.Image:
    """`crop` in black and white, its edges ragged and its ink with holes,
    with specks and smudges on the paper."""
    # Sometimes finer than the crop, as a scan is before it's scaled down.
    small = crop.size
    if rng.random() < 0.6:
        crop = crop.resize((2 * crop.width, 2 * crop.height), Image.BICUBIC)
    a = 1 - np.asarray(crop, np.float32) / 255.0
    h, w = a.shape
    noise = np.random.default_rng(rng.getrandbits(32))

    def grain(cell: float) -> np.ndarray:
        n = max(2, round(h / cell)), max(2, round(w / cell))
        small = Image.fromarray(noise.normal(0, 1, n).astype(np.float32))
        return np.asarray(small.resize((w, h), Image.BICUBIC), np.float32)

    level = rng.uniform(0.28, 0.6)
    ragged = rng.uniform(0.03, 0.2)
    field = a + ragged * grain(rng.uniform(1.0, 2.0)) * (0.3 + a)
    # The toner thins out in places.
    field *= 1 - np.clip(grain(rng.uniform(30, 120)) - rng.uniform(0.8, 2.5), 0, 1) * rng.uniform(0.1, 0.5)
    ink = field > level
    if rng.random() < 0.5:
        ink |= noise.random((h, w)) < rng.uniform(0, 0.004)
    if rng.random() < 0.15:
        ink |= (noise.random((h, w)) < 0.2) & (grain(rng.uniform(40, 120)) > 1.3)
    black, white = rng.uniform(0, 60), rng.uniform(225, 255)
    out = Image.fromarray(np.where(ink, black, white).astype(np.uint8))
    return out if out.size == small else out.resize(small, Image.BOX)

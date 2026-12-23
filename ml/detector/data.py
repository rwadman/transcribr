"""Training examples from `cargo xtask dataset`: crops of page images scaled
to a fixed staff space, made to look scanned or photographed, with
CenterNet targets."""

import io
import json
import math
import random
from dataclasses import dataclass
from pathlib import Path

import numpy as np
import torch
from PIL import Image, ImageFilter

from .hand import photocopy, redraw, speckle, waver
from .synth import add_marks

# Pages are scaled so staff lines are this many pixels apart; at inference
# the staff finder's staff space sets the same scale.
STAFF_SPACE = 12.0
# The model's output is this many times smaller than its input.
STRIDE = 4
# The classes there are few of, which more crops are centred on.
RARE = {
    "trill", "trillLine", "shortTrill", "mordent", "turn", "invertedTurn", "stopped", "open",
    "breath", "caesura", "slideUp", "slideUpWavy", "slideDown", "slideDownWavy",
    "glissando", "glissandoWavy",
}


@dataclass
class Page:
    image: Path
    staff_space: float
    degraded: bool
    style: str
    # (n, 5): class, x0, y0, x1, y1 in image pixels
    boxes: np.ndarray


def load(jsonl: Path, corpus: Path) -> list[Page]:
    pages = []
    with jsonl.open() as f:
        for line in f:
            ex = json.loads(line)
            if ex["staff_space"] <= 0 or not ex["boxes"]:
                continue
            pages.append(
                Page(
                    corpus / ex["image"],
                    ex["staff_space"],
                    ex["degraded"],
                    ex["style"],
                    np.array(ex["boxes"], dtype=np.float32).reshape(-1, 5),
                )
            )
    return pages


def scaled(page: Page, factor: float = 1.0) -> tuple[Image.Image, np.ndarray]:
    """The page as grayscale at [STAFF_SPACE] times `factor`, and its boxes."""
    img = Image.open(page.image).convert("L")
    s = STAFF_SPACE / page.staff_space * factor
    w, h = max(1, round(img.width * s)), max(1, round(img.height * s))
    boxes = page.boxes.copy()
    boxes[:, 1:] *= np.array([w / img.width, h / img.height] * 2, np.float32)
    return img.resize((w, h), Image.BILINEAR, reducing_gap=2.0), boxes


def degrade(img: Image.Image, rng: random.Random) -> Image.Image:
    """Makes a clean render look printed and scanned or photographed."""
    a = np.asarray(img, dtype=np.float32)
    h, w = a.shape
    # Ink weight: a light or heavy print.
    r = rng.random()
    if r < 0.2:
        a = np.asarray(Image.fromarray(a.astype(np.uint8)).filter(ImageFilter.MinFilter(3)), np.float32)
        a = 0.5 * a + 0.5 * np.asarray(img, np.float32)
    elif r < 0.35:
        a = np.asarray(Image.fromarray(a.astype(np.uint8)).filter(ImageFilter.MaxFilter(3)), np.float32)
        a = 0.6 * a + 0.4 * np.asarray(img, np.float32)
    # Paper and ink tone, and light that falls off across the page.
    paper = rng.uniform(170, 255)
    ink = rng.uniform(0, 90)
    a = ink + (paper - ink) * (a / 255.0)
    if rng.random() < 0.7:
        yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
        cx, cy = rng.uniform(-0.5, 1.5) * w, rng.uniform(-0.5, 1.5) * h
        d = np.sqrt((xx - cx) ** 2 + (yy - cy) ** 2) / math.hypot(w, h)
        a *= 1.0 - rng.uniform(0, 0.45) * d
    # Blur, noise, and sometimes a hard threshold as a fax or copier does.
    img = Image.fromarray(np.clip(a, 0, 255).astype(np.uint8))
    if rng.random() < 0.6:
        img = img.filter(ImageFilter.GaussianBlur(rng.uniform(0.2, 1.3)))
    a = np.asarray(img, np.float32)
    a = a + np.random.default_rng(rng.getrandbits(32)).normal(0, rng.uniform(0, 12), a.shape)
    if rng.random() < 0.1:
        t = rng.uniform(100, 170)
        a = np.where(a < t, 0, 255).astype(np.float32)
    img = Image.fromarray(np.clip(a, 0, 255).astype(np.uint8))
    if rng.random() < 0.7:
        buf = io.BytesIO()
        img.save(buf, "JPEG", quality=rng.randint(25, 90))
        img = Image.open(io.BytesIO(buf.getvalue())).convert("L")
    return img


def warp(img: Image.Image, boxes: np.ndarray, rng: random.Random, size: int, rare: np.ndarray | None = None):
    """A `size` square crop, turned a little and seen slightly askew, and
    the boxes whose centres fall in it. A third of the crops are of one of
    the boxes `rare`, if there are any."""
    # Centre on a symbol most of the time, so crops aren't mostly margin.
    if rare is not None and len(rare) and rng.random() < 0.33:
        b = rare[rng.randrange(len(rare))]
        cx = (b[1] + b[3]) / 2 + rng.uniform(-size / 3, size / 3)
        cy = (b[2] + b[4]) / 2 + rng.uniform(-size / 3, size / 3)
    elif len(boxes) and rng.random() < 0.85:
        b = boxes[rng.randrange(len(boxes))]
        cx = (b[1] + b[3]) / 2 + rng.uniform(-size / 3, size / 3)
        cy = (b[2] + b[4]) / 2 + rng.uniform(-size / 3, size / 3)
    else:
        cx, cy = rng.uniform(0, img.width), rng.uniform(0, img.height)
    angle = math.radians(rng.uniform(-3, 3))
    shear = rng.uniform(-0.03, 0.03)
    sx = rng.uniform(0.92, 1.08)
    sy = sx * rng.uniform(0.95, 1.05)
    cos, sin = math.cos(angle), math.sin(angle)
    # Output pixel (u, v), relative to the crop centre, comes from source
    # c + A (u, v); A = R(angle) · shear · scale⁻¹.
    a = np.array([[cos, -sin], [sin, cos]]) @ np.array([[1, shear], [0, 1]]) @ np.diag([1 / sx, 1 / sy])
    half = size / 2
    off = np.array([cx, cy]) - a @ np.array([half, half])
    crop = img.transform(
        (size, size),
        Image.AFFINE,
        (a[0, 0], a[0, 1], off[0], a[1, 0], a[1, 1], off[1]),
        resample=Image.BILINEAR,
        fillcolor=255,
    )
    inv = np.linalg.inv(a)
    corners = np.stack(
        [boxes[:, [1, 2]], boxes[:, [3, 2]], boxes[:, [1, 4]], boxes[:, [3, 4]]], axis=1
    )  # (n, 4, 2)
    moved = (corners - off) @ inv.T
    out = np.concatenate(
        [boxes[:, :1], moved.min(axis=1), moved.max(axis=1)], axis=1
    ).astype(np.float32)
    centre = (out[:, 1:3] + out[:, 3:5]) / 2
    keep = (centre >= 0).all(axis=1) & (centre < size).all(axis=1)
    return crop, out[keep]


def targets(boxes: np.ndarray, size: int, classes: int):
    """CenterNet targets at [STRIDE]: a heatmap per class with a Gaussian
    at each centre, shaped like its box; and at each centre cell, the box's
    log size and the centre's offset within the cell."""
    n = size // STRIDE
    heat = np.zeros((classes, n, n), np.float32)
    reg = np.zeros((4, n, n), np.float32)
    mask = np.zeros((n, n), np.float32)
    ys, xs = np.mgrid[0:n, 0:n].astype(np.float32)
    # Symbols can share a centre (a head on a ledger line, a stem's middle
    # and a beam's); the cell's box is the smallest one's, the larger ones
    # being written first.
    order = np.argsort(-(boxes[:, 3] - boxes[:, 1]) * (boxes[:, 4] - boxes[:, 2]), kind="stable")
    for c, x0, y0, x1, y1 in boxes[order]:
        w, h = max(x1 - x0, 1.0) / STRIDE, max(y1 - y0, 1.0) / STRIDE
        cx, cy = (x0 + x1) / 2 / STRIDE, (y0 + y1) / 2 / STRIDE
        ix, iy = min(int(cx), n - 1), min(int(cy), n - 1)
        sx, sy = max(w / 6, 0.6), max(h / 6, 0.6)
        rx, ry = int(3 * sx) + 1, int(3 * sy) + 1
        xa, xb, ya, yb = max(ix - rx, 0), min(ix + rx + 1, n), max(iy - ry, 0), min(iy + ry + 1, n)
        g = np.exp(
            -((xs[ya:yb, xa:xb] - ix) ** 2) / (2 * sx * sx)
            - ((ys[ya:yb, xa:xb] - iy) ** 2) / (2 * sy * sy)
        )
        hm = heat[int(c), ya:yb, xa:xb]
        np.maximum(hm, g, out=hm)
        reg[:, iy, ix] = (math.log(w), math.log(h), cx - ix, cy - iy)
        mask[iy, ix] = 1.0
    return heat, reg, mask


class Crops(torch.utils.data.Dataset):
    """`per_page` augmented crops from each page, many of them with marks
    drawn at their notes that the corpus has few of (`synth.py`)."""

    def __init__(self, pages: list[Page], names: list[str], size: int = 384, per_page: int = 8,
                 hand: float = 0.0):
        self.pages, self.names, self.size, self.per_page = pages, names, size, per_page
        # The share of clean pages that are made to look done by hand.
        self.hand = hand
        self.rare = [i for i, n in enumerate(names) if n in RARE]

    def __len__(self) -> int:
        return len(self.pages)

    def __getitem__(self, i: int):
        rng = random.Random()
        page = self.pages[i]
        factor = rng.uniform(0.8, 1.25)
        img, boxes = scaled(page, factor)
        if rng.random() < 0.6:
            img, boxes = add_marks(img, boxes, self.names, STAFF_SPACE * factor, rng, rng.randint(6, 20))
        by_hand = not page.degraded and rng.random() < self.hand
        if by_hand:
            img, boxes = redraw(img, boxes, self.names, STAFF_SPACE * factor, rng)
        rare = boxes[np.isin(boxes[:, 0], self.rare)]
        out = []
        for _ in range(self.per_page):
            crop, b = warp(img, boxes, rng, self.size, rare)
            if by_hand and rng.random() < 0.8:
                crop, b = waver(crop, b, STAFF_SPACE * factor, rng)
            if by_hand and rng.random() < 0.6:
                crop = photocopy(crop, rng)
            elif not page.degraded and rng.random() < 0.8:
                crop = degrade(crop, rng)
            if rng.random() < (0.5 if by_hand else 0.1):
                crop = speckle(crop, STAFF_SPACE * factor, rng)
            heat, reg, mask = targets(b, self.size, len(self.names))
            x = np.asarray(crop, np.float32)[None] / 255.0
            out.append((x, heat, reg, mask))
        return tuple(torch.from_numpy(np.stack(t)) for t in zip(*out))


def collate(batch):
    return tuple(torch.cat(t) for t in zip(*batch))


def balance(pages: list[Page]) -> list[float]:
    """How often to pick each page, so that no score counts for as much as
    its number of pages: a few long ones, full of quintuplets, would teach
    the detector to expect those everywhere."""
    titles = [p.image.parts[p.image.parts.index("scores") + 1] for p in pages]
    count = {t: titles.count(t) for t in set(titles)}
    return [count[t] ** -0.5 for t in titles]

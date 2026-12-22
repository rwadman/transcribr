"""Decoding the detector's output into boxes, and scoring them against the
truth."""

import random

import numpy as np
import torch
import torch.nn.functional as F

from .data import STAFF_SPACE, STRIDE, Page, scaled
from .model import Detector
from .synth import add_marks


def decode(heat: torch.Tensor, reg: torch.Tensor, threshold: float = 0.3) -> np.ndarray:
    """Boxes (n, 6): class, score, x0, y0, x1, y1 in input pixels, from one
    image's heatmap probabilities (classes, h, w) and regression (4, h, w)."""
    peaks = F.max_pool2d(heat[None], 3, 1, 1)[0]
    keep = (heat == peaks) & (heat >= threshold)
    c, y, x = keep.nonzero(as_tuple=True)
    score = heat[c, y, x]
    lw, lh, ox, oy = reg[:, y, x]
    w, h = lw.exp() * STRIDE, lh.exp() * STRIDE
    cx, cy = (x + ox) * STRIDE, (y + oy) * STRIDE
    out = torch.stack([c.float(), score, cx - w / 2, cy - h / 2, cx + w / 2, cy + h / 2], 1)
    return out.cpu().numpy()


@torch.no_grad()
def predict(model: Detector, img: np.ndarray, device, threshold: float = 0.3) -> np.ndarray:
    """Boxes for a grayscale page (h, w) in 0..255 at the model's staff
    space."""
    h, w = img.shape
    ph, pw = -h % 32, -w % 32
    x = np.pad(img, ((0, ph), (0, pw)), constant_values=255).astype(np.float32) / 255.0
    heat, reg = model(torch.from_numpy(x)[None, None].to(device))
    return decode(torch.sigmoid(heat[0]), reg[0], threshold)


def match(pred: np.ndarray, truth: np.ndarray, classes: int) -> np.ndarray:
    """Per class: (true positives, predicted, true). A prediction is right
    if its class is and its centre falls in an unclaimed true box of it
    (widened to at least 6 pixels), the highest-scored first."""
    counts = np.zeros((classes, 3), np.int64)
    for c in range(classes):
        p = pred[pred[:, 0] == c]
        t = truth[truth[:, 0] == c]
        counts[c, 1:] = len(p), len(t)
        if not len(p) or not len(t):
            continue
        p = p[np.argsort(-p[:, 1])]
        pc = (p[:, 2:4] + p[:, 4:6]) / 2
        tc = (t[:, 1:3] + t[:, 3:5]) / 2
        half = np.maximum((t[:, 3:5] - t[:, 1:3]) / 2, 3.0)
        free = np.ones(len(t), bool)
        for q in pc:
            ok = free & (np.abs(tc - q) <= half).all(axis=1)
            if ok.any():
                d = np.abs(tc - q).sum(axis=1)
                d[~ok] = np.inf
                free[int(np.argmin(d))] = False
                counts[c, 0] += 1
    return counts


def evaluate(model: Detector, pages: list[Page], names: list[str], device, drawn: bool = False) -> np.ndarray:
    """The counts of [match] over `pages`; with `drawn`, with the marks
    `synth.py` draws on them, the same ones each time."""
    classes = len(names)
    model.eval()
    counts = np.zeros((classes, 3), np.int64)
    for i, page in enumerate(pages):
        img, boxes = scaled(page)
        if drawn:
            img, boxes = add_marks(img, boxes, names, STAFF_SPACE, random.Random(i), 20)
        pred = predict(model, np.asarray(img), device)
        counts += match(pred, boxes, classes)
    model.train()
    return counts


def report(counts: np.ndarray, names: list[str]) -> tuple[str, float]:
    """A table of precision, recall and F1 per class, and the mean F1 over
    the classes with at least 20 true symbols."""
    lines, f1s = [], []
    for name, (tp, np_, nt) in zip(names, counts):
        if nt == 0 and np_ == 0:
            continue
        p = tp / max(np_, 1)
        r = tp / max(nt, 1)
        f = 2 * p * r / max(p + r, 1e-9)
        if nt >= 20:
            f1s.append(f)
        lines.append(f"  {name:22} {nt:7} true  P {100 * p:5.1f}  R {100 * r:5.1f}  F1 {100 * f:5.1f}")
    mean = float(np.mean(f1s)) if f1s else 0.0
    return "\n".join(lines), mean

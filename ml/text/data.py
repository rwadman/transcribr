"""Lines of text cut from the dataset's pages (`cargo xtask dataset` writes
what each text box says), for the text reader: chord symbols, rehearsal
marks, tempo marks and other words, made to look scanned on the fly."""

import json
import random
from concurrent.futures import ProcessPoolExecutor
from dataclasses import dataclass
from pathlib import Path

import numpy as np
from PIL import Image

from detector.data import degrade

# Lines are read at this height in pixels.
HEIGHT = 32
# Cut out with this much room around the box (times its height), for the
# training crops to move about in: the detector's boxes are looser or
# tighter than the labels.
ROOM = 0.5
# Ligatures as the letters they join.
SPELLED = {"ﬁ": "fi", "ﬂ": "fl", "ﬀ": "ff", "ﬃ": "ffi", "ﬄ": "ffl", "\u00a0": " "}


def spelled(text: str) -> str:
    return " ".join("".join(SPELLED.get(c, c) for c in text).split())


@dataclass
class Line:
    # The box's surroundings, grayscale, scaled so the box is [HEIGHT]
    # pixels high; and the box in it.
    image: np.ndarray
    box: tuple[float, float, float, float]
    text: str
    kind: str
    degraded: bool


def _cut(args) -> list[Line]:
    path, texts, names, degraded = args
    img = Image.open(path).convert("L")
    out = []
    for c, x0, y0, x1, y1, text in texts:
        h = max(y1 - y0, 2.0)
        if x1 - x0 < 2:
            continue
        room = ROOM * h
        left, top = max(0, round(x0 - room)), max(0, round(y0 - room))
        right, bottom = min(img.width, round(x1 + room)), min(img.height, round(y1 + room))
        k = HEIGHT / h
        size = (max(1, round((right - left) * k)), max(1, round((bottom - top) * k)))
        crop = img.crop((left, top, right, bottom)).resize(size, Image.BILINEAR, reducing_gap=2.0)
        box = ((x0 - left) * k, (y0 - top) * k, (x1 - left) * k, (y1 - top) * k)
        out.append(Line(np.asarray(crop, np.uint8), box, spelled(text), names[c], degraded))
    return out


class Store:
    """Lines kept in one file of pixels, read where needed: the training
    workers share it instead of each holding its own copy."""

    def __init__(self, pixels: Path, meta: dict):
        self.pixels = pixels
        self.offsets = np.array(meta["offsets"], np.int64)
        self.shapes = np.array(meta["shapes"], np.int32).reshape(-1, 2)
        self.boxes = np.array(meta["boxes"], np.float32).reshape(-1, 4)
        self.texts: list[str] = meta["texts"]
        self.kinds: list[str] = meta["kinds"]
        self.degraded = np.array(meta["degraded"], bool)
        self._map = None

    def __len__(self) -> int:
        return len(self.texts)

    def __getstate__(self):
        return {k: v for k, v in self.__dict__.items() if k != "_map"} | {"_map": None}

    def line(self, i: int) -> Line:
        if self._map is None:
            self._map = np.memmap(self.pixels, np.uint8, "r")
        h, w = self.shapes[i]
        o = self.offsets[i]
        image = np.asarray(self._map[o : o + h * w]).reshape(h, w)
        return Line(image, tuple(self.boxes[i]), self.texts[i], self.kinds[i], bool(self.degraded[i]))

    def width(self, i: int) -> float:
        """How long the line is, in heights."""
        b = self.boxes[i]
        return (b[2] - b[0]) / max(b[3] - b[1], 1.0)


def load(jsonl: Path, corpus: Path, names: list[str], out: Path, workers: int = 6, limit: int | None = None) -> Store:
    """Every line of text on the pages of `jsonl`, cut out into `out`
    (`.u8` pixels and `.json` index) the first time."""
    pixels, index = out.with_suffix(".u8"), out.with_suffix(".json")
    if not index.exists():
        jobs = []
        with jsonl.open() as f:
            for line in f:
                ex = json.loads(line)
                if ex.get("texts"):
                    jobs.append((corpus / ex["image"], ex["texts"], names, ex["degraded"]))
        if limit:
            random.Random(0).shuffle(jobs)
            jobs = jobs[:limit]
        meta = {k: [] for k in ("offsets", "shapes", "boxes", "texts", "kinds", "degraded")}
        at = 0
        with ProcessPoolExecutor(workers) as pool, pixels.open("wb") as f:
            for lines in pool.map(_cut, jobs, chunksize=8):
                for line in lines:
                    f.write(line.image.tobytes())
                    meta["offsets"].append(at)
                    at += line.image.size
                    meta["shapes"].extend(line.image.shape)
                    meta["boxes"].extend(round(v, 2) for v in line.box)
                    meta["texts"].append(line.text)
                    meta["kinds"].append(line.kind)
                    meta["degraded"].append(line.degraded)
        index.write_text(json.dumps(meta))
    return Store(pixels, json.loads(index.read_text()))


def alphabet(texts: list[str], least: int = 3) -> list[str]:
    """The characters seen at least `least` times, most common first."""
    counts: dict[str, int] = {}
    for text in texts:
        for c in text:
            counts[c] = counts.get(c, 0) + 1
    return [c for c, n in sorted(counts.items(), key=lambda kv: -kv[1]) if n >= least]


def crop(line: Line, rng: random.Random | None) -> np.ndarray:
    """The line at [HEIGHT], with a little room around it: moved and
    resized at random for training (`rng`), or as it is."""
    x0, y0, x1, y1 = line.box
    h = y1 - y0
    if rng:
        # Boxes a little off, as the detector's are.
        x0 += rng.uniform(-0.35, 0.15) * h
        x1 += rng.uniform(-0.15, 0.35) * h
        y0 += rng.uniform(-0.15, 0.12) * h
        y1 += rng.uniform(-0.12, 0.15) * h
    pad = 0.12 * h
    a = line.image
    box = (
        max(0, round(x0 - pad)),
        max(0, round(y0 - pad)),
        min(a.shape[1], round(x1 + pad)),
        min(a.shape[0], round(y1 + pad)),
    )
    img = Image.fromarray(a).crop(box)
    stretch = rng.uniform(0.85, 1.15) if rng else 1.0
    w = max(8, round(img.width * HEIGHT / max(img.height, 1) * stretch))
    img = img.resize((w, HEIGHT), Image.BILINEAR)
    if rng and not line.degraded and rng.random() < 0.7:
        img = degrade(img, rng)
    return np.asarray(img, np.uint8)

"""Draws a dataset line's boxes onto its image, for checking by eye.

    uv run python show.py <dataset.jsonl> <line number> <out.png> [--corpus DIR]
"""

import argparse
import json
from pathlib import Path

from PIL import Image, ImageDraw


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("jsonl", type=Path)
    ap.add_argument("line", type=int)
    ap.add_argument("out", type=Path)
    ap.add_argument("--corpus", type=Path, default=Path(__file__).parent.parent / "corpus")
    args = ap.parse_args()
    classes = json.loads((args.jsonl.parent / "classes.json").read_text())
    with args.jsonl.open() as f:
        ex = json.loads(next(line for i, line in enumerate(f) if i == args.line))
    img = Image.open(args.corpus / ex["image"]).convert("RGB")
    draw = ImageDraw.Draw(img)
    for c, x0, y0, x1, y1 in ex["boxes"]:
        hue = (c * 47) % 360
        color = f"hsl({hue}, 90%, 40%)"
        draw.rectangle([x0, y0, x1, y1], outline=color)
        draw.text((x0, y1 + 1), classes[c][:10], fill=color)
    img.save(args.out)
    print(ex["image"], len(ex["boxes"]), "boxes")


if __name__ == "__main__":
    main()

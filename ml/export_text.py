"""Exports a trained text reader to ONNX for transcribr's Rust side.

    uv run python export_text.py runs/text/best.pt [text.onnx]

Without an output path it installs the model beside the detector, where
transcribr looks for it (on macOS ~/Library/Application Support/
transcribr/text.onnx).

The model takes `image`: (1, 1, height, w) float grayscale in 0..255,
white paper, the line scaled to `height` pixels with a little room around
it, w a multiple of 4. It gives `probs`: (1, w/4, characters + 1), for
each column the probability of a blank (0) and of each character. The
characters and the height are stored in the file's metadata.
"""

import argparse
import json
from pathlib import Path

import numpy as np
import onnx
import onnxruntime
import torch

from export import installed_path
from text.data import HEIGHT
from text.model import Exported, Reader


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("checkpoint", type=Path)
    ap.add_argument("out", type=Path, nargs="?", help="default: beside the installed detector")
    args = ap.parse_args()
    if args.out is None:
        args.out = installed_path().with_name("text.onnx")
        args.out.parent.mkdir(parents=True, exist_ok=True)

    ck = torch.load(args.checkpoint, map_location="cpu")
    characters = ck["characters"]
    model = Reader(len(characters))
    model.load_state_dict(ck["model"])
    model.eval()
    wrapped = Exported(model).eval()

    x = torch.full((1, 1, HEIGHT, 160), 255.0)
    torch.onnx.export(
        wrapped,
        x,
        args.out,
        input_names=["image"],
        output_names=["probs"],
        dynamic_axes={"image": {3: "w"}, "probs": {1: "w4"}},
        opset_version=17,
        dynamo=False,
    )
    m = onnx.load(args.out)
    for k, v in {"characters": json.dumps(characters), "height": str(HEIGHT), "step": str(ck["step"])}.items():
        m.metadata_props.add(key=k, value=v)
    onnx.save(m, args.out)

    # The same answer as PyTorch, at another width.
    x = torch.rand(1, 1, HEIGHT, 236) * 255
    with torch.no_grad():
        want = wrapped(x).numpy()
    got = onnxruntime.InferenceSession(str(args.out)).run(None, {"image": x.numpy()})[0]
    assert np.abs(got - want).max() < 1e-3, np.abs(got - want).max()
    print(f"wrote {args.out} (step {ck['step']}, {len(characters)} characters)")


if __name__ == "__main__":
    main()

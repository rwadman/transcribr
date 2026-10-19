"""Exports a trained detector to ONNX for transcribr's Rust side.

    uv run python export.py runs/detector/best.pt [detector.onnx]

Without an output path it installs the model where transcribr looks for
it (on macOS ~/Library/Application Support/transcribr/detector.onnx).

The model takes `image`: (1, 1, h, w) float grayscale in 0..255, white
paper, scaled so staff lines are `staff_space` pixels apart, with h and w
multiples of 32. It gives `heat`: (1, classes, h/4, w/4), the probability
of a symbol's centre in each cell, zero except at local maxima; and
`boxes`: (1, 4, h/4, w/4), each cell's box log width and height (in
cells) and centre offset within the cell. The class names, stride and
staff space are stored in the file's metadata.
"""

import argparse
import json
import os
import sys
from pathlib import Path

import numpy as np
import onnx
import onnxruntime
import torch

from detector.data import STAFF_SPACE, STRIDE
from detector.model import Detector, Exported


def installed_path() -> Path:
    """Where transcribr looks for the detector (see `detector_path` in
    crates/transcribr-pipeline)."""
    if sys.platform == "darwin":
        data = Path.home() / "Library/Application Support"
    elif sys.platform == "win32":
        data = Path(os.environ["APPDATA"])
    else:
        data = Path(os.environ.get("XDG_DATA_HOME", Path.home() / ".local/share"))
    return data / "transcribr" / "detector.onnx"


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("checkpoint", type=Path)
    ap.add_argument("out", type=Path, nargs="?", help="default: where transcribr looks for it")
    args = ap.parse_args()
    if args.out is None:
        args.out = installed_path()
        args.out.parent.mkdir(parents=True, exist_ok=True)

    ck = torch.load(args.checkpoint, map_location="cpu")
    names = ck["classes"]
    model = Detector(len(names))
    model.load_state_dict(ck["model"])
    model.eval()
    wrapped = Exported(model).eval()

    x = torch.full((1, 1, 256, 192), 255.0)
    torch.onnx.export(
        wrapped,
        x,
        args.out,
        input_names=["image"],
        output_names=["heat", "boxes"],
        dynamic_axes={"image": {2: "h", 3: "w"}, "heat": {2: "h4", 3: "w4"}, "boxes": {2: "h4", 3: "w4"}},
        opset_version=17,
        dynamo=False,
    )
    m = onnx.load(args.out)
    for k, v in {
        "classes": json.dumps(names),
        "stride": str(STRIDE),
        "staff_space": str(STAFF_SPACE),
        "step": str(ck["step"]),
    }.items():
        m.metadata_props.add(key=k, value=v)
    onnx.save(m, args.out)

    # The exported model must agree with PyTorch.
    probe = torch.from_numpy(np.random.default_rng(0).uniform(0, 255, (1, 1, 320, 256)).astype(np.float32))
    with torch.no_grad():
        want = [t.numpy() for t in wrapped(probe)]
    got = onnxruntime.InferenceSession(str(args.out)).run(None, {"image": probe.numpy()})
    for w, g in zip(want, got):
        assert np.allclose(w, g, atol=1e-2), np.abs(w - g).max()
    print(f"wrote {args.out} ({args.out.stat().st_size / 1e6:.1f} MB), {len(names)} classes, step {ck['step']}")


if __name__ == "__main__":
    main()

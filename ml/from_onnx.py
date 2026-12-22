"""Makes a checkpoint of an exported detector, to train on from it when the
one it was exported from is gone.

    uv run python from_onnx.py detector.onnx runs/old/best.pt
    uv run python train.py --init runs/old/best.pt …

The export folds each batch norm into its convolution. Here they are taken
apart again: the norm gets the statistics its input has on training pages,
and the scale and bias that undo them, so the model computes the same.
"""

import argparse
import json
import random
from pathlib import Path

import numpy as np
import onnx
import onnxruntime
import torch
from onnx import numpy_helper
from torch import nn

from detector.data import Crops, load
from detector.model import Detector, Exported

ROOT = Path(__file__).resolve().parent.parent


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("model", type=Path)
    ap.add_argument("out", type=Path)
    ap.add_argument("--corpus", type=Path, default=ROOT / "corpus")
    ap.add_argument("--pages", type=int, default=24, help="training pages to take the statistics from")
    args = ap.parse_args()

    exported = onnx.load(args.model)
    meta = {p.key: p.value for p in exported.metadata_props}
    names = json.loads(meta["classes"])
    values = {i.name: torch.from_numpy(numpy_helper.to_array(i).copy()) for i in exported.graph.initializer}
    model = Detector(len(names)).eval()

    # Convolutions run in the order they are in the file.
    order: list[nn.Module] = []
    norm_of: dict[nn.Module, nn.BatchNorm2d] = {}
    hooks = [
        m.register_forward_hook(lambda m, _i, _o: order.append(m))
        for m in model.modules()
        if isinstance(m, (nn.Conv2d, nn.BatchNorm2d))
    ]
    with torch.no_grad():
        model(torch.ones(1, 1, 64, 64))
    for h in hooks:
        h.remove()
    for a, b in zip(order, order[1:]):
        if isinstance(b, nn.BatchNorm2d):
            norm_of[a] = b
    convs = [m for m in order if isinstance(m, nn.Conv2d)]
    nodes = [n for n in exported.graph.node if n.op_type == "Conv"]
    assert len(convs) == len(nodes)
    with torch.no_grad():
        for conv, node in zip(convs, nodes):
            weight, bias = values[node.input[1]], values[node.input[2]]
            assert conv.weight.shape == weight.shape, node.name
            conv.weight.copy_(weight)
            if conv in norm_of:
                norm = norm_of[conv]
                norm.running_mean.zero_()
                norm.running_var.fill_(1 - norm.eps)
                norm.weight.fill_(1)
                norm.bias.copy_(bias)
            else:
                conv.bias.copy_(bias)

    pages = load(args.corpus / "dataset/train.jsonl", args.corpus)
    random.Random(0).shuffle(pages)
    dataset = json.loads((args.corpus / "dataset/classes.json").read_text())
    crops = Crops(pages[: args.pages], dataset)
    sums = {c: [0.0, 0.0, 0] for c in norm_of}

    def count(conv, _input, out):
        s = sums[conv]
        s[0] += out.double().sum(dim=(0, 2, 3))
        s[1] += (out.double() ** 2).sum(dim=(0, 2, 3))
        s[2] += out.numel() // out.shape[1]

    hooks = [c.register_forward_hook(count) for c in norm_of]
    with torch.no_grad():
        for i in range(len(crops)):
            model(crops[i][0])
        for h in hooks:
            h.remove()
        for conv, norm in norm_of.items():
            total, squares, n = sums[conv]
            mean = total / n
            var = (squares / n - mean**2).clamp(min=1e-6)
            norm.bias.add_(mean.float())
            norm.running_mean.copy_(mean)
            norm.running_var.copy_(var)
            norm.weight.copy_((var + norm.eps).sqrt())

    probe = (crops[0][0][:1] * 255).contiguous()
    with torch.no_grad():
        got = Exported(model).eval()(probe)
    want = onnxruntime.InferenceSession(str(args.model)).run(None, {"image": probe.numpy()})
    off = [float(np.abs(w - g.numpy()).max()) for w, g in zip(want, got)]
    assert max(off) < 1e-2, off
    args.out.parent.mkdir(parents=True, exist_ok=True)
    torch.save({"model": model.state_dict(), "step": int(meta["step"]), "classes": names}, args.out)
    print(f"wrote {args.out}: {len(names)} classes, step {meta['step']}, off by at most {max(off):.1e}")


if __name__ == "__main__":
    main()

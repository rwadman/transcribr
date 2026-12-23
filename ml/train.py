"""Trains the symbol detector on `cargo xtask dataset`'s output.

    uv run python train.py [--steps 30000] [--out runs/detector]

Checkpoints and the scores on the validation pages go to `--out`; the
best checkpoint is `best.pt` (export it with export.py).
"""

import argparse
import json
import math
import random
import time
from pathlib import Path

import numpy as np
import torch

from detector.data import RARE, Crops, balance, collate, load
from detector.evaluate import evaluate, report
from detector.model import Detector, focal_loss, reg_loss

ROOT = Path(__file__).resolve().parent.parent


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--corpus", type=Path, default=ROOT / "corpus")
    ap.add_argument("--dataset", type=Path, help="default: <corpus>/dataset")
    ap.add_argument("--out", type=Path, default=Path("runs/detector"))
    ap.add_argument("--steps", type=int, default=30000)
    ap.add_argument("--pages", type=int, default=2, help="pages per batch")
    ap.add_argument("--crops", type=int, default=8, help="crops per page")
    ap.add_argument("--size", type=int, default=384)
    ap.add_argument("--lr", type=float, default=2e-3)
    ap.add_argument("--workers", type=int, default=6)
    ap.add_argument("--eval-every", type=int, default=2000)
    ap.add_argument("--eval-pages", type=int, default=60)
    ap.add_argument("--hand", type=float, default=0.5, help="share of clean pages made to look done by hand")
    ap.add_argument("--resume", type=Path)
    ap.add_argument(
        "--init",
        type=Path,
        help="start from this checkpoint's weights; classes are matched by name, new ones start fresh",
    )
    args = ap.parse_args()
    dataset = args.dataset or args.corpus / "dataset"
    args.out.mkdir(parents=True, exist_ok=True)

    names = json.loads((dataset / "classes.json").read_text())
    train = load(dataset / "train.jsonl", args.corpus)
    val = load(dataset / "val.jsonl", args.corpus)
    random.Random(0).shuffle(val)
    # Half clean and half degraded, as the eval's images are.
    half = args.eval_pages // 2
    kinds = [[p for p in val if p.degraded], [p for p in val if not p.degraded]]
    val = [p for kind in kinds for p in kind[:half]]
    # Some more with the marks there are few of.
    rare = [i for i, n in enumerate(names) if n in RARE]
    val += [
        p
        for kind in kinds
        for p in [p for p in kind[half:] if np.isin(p.boxes[:, 0], rare).any()][: half // 2]
    ]
    print(f"{len(train)} training pages, {len(val)} validation pages, {len(names)} classes")

    device = torch.device("mps" if torch.backends.mps.is_available() else "cpu")
    model = Detector(len(names)).to(device)
    print(f"{sum(p.numel() for p in model.parameters()) / 1e6:.1f}M parameters on {device}")
    opt = torch.optim.AdamW(model.parameters(), lr=args.lr, weight_decay=1e-4)
    step, best = 0, -1.0
    if args.init:
        init(model, torch.load(args.init, map_location=device), names)
    if args.resume:
        ck = torch.load(args.resume, map_location=device)
        model.load_state_dict(ck["model"])
        opt.load_state_dict(ck["opt"])
        step, best = ck["step"], ck.get("best", -1.0)

    loader = torch.utils.data.DataLoader(
        Crops(train, names, args.size, args.crops, args.hand),
        batch_size=args.pages,
        sampler=torch.utils.data.WeightedRandomSampler(balance(train), len(train)),
        num_workers=args.workers,
        collate_fn=collate,
        persistent_workers=True,
        drop_last=True,
    )
    warmup = 500
    t0, seen = time.time(), 0
    while step < args.steps:
        for x, heat, reg, mask in loader:
            lr = args.lr * min(1.0, (step + 1) / warmup) * 0.5 * (1 + math.cos(math.pi * step / args.steps))
            for g in opt.param_groups:
                g["lr"] = lr
            x, heat, reg, mask = (t.to(device) for t in (x, heat, reg, mask))
            ph, pr = model(x)
            lh = focal_loss(ph, heat)
            lsize = reg_loss(pr[:, :2], reg[:, :2], mask)
            loff = reg_loss(pr[:, 2:], reg[:, 2:], mask)
            loss = lh + 0.5 * lsize + loff
            opt.zero_grad(set_to_none=True)
            loss.backward()
            torch.nn.utils.clip_grad_norm_(model.parameters(), 10.0)
            opt.step()
            step += 1
            seen += x.shape[0]
            if step % 100 == 0:
                rate = seen / (time.time() - t0)
                print(
                    f"step {step}  loss {loss.item():.3f} (heat {lh.item():.3f} size {lsize.item():.3f}"
                    f" offset {loff.item():.3f})  lr {lr:.2e}  {rate:.0f} crops/s",
                    flush=True,
                )
            if step % args.eval_every == 0 or step == args.steps:
                table, mean = report(evaluate(model, val, names, device), names)
                # Most of the rare marks aren't in the validation pages at
                # all; how those drawn on them do is only a hint.
                counts = evaluate(model, val[: args.eval_pages // 3], names, device, drawn=True)
                counts[[i for i in range(len(names)) if i not in rare]] = 0
                table += f"\ndrawn on them:\n{report(counts, names)[0]}"
                print(f"\nstep {step}: mean F1 {100 * mean:.1f}\n{table}\n", flush=True)
                ck = {"model": model.state_dict(), "opt": opt.state_dict(), "step": step,
                      "best": max(best, mean), "classes": names}
                torch.save(ck, args.out / "last.pt")
                if mean > best:
                    best = mean
                    torch.save(ck, args.out / "best.pt")
                    (args.out / "best.txt").write_text(f"step {step}: mean F1 {100 * mean:.1f}\n{table}\n")
            if step >= args.steps:
                break


def init(model: Detector, ck: dict, names: list[str]) -> None:
    """Copies `ck`'s weights into `model`. The heatmap's last layer has a
    row per class: rows of classes both know are copied by name."""
    state = model.state_dict()
    old = ck["model"]
    index = {c: i for i, c in enumerate(ck["classes"])}
    for key, value in old.items():
        if key not in state:
            continue
        if state[key].shape == value.shape:
            state[key] = value
        elif key.startswith("heat.1."):
            for i, c in enumerate(names):
                if c in index:
                    state[key][i] = value[index[c]]
    model.load_state_dict(state)
    kept = sum(c in index for c in names)
    print(f"initialized from a checkpoint at step {ck['step']}: {kept} of {len(names)} classes known")


if __name__ == "__main__":
    np.seterr(all="ignore")
    main()

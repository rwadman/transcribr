"""Trains the text reader on the lines `cargo xtask dataset` names.

    uv run python train_text.py [--steps 24000] [--out runs/text]

The lines are cut from the pages once and kept in `<out>/lines-*`.
Checkpoints and the scores on the validation titles go to `--out`; the
best checkpoint is `best.pt` (export it with export_text.py).
"""

import argparse
import json
import math
import random
import time
from pathlib import Path

import numpy as np
import torch

from text.data import HEIGHT, Store, alphabet, crop, load
from text.model import Reader, decode

ROOT = Path(__file__).resolve().parent.parent
WIDTHS = 32


def batch(store: Store, items: list[int], characters: dict[str, int], rng: random.Random | None):
    """Images padded white to the widest, their widths in columns, and the
    CTC targets. Widths are rounded up to [WIDTHS]: the GPU compiles (and
    keeps) a graph for each new shape."""
    images = [crop(store.line(i), rng) for i in items]
    width = max(math.ceil(a.shape[1] / WIDTHS) * WIDTHS for a in images)
    x = np.full((len(images), 1, HEIGHT, width), 255, np.uint8)
    for k, a in enumerate(images):
        x[k, 0, :, : a.shape[1]] = a
    widths = [math.ceil(a.shape[1] / 4) for a in images]
    targets = [[characters[c] for c in store.texts[i]] for i in items]
    return torch.from_numpy(x).float() / 255.0, widths, targets


class Batches(torch.utils.data.IterableDataset):
    """Endless training batches of lines about as long as each other, so
    little is padding; each worker makes its own."""

    def __init__(self, store: Store, items: list[int], characters: dict[str, int], size: int):
        self.store, self.characters, self.size = store, characters, size
        self.items = sorted(items, key=store.width)

    def __iter__(self):
        rng = random.Random()
        n = len(self.items)
        while True:
            at = rng.randrange(max(1, n - 4 * self.size))
            items = rng.sample(self.items[at : at + 4 * self.size], min(self.size, n))
            yield batch(self.store, items, self.characters, rng)


def edits(a: str, b: str) -> int:
    row = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        prev, row[0] = row[0], i
        for j, cb in enumerate(b, 1):
            prev, row[j] = row[j], min(row[j] + 1, row[j - 1] + 1, prev + (ca != cb))
    return row[-1]


def score(model, store: Store, items: list[int], characters: dict[str, int], device) -> dict:
    """Lines read exactly and characters wrong per character (edit
    distance), in %, by kind and by clean or degraded page; and how many."""
    model.eval()
    chars = [c for c, _ in sorted(characters.items(), key=lambda kv: kv[1])]
    tally: dict[str, list[float]] = {}
    items = sorted(items, key=store.width)
    with torch.no_grad():
        for k in range(0, len(items), 64):
            some = items[k : k + 64]
            x, _, _ = batch(store, some, characters, None)
            for i, read in zip(some, decode(model(x.to(device)).cpu(), chars)):
                want = store.texts[i]
                for key in (store.kinds[i], "degraded" if store.degraded[i] else "clean", "all"):
                    t = tally.setdefault(key, [0, 0, 0, 0])
                    t[0] += read == want
                    t[1] += 1
                    t[2] += edits(read, want)
                    t[3] += max(len(want), 1)
    model.train()
    return {k: (100 * t[0] / t[1], 100 * t[2] / t[3], t[1]) for k, t in tally.items()}


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--corpus", type=Path, default=ROOT / "corpus")
    ap.add_argument("--dataset", type=Path, help="default: <corpus>/dataset")
    ap.add_argument("--out", type=Path, default=Path("runs/text"))
    ap.add_argument("--steps", type=int, default=24000)
    ap.add_argument("--batch", type=int, default=48)
    ap.add_argument("--lr", type=float, default=1e-3)
    ap.add_argument("--workers", type=int, default=5)
    ap.add_argument("--eval-every", type=int, default=2000)
    ap.add_argument("--eval-lines", type=int, default=3000)
    ap.add_argument("--init", type=Path, help="start from this checkpoint's weights")
    ap.add_argument("--limit", type=int, help="only this many pages (to try things out)")
    args = ap.parse_args()
    args.dataset = args.dataset or args.corpus / "dataset"
    args.out.mkdir(parents=True, exist_ok=True)

    names = json.loads((args.dataset / "classes.json").read_text())
    t0 = time.time()
    tag = f"-{args.limit}" if args.limit else ""
    train = load(args.dataset / "train.jsonl", args.corpus, names, args.out / f"lines-train{tag}", limit=args.limit)
    val = load(
        args.dataset / "val.jsonl", args.corpus, names, args.out / f"lines-val{tag}", limit=args.limit and args.limit // 4
    )
    chars = alphabet(train.texts)
    characters = {c: i + 1 for i, c in enumerate(chars)}

    def known(store: Store, i: int) -> bool:
        text = store.texts[i]
        return 0 < len(text) <= 80 and all(c in characters for c in text) and store.width(i) < 50

    train_items = [i for i in range(len(train)) if known(train, i)]
    val_items = [i for i in range(len(val)) if known(val, i)]
    random.Random(0).shuffle(val_items)
    val_items = val_items[: args.eval_lines]
    print(
        f"{len(train_items)} training lines, {len(val_items)} validation lines, {len(chars)} characters "
        f"({time.time() - t0:.0f} s to load)",
        flush=True,
    )

    device = torch.device("mps" if torch.backends.mps.is_available() else "cpu")
    model = Reader(len(chars))
    if args.init:
        ck = torch.load(args.init, map_location="cpu")
        assert ck["characters"] == chars, "the checkpoint reads other characters"
        model.load_state_dict(ck["model"])
    model = model.to(device)
    opt = torch.optim.AdamW(model.parameters(), lr=args.lr, weight_decay=1e-4)
    sched = torch.optim.lr_scheduler.OneCycleLR(opt, args.lr, total_steps=args.steps, pct_start=0.05)
    ctc = torch.nn.CTCLoss(zero_infinity=True)
    batches = iter(
        torch.utils.data.DataLoader(
            Batches(train, train_items, characters, args.batch),
            batch_size=None,
            num_workers=args.workers,
            prefetch_factor=4,
            persistent_workers=True,
        )
    )
    best, started, running = -1.0, time.time(), 0.0
    for step in range(1, args.steps + 1):
        x, widths, targets = next(batches)
        logits = model(x.to(device))
        log_probs = logits.log_softmax(-1).transpose(0, 1).cpu()
        flat = torch.tensor([k for t in targets for k in t], dtype=torch.long)
        loss = ctc(log_probs, flat, torch.tensor(widths), torch.tensor([len(t) for t in targets]))
        opt.zero_grad()
        loss.backward()
        torch.nn.utils.clip_grad_norm_(model.parameters(), 5.0)
        opt.step()
        sched.step()
        running = loss.item() if step == 1 else 0.98 * running + 0.02 * loss.item()
        if step % 200 == 0:
            print(f"step {step} loss {running:.3f} ({(time.time() - started) / step:.2f} s/step)", flush=True)
        if step % args.eval_every == 0 or step == args.steps:
            s = score(model, val, val_items, characters, device)
            line = "  ".join(f"{k} {v[0]:.1f}% exact, {v[1]:.1f}% cer" for k, v in sorted(s.items()))
            print(f"step {step} val: {line}", flush=True)
            ck = {"model": model.state_dict(), "characters": chars, "step": step, "score": s}
            torch.save(ck, args.out / "last.pt")
            if s["all"][0] > best:
                best = s["all"][0]
                torch.save(ck, args.out / "best.pt")
    (args.out / "score.json").write_text(json.dumps(score(model, val, val_items, characters, device), indent=1))


if __name__ == "__main__":
    main()

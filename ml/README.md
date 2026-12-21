# The learned symbol detector

PLAN.md M6. The classical detectors in `transcribr-omr` are tuned on clean
renders and fall apart on scans and photos. This trains a small CenterNet
(5M parameters, plain convolutions; `detector/model.py`) to find noteheads,
rests, clefs, accidentals, flags, dynamics, stems, barlines, beams and text
regions, 81 classes in all. transcribr runs it with ONNX Runtime
(`crates/transcribr-detector`).

Everything here is trained on the local corpus, which can't be redistributed
(PLAN.md §5), so datasets and checkpoints stay local like the corpus itself.
An exported model holds only weights and class names. It isn't kept in git
(`runs/` and `*.onnx` are git-ignored): the model the app's installers bring
along is attached to a GitHub release (see `crates/transcribr-app/README.md`).

## Data

```bash
cargo xtask corpus     # renders, including a vector PDF and SVG per style variant
cargo xtask labels     # SVG labels: stems, barlines, beams, text regions
cargo xtask dataset    # writes corpus/dataset/{train,val,test}.jsonl and classes.json
```

`cargo xtask dataset` reads each page's class and box from the glyphs of the
vector PDF MuseScore exported alongside it. Each glyph is an exact SMuFL
character, so the classes are fine-grained (`noteheadHalf`, `rest16th`,
`accidentalNatural`, `timeSig6`, …). Things the PDF draws as lines and shapes
come from the SVG labels. Each page comes in four music fonts (Leland,
Bravura, Petaluma and MuseJazz), plus a scan-like degraded copy of the default
render. Titles in the corpus's test split go to `test`, which is never trained
on. A quarter of the remaining titles are held out as `val`.

Check a page's boxes by eye:

```bash
uv run python show.py ../corpus/dataset/train.jsonl 0 /tmp/page.png
```

## Training

```bash
uv sync
uv run python train.py --steps 30000          # about 8 hours on an M1 (MPS)
uv run python export.py runs/detector/best.pt detector.onnx
```

Pages are scaled so their staff lines are 12 px apart; at inference the staff
finder supplies each page's staff space. Clean renders are degraded on the fly
(`detector/data.py`):

- ink weight, paper and ink tone, and uneven light;
- blur, noise, thresholding and JPEG;
- small rotations, shear and scale changes.

`train.py` scores the validation pages every 2000 steps and keeps the best
checkpoint.

## Using it

```bash
uv run python export.py runs/detector/best.pt   # installs it for transcribr
```

Exported without an output path, the model goes where transcribr looks for
it: on macOS `~/Library/Application Support/transcribr/detector.onnx`. You
can also point `TRANSCRIBR_DETECTOR` at a model, or set it empty to use the
classical detectors. With a model, the image path takes these from the
detector:

- noteheads, with kind, cue size and x heads;
- accidentals, dots, flags and rests;
- tuplet numbers, measure-repeat signs, and barlines the pixel test missed.

Staves, clefs, keys and time signatures are still read from the pixels. So
are stems, beams and ties, except that the detector's stems and beams fill
in where the ink breaks up.

To retrain with new classes, start from the old weights:

```bash
uv run python train.py --init runs/detector/best.pt --lr 1e-3 --steps 12000 --out runs/detector2
```

## Benchmark

```bash
cargo xtask detect --split val --model ml/detector.onnx [--degraded]
cargo xtask detect --split val [--degraded]   # the classical detectors
```

End to end, on titles the detector wasn't trained on:

```bash
cargo xtask eval --kind part --detector-split val --inputs clean,degraded
TRANSCRIBR_DETECTOR= cargo xtask eval --kind part --detector-split val --inputs clean,degraded
```

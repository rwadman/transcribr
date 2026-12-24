# The learned symbol detector and text reader

PLAN.md M6. The classical detectors in `transcribr-omr` are tuned on clean
renders and fall apart on scans and photos. This trains a small CenterNet
(5M parameters, plain convolutions; `detector/model.py`) to find noteheads,
rests, clefs, accidentals, flags, dynamics, ornaments, slides, stems,
barlines, beams and text regions, 105 classes in all. transcribr runs it with ONNX Runtime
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
come from the SVG labels, which also tell which lines and curves are falls or
glissandos. Slides are classes by shape alone (`slideUp`, `slideDown`,
`glissando`, each straight or wavy): whether one is a fall, doit, scoop or
plop depends on its side of the note, which `transcribr-omr` works out. Each page comes in four music fonts (Leland,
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

Some marks are rare in the corpus or, like mordents, not in it at all. So
`detector/synth.py` draws ornaments, slides, breaths, caesuras and
stopped/open signs at the real noteheads of 60% of the training pages, and a
third of the crops are centred on such marks. It uses the music fonts of an
installed MuseScore 4 (`MUSESCORE_FONTS` points at another folder of them).

Old band parts are often engraved or copied by hand and photocopied, and no
page of the corpus looks like that. So half of the clean training pages are
made to (`detector/hand.py`, `--hand` sets the share): quarter, eighth and
sixteenth rests and rhythm slashes are drawn with a pen in place of the
font's, lines waver, and the toner is black, grainy or missing. Black-and-white scans
of such copies show a filled head as grey specks in a dark rim, which the
detector took for a half note before it was trained on that.

Pages are drawn by the square root of their title's number of pages, so
that a few long scores full of quintuplets don't set what the detector
expects everywhere.

`train.py` scores the validation pages every 2000 steps and keeps the best
checkpoint. It also scores the rare marks as drawn on validation pages:
mordents, turns, stopped and open signs, breaths and caesuras have no real
examples there, so nothing shows yet how well they're read on real scans.

The wavy lines' precision there looks worse than it is. The detector often
makes a second, less certain guess at the same line (a wavy fall as a
`slideDown`, a trill line as a `glissandoWavy`), and only the surest line at
each side of a note is kept.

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
- tuplet numbers, measure-repeat signs, and barlines the pixel test missed;
- articulations, ornaments, falls and other slides, breaths and caesuras.

Staves, clefs, keys and time signatures are still read from the pixels. So
are stems, beams and ties, except that the detector's stems and beams fill
in where the ink breaks up.

To retrain with new classes, start from the old weights:

```bash
uv run python train.py --init runs/detector/best.pt --lr 1e-3 --steps 12000 --out runs/detector2
```

If only the exported model is left, make a checkpoint from it first:

```bash
uv run python from_onnx.py --help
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

`--inputs scans` scores the real scans whose score is known instead. Set
`TRANSCRIBR_SYMBOL_CACHE` to a folder to keep what the detector finds on each
page there: runs after the first are then much faster while only the reading
of its symbols changes. `--rescore` compares the last run's output again.

The 91 `test` parts (`--split test --detector-split test`) before and after
the detector was trained on hand-drawn, photocopied-looking pages and the
rhythm solver came to prefer rhythms that keep to the beats (clean /
degraded):

| | before | after |
|---|---|---|
| measures exact (%) | 78.2 / 65.0 | 80.4 / 69.7 |
| duration (% of matched notes) | 91.0 / 86.8 | 93.1 / 92.1 |
| bars with too fine a rhythm (%) | 3.8 / 7.9 | 1.8 / 2.4 |
| bars with an invented tuplet (%) | 1.3 / 1.4 | 1.0 / 1.1 |
| tuplets (F1) | 23.8 / 20.3 | 33.1 / 29.7 |

On 37 real scans without a known score, mostly hand-engraved, the share of
bars whose rhythm had to be corrected to add up fell from 71% to 35%.

The 98 held-out parts before and after the ornaments, slides and breaths were
added (clean / degraded scans, F1):

| | before | after |
|---|---|---|
| falls, glissandos | 0.0 / 0.0 | 90.4 / 84.7 |
| ornaments, other marks | 33.3 / 28.0 | 93.0 / 88.4 |
| articulations | 79.1 / 67.4 | 79.0 / 67.3 |
| notes | 95.4 / 84.6 | 95.4 / 84.5 |
| rests | 87.6 / 79.9 | 87.7 / 79.9 |
| accidentals (recall) | 94.2 / 81.4 | 93.7 / 80.2 |

These parts have 90 trills, 52 falls, 2 short trills and 1 wavy glissando
(missed); nothing else among the new marks.

## The text reader

The detector finds text but can't read it. A second small model reads what
each box says: chord symbols, rehearsal marks, tempo marks and other words.
It's a CRNN (convolutions down to one column per 4 pixels, then two
bidirectional LSTM layers) trained with CTC (`text/model.py`). The pipeline
turns what it reads into chord symbols, rehearsal marks, tempo marks and
words, using the same rules as the vector PDF reader (`transcribr-omr`'s
`text.rs`).

What has no music signs in it is read better by the pretrained PaddleOCR
model that also reads titles and names: words, rehearsal marks, and the
number in the gap of a tuplet's bracket ("4:7", "11"), which the detector
only knows as single digits. That one can't read ♭ or ♩, so chord symbols and
tempo marks stay with the model here, and so does everything where the other
isn't sure. Lines of held-out titles read exactly, but for spaces (clean /
degraded, %, 40 to 300 lines each; the ratios are of scores made up for it):

| | the model here | PaddleOCR |
|---|---|---|
| chord symbols | 97 / 97 | 66 / 67 |
| text with ♭ or ♩ | 87 / 80 | 0 / 0 |
| rehearsal marks | 91 / 92 | 96 / 98 |
| other words | 85 / 81 | 98 / 97 |
| tuplet ratios | 51 / 51 | 100 / 100 |

`cargo xtask dataset` writes what each text box says, taken from the vector
PDF's glyphs (`texts` in the jsonl), with music-font accidentals, chord
signs and metronome notes as ♭, ♯, △, ø, ♩ and so on. Training cuts the
lines from the page images once (`runs/text/lines-*`, about 2 GB),
then moves the boxes about and degrades them as for the detector. Rerun
`cargo xtask dataset` first if your dataset predates the `texts`.

```bash
uv run python train_text.py --steps 24000      # about an hour on an M1 (MPS)
uv run python export_text.py runs/text/best.pt # installs it beside the detector
```

It's installed as `text.onnx` beside `detector.onnx`. `TRANSCRIBR_TEXT`
points at another model, or turns the reader off when empty. The app's
installers bring along the model `crates/transcribr-app/models/text.toml`
names; `cargo xtask model release text.onnx --kind text --tag text-2`
publishes a new one. Lines of
held-out titles read exactly: 96.5% (chord symbols 99.9%, other text 93.8%,
on clean and degraded pages alike).

End to end, on the 98 held-out parts (clean / degraded scans; without the
reader all of these are 0):

| | F1 |
|---|---|
| chord symbols | 83.2 / 76.3 |
| rehearsal, tempo marks | 57.6 / 52.6 |
| other text | 42.6 / 40.1 |

```bash
TRANSCRIBR_TEXT= cargo xtask eval --kind part --detector-split val --inputs clean,degraded
```

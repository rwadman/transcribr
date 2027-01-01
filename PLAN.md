# transcribr — plan

Read PDFs and images of sheet music and produce a score that MuseScore opens.
Written in Rust.

**Main requirement:** the output must never be corrupt. A score that is
incomplete but opens cleanly is fine, because the user fills in the gaps by
hand. A score that is "more correct" but crashes MuseScore, or opens with
broken measures, is worse than useless.

---

## 1. Output format: MusicXML, not native .mscz

| Option | Pros | Cons |
|---|---|---|
| **MusicXML 4.0** (`.musicxml` / `.mxl`) | Published standard with an XSD, so we can validate it ourselves. MuseScore's importer is mature and tolerant. Every other notation program reads it too. | MuseScore's importer drops or guesses some of it (below), and layout details are lost. |
| Native `.mscx`/`.mscz` | Exact control over the file. | Undocumented, changes between MuseScore versions (3 → 4 → 4.x). We can't validate it except by opening it in MuseScore. High risk of exactly the corruption we want to avoid. |

**Decision:** write both ourselves. MuseScore files used to be made by MuseScore
from our MusicXML, but then it has to be installed, and its importer loses some of
the score: "7sus4" became "sus4", segnos, codas and "D.S. al Coda" plain text that
isn't played, wavy glissandos straight, and the arranger was dropped.

`crates/transcribr-pipeline/src/mscx.rs` writes the score as MuseScore 4.7 writes
the same music, and `mscz.rs` packs it with the look and title frame of a template,
if one is set. Instruments never come from the template. MuseScore 4.7 or later is
meant to open it.

What makes up for the risks in the table:

- The writer makes the file from the finished score document, after it has passed
  the checks in section 2, not from anything less certain.
- CI has MuseScore open what we write and give the music back
  (`cargo xtask round-trip`). Every note, rest, tie, slur and tuplet must be there.
- When MuseScore changes the format, it still reads files of earlier versions.

Scores merged from other programs' files can have things in them that we never
write, such as grace notes. The writer says what it had no place for.
MuseScore makes those files instead if it is installed; if not, the person is told
what was left out. Reading `.mscz` files, to merge them, still takes MuseScore.

## 2. How we guarantee "not corrupt"

There are four layers. Every one of them must pass before a file is written.

1. **Valid by construction (type system).** The internal score model (IR)
   makes invalid states hard to represent:
   - Durations are exact rationals (`num/den` in whole notes), never floats.
   - A `Measure` holds `Voice`s, and a voice's events must sum to exactly the
     measure's length. The only way to build a `Measure` is through a
     constructor that checks this (or the sanitizer below).
   - Pitches are `(step, alter, octave)` with checked ranges; no raw strings.
   - Ties, slurs, tuplets and beams are stored as *spans* with start/end IDs,
     not loose start/stop flags, so we can't emit a "start" without a "stop".
2. **Sanitizer (graceful degradation).** Recognition output is uncertain.
   Before it becomes IR, every measure goes through rules that always
   succeed:
   - Voice too short → pad with rests (low confidence).
   - Voice too long → try a different rhythm interpretation (e.g. eighths
     instead of quarters, a tuplet). If none fits → **replace the voice
     with a measure rest** and flag the measure.
   - A span with an end missing → drop the span.
   - Unknown clef/key/time → use the previous value (or treble, C major, 4/4)
     and flag it.
   - Unequal measure counts between staves in a system → pad with measure
     rests.

   The sanitizer is a total function: `fn sanitize(raw: RawMeasure) -> Measure`.
   It can produce wrong music, but it can never produce an invalid measure.
3. **Serializer from IR only.** One `MusicXmlWriter` turns the IR into XML
   with `quick-xml`. It writes elements in the order the XSD requires
   (e.g. `<note>`: chord, pitch/rest, duration, tie, voice, type, dot,
   accidental, time-modification, stem, staff, beam, notations). Each
   element order is written in exactly one place. `<backup>` durations are
   computed, never estimated.
4. **Verify the serialized bytes, not just the IR.**
   - Re-parse the output and run an independent checker: every measure,
     every voice, durations add up; every `<tie type="start">` has a stop;
     `divisions` divides every duration.
   - XSD validation against the official MusicXML 4.0 schema (via `libxml2`
     bindings, or `xmllint` in CI).
   - CI only: run `mscore` headless on every golden file and fail if it
     reports an error.

   If verification fails (a bug in our code), we **fall back to a
   skeleton score**: right number of parts, staves and measures, with
   detected clefs/keys/times and every measure a measure rest. The program
   never writes a file that failed verification.

**Uncertainty is visible in the score.** Low-confidence notes get
`color="#E0301E"` and flagged measures get a small staff text (`?`). The user
can see where to look in MuseScore, and delete the markers once fixed.

## 3. Recognition pipeline

```text
 PDF / image
     │
     ▼
 [1] Load & rasterize ─── PDF: extract embedded scans directly (lopdf) or
     │                    render vector pages (pdfium-render), ~300 dpi
     ▼
 [2] Preprocess ───────── grayscale, adaptive binarization (Sauvola),
     │                    denoise; the right way up, level and flat, by the
     │                    staves (see below)
     ▼
 [3] Staff detection ──── horizontal projection + run-length stats gives
     │                    line thickness and staff space; group lines into
     │                    5-line staves; staff space sets the scale for
     │                    everything after this
     ▼
 [4] Staff-line removal ─ erase line pixels without breaking symbols
     ▼
 [5] Layout ───────────── barlines (vertical runs spanning the staff),
     │                    systems (barlines/braces connecting staves),
     │                    measure grid
     ▼
 [6] Symbol detection ─── noteheads (filled/hollow), stems, beams, flags,
     │                    rests, accidentals, clefs, key/time signatures,
     │                    dots, ties/slurs, dynamics, hairpins, text
     ▼
 [7] Assembly ─────────── notehead + stem + beams/flags → durations;
     │                    vertical position + clef + key + accidentals →
     │                    pitch; horizontal alignment → chords and voices
     ▼
 [8] Sanitize → IR → MusicXML → verify → write
```

**Stage 2, putting a page straight** (`page.rs` in `transcribr-pipeline`,
`flatten.rs` and `geometry.rs` in `transcribr-input`). A photo's own note of
which way is up is followed first. The direction most of the page's ink lines
up in then says how far it is turned. Every staff is followed across the page
in narrow strips, and one smooth surface is fitted to all of them; barlines and
stems show how uprights lean. If that is more than a little off flat, the page
is resampled along it, once, so everything after this sees level staves. A page
that is flat already takes the old way (a small deskew) and reads exactly as
before. Pages with hardly any clefs are also tried upside down. PDFs read from
their glyphs skip all of it.

Stages 1–5 work well with classical image processing. Stage 6 is where
quality is decided:

- **Classical first** (template matching, morphology, connected components).
  It gives us a working end-to-end system early.
- **Then ML via ONNX** (`ort` crate). Segmentation models like the ones
  [oemer](https://github.com/BreezeWhite/oemer) uses (separate masks for
  staff lines, noteheads, stems, clefs/keys, symbols), or an end-to-end
  staff-to-sequence model like the one in
  [homr](https://github.com/liebharc/homr). Models are trained in Python
  and only *run* in Rust. Check each model's license before shipping it.
- **Optional external engine:** an adapter that runs
  [Audiveris](https://github.com/Audiveris/audiveris) (Java, AGPL) and
  imports its MusicXML *through our own parser and sanitizer*. This gives
  the best accuracy available today and the same no-corruption guarantee.
  Keep it a separate optional binary for licensing reasons.

All engines implement one trait, so they're interchangeable and can be
compared on the same test set:

```rust
pub trait Recognizer {
    fn recognize(&self, page: &PageImage, layout: &PageLayout) -> RawPage;
}
```

### Known hard cases (found by testing the POC on real scores)

| Problem seen in the POC | Cause | Approach in the real implementation |
|---|---|---|
| **Rests read as notes**, especially half rests and eighth rests | The POC finds noteheads by size alone. A half/whole rest is a filled block about the size of a notehead, and an eighth rest's blob looks like one too. | Classify shapes, not sizes. Half/whole rests are rectangles with straight edges, sitting on or hanging from a staff line (line 3 / line 4), with no stem. Eighth/16th rests are a blob plus a diagonal stroke. Noteheads are ellipses, usually with a stem attached. Use template matching per class first, then a trained classifier (see §5, the SVG export gives labelled examples). Reject "noteheads" that have no stem and aren't hollow/whole-note shaped. |
| **Accidentals missed** | Not implemented. | Detect ♯ ♭ ♮ (and 𝄪 𝄫) just left of noteheads, and the key signature after the clef. Pitch spelling then follows the rules: key signature, accidentals that last until the barline, ties carrying an accidental across the barline. Courtesy accidentals are allowed but don't change pitch. |
| **Multi-bar rests missed** | Not implemented. A thick horizontal bar with a number above it looks like nothing the POC knows. | Detect the H-bar shape in the middle of the staff and read the number above it (a small digit classifier, since engraving fonts have few digit shapes). Expand into N measures, and write them as N real measures plus `<measure-style><multiple-rest>`, so measure numbers stay right. The number is critical: if it's wrong, every measure after it is shifted, so a low-confidence count gets flagged. |
| **Tuplets read as regular notes** | No tuplet detection; the POC decides rhythm by counting notes. | Detect the tuplet number (3, 5, 6…) and its bracket. Also infer tuplets from rhythm: when a beamed group overfills its beat, a tuplet is a candidate interpretation (see below). Write `<time-modification>` and `<tuplet>` start/stop as a span, so they're always paired. |
| **Eighths read as quarters** | The POC doesn't look at flags or beams at all. | Determine duration from what's visible: hollow vs filled head, stem, number of flags or beams along the stem (1 = eighth, 2 = 16th, …), augmentation dots. Beam counting runs along each stem, because a beam's thickness and count tell the duration. |

### Rhythm: solve it, don't count it

The POC picks a rhythm by counting noteheads. The real implementation treats
rhythm as a small optimization problem per measure and voice:

1. Every detected symbol gets a list of **candidate readings with costs**, from
   the detector's confidence. Example: "eighth (0.2), quarter (1.5)", or
   "eighth rest (0.3), notehead (2.0)". Tuplet candidates are added for
   beamed groups.
2. **Hard constraint:** the voice must sum exactly to the time signature
   (except pickup measures and measures with a visible non-standard length).
3. A dynamic program over the symbols picks the cheapest combination that
   satisfies the constraint. With the cost of that solution we can judge how
   confident the measure is.
4. If no combination is cheap enough, the existing fallback applies: pad
   with rests, or replace with a measure rest, and flag the measure.
5. The solver keeps the **k cheapest distinct solutions** (k = 3), not just
   the best. They become the measure's ranked readings in a **review
   session** (`transcribr_sanitize::Session`): per measure its place on the
   page, its readings, why it is flagged, and which reading is taken.
   `sanitize()` is a session with every default taken; the app (or
   `transcribr --session`) lets a person pick another reading before export.

This fixes "eighths read as quarters" even when one flag was missed, because
the measure won't add up otherwise. It also feeds the "?" markers with a real
confidence instead of a fixed rule.

### Merging parts into a score

`transcribr --merge "Tundra - Alto.mscz" "Tundra - Bass.musicxml" -o Tundra.mscz`
puts part files together, in the order given. It takes and writes `.musicxml`,
`.mxl` and, through MuseScore, `.mscz`. The files are merged as MusicXML
documents (`transcribr_musicxml::merge`), not through the IR, so what a person
has added in MuseScore (lyrics, articulations) stays.

Bars line up by counting. What the whole score shares (repeats, endings, time
signatures, rehearsal and tempo marks) is taken from what most parts have, so
one misread part doesn't spoil the rest. The result always opens; where the
parts disagree, a warning names the part and the bar.

Some disagreements can be mended first (`crates/transcribr-musicxml/src/mend.rs`),
without changing what is played. `--write-out-repeats` writes out a repeat in a
part where others have the music written out, if the parts are then as long as
each other. `--same-keys` gives a part the key signature most have, as it
sounds, and works its accidentals out anew. A part in another key from start to
end whose instrument isn't known, or that looks written at concert pitch, is
left alone: its transposition is more likely wrong. So is a score whose staves
agree as printed but not as they would sound: it is at concert pitch. `--split disagreeing` puts
parts that still don't agree in files of their own, and `--split each` every
part.

The app does the same from the sheets themselves: several PDFs opened together
(or added later) are the parts of one score, each checked on its own; images
opened together are the pages of one part. While a part's bars are checked, they
are compared with the other parts' (`transcribr_pipeline::compare`): the number
of bars, time signatures, repeats, and the key as it sounds. Where at least as
many parts say something else, the bar is marked, with what the others have.
This finds misread keys and bar counts, not misread notes.

## 4. Project structure (Cargo workspace)

```text
crates/
  transcribr-ir/        Score model: Rational, Pitch, Measure, Voice, spans.
                        No dependencies. Invariants live here.
  transcribr-sanitize/  RawPage → review session → IR. Total functions,
                        heavily property-tested.
  transcribr-musicxml/  IR → MusicXML writer, MusicXML → checker/parser,
                        .mxl (zip) container, skeleton fallback.
  transcribr-input/     PDF/image loading, rasterization, preprocessing.
  transcribr-omr/       Staff detection, layout, classical symbol detection,
                        Recognizer trait, ONNX engine behind a feature flag.
  transcribr-pipeline/  The run shared by CLI and app: recognize pages,
                        open a session, write verified output, instruments,
                        compare and merge parts, MuseScore.
  transcribr-cli/       `transcribr in.pdf -o out.musicxml [--mxl] [--debug-dir]`;
                        headless. `--review` hands the input to the app.
                        `--merge` makes one score of several part files.
  transcribr-app/       The main product: a Tauri v2 desktop app (its own
                        Cargo workspace; plain TypeScript UI, Verovio for
                        notation). Drop a PDF, or one for each part, check the
                        flagged measures by picking among their readings,
                        export one score or open it in MuseScore. Work in
                        progress saves to a `.transcribr` file.
```

Main crates: `image`, `imageproc`, `lopdf`, `pdfium-render`, `quick-xml`,
`zip`, `ort` (feature), `clap`, `thiserror`, `proptest`, `insta`.

## 5. Testing strategy

### Test corpus from our own MuseScore library

A personal library of `.mscz` scores is the first source. MuseScore can export each one into a ready-made
test case, so we get thousands of measures of ground truth without labelling
anything by hand.

For each score, a `tools/build-corpus` script runs **one** MuseScore batch
job (`mscore -j job.json -r 300`, much faster than one process per file) and
writes:

```text
corpus/<score-id>/
  source.mscz          copy of the original (never modified)
  truth.musicxml       ground truth: what transcribr should produce
  score.pdf            input: vector PDF (tests the born-digital path)
  page-1.png …         input: 300 dpi renders, one per page
  page-1.svg …         symbol labels: every element has class="Note",
                       "Rest", "Accidental", "Beam", "Stem", "BarLine",
                       "Clef", "TimeSig", … in the same coordinates as the PNG
  meta.json            MuseScore metadata, page count, export settings
```

Verified with MuseScore 4.7.5 on one of the scores: the job exported
MusicXML, PDF, PNG and SVG, and the SVG had 102 `Note`, 159 `Rest`, 204
`BarLine`, 3 `Accidental` and 2 `Beam` elements.

How we use it:

- **End-to-end accuracy.** Run transcribr on `page-*.png` and on
  `score.pdf`, align our MusicXML with `truth.musicxml` measure by measure,
  and report: measure count, pitch accuracy, duration accuracy, rest
  accuracy, accidentals, tuplets, multi-bar rests. These match the problems
  listed in §3, so we can see each one improve. Lyrics count as right if a
  syllable says the same, on the same note and in the same verse. Elements we
  don't recognize yet are ignored when comparing.
- **Detector training and testing.** The SVG boxes give labelled examples of
  every symbol class. That covers the rest-vs-notehead confusion directly,
  and it's what an ML detector (M6) would be trained on.
- **"Never corrupt" gate.** 100% of corpus outputs must pass the checker and
  the MuseScore round trip. This is a hard CI failure, not a metric.
- **Variants for robustness.** Render the same score again with different
  style files (`mscore -S`): other music fonts (Leland, Bravura, Petaluma,
  the jazz font), staff sizes, and **multi-measure rests turned on**. MuseScore
  only draws multi-bar rests when that style setting is on, so this is how we
  get test images for them. Then degrade the PNGs to look like scans:
  rotation, blur, noise, uneven lighting, JPEG artefacts, lower dpi.
- **Dev/test split.** About 20% of scores are held out and only used for
  reported numbers. Otherwise the heuristics end up tuned to the scores we
  look at every day.
- **Storage.** `corpus/` is **git-ignored**: it holds personal and
  copyrighted scores and hundreds of MB of renders. The repo commits only the
  build script and a manifest of hashes. Point the script at your own scores to
  build a corpus like it.

Clean renders are much easier than real scans, so the corpus also gets a
small set of real scans/photos with hand-checked truth (see §7).

### Second source: a big band library

A private library of big band parts, one PDF per instrument, plus full
scores, some with their `.mscz`. It's the real use case (parts for a band),
and it gives three tiers of test data:

| Tier | What | Truth | Use |
|---|---|---|---|
| A | Parts/scores exported by MuseScore, with their `.mscz` | **Yes:** export parts from the `.mscz` (`--score-parts`), one `truth.musicxml` per part | Main accuracy benchmark on real parts: transposed instruments, multi-bar rests, chord symbols, repeats |
| B | Vector PDFs from MuseScore whose `.mscz` isn't here, plus vector PDFs from other sources | Sometimes: match against the other scores by title | Tests engraving styles other than our own; tests the born-digital PDF path |
| C | **Real scans** | Not yet | Must never produce corrupt output (hard gate). Visual spot checks. Becomes truth over time (below). |

Practical points:

- **Strictly read-only.** Sources may be folders that sync to other people.
  The build script copies files into `corpus/` and never writes, renames or
  creates anything in a source, not even MuseScore autosave/backup files.
  MuseScore only ever opens the copy.
- **Online-only files.** A cloud drive may keep files online only, where they
  can't be read. The script reports what it skipped; mark the folder as
  available offline and run it again.
- **Old PDF vs current `.mscz`.** A part PDF in tier A may have been
  exported before the score was last edited. Truth always comes from a
  fresh export of the `.mscz`. The old PDF is used as an extra input only
  if its page count and measure count match the fresh export; otherwise
  it's listed as "stale" and skipped.
- **Copyright.** Many arrangements are published charts. They stay local
  only: never in git, never in CI artefacts that leave the machine.
- **Scans become truth over time.** Run transcribr on a tier C scan, fix
  the result in MuseScore, and save the corrected `.mscz` into `corpus/` (not
  the source) as `truth.mscz`. That scan then moves into the
  benchmark. Using the tool turns real scans into a growing hand-checked
  test set, and those are exactly the cases the renders can't cover.

### What this repertoire adds to the scope

Big band parts use notation the plan didn't cover yet. Each item below
goes into the recognizer, the IR and the writer (with spans, so nothing can
be left half-open):

- **Transposing instruments.** Trumpet/tenor parts are in B♭, alto/bari in
  E♭. The part shows *written* pitch. Write it as written pitch plus
  `<transpose>`, so MuseScore shows both concert and written pitch
  correctly. Guess the instrument from the part name or file name ("Trumpet
  in Bb", "Sax 1 - alt"), and let the user override it.
- **Multi-bar rests.** Very common in parts (already in §3; it comes up a
  lot in this material).
- **Chord symbols** (Cm7, F7♯9, B♭maj7/D) above the staff → `<harmony>`.
  Needs text recognition for a small, well-defined grammar. Comping piano
  parts depend on them.
- **Slash notation and rhythm slashes** ("Comp" parts, drum parts) →
  slash noteheads, not pitched notes.
- **Repeats and navigation:** repeat barlines, 1st/2nd endings (voltas),
  segno, coda, D.S./D.C. al Coda, "To Coda". These change how the music is
  played back, so wrong ones are costly. Flag them if unsure, never guess
  silently.
- **Measure-repeat signs** (𝄎, the "%" sign) and **rehearsal marks**
  (A, B, letters in boxes), which help align parts with each other.
- **Drum notation:** percussion clef, unpitched notes on staff positions,
  x-noteheads. Lowest priority. Drum parts are mostly slashes, fills and
  text.
- **Swing/text markings** ("Swing", "Medium", "Fine"), tempo text,
  dynamics, articulations (accents and marcatos are everywhere in horn
  parts).

**Priority from this repertoire:** single-staff horn and bass parts first
(most files, simplest layout), then piano, then vocal (lyrics), and drums
last.

### Task: corpus build script (`cargo xtask corpus`)

Part of M0. A Rust `xtask`, so it lives in the workspace and needs no
Python. Rerunning it is safe: a score whose source hash hasn't changed is
skipped.

**Sources** are listed in a local, git-ignored `corpus/sources.toml`, so
paths to personal folders never get committed:

```toml
[[source]]
name = "musescore4"
path = "~/Documents/MuseScore4/Scores"
[[source]]
name = "band"
path = "~/Documents/Band"
exclude = ["Photos", "Recordings"]
```

Every source is treated as read-only. There's no flag for it, because
nothing is ever written to any of them.

**Steps:**

1. **Discover.** Walk each source read-only for `.mscz` and `.pdf`. Skip
   `*.mscz~` backups, `Templates/`, `.DS_Store` and autosaves.
2. **Copy and dedupe.** Copy into `corpus/<id>/`. The id is the
   normalized title plus a short content hash. Identical copies (e.g. a
   live folder and its backup) collapse into one entry.
   Different versions (big band vs octet) stay separate. Files Drive
   keeps online-only are recognized by their `dataless` flag. They're skipped
   straight away and reported, instead of being read: reading one makes
   macOS ask Drive to fetch it, and if the Drive app isn't running that
   waits until it times out.
3. **Pair and sort into tiers.** Match PDFs to scores by normalized title.
   Strip instrument suffixes like `-Piano`, `-Comp`, `- Bb`,
   `_in_Bb`, `-Score`. Read each PDF's producer and whether it contains
   page images or fonts, then assign tier A (MuseScore PDF with its
   `.mscz`), B (vector PDF without `.mscz`) or C (scan), as in the
   survey. MuseScore's own PDFs (written by Qt) have cross-reference
   tables that `lopdf` rejects. For those, a fallback scanner reads the
   page count, producer and image/font objects straight from the bytes.
4. **Split into parts.** `mscore --score-parts` returns every part as an
   embedded `.mscz`. Each part becomes its own unit, under
   `scores/<id>/parts/<part>/`, and is exported like a score. The batch
   job format can export part *PDFs* but not part *MusicXML* (verified
   on 4.7.5), so this route is needed. Transposing parts keep their
   `<transpose>`.
5. **Export with MuseScore.** MuseScore renders `render.mscz`, a copy of
   `source.mscz` with page layout forced: `<layoutMode>` removed from every
   `.mscx`, and `viewMode` set to `page` in `viewsettings.json`. Scores
   saved in continuous view otherwise export as one panoramic strip (seen:
   53890×3520 px). That affected 45 of 557 units. `source.mscz` stays
   byte-identical to the original. Batch jobs (`mscore -j`) of 10 units, 3
   processes at a time, at 300 dpi. Each unit gets `truth.musicxml`,
   `score.pdf`, page PNGs (flattened to 8-bit grayscale) and page SVGs
   (gzipped symbol labels). MuseScore's exit code isn't trusted (see
   "MuseScore smoke test" below). Every expected file is checked to exist,
   and missing ones are rerun one output per process.
6. **Stale check for old PDFs.** An old MuseScore PDF from a source is
   attached to the matching score or part (matched by title plus part name,
   e.g. `Blue Skies-Trumpet_in_Bb`) only if its page count equals the
   fresh export's. Otherwise it's listed as `stale`. Timestamps can't be
   used: a synced folder can give every file the same modification date. A PDF can't be
   measure-counted without OMR, so page count is the best available check.
7. **Variants.** Re-render every unit at 200 dpi with three style files:
   Bravura, Petaluma and MuseJazz music fonts (the default render is
   Leland), each with multi-measure rests on. Each variant has its own
   `truth.musicxml`, since multi-measure rests change it. Parts already
   have multi-bar rests by default. In full scores they rarely appear,
   because every instrument has to rest at once. Then make one degraded
   "scan-like" JPEG per clean page (150–300 dpi, rotation, blur, noise,
   uneven light, specks, JPEG quality 40–75). The parameters come from a
   hash of the unit and page, so a rebuild gives identical images; they're
   recorded in `meta.json`.
8. **Split.** Assign dev or test (≈80/20) from a hash of the
   **normalized title**, not the file. Different files of the same tune
   (library copy vs band copy, big band vs octet) then always land on the
   same side, and nothing leaks between dev and test. Parts and attached
   PDFs inherit their score's split. A scan that gets a hand-corrected
   `truth.mscz` (tier C → truth) is exported like any other score on the
   next run and joins the benchmark.
9. **Manifest and report.**
   - `corpus/manifest.json` (local): every entry with source path, hash,
     tier, split, part list, page/measure counts, stale/skipped status.
   - Committed `corpus.manifest.toml`: tier, split and hash only. It
     lets us notice if the corpus changes between runs.
   - Summary printed at the end and saved as `corpus/report.md`: counts
     per tier, parts exported, content totals (notes, rests, tuplets,
     accidentals, multi-bar rests, chord symbols, transposing parts),
     skipped online-only files, stale PDFs, failed exports, and whether
     the sources were unchanged.

Rerunning is incremental: MuseScore only runs for units whose outputs are
missing. After syncing a cloud drive, a rerun picks up the
files that were online-only.

**Done when:**

- every readable score in both sources is exported, and has passed the
  checker and the MuseScore round trip;
- the source folders are byte-for-byte unchanged (checked by comparing a
  listing with modification times before and after);
- `cargo xtask eval` runs over the corpus. It prints all zeros until
  recognition exists, but the plumbing works from day one.

### Other tests

- **Property tests (proptest) on the sanitizer + writer:** generate random,
  deliberately nonsensical `RawPage`s (overfull measures, orphan ties,
  negative positions, NaN confidences). Assert that the output always passes
  the checker. This is the most important test in the project.
- **Golden files:** a small corpus of real scans/PDFs with hand-checked
  MusicXML. Snapshot the output (insta), and score accuracy (pitch, rhythm,
  measure count) so changes show as numbers going up or down.
- **MuseScore smoke test in CI:** `mscore -o /tmp/x.mscz out.musicxml` on
  every golden output and every 100th proptest case. **Don't trust the exit
  code alone:** MuseScore 4.7.5 on macOS sometimes aborts (exit 134) *after*
  writing the file, even for MusicXML that MuseScore exported itself (seen
  while testing the POC). The check must instead (1) confirm the `.mscz`
  exists, (2) convert it back (`mscore -o back.musicxml x.mscz`, which exits
  cleanly), and (3) compare measure/note/rest counts with what we wrote.
- **Synthetic data:** render known MusicXML to images (via MuseScore or
  Verovio) to get unlimited ground truth for detectors and ML.
- **Debug dumps:** `--debug-dir` writes an overlay PNG per stage. Same idea as
  the HTML POC.

## 6. Milestones

| # | Milestone | Usable result |
|---|---|---|
| M0 | Workspace, IR, writer, checker, skeleton fallback, proptests, MuseScore CI check. **`cargo xtask corpus` over both sources (MuseScore library + band library) and `cargo xtask eval`** (all zeros at first) | `transcribr --empty 3x16` makes a valid 3-staff, 16-measure score; `cargo xtask eval` prints a report for the corpus |
| M1 | Input: images + PDFs, preprocessing, staff detection | Debug overlays of staves on real scans |
| M2 | Barlines, systems, measure grid, **multi-bar rests (with count)** | **First useful output:** correct parts/staves/measures with system breaks, all rests. Saves the tedious setup when transcribing by hand. |
| M3 | Clefs, key and time signatures | The skeleton has the right signatures |
| M4 | Noteheads vs **rests by shape** (classified, not by size), stems, **flags and beam counting**, dots; rhythm solver | Simple single-voice music comes out mostly right; eighths and rests stop being misread |
| M5 | Chords, **accidentals and key-signature pitch spelling**, multiple voices, ties, **tuplets** (numbers + rhythm inference), **transposing instruments** | Horn and bass parts from the band library come out mostly right; piano becomes workable |
| M6 | ONNX engine; accuracy benchmark vs classical (first version: `ml/`, `crates/transcribr-detector`, `cargo xtask dataset`; the image pipeline uses it when a model is installed) | Big jump in recognition quality |
| M7 | GUI with overlays and per-measure confidence (first version: `crates/transcribr-app`) | Review before export |
| M8 | Big band extras: repeats/voltas/segno/coda, chord symbols, slash notation, measure repeats, rehearsal marks, articulations, dynamics, slurs, lyrics, drum notation | Full parts from the band library, closer to finished scores |

M0 comes first on purpose: the no-corruption guarantee is built and tested
before any recognition code exists, and each later stage only adds content
inside a structure that's already safe.

## 7. Risks and open questions

- **Scan quality varies a lot.** Phone photos are turned, seen from the side
  and curled. They are flattened by their staves (§3, stage 2), measured so
  far on simulated photos. Strong curl by a book's spine also squeezes the
  notes, and hard shadows can hide staff lines.
- **Born-digital PDFs** (exported from notation software) may contain music
  fonts as text glyphs (e.g. SMuFL/Bravura codepoints). Reading those
  directly is far more accurate than image recognition, so it's worth a
  special path later.
- **Multi-voice and piano music** is the hardest part of OMR. Expect
  M5 to be the longest milestone.
- **Model licensing** (oemer, homr, Audiveris) needs checking before
  bundling anything.
- **The corpus is biased:** clean renders from our own files, in a few
  styles (folk tunes, jazz with chord symbols). It will make us
  overconfident on scans and on genres it lacks. Counter this with
  degradation, style variants, and a small hand-checked set of real scans.
  Some scores in the library may be downloaded rather than written by us,
  which is one more reason to keep the corpus out of git.
- **MuseScore import quirks:** keep a list of MusicXML constructs MuseScore
  handles badly and avoid them in the writer (the CI smoke test will find
  these).

## 8. The HTML POC (`poc/index.html`)

A single-file, in-browser version of stages 1–8 using simple heuristics. It
shows the architecture, especially the sanitizer, the independent checker and
the skeleton fallback. It is not meant to be accurate. It assumes treble (or
treble+bass for grand staff), 4/4, C major, and filled noteheads only.

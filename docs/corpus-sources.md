# Corpus sources: where to find more jazz and modern scores

Researched October 2026. This document covers how to extend the evaluation corpus beyond the user's own
scores, which today are about 60% MuseScore vector PDFs and 37% scans. It lists sources with ground
truth for jazz, swing, big band, funk, latin, pop arrangements and lead sheets, plus sources of input
types the corpus lacks: PDFs from other notation programs, real scans and phone photos.

**The copyright rule from PLAN.md §5 still applies to everything here.** Downloads go to
`corpus-candidates/` or `corpus/`, both outside git. A "CC0" or "public domain" label on
a jazz or pop file is often wrong: the uploader licensed their *arrangement*, but the tune is still
under copyright. Treat every jazz or pop source below as local-only, whatever its label says.

## How sources plug in today

`cargo xtask corpus` reads the folders listed in `corpus/sources.toml`. `discover()` in
`xtask/src/corpus.rs` picks up three kinds of file:

- `.mscz` files become units with truth. MuseScore renders them to PDF, PNG and SVG, exports
  `truth.musicxml`, makes the style variants and degraded copies, and extracts the parts.
- `.mxl` and `.musicxml` files are converted to `.mscz` with MuseScore first, and are then treated the
  same. MuseScore lays an imported file out again, so the truth is the score as MuseScore reads it.
- `.pdf` files become inputs. A PDF whose name matches a score is attached to that score. Any other
  PDF becomes a tier B input (vector) or a tier C input (scan) without truth.

**File names must be titles.** The unit title, the dev/test split (`split_of`, based on the normalized
title) and PDF matching all come from the file stem. Some datasets use hashed file names, so they need a
small script that writes `<Title>.mxl`, as `scripts/pdmx.py` does for PDMX. A side benefit of the
title-based split: duplicates such as five versions of "Fly Me to the Moon" can never end up on both
sides.

Each new source becomes one more `[[source]]` entry pointing at a folder under `corpus-candidates/`.
`cargo xtask corpus --only <name>` builds just that source and leaves the rest of the corpus as it is;
without `--only`, scores that were changed or deleted in the other sources are replaced or removed too.
When a folder has several files of one tune under different titles, such as a score and its parts, give the
source `split = "dev"` (or `"test"`) so that the tune stays on one side.

Images that come with their own truth (the Jazzmus and OpenScore scan pairs below) don't fit this
model, because the builder makes its own images. They would need a new source kind that keeps the
dataset's image and its MusicXML. That's only worth building when the detector work needs it.

## Ranking

The sources are ranked by usefulness for jazz and modern music first, then by truth, then by effort.
"Local-only" means it's fine to use on this machine, but never commit or publish it.

| # | Source | Jazz/modern | Truth | License / terms | Effort | Size (usable) |
|---|---|---|---|---|---|---|
| 1 | **PDMX** (MuseScore.com public-domain dump) | High | MusicXML | CC BY 4.0 as a dataset; tunes often copyrighted → local-only | Medium | 857 jazz-tagged, 4,434 modern |
| 2 | **iReal Pro playlists → MusicXML** (ireal-musicxml) | Very high (chords) | MusicXML, chords only | Converter GPL-3.0; charts made by forum users → local-only | Low–medium | ~1,900 charts |
| 3 | **OpenEWLD** (public-domain part of Wikifonia) | High (lead sheets) | MusicXML: melody + chords | MIT/CC0 metadata; "PD" scores include 1930s songs → local-only | Low | 502 lead sheets |
| 4 | **Phone photos of our own renders** (make them ourselves) | Matches the corpus | Yes (existing truth) | Our own material | Low, manual | Any number |
| 5 | **iReal Pro PDF export** (from the user's app) | Very high | Yes, if paired with #2 | User's app → local-only | Manual per song | Dozens |
| 6 | **IMSLP "Jazz style"** | Medium | Mostly none | Per-file PD/CC; bulk scraping discouraged (bot checks) | High | 1,532 works |
| 7 | **US military band charts** (Army Field Band "Perspectives", USAF Band arrangements) | High (big band) | None (PDF only) | Royalty-free; probably public domain as US-government works, needs checking | Manual | Tens |
| 8 | **Jazzmus** (PRAIG) | High, but handwritten | MusicXML + kern, with images | CC BY-NC 4.0, gated on Hugging Face | Medium | 293 pages |
| 9 | **EWLD / Wikifonia archive** (full) | High | MusicXML | Restricted: request access, non-commercial; copyrighted → local-only | Low once obtained | ~5,000 lead sheets |
| 10 | **Weimar Jazz Database** | High (solos) | Notes only: SQLite/MIDI, no spelling or layout | ODbL | High (would need conversion) | 456 solos |
| 11 | **OpenScore String Quartets OMR / OLiMPiC** | None (classical) | Real IMSLP scans paired with MusicXML | CC BY 4.0 / CC BY-SA 4.0 | Medium | 252 pages / 1,295 songs |
| 12 | **OpenScore Lieder** | None | `.mscz` directly | CC0 | Very low | 1,462 scores |
| 13 | **Library of Congress Historic Sheet Music** | Low (ragtime, Tin Pan Alley) | None | Mostly public domain, rights stated per item | Medium | ~9,000 items |
| 14 | DeepScoresV2, CPMS, DoReMi | None | Symbol boxes / synthetic | CC BY etc. | For the detector only | — |
| — | Mutopia, music21 corpus, Lakh MIDI | None / no notation truth | — | — | Not worth it | — |

## Sources in detail

### 1. PDMX: about 850 jazz and 4,400 modern scores with MusicXML truth

[PDMX](https://github.com/speechprojects/PDMX) ([paper](https://arxiv.org/abs/2409.10831),
[Zenodo v9](https://zenodo.org/records/15571083)) is a dump of 254,077 scores that MuseScore.com users
marked CC0 or public domain. Downloading it is the legitimate way to get MuseScore.com material: the
site itself caps basic accounts at 20 downloads a day, and its operators have sent takedowns to
scraper projects.

- **Files:** `PDMX.csv` (225 MB, one row per score) plus tarballs: `mxl.tar.gz` 1.9 GB,
  `pdf.tar.gz` 9.6 GB, `mid`, `metadata`, and MusicRender JSON. There's no per-file download, so the
  whole 1.9 GB MXL tarball is needed. The PDFs are MuseScore renders and add nothing, because we
  render ourselves.
- **What's there for us.** I downloaded the CSV and counted. The filter was: no license conflict,
  deduplicated, and all files valid.
  - **857** scores tagged jazz, swing, bebop, big band, bossa, latin, blues, lead sheet or standard.
    They hold 67k bars and 1.6M notes; 268 of them have 5 or more parts.
  - **4,434** with a modern genre (jazz, rock, pop, R&B/funk/soul, blues, …). They hold 382k bars.
  - Most-viewed jazz examples: *Superstition*, *Sing Sing Sing*, *Harlem Nocturne*, *Wave*,
    *Chameleon*, *Whiplash* (sax quartet), several *Fly Me to the Moon*s.
- **Quality caveats.** I looked at 5 sample files (big-band and brass-funk arrangements). All five
  had been re-exported by MuseScore 3.6.2, had dynamics, repeats and text, but contained **no chord
  symbols**. So the fetch script has to filter on content: count `<harmony>` elements, measures and
  parts, and keep the scores that have what we test. Rating and views help weed out drafts.
- **License:** the dataset is CC BY 4.0, and each row has its own license (`cc-zero` or
  `publicdomain`). But most of the jazz and pop rows are arrangements of copyrighted songs
  (Coldplay, Mancini, Stevie Wonder). **Local-only.**
- **Plugging in:** done. Download `PDMX.csv` and `mxl.tar.gz` from Zenodo, then

  ```sh
  python3 -I scripts/pdmx.py PDMX.csv mxl.tar.gz corpus-candidates/pdmx-scores --corpus corpus
  cargo run --release -p xtask -- corpus --only pdmx
  ```

  with a `[[source]]` named `pdmx` for that folder. The script reads the scores themselves, prefers the
  ones with tuplets, chord symbols and a jazz tag, keeps one arrangement per tune, and leaves out tunes
  the corpus already has. MuseScore could read 391
  of its first 400 picks; delete the ones the builder's report lists as skipped or as problems. They make
  about 3,300 pages, and the training set has eight times as many triplet numbers with them. `--count`
  takes more of the 3,275 usable ones. Use `--release`: making the degraded copies is
  very slow without it.

### 2. iReal Pro playlists: about 1,900 chord charts

[infojunkie/ireal-musicxml](https://github.com/infojunkie/ireal-musicxml) (GPL-3.0, JavaScript)
converts iReal Pro playlists to MusicXML lead sheets. Its test data holds the standard forum
playlists: `jazz1460.txt` (1,460 songs), `pop400.txt` (403), `blues50.txt` (~50), plus Dixieland and
country lists. Its sample `bolivia.musicxml` has 33 `<harmony>` elements.

- **What it tests:** chord symbols (the full iReal vocabulary), section letters, repeats, first and
  second endings, segno/coda, time signature changes and slash notation. There's no melody, so it
  adds nothing for note accuracy, but it is the largest source of chord-symbol truth there is.
- **License:** the converter is GPL. We'd run it as a separate tool (`npx`), not link it into
  transcribr, so the GPL doesn't affect our code. The charts were written by forum users. Chord
  progressions are mostly not copyrightable, but the files are still not ours. **Local-only.**
- **Plugging in:** convert the playlists to `corpus-candidates/ireal/<title>.musicxml` and add one
  source. The builder reads MusicXML.
- **Bonus (#5):** the iReal Pro app exports PDFs. Those are real, non-MuseScore engravings with a very
  jazz-specific look (handwritten-style font, bar numbers, slashes). Named after the song, they'd
  attach to the matching unit as extra inputs, which is exactly the "other program" input the corpus
  lacks. This is manual work in the user's own app.

### 3. OpenEWLD: 502 lead sheets with melody and chords

[OpenEWLD](https://github.com/00sapo/OpenEWLD) is the part of the Enhanced Wikifonia Leadsheet
Dataset that its author judged to be public domain. It has 502 `.mxl` files, plus lyrics and an
SQLite file with Discogs genres and styles. The melodies and chords are mostly standards: Rodgers &
Hart (35), Gershwin (21+5), Kern, Warren, Donaldson and traditional songs. I sampled 4 files: each has
25–55 chord symbols and 40–130 notes, written out by music21.

- **License:** MIT for code and database, CC0 for genres, CC BY-NC for metadata from
  secondhandsongs. The scores are "intended to be public domain", but the set includes songs such as
  *There's a Small Hotel* (1936), which are still under copyright in the US and the EU.
  **Local-only.**
- **Plugging in:** the files are already named by title, so just clone the repo and add a source.
  It's the cheapest source of melody-plus-chords truth.

### 4. Phone photos of the corpus's own pages (the best source for photos)

No public dataset has phone photos of jazz parts with truth. The closest,
[CPMS](https://doaj.org/article/86b5e8afc4494b11b25366fe73d8751f), has single monophonic staves.
The cheapest route to photos *with* truth: print renders the corpus already has (`page-N.png`), or the
band's real printed parts, and photograph them with a phone in realistic conditions (music stand,
angle, curl, dim light). Name each photo after its unit and page. A small builder change can then
attach photos as a "photo" input next to the degraded copies. Even 50–100 photos would show how far
real photos are from the synthetic degradation.

### 6. IMSLP "Jazz style": PDFs from other notation programs

[IMSLP's Jazz style category](https://imslp.org/wiki/Category:Jazz_style) lists 1,532 works. They're
a mix of modern Creative Commons uploads by living composers (rags, big band and combo pieces, often
engraved in Sibelius, Finale or Dorico, sometimes with the source files) and historical ragtime scans.
That makes it the best free source of **non-MuseScore PDFs** and **real scans**, but it has almost no
truth.

- **Terms:** each file has its own license (public domain, or a CC variant), shown on its page. IMSLP
  has bot checks and doesn't welcome scripted bulk downloads. Pick 20–50 files by hand through the
  site.
- **Plugging in:** put them in a folder of PDFs and add a source. They become tier B or C inputs with
  no builder change.

### 7. US military band charts: big band PDFs not made with MuseScore

The [Army Field Band "Perspectives"](https://www.armyfieldband.com/perspectives) programme offers
free big band charts in three grades, with score and parts. The
[US Air Force Band](https://www.music.af.mil/Bands/The-United-States-Air-Force-Band/Audio-and-Visual/Arrangements)
publishes in-house arrangements as PDF score and parts. Both are royalty-free. Works by federal
employees are generally public domain in the US (17 USC §105), but check the terms on each site before
redistributing. Both sites refused automated access from here, so fetch them by hand. These are real
big band layouts made in Finale or Sibelius, and they'd be tier B inputs with no builder change.

### 8. Jazzmus: handwritten lead sheets with truth

[Jazzmus](https://grfia.dlsi.ua.es/jazz-omr/) ([HF](https://huggingface.co/datasets/PRAIG/JAZZMUS),
ISMIR 2025) has 293 handwritten jazz lead-sheet pages of 163 tunes: 2,021 staves with per-system
boxes, plus `**kern` and MusicXML truth. License CC BY-NC 4.0, gated. Handwriting is not a goal for
transcribr, but these are real photographed or scanned jazz images with chord-symbol truth. They're
worth getting once the learned detector needs varied training images. Plugging them in needs the
"images that come with their own truth" source kind described above.

### 9. Full EWLD and the Wikifonia archive

The full [EWLD](https://zenodo.org/record/1476555) has about 5,000 lead sheets, available on request
for non-commercial research only. Unofficial copies of the closed Wikifonia site (about 6,000 MusicXML
lead sheets) circulate on the web. Both are copyrighted pop and jazz standards. They'd give much more
melody-plus-chords truth than OpenEWLD, but only through the EWLD request. Don't use the unofficial
copies.

### 10–14. Lower priority

- **[Weimar Jazz Database](https://jazzomat.hfm-weimar.de/download/download.html)** has 456
  transcribed jazz solos (ODbL), but only as SQLite and MIDI. Turning them into notation means
  inventing spelling, beaming and layout, so the truth would be our own guess.
- **[OpenScore String Quartets OMR](https://huggingface.co/datasets/guangyangmusic/OpenScore-StringQuartets)**
  has 252 *real IMSLP scan* pages paired with MusicXML, plus a MuseScore render of each (CC BY 4.0).
  **OLiMPiC** (`ufal/olimpic-icdar24`) has 1,295 Lieder piano parts, synthetic and scanned, from
  OpenScore. Both are classical, but they're rare real-scan-to-truth pairs for detector training.
- **[OpenScore Lieder](https://github.com/OpenScore/Lieder)** has 1,462 `.mscz` scores, CC0. It
  drops straight into `sources.toml`, but it isn't jazz. Use it only if a test needs neutral volume.
- **Library of Congress Historic Sheet Music** has about 9,000 scans from 1800 to 1922 (ragtime, early
  popular songs), mostly public domain. They're real old scans, but with no chord symbols or jazz
  layout.
- **DeepScoresV2, DoReMi, CPMS** are synthetic or narrow, with symbol-level labels. Look at them again
  when the detector work starts.
- **Not worth it:** Mutopia (classical LilyPond, no MusicXML), the music21 corpus (classical and folk),
  and Lakh MIDI (MIDI says nothing about notation).

## Recommendation: add these three first

1. **OpenEWLD.** 502 lead sheets with melody and chord symbols. Lowest effort: the files are already
   named by title. Doing it first means writing the MusicXML import in `discover()`, which #2 and #3
   reuse. Expect about 500 units, each with roughly 20–60 chord symbols.
2. **iReal Pro playlists (jazz1460 + pop400 + blues50).** About 1,900 chord charts. That's roughly
   ten times the corpus's current 15.5k chord symbols, plus many repeats, endings, segno/coda and
   slashes. Add a small step that runs `ireal-musicxml`. Optionally, export a few dozen of the same
   tunes as PDFs from the iReal Pro app, to get non-MuseScore inputs with truth.
3. **PDMX, jazz and modern subset.** Start with the 857 jazz-tagged scores and keep those that pass a
   content filter: chord symbols present, at least 16 bars, rated or with 5 or more parts. I expect a
   few hundred multi-part arrangements in many users' styles (big band, horn sections, combo). Later,
   widen to the 4,434 modern scores for pop and funk.

Alongside these, at no download cost: **photograph 50–100 printed corpus pages** (#4) to start a phone
photo tier with truth, and **pick 20–50 IMSLP and military band PDFs by hand** (#6, #7) for
Finale, Sibelius and Dorico inputs.

All three are local-only, like the rest of `corpus/`. Only `corpus.manifest.toml` is committed, and
it holds hashes, not titles or music.

## Samples checked

Under `corpus-candidates/` (outside the repo):

- `pdmx/PDMX.csv` and 5 `.mxl` samples, taken from the first 60 MB of `mxl.tar.gz`.
- `openewld/`: 4 `.mxl` lead sheets.
- `ireal/`: `jazz1460.txt`, `pop400.txt`, `blues50.txt` and `bolivia.musicxml` from the
  ireal-musicxml test data.

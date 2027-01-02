# transcribr app

The desktop app: drop in a PDF or scan of a part, check the bars and then
the notes, and export MusicXML or open it in MuseScore 4.

- **Backend** (`src/`, Rust, Tauri v2). Commands call the library
  directly through `transcribr-pipeline`: recognize, `Session::choose`,
  and output through `transcribr_musicxml::write_verified`.
- **Frontend** (`ui/`, plain TypeScript, no framework or bundler).
  `tsc` compiles it into `dist/`, and `scripts/copy-assets.mjs` copies the
  page, its stylesheet and Verovio (npm `verovio`, ESM build with the
  wasm inlined), which draws each reading from a one-measure MusicXML
  snippet.

The work goes in three steps, named at the top of the window: Bars, Notes and
Export. Each always shows what was read and waits for you to go on, even when
transcribr is sure of all of it. Click a step's name to go to it. Export
opens once the notes have been read into the bars as they are, so after a
change to the bars, go by the notes again. If bars transcribr isn't sure of
haven't been looked at, "Bars look right" asks about them first; "This bar is
right" (Enter) settles one. The top of the window says how many bars you have
checked, and so does Export.

← and → go to the bars beside the selected one, N and P (or the buttons at the
top) to the next and previous one to check. ? lists all keys. ⌘+, ⌘- and ⌘0, a
pinch, or ⌘ and the scroll wheel zoom the pages (`ui/zoom.ts`).

Everything done to the score can be undone (⌘Z) and redone (⇧⌘Z), up to a
hundred changes, and the window goes to where the change was. The backend keeps
the score as it was before each change (`Project::remember`); parts that didn't
change are shared between them. Whatever changes the score has to go through
`Work::change`. While a bar is being written, undo takes back what was last
written in it, and in a text field what was typed. While a page is being
adjusted, it takes back turns, moved corners and the choice to flatten it; once
the page has been read again, all of that is one change to the score.

Scans and photos are put straight before they are read. Where that fails,
"Adjust page" on the page (`ui/adjust.ts`) shows it as it was scanned, to turn
it, drag its corners into place, and say whether to level and flatten it by its
staves. That page alone is read again: its bars and notes start over, and the
bars are to be checked again, but the other pages keep theirs. A page no music
was found on offers it by itself. PDFs that draw their music don't need it, and
don't have it.

A bar's clef, time and key signatures can be set in both steps: among its
fields when checking the bars, and under the picture of the bar when
checking the notes. A change holds until the next one; the notes are read
again with it. After a new key, the bars already checked stay checked, in
that key. After a new time, those it applies to have to be checked again.
A clef set on the first bar holds for the whole part, even where the page
was read as showing another.

A repeat's endings (1., 2.) are set in the Bars step, and shown as brackets
over their bars. Choose a number under "Ending (volta)" in the bar where one
starts: a first ending goes to the next end repeat, others over that bar, until
you set how far. In a bar under one that's there, a number changes it, "None"
removes it, and "Start 2. here" divides it.

Who plays can change through a piece: a soloist alone, then a choir
without the soloist. Which part each staff belongs to is told by the names
beside the staves (on scans too), else by clef, key and who played before
(`crates/transcribr-omr/src/parts.rs`), and the parts not on a line rest
there. The list of a line's staves, under "Line" when checking the bars, says
who plays each, by name; the arrows there give a staff to another part, on that
line and those after it with the same parts. The pencil sets the part's name,
instrument and transposition, and the brace makes a staff one instrument with
the staff above it, as a piano's two. A piano, organ, harp or accordion whose
two staves are found by name is one instrument from the start.
If no names are printed, a soloist can't be told from the choir's first part:
choose "A new part" there. A chart of a single staff has the pencil there too,
and in a score made of several files the selected one has the same fields in
the list of parts on the left.

Staves that can be seen on the page but are on no line are pointed out in
the Bars step, with a dashed orange outline: a whole system as one, or the
staves missing on a line that was read. "Add this line" (or "staff") does
what "+ Missed line" there does, and "Not music" leaves it alone while the
sheet is open. They are listed first in the panel, Next and Previous stop at
them, and "Bars look right" asks before going on without them. A line that
was read and then removed isn't pointed out, nor a staff with nothing on it.
They are looked for once, after the sheet has opened
(`crates/transcribr-pipeline/src/missed.rs`, about a tenth of a second a
page, longer for very large scans), and compared with the bars as they are
(`ui/missed.ts`).

When the bars are confirmed, those that changed are read again on the
page: bars whose barlines moved, lines whose height was corrected, and
lines drawn in where recognition missed them (about a third of a second a
line for a single staff). Bars already checked in the notes step keep what
was chosen in them, and in a PDF read exactly only lines drawn in are read
again.

A PDF can hold several parts one after another (tenor sax on pages 1–3,
baritone on 4–6). "New part from here", over each page but the first,
makes that page and those after it a part of their own, keeping their bars
and what was checked in them. It is named by its pages until its
instrument is set, then by that; "Join with above" undoes it.

On the page, a bar's fill says how far it is (orange to check, green
checked) and its blue outline what it has to do with the selected bar:
solid if it plays the same, dashed if it looks similar. The legend over
the page names the ones there are.

When checking the notes, the score as read can be shown over the scan
(`ui/rendering.ts`): the slider over the page goes from one to the other, with
both in the middle to begin with, where what doesn't match shows as red or black on its own;
R switches between them. Each bar is drawn by itself, by Verovio, exactly as
wide and high as on the scan, so barlines and staff lines coincide, and the
notes nearly do: within the bar they are spaced as Verovio does it. Changes
show at once. The title, the names of who made it and the part's name are drawn
too, as they were read and where they are printed. The staves of a line are
connected by a bracket and by their barlines, and are made to line up, with each
barline where most of them have it on the scan (the bars step shows it where it
is on each). A slur, tie or hairpin over several bars is one, as far as the line
goes. So is the bracket of a first or second ending, over the top staff.

Several bars next to each other on a staff can be written in one go when
checking the notes: drag a box over them, Shift+click the last, or ⌘+click
(Ctrl+click on Windows and Linux) the one before or after to take it in (and
the first or last to leave it out). The editor then has all of them side by
side, on the lines they are on in the score: the scan, the music as written and
the notes of every voice, lined up bar by bar. The arrows and the note letters
go on from one bar into the next, and a tie over the barline shows in both. A
bar that plays the same as another in there changes with it until it is written
in itself. "Use these bars" takes them all, or none if one can't be taken;
those left as they were count as checked. A line that is too long for the panel
scrolls sideways; drag the panel's edge to give it more room. The width is kept
(double-click the edge for the usual one).

A bar's chord symbols, dynamics, hairpins, slurs, tempo and rehearsal marks,
lyrics and other text are under its readings when checking the notes, drawn at their
beats. Click a beat, then what goes there; click its button again (or press
Backspace) to take it away, and once more to get it back as it was. Drag one
to move it. A chord symbol can be typed ("Bbm7b5/Ab"; space goes on to the
next beat) or put together from buttons. A change is taken at once, and
shows in the readings. A hairpin is listed in the bar it starts in and can
end in a later one; where two would overlap, the later one cuts the earlier
one short. Slurs work the same way, but go from note to note, in one voice;
they aren't read off the page yet, so all of them are put in by hand. What
you've set stays when the bars are read again, unless the
bar itself moves.

Lyrics are read from PDFs and scans, a verse for each line of them under a
staff, and are sung on the notes they are printed at. "la-la" writes them by
hand, with MuseScore's keys: type a syllable, then space for the next word,
- for the next syllable of the same one, or _ for a line under the notes it is
held over. Each goes on to the next note, also in the next bar. ⇧Space puts two
words on one note. Going over lyrics with the space bar leaves them as they are.
What is sung on a note that changes place goes along with it, and goes to the
next note if its own becomes a rest. On a scan, syllables printed so near each
other that there is no gap between them are read as one, and have to be put
apart by hand.

Writing a bar takes MuseScore's keys: 2–7 for note values, W and Q to
double and halve (with ⇧, to the next value, dotted ones among them), T or +
for ties, J to spell a note the other way (G♯, A♭),
⌘2–⌘9 for tuplets ("Tuplet…" takes other ratios), A–G for pitches,
arrows to move them, ⇧S, ⇧N, ⇧V and ⇧O for staccato, tenuto, accent and
marcato. Buttons give a note a double dot and its other marks: trills and other ornaments,
falls, doits, scoops and plops, glissandos, fermatas, breaths. A bar that comes out short is filled up with rests.
In the Bars step, "+ Missed line" and a click adds a line like the ones
around it; a dragged box adds one where it is drawn. The staves there are
found on the page (all of the system clicked on, or those in the box) and
matched to the parts by clef and key, not by the names beside them. Then the
line's bars are found, with their clefs, key and time signatures, barlines and multi-bar
rests; if none are found it stays a single bar, to split by hand.

A line is a whole system: every staff played at the same time, with a
bracket beside them if there are several. The selected bar's line is
outlined, and the staff clicked on it shaded (↑ and ↓ go to the others), each
staff with its part's name and the key it is in. Any line can be removed. The buttons
under "Line" in the panel remove a staff, add one that was missed, separate the
staves from one down into a line of their own, and group the line with the one
above or below: two lines become one, with the bars of one of them. Backspace removes what is
selected and stands out: the bar clicked on, with its notes; a staff, by its
name on the page or ↑ and ↓; or the whole line, by the strip to the left of
it. On a page that
is tilted or written by hand, a staff's barlines can be beside the others': the
handles on the selected staff move one there alone, the line's own handles move
it on all staves. Near the line's, it is that one again. Lines grouped keep
theirs, if they have as many bars.

The app is its own Cargo workspace, so the library crates' CI doesn't
need a webview. It builds into the main `target/` directory, where
`transcribr --review sheet.pdf` finds it next to the CLI.

## Windows

Each window has a piece of its own (`Work` in `src/main.rs`; the command's
window says which), and what is sent to a window has to be sent to its label
and listened for on that window, or all of them get it. "New window" (⌘N) opens
an empty one. "Open…" (⌘O) opens a piece in this window if it is empty, else in
a new one. Saved work is open in one window at a time: opening it again shows
that one, as two would save over each other's changes. Quitting asks in each
window with unsaved work in turn, and Cancel in one stops it.

## Settings

"Settings…" (⌘,) has them; they hold for all windows and are kept in
`settings.json` in the app's folder for settings (`src/settings.rs`).

- **Appearance**: as the system, light or dark.
- **Save as**: the kind of file offered first when a score is saved.
- **MuseScore template**: a `.mscz`, `.mscx` or `.mss` file. MuseScore files
  get its style (page size, fonts, spacing) and the title frame of its first
  page, with the score's own title and names in it. Its instruments aren't used.
- **MuseScore**: where it is, if it isn't found by itself. It is only needed for
  "Open in MuseScore".
- **Keys**: those in `ui/keys.ts`. A key two things would share is refused.
  Those that go with what they write (note letters, digits, arrows, Esc, Enter,
  ⌫ and the tuplets') can't be changed.

## Exporting

Who plays each part is found in the names beside the staves, the heading or the
file's name. All of it can be changed while checking the bars, too. The Export
screen lists every part of the score with its name, its instrument and how far
from what is written it sounds, which is as usual for the instrument unless
something else is chosen (a horn in a score at concert pitch). A name that was
printed or given stays when the instrument changes, unless it's another
instrument's.

With several parts, the screen says which files are made: one score, one with
the parts that agree and others for those that don't (by their number of bars
and their key), or one for each part. The first has the name chosen when saving,
the others that and the parts in them. Parts are mended first, unless that is
turned off: repeats that others have written out are written out, and all parts
get the key signature most have, their notes staying the same. What was mended
and what still doesn't agree is listed. These choices are saved with the work.

transcribr writes MuseScore files itself (`PLAN.md`, section 1), so MuseScore
needn't be installed to save one. "Open in MuseScore" opens
the saved score. If it hasn't been saved since it last changed, it first asks
where to: MuseScore saves to the file it has open, so a temporary one could be
lost.

## Saved work

"Save progress" (⌘S) writes a `.transcribr` file, which opens like a
sheet does and goes on where it was left, with all its parts. It is a zip
of `work.json` (for each part what recognition read, the bars, the review
session and the place in it) and the page images, both put straight and as
they were scanned where that differs, so the sheets aren't
needed again and nothing is recognized anew. A score of one part is saved
as version 1, which older versions of the app can open; several parts are
version 2. If some lines leave out the staves of some parts, they are
versions 3 and 4, and 4 more than that if lines or staves were removed or
regrouped, or a staff has barlines of its own; older versions refuse those. A change to those types that an older file can't be read with
needs a new version in `src/work.rs`, and a way to read the old one.

Closing the window, quitting and opening another sheet in it ask first if there
is unsaved work (`src/quit.rs` has why quitting takes more on macOS).

Unsaved work is also copied every few seconds while it changes, in case the app
or the computer goes down (`src/recovery.rs`). The copies are in the app's local
data folder, in `recovery/`, with a folder for each run of the app that it keeps
locked. What a run left without saving or discarding it is offered on the first
screen when the app is next started. It opens as unsaved work, and is saved to
the file it came from.

Reading sheets says which page it is at, and Cancel (Esc) gives up after the
page being read. What was open stays as it was.

## Running

```bash
cargo xtask setup                        # once, in the repository's root
cd crates/transcribr-app
cargo tauri dev                          # build the UI and start the app
```

The setup installs Tauri's build tool, the npm packages and the models, and on
Linux the system's libraries. `cargo xtask app`, also in the root, builds the
app for release with the models, installs it on this system (macOS, Windows or
Linux) and starts it. `cargo xtask install` does all of that, and installs the
command-line tool too.

`transcribr --review sheet.pdf` opens a sheet in the app. It looks for
the app in `TRANSCRIBR_APP`, next to the `transcribr` binary, on the
`PATH`, and where it is installed on macOS and Windows. "Open in MuseScore"
looks for MuseScore where the settings say, in `MSCORE_BIN`, as `mscore` on the `PATH`, then in the
default MuseScore 4 install location.

## Releasing

Every commit on `main` has a version of its own, which `scripts/version.sh`
prints. The third number is the number of commits since the first two were set,
so `0.3.5` is the fifth commit after the one that went on to `0.3`, which is
`0.3.0`. A release has the same number as the build of `main` it's made from.

To release the newest `main`, tag it with its version:

```bash
git fetch && git switch --detach origin/main
git tag "v$(scripts/version.sh)" && git push origin "v$(scripts/version.sh)"
```

The first two numbers are chosen by hand. To go on to `0.3`, run
`scripts/version.sh 0.3`, and commit and merge that before releasing.

The "Release" workflow (`.github/workflows/release.yml`) stops if the tag
isn't the commit's version. It builds the app for macOS, Linux and Windows, installs
each build and checks that the window opens, and only if all of them pass
publishes them as a GitHub release. Its notes are `.github/release-notes.md`
and the pull requests since the last version.

Every push to `main` is built the same way, and replaces the files of the
pre-release
[main-build](https://github.com/rwadman/transcribr/releases/tag/main-build).
The Linux and Windows files are published without waiting for macOS, whose
runners can take long to get, so the macOS file can be of an earlier commit for
a while: the notes name the commit of each. If more are pushed during a macOS
build, only the newest of them is built for macOS next. Older builds of `main`
are the workflow runs' artifacts, which GitHub keeps for 90 days.

To build a branch without publishing (the artifacts' names end in the branch
and commit):

```bash
gh workflow run release.yml --ref <branch>
gh run download <run-id> -p 'transcribr-macos-*'   # or -linux-, -windows-
```

Windows is built by a workflow of its own (`.github/workflows/windows.yml`),
which the release calls.

The macOS app has only an ad-hoc signature, and the Windows installer none, so
both systems warn when they're first opened.

## The models

Installers bring the learned detector, the text reader and the two models that
read titles, names and other words along. The models aren't in git. The last two are
PaddleOCR's, downloaded from the URLs in `models/ocr-find.toml` and
`models/ocr-read.toml`. Each of the others is a GitHub release of its own holding only
`detector.onnx` (or `text.onnx`) and its checksum, and `models/detector.toml`
and `models/text.toml` name the releases this commit goes with and the models'
hashes. A model in the user's data folder (`%APPDATA%\transcribr\`, on macOS
`~/Library/Application Support/transcribr/`) takes precedence over the bundled
one.

```bash
cargo xtask model fetch                            # downloads them to models/ and checks the hashes
cargo tauri dev --config tauri.model.json          # run the app with them
cargo tauri build --bundles app --config tauri.model.json
```

`tauri.model.json` adds the models to the bundle; `cargo xtask app` and the
workflows fetch them the same way. `cargo xtask install` puts them in
`share/transcribr`, next to the `bin` folder of the command-line tool, which
looks there. For one run from `target/`, point `TRANSCRIBR_DETECTOR` at
`models/detector.onnx`, `TRANSCRIBR_TEXT` at `models/text.onnx` and
`TRANSCRIBR_OCR` at the `models` folder.

To ship a new model, `cargo xtask model release path/to/detector.onnx --tag
detector-2` (or `release path/to/text.onnx --kind text --tag text-2`)
publishes it and updates its `.toml`; commit that.

## Checks

```bash
npm run build && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
npm run smoke                       # the window in headless Chrome, with a stand-in for the Rust side
npm run trial -- steps.js [file…]   # the real app, driven by a script (macOS)
```

`npm run trial` builds a copy of the app with settings of its own and has its
page run the steps, without taking the screen: `scripts/trial.mjs` says what
the steps can do.

// The transcribr window: open a sheet, check its bars (how many, their
// barlines, time and key), then the notes by picking among recognition's
// readings, export. Each step is always shown, however sure recognition
// is, and the header leads to any of them. All the music work is done by the
// Rust commands; this only shows it.

import {
  AFTER,
  BarMarkings,
  BEATS,
  chordParts,
  CHORDS,
  chordText,
  compare,
  DYNAMICS,
  isLine,
  isLyric,
  Line,
  Lyric,
  Marking,
  MOST_VERSES,
  newMarking,
  noteAt,
  placeName,
  placeOf,
  placeValue,
  slurStart,
  sungOn,
  versesOf,
} from "./markings.js";
import { Adjust, askAdjust, startAdjust, undoAdjust } from "./adjust.js";
import { el } from "./dom.js";
import { ActionId, actionOf, isMac, keyOf, labelKeys, pressed, shown } from "./keys.js";
import { closeMenu, Menu, openMenu } from "./menu.js";
import { linesBefore, Missed, missedText, startMissed } from "./missed.js";
import { joinLines, joinTies, PlacedBox, PlacedSnippet, renderPlaced, renderSnippet, Snippet } from "./notation.js";
import { startPanel } from "./panel.js";
import { alignStaves, drawPages, PlacedEnding, PlacedSystem, PlacedText } from "./rendering.js";
import { face, hairpin, movable, slur, strip, chordFace } from "./strip.js";
import {
  Clef,
  Draft,
  describe,
  Fraction,
  glyph,
  MAX_VOICES,
  middleLine,
  Pitch,
  pitchName,
  Reading,
  ReadingError,
  VALUES,
} from "./rhythm.js";
import { fits, markIcon, markName, OTHERS, USUAL, type Mark } from "./marks.js";
import {
  applyDifference,
  differenceText,
  Difference,
  fixable,
  inPart,
  playerOf,
  PartView,
  PlayerView,
  Choices,
  instrumentMenu,
  Making,
  Plan,
  transpositionMenu,
  progressOf,
  ProjectView,
  warningNote,
} from "./parts.js";
import { baseName, Settings, showSettings, startSettings, takeSettings } from "./settings.js";
import { showShortcuts, startShortcuts } from "./shortcuts.js";
import { startZoom, zoomKey } from "./zoom.js";
import {
  addLine,
  betterBars,
  canGroup,
  columnsOn,
  moveBarline,
  clefPicture,
  dropBar,
  dropLine,
  dropStaff,
  group,
  keySign,
  splitLine,
  keyPicture,
  majorName,
  timePicture,
  evenStaves,
  overlapping,
  linePlaced,
  Bar,
  BarKey,
  BARLINES,
  barAt,
  dropEnding,
  endEnding,
  Ending,
  endingAt,
  endingNumbers,
  endings,
  nextNumber,
  setEnding,
  barlineAfter,
  barlinesAfter,
  barCount,
  barOn,
  partCount,
  headOf,
  Player,
  playerNames,
  playersOf,
  setPlayerOf,
  partNames,
  partsOf,
  sameParts,
  setPart,
  barNumbers as numberBars,
  CLEFS,
  ClefName,
  clefName,
  inForce,
  join,
  keyName,
  keys as allBars,
  lineEdges,
  margin,
  parseTime,
  setBarlineAfter,
  setClef,
  signatures,
  span,
  split,
  stretched,
  Structure,
  SystemBars,
  timeName,
  TIMES,
} from "./structure.js";
import { barlineIcon, icon, IconName, placeIcons } from "./icons.js";

// ---- Types sent by the Rust side (see transcribr_sanitize::Session) ----

interface Bounds {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

interface Measure {
  location: { page: number; bounds: Bounds } | null;
  attributes: { clef: Clef | null; key?: number | null };
  length: Fraction;
  /// The first of a line.
  new_system: boolean;
  count: number;
  flags: string[];
  readings: Reading[];
  chosen: number;
  reviewed: boolean;
  /// Plays the same as this measure of its part.
  same_as?: number | null;
  /// That link was made automatically: the bars read the same.
  auto_linked?: boolean;
  /// Someone has changed its dynamics or text.
  marked_by_hand?: boolean;
}

interface Session {
  parts: { name: string; measures: Measure[] }[];
  instrument: string | null;
  /// What is printed over the music. Without anything there it's left out,
  /// as its lines are in work saved before they were kept.
  heading?: { lines?: PlacedText[] };
}

interface Opened {
  /// Another one once the pages are others.
  id?: number;
  pages: { width: number; height: number }[];
  session: Session;
  flagged: [number, number][];
  instruments: string[];
  structure: Structure;
  /// The bars have been checked and the notes read into them.
  bars_checked: boolean;
  /// Where to go on, in work saved earlier.
  place: Place | null;
  /// Of each page, whether it is a picture that can be put straight
  /// otherwise, and how it last was by hand.
  adjustable: boolean[];
  adjusted: (Adjust | null)[];
}

/// The step someone was at, and the bar selected there: a BarKey in the
/// bars step, a Key in the notes step.
interface Place {
  step: "bars" | "notes";
  selected: [number, number] | null;
}

interface Edited {
  /// Of each bar, the index of its reading.
  readings: number[];
  flagged: Key[];
}

/// A bar being written, drawn, or what's wrong with it. With both, it's
/// short, and drawn filled up with rests.
interface DraftView {
  snippet: PlacedSnippet | null;
  error: ReadingError | string | null;
}

interface OpenedFiles extends Opened {
  /// The files that couldn't be read, with why.
  failed: string[];
}

interface Exported {
  /// One, or several where the parts are in files of their own.
  paths: string[];
  /// The parts that failed the final check and are blank.
  blank: string[];
  /// Where the parts don't agree.
  warnings: string[];
  /// What was done to parts so that they fit with the others.
  mended: string[];
  /// What else didn't go as set.
  note: string | null;
}

type Key = [part: number, measure: number];

/// Bars being written that are on one line of the score, side by side.
interface WrittenLine {
  bars: WrittenBar[];
  /// They are drawn on this, over the room each leaves for it.
  svg: SVGSVGElement;
}

/// A bar in the editor.
interface WrittenBar {
  measure: number;
  draft: Draft;
  /// Its reading when the editor opened.
  start: string;
  /// The measure whose music it plays, until something is changed in it.
  follows: number | null;
  /// Where its notes are, and whether they add up.
  row: HTMLElement;
  chips: HTMLElement;
  fit: HTMLElement;
  /// How it looks: in `#draft-notation` by itself, else as a part of its
  /// line.
  music: Element | null;
  /// What `music` was drawn from.
  drawn: string;
}

// ---- Tauri, from the global it injects (`app.withGlobalTauri`) ----

interface TauriGlobal {
  core: { invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> };
  event: { listen<T>(name: string, f: (e: { payload: T }) => void): Promise<unknown> };
  webviewWindow: {
    /// What is sent to this window alone; `event.listen` hears what is sent
    /// to any.
    getCurrentWebviewWindow(): { listen<T>(name: string, f: (e: { payload: T }) => void): Promise<unknown> };
  };
  webview: {
    getCurrentWebview(): {
      onDragDropEvent(
        f: (e: { payload: { type: "enter" | "over" | "drop" | "leave"; paths?: string[] } }) => void,
      ): Promise<unknown>;
    };
  };
}

const tauri = (window as unknown as { __TAURI__: TauriGlobal }).__TAURI__;
const invoke = tauri.core.invoke;

// ---- Plain-language reasons ----

const REASONS: Record<string, string> = {
  missing_measure: "This staff had no bar here",
  uncertain_barline: "Barlines unclear",
  multi_rest_count: "Unsure how many bars' rest",
  disputed_time: "Time signature unclear",
  unread_clef: "Clef not read",
  inferred_tuplet: "Triplets guessed from the rhythm",
  padded_voice: "Rhythm didn't add up; filled out",
  rest_fallback: "Couldn't read the notes; shown as a rest",
  guessed_rhythm: "Rhythm didn't add up; note lengths guessed",
  nothing_recognized: "Nothing recognized here: write the rhythm yourself",
};

const reason = (flag: string) => REASONS[flag] ?? flag.replace(/_/g, " ");

// ---- State ----

/// The part being worked on.
let doc: Opened | null = null;
/// The score it belongs to.
let project: ProjectView = { title: "", parts: [] };
/// Where the part differs from the others, by its bars as last sent.
let differences: Difference[] = [];
/// Going to another part, or changing the list of them.
let switching: Promise<void> | null = null;
let flagged: Key[] = [];
let current: Key | null = null;
/// Page images, loaded for drawing crops.
let pageImages: HTMLImageElement[] = [];
/// Bar numbers (counting multi-bar rests) of each part's measures.
let barNumbers: number[][] = [];
/// Rendered notation by "part/measure/reading", until a change.
const notation = new Map<string, Promise<string>>();
/// The bars being written: the current one, or a run of them next to each
/// other, in order.
let writingBars: WrittenBar[] = [];
/// The panel is about a run of bars, or was when all but one were left out.
let runShown = false;
/// The lines they are on, as in the score.
let writtenLines: WrittenLine[] = [];
/// The one of them the keys and buttons go to, if any are being written.
let draft: Draft | null = null;

/// Checking the bars first, then the notes.
let step: "bars" | "notes" = "bars";
/// The bars as being checked.
let bars: Structure = { systems: [] };
let currentBar: BarKey | null = null;
/// The bars have changed since the notes were last read into them.
let barsChanged = false;
/// The bar selected in the notes step when it was left for the bars.
let leftAt: Key | null = null;
/// Waiting for a click where a new barline goes in the current bar.
let splitting = false;
/// Waiting for a click on a missed line, or a box dragged over it.
let drawing = false;
/// What is drawn is staves missing on this line, not a line of its own.
let drawingOnto: number | null = null;
/// The staff selected on the current bar's line, counting from the top.
let currentStaff = 0;
/// What of those is selected, to remove with ⌫: the bar, the staff or the
/// whole line.
let selected: "bar" | "staff" | "line" = "bar";
/// The bars that look like the current one, highlighted on the page.
let lookalikesOfCurrent: number[] = [];

/// Picking bars on the page: the one the current bar is the same as
/// ("source"), or bars to make (or stop being) the same as it
/// ("followers").
let picking: "source" | "followers" | null = null;

/// How far the page is from the scan (0) to the score as read (1). In the
/// middle to begin with: what doesn't match stands out.
let blend = 0.5;

/// Changes made to the open score, and how many of them are saved.
let changes = 0;
let savedChanges = 0;

// ---- DOM helpers ----

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;

type Screen = "start" | "loading" | "review" | "export";

function show(screen: Screen) {
  for (const s of ["start", "loading", "review", "export"] as Screen[]) {
    $(s).hidden = s !== screen;
  }
  $("steps").hidden = screen !== "review" && screen !== "export";
  $("review-actions").hidden = screen !== "review";
  $("save-work").hidden = screen !== "review" && screen !== "export";
  $("history").hidden = $("save-work").hidden;
  tellUnsaved();
  updateStatus();
}

let toastTimer = 0;
function toast(message: string, kind: "error" | "done" = "error") {
  const t = $("toast");
  t.classList.toggle("done", kind === "done");
  t.textContent = message;
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => (t.hidden = true), 7000);
}

/// Says what was done, with a button to undo it until anything else is
/// changed.
function toastUndo(message: string, undo: () => void) {
  toast(message, "done");
  const button = el("button", { className: "undo" }, "Undo");
  button.addEventListener("click", undo);
  $("toast").append(button);
}

function dropUndo() {
  if ($("toast").querySelector(".undo")) $("toast").hidden = true;
}

// ---- Unsaved work ----

/// A bar is being written, and differs from what the editor opened with.
const writing = () => writingBars.some((b) => JSON.stringify(b.draft.reading()) !== b.start);

/// Another piece is being opened: the one before it has been given up,
/// unless that fails.
let replacing = false;
const unsaved = () => !replacing && (changes !== savedChanges || writing());

let toldUnsaved = false;
/// Lets the Rust side know whether to ask before the window closes.
function tellUnsaved() {
  if (unsaved() === toldUnsaved) return;
  toldUnsaved = !toldUnsaved;
  invoke("set_unsaved", { unsaved: toldUnsaved });
}

function markChanged() {
  dropUndo();
  changes++;
  // A tie into a bar is drawn with it, so one bar's music shows in the
  // next one's choices too.
  notation.clear();
  renderScore();
  tellUnsaved();
  // Once what is being changed has been sent.
  setTimeout(showHistory);
}

// ---- Undo ----

/// Whether there is anything to undo, and to redo.
async function showHistory() {
  if (draft) {
    showUndoable(written.length > 0, unwritten.length > 0);
    return;
  }
  if (!doc) return;
  try {
    await sending;
    const { undo, redo } = await invoke<{ undo: boolean; redo: boolean }>("history");
    if (!draft) showUndoable(undo, redo);
  } catch (e) {
    console.error(e);
  }
}

function showUndoable(undo: boolean, redo: boolean) {
  $<HTMLButtonElement>("undo").disabled = !undo;
  $<HTMLButtonElement>("redo").disabled = !redo;
}

/// Undoes the last change, or makes it `again`, and goes to where it was.
/// While a bar is being written, that is what was last written in it.
async function undo(again = false) {
  if (draft) {
    undoWriting(again);
    return;
  }
  if (!doc || !$("rereading").hidden || ($("review").hidden && $("export").hidden)) return;
  // Pressed several times, each counts.
  while (switching) await switching;
  if (draft) return;
  const what = again ? "redo it" : "undo it";
  await changeParts(what, async () => {
    const opened = await invoke<Opened | null>("undo", { again });
    if (!opened) return;
    const exporting = !$("export").hidden;
    await goBackTo(opened);
    markChanged();
    if (exporting && opened.bars_checked) await showExport();
  });
}

/// Shows the part as it was, or is again.
async function goBackTo(opened: Opened) {
  if (opened.id === undefined || opened.id !== doc?.id) {
    const before = { adjusted: doc?.adjusted ?? [], parts: project.parts.length };
    await load(opened);
    // To the page that is put straight otherwise, if that is the change.
    if (project.parts.length !== before.parts || opened.adjusted.length !== before.adjusted.length) return;
    const page = opened.adjusted.findIndex((a, i) => JSON.stringify(a) !== JSON.stringify(before.adjusted[i]));
    if (page >= 0) pageElement(page).scrollIntoView();
    return;
  }
  setPicking(null);
  setDrawing(false);
  closeEditor();
  await refreshParts();
  takeOpened(opened);
  goToPlace(opened);
}

let asking = false;
/// Whether the open score can be left: there's nothing to save, or it
/// has been saved, or it isn't wanted.
async function mayLeave(): Promise<boolean> {
  if (!unsaved()) return true;
  if (asking) return false;
  asking = true;
  try {
    const answer = await invoke<"save" | "discard" | "cancel">("ask_unsaved", { writing: writing() });
    return answer === "discard" || (answer === "save" && (await saveWork()));
  } finally {
    asking = false;
  }
}

const same = (a: Key | null, b: Key | null) => !!a && !!b && a[0] === b[0] && a[1] === b[1];
const isFlagged = (k: Key) => flagged.some((f) => same(f, k));
const measureAt = (k: Key) => doc!.session.parts[k[0]].measures[k[1]];

// ---- Opening ----

/// Counted up when files start to be read and when that is given up.
let reading = 0;
/// Where to go back to if it is.
let readingFrom: Screen = "start";

async function cancelReading() {
  // Too late: they are about to be shown.
  if ($("loading").hidden || !(await invoke<boolean>("cancel_open"))) return;
  reading++;
  replacing = false;
  show(readingFrom);
}

/// Shows that something is being read, with how far it is if `steps`.
function showReading(title: string, detail: string, steps: boolean) {
  readingFrom = (["review", "export"] as Screen[]).find((s) => !$(s).hidden) ?? "start";
  $("loading-title").textContent = title;
  $("loading-detail").textContent = detail;
  $("loading-done").hidden = !steps;
  $("loading-done").removeAttribute("value");
  $("loading-cancel").hidden = !steps;
  show("loading");
}

/// Opens files as a new piece, or as more parts of this one.
async function openFiles(paths: string[], add = false) {
  if (paths.length === 0 || (!add && !(await mayLeave()))) return;
  clearTimeout(partsTimer);
  if (add) await sendBars();
  replacing = !add;
  const saved = paths.every((p) => /\.transcribr$/i.test(p));
  const what = paths.length === 1 ? baseName(paths[0]) : `${paths.length} files`;
  showReading(`${saved ? "Opening" : "Reading"} ${what}…`, "", !saved);
  const ticket = ++reading;
  let opened: OpenedFiles | null;
  try {
    opened = await invoke<OpenedFiles | null>("open_files", { paths, add });
  } catch (e) {
    if (ticket !== reading) return;
    replacing = false;
    show(readingFrom);
    toast(`Couldn't read that file: ${e}`);
    return;
  }
  if (!opened || ticket !== reading) return;
  if (add) changes++;
  else changes = savedChanges = 0;
  if (!add) missed.forget();
  replacing = false;
  // A failure from here on is the window's, not the file's.
  try {
    await load(opened);
  } catch (e) {
    console.error(e);
    toast(`Couldn't show it: ${e}`);
  }
  if (opened.failed.length) toast(`Couldn't read ${opened.failed.join("; ")}`);
}

/// Work from before the app ended without saving it.
interface Recovered {
  id: string;
  title: string;
  file: string | null;
  time: number;
}

function showRecovered(found: Recovered[]) {
  $("recovered").hidden = found.length === 0;
  $("recovered-list").replaceChildren(
    ...found.map((work) => {
      const when = new Date(work.time).toLocaleString([], { dateStyle: "medium", timeStyle: "short" });
      const open = el("button", { title: work.file ?? "Never saved" }, el("span", { className: "part-name" }, work.title), el("span", { className: "hint" }, when));
      open.addEventListener("click", () => openRecovered(work));
      const discard = el("button", { className: "link discard", title: "Delete this work for good" }, "Discard");
      discard.addEventListener("click", async () => {
        // It can't be undone, so it takes two clicks.
        if (!discard.dataset.sure) {
          discard.dataset.sure = "yes";
          discard.textContent = "Really discard?";
          return;
        }
        try {
          showRecovered(await invoke<Recovered[]>("discard_recovered", { id: work.id }));
        } catch (e) {
          toast(`Couldn't discard it: ${e}`);
        }
      });
      return el("li", {}, open, discard);
    }),
  );
}

async function openRecovered({ id, title }: Recovered) {
  showReading(`Opening ${title}…`, "", false);
  try {
    const opened = await invoke<OpenedFiles>("open_recovered", { id });
    // It isn't saved yet.
    [changes, savedChanges] = [1, 0];
    missed.forget();
    tellUnsaved();
    await load(opened);
  } catch (e) {
    show("start");
    toast(`Couldn't open it: ${e}`);
    showRecovered(await invoke<Recovered[]>("recovered"));
  }
}

async function pickAndOpen(add: boolean) {
  const paths = await invoke<string[] | null>("pick_files");
  if (paths) await openFiles(paths, add);
}

/// Opens files here if there's nothing here yet, else in a window of
/// their own.
async function openSomewhere(paths: string[]) {
  if (!$("start").hidden) await openFiles(paths);
  else await newWindow(paths);
}

async function newWindow(paths: string[] = []) {
  try {
    await invoke("new_window", { paths });
  } catch (e) {
    toast(`Couldn't open a window: ${e}`);
  }
}

/// What can be done anywhere, by its key or from a menu.
const APP_ACTIONS: Partial<Record<ActionId, () => unknown>> = {
  new_window: () => newWindow(),
  open: async () => {
    const paths = await invoke<string[] | null>("pick_files");
    if (paths?.length) await openSomewhere(paths);
  },
  save: () => saveWork(),
  settings: showSettings,
};

function showRecent({ recent }: Settings) {
  $("recent").hidden = recent.length === 0;
  $("recent-list").replaceChildren(
    ...recent.map((path) => {
      const folder = path.slice(0, -baseName(path).length - 1);
      const button = el(
        "button",
        { title: path },
        el("span", { className: "part-name" }, baseName(path).replace(/\.transcribr$/i, "")),
        el("span", { className: "hint" }, baseName(folder)),
      );
      button.addEventListener("click", () => openFiles([path]));
      return el("li", {}, button);
    }),
  );
}

/// Shows the part the Rust side has selected.
async function load(opened: Opened) {
  closeEditor();
  pageImages.forEach((img) => URL.revokeObjectURL(img.src));
  staffStarts.clear();
  pageImages = await Promise.all(opened.pages.map((_, i) => loadPage(i)));
  await refreshParts();
  takeOpened(opened);
  missed.look(opened.pages.length);
  renderPages();
  $("pages").scrollTop = 0;
  goToPlace(opened);
  showHistory();
}

/// A part, like saved work, goes on where it was left.
function goToPlace({ place, bars_checked }: Opened) {
  if (place ? place.step === "notes" : bars_checked) {
    enterNotes(place?.selected);
  } else {
    enterBars();
    const at = place?.selected;
    if (at && bars.systems[at[0]]?.bars[at[1]]) selectBar(at);
  }
}

// ---- The parts of the score ----

const together = () => project.parts.length > 1;

/// Asks for the parts' progress and where this one differs from the
/// others, and shows both.
async function refreshParts() {
  const [view, found] = await Promise.all([
    invoke<ProjectView>("parts"),
    invoke<Difference[]>("disagreements"),
  ]);
  showParts(view);
  differences = found;
}

function showParts(view: ProjectView) {
  project = view;
  $("doc-title").textContent = view.title;
  $("doc-title").title = view.title;
  $("parts").hidden = !together();
  // A field being used stays so, with what has been typed.
  const list = $("part-list");
  const active = document.activeElement;
  const field = active instanceof HTMLElement && list.contains(active) ? active.dataset.field : undefined;
  const typed = active instanceof HTMLInputElement ? { value: active.value, from: active.selectionStart, to: active.selectionEnd } : null;
  list.replaceChildren(...view.parts.map(partItem));
  const again = field && list.querySelector<HTMLElement>(`[data-field="${field}"]`);
  if (!again) return;
  again.focus({ preventScroll: true });
  if (typed && again instanceof HTMLInputElement) {
    again.value = typed.value;
    again.setSelectionRange(typed.from, typed.to);
  }
}

function partItem(part: PartView, index: number) {
  const { text, done } = progressOf(part);
  const button = el(
    "button",
    { className: `part${part.current ? " current" : ""}${done ? " done" : ""}` },
    el("span", { className: "part-name" }, part.label),
    el("span", { className: "hint" }, text),
  );
  if (part.disagreements) {
    const n = part.disagreements;
    const title = "Things in its bars that the other parts have differently";
    button.append(el("span", { className: "differs", title }, `${n} unlike the others`));
  }
  button.addEventListener("click", () => selectPart(index));
  const item = el("li", {}, button);
  if (!part.current) return item;

  // A sheet of several parts has the fields of each under its name.
  const only = playerOf(part);
  const names = playerNames(part.players);
  part.players.forEach((player, p) => {
    if (player.joined) return;
    const fields = partFields(index, p, player, only ? part.label : names[p]);
    if (only) {
      item.append(...fields);
      return;
    }
    const details = el("details", { className: "part-player", open: openPlayer === p }, el("summary", {}, names[p]), ...fields);
    details.addEventListener("toggle", () => {
      if (details.open) openPlayer = p;
      else if (openPlayer === p) openPlayer = null;
    });
    item.append(details);
  });
  const action = (label: string, title: string, act: () => void, disabled = false) => {
    const b = el("button", { className: "link", title, disabled }, label);
    b.addEventListener("click", act);
    return b;
  };
  const remove = action("Remove", "Take this part out of the score", () => {
    // What was checked in it is lost, so it takes two clicks.
    if (remove.dataset.sure) removePart(index);
    remove.dataset.sure = "yes";
    remove.textContent = "Really remove?";
  });
  item.append(
    el(
      "div",
      { className: "part-actions" },
      action("↑", "Move up in the score", () => movePart(index, index - 1), index === 0),
      action("↓", "Move down in the score", () => movePart(index, index + 1), index === project.parts.length - 1),
      remove,
      ...(index > 0
        ? [action("Join with above", "This isn't a part of its own: its pages continue the part above", () => joinPart(index))]
        : []),
    ),
  );
  return item;
}

/// Which part of a sheet of several has its fields open in the list.
let openPlayer: number | null = null;

/// Fields for the name of part `p` of sheet `index` (without one it is
/// called `label`), its instrument and how that sounds.
function partFields(index: number, p: number, player: Player, label: string) {
  const set = (change: Partial<Player>) => setPartPlayer(index, p, { ...player, ...change });
  const name = el("input", { type: "text", value: player.name ?? "", placeholder: label, spellcheck: false });
  const use = () => {
    if (name.isConnected && name.value.trim() !== (player.name ?? "")) set({ name: name.value.trim() || null });
  };
  name.addEventListener("blur", use);
  name.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") name.value = player.name ?? "";
    if (e.key === "Enter" || e.key === "Escape") name.blur();
  });
  const instrument = instrumentMenu(choices, player.instrument);
  instrument.addEventListener("change", () => set({ instrument: instrument.value || null }));
  const transposition = transpositionMenu(choices, player.instrument, player.transposition ?? null);
  transposition.title = "How it sounds, from what is written";
  transposition.addEventListener("change", () => set({ transposition: transposition.value || null }));
  return Object.entries({ Name: name, Instrument: instrument, "Sounds in": transposition }).map(([what, field]) => {
    field.dataset.field = `${index}/${p}/${what}`;
    return el("label", { className: "part-field" }, `${what} `, field);
  });
}

/// One change to the parts at a time: each may show another part.
async function changeParts(what: string, f: () => Promise<void>) {
  if (switching) return;
  switching = (async () => {
    try {
      await sendBars();
      await f();
    } catch (e) {
      toast(`Couldn't ${what}: ${e}`);
    }
  })();
  await switching;
  switching = null;
}

const selectPart = (index: number) =>
  changeParts("show that part", async () => {
    if (project.parts[index].current && !$("review").hidden) return;
    await load(await invoke<Opened>("select_part", { index }));
  });

const movePart = (from: number, to: number) =>
  changeParts("move it", async () => {
    showParts(await invoke<ProjectView>("move_part", { from, to }));
    markChanged();
  });

const joinPart = (index: number) =>
  changeParts("join them", async () => {
    const opened = await invoke<Opened>("join_part", { index });
    markChanged();
    await load(opened);
  });

const splitPart = (page: number) =>
  changeParts("make it a part", async () => {
    const index = project.parts.findIndex((p) => p.current);
    const opened = await invoke<Opened>("split_part", { index, page });
    markChanged();
    await load(opened);
    toast("These pages are a part of their own now. Set what it's played on in the list of parts; “Join with above” undoes it.");
  });

const removePart = (index: number) =>
  changeParts("remove it", async () => {
    const view = await invoke<ProjectView>("remove_part", { index });
    markChanged();
    await load(await invoke<Opened>("select_part", { index: view.parts.findIndex((p) => p.current) }));
  });

const setPartPlayer = (index: number, part: number, player: Player) =>
  changeParts("change who plays it", async () => {
    const all = await invoke<PlayerView[]>("set_player", { doc: index, part, player });
    takePlayers(index, all);
    markChanged();
    await refreshParts();
    if (step !== "bars") return;
    renderOverlay();
    showBar(currentBar);
  });

/// The bars say who plays, too, if they are those of sheet `index`.
function takePlayers(index: number, all: PlayerView[]) {
  if (!project.parts[index]?.current) return;
  bars.players = all
    .filter((p) => p.doc === index)
    .map((p): Player => ({ name: p.named ? p.name : null, instrument: p.instrument, transposition: p.transposition, joined: p.joined }));
}

let partsTimer = 0;

/// Soon after a change: this part's bars are sent, and all parts compared
/// again.
function partsChanged() {
  clearTimeout(partsTimer);
  if (!doc || !together()) return;
  partsTimer = window.setTimeout(async () => {
    // Between two parts, these bars may not be the selected one's.
    if (switching || !$("rereading").hidden) return;
    const of = doc;
    try {
      await sendBars();
      await refreshParts();
    } catch (e) {
      console.error(e);
      return;
    }
    if (doc === of) showDifferences();
  }, 150);
}

/// Where this part was left, and the bars being checked as they are now,
/// to the Rust side: they're there when the part is shown again.
function sendBars(): Promise<unknown> {
  clearTimeout(partsTimer);
  if (!doc) return Promise.resolve();
  const inBars = step === "bars";
  const place: Place = { step, selected: inBars ? currentBar : current };
  const now = { structure: inBars ? structuredClone(bars) : null, place };
  // One after the other: each can be undone.
  return (sending = sending.catch(() => {}).then(() => invoke("keep_part", now)));
}
let sending: Promise<unknown> = Promise.resolve();

/// The differences at a bar (`null`: all of them).
const differencesAt = (key: BarKey | null) =>
  key ? differences.filter((d) => sameBar(allBars(bars)[d.bar ?? -1] ?? null, key)) : differences;

/// Marks the bars that differ from the other parts, and says how.
function showDifferences() {
  if (step !== "bars") return;
  updateBarBoxes();
  updateStatus(false);
  const part = project.parts.find((p) => p.current);
  const instrument = (part && playerOf(part)?.instrument) ?? null;
  const row = (d: Difference, inBar: boolean) => {
    const key = allBars(bars)[d.bar ?? -1] ?? null;
    const text = differenceText(d, instrument);
    const item = el("li", {}, el("span", {}, inBar || d.number === null ? text : `Bar ${d.number}: ${text}`));
    if (key && !inBar) {
      const go = el("button", { className: "link" }, "Show");
      go.addEventListener("click", () => selectBar(key));
      item.append(go);
    }
    if (key && inBar && fixable(bars, key, d)) {
      const use = el("button", {}, "Change it");
      use.addEventListener("click", () => changeBar(() => applyDifference(bars, key, d)));
      item.append(use);
    }
    return item;
  };
  $("bar-differences").replaceChildren(...(currentBar ? differencesAt(currentBar).map((d) => row(d, true)) : []));
  $("differences").replaceChildren(
    ...(differences.length
      ? [
          el("h3", {}, "Unlike the other parts"),
          el("ul", { className: "differences" }, ...differences.map((d) => row(d, false))),
        ]
      : []),
  );
}

/// The document as the Rust side has it now.
function takeOpened(opened: Opened) {
  dropUndo();
  doc = opened;
  flagged = opened.flagged;
  bars = structuredClone(opened.structure);
  barsChanged = false;
  leftAt = null;
  current = null;
  notation.clear();
  removedMarkings.clear();
  barNumbers = opened.session.parts.map((part) => {
    let bar = 1;
    return part.measures.map((m) => {
      const n = bar;
      bar += Math.max(1, m.count);
      return n;
    });
  });
}

/// The notes step, at the bar `at` if given, else the first one
/// recognition is unsure of. With none, nothing is selected: the panel
/// says to look the notes through.
function enterNotes(at?: Key | null) {
  step = "notes";
  splitting = false;
  currentBar = null;
  $("panel-bars-empty").hidden = true;
  $("panel-bar").hidden = true;
  renderOverlay();
  showMeasure(null);
  const first = at && doc!.session.parts[at[0]]?.measures[at[1]] ? at : flagged[0];
  show("review");
  if (first) select(first);
}

async function loadPage(index: number, cmd = "page_image"): Promise<HTMLImageElement> {
  const bytes = await invoke<ArrayBuffer>(cmd, { index });
  const img = new Image();
  img.src = URL.createObjectURL(new Blob([bytes], { type: "image/png" }));
  await img.decode();
  return img;
}

// ---- Page view ----

function renderPages() {
  const pages = $("pages");
  pages.replaceChildren();
  doc!.pages.forEach((size, i) => {
    const page = el("div", { className: "page" });
    page.style.aspectRatio = `${size.width} / ${size.height}`;
    page.dataset.page = String(i);
    const img = el("img", { src: pageImages[i].src, alt: `Page ${i + 1}`, draggable: false });
    page.append(img, el("span", { className: "page-number" }, `Page ${i + 1}`));
    if (i > 0) {
      const title = "The file holds several parts: the one on this page and after is a part of its own";
      const split = el("button", { className: "page-split", title }, "New part from here");
      split.addEventListener("click", () => splitPart(i));
      page.append(split);
    }
    if (doc!.adjustable[i]) page.append(adjustButton(i, "Adjust page", "page-adjust"));
    pages.append(page);
  });
  renderOverlay();
}

function adjustButton(page: number, label: string, className: string) {
  const title = "Turn the page or set its corners, and read it again";
  const button = el("button", { className, title }, label);
  button.addEventListener("click", () => adjustPage(page));
  return button;
}

/// Says so on pages no music was found on: they may be the wrong way up.
function renderEmptyPages() {
  $("pages").querySelectorAll(".page-empty").forEach((e) => e.remove());
  doc!.adjustable.forEach((adjustable, i) => {
    if (!adjustable || step !== "bars" || bars.systems.some((s) => s.page === i)) return;
    // Lines that can be seen there are pointed out instead.
    if (missed.all().some((m) => m.page === i)) return;
    const say = "No music was found on this page. If there is some, the page may be turned, bent or seen from the side.";
    pageElement(i).append(el("div", { className: "page-empty" }, el("p", {}, say), adjustButton(i, "Adjust page…", "primary")));
  });
}

/// Has a page put straight by hand, and read again.
async function adjustPage(page: number) {
  if (switching || writing()) {
    if (writing()) toast("Finish the bar you're writing first.");
    return;
  }
  const of = doc!;
  let original: HTMLImageElement;
  try {
    original = await loadPage(page, "page_original");
  } catch (e) {
    toast(`Couldn't show the page: ${e}`);
    return;
  }
  if (doc !== of || document.querySelector("dialog[open]")) return;
  const adjust = await askAdjust(original, of.adjusted[page]);
  URL.revokeObjectURL(original.src);
  if (!adjust || doc !== of) return;
  await changeParts("read the page again", async () => {
    $("rereading-title").textContent = "Reading the page again…";
    $("rereading-detail").textContent = "Finding staves, bars and notes";
    $("rereading").hidden = false;
    try {
      const opened = await invoke<Opened>("adjust_page", { index: page, adjust });
      markChanged();
      await load(opened);
    } finally {
      $("rereading").hidden = true;
    }
    pageElement(page).scrollIntoView();
    if (!bars.systems.some((s) => s.page === page)) toast("There's still no music found on this page.");
  });
}

const pageElement = (page: number) => $("pages").querySelector<HTMLElement>(`[data-page="${page}"]`)!;

/// The boxes over the pages: bars in the bars step, measures to pick
/// readings for in the notes step.
function renderOverlay() {
  document.querySelectorAll(".box, .split-guide, .barline-handle, .line-handle, .line-mark, .line-side, .bracket, .own-barline").forEach((box) => box.remove());
  showBlend();
  renderScore();
  renderEmptyPages();
  missed.render();
  if (step === "bars") {
    renderBarBoxes();
    return;
  }
  doc!.session.parts.forEach((part, p) =>
    part.measures.forEach((m, i) => {
      if (!m.location) return;
      const size = doc!.pages[m.location.page];
      const b = m.location.bounds;
      // The box covers the staff's lines; show a bit above and below.
      const pad = (b.y1 - b.y0) * 0.45;
      const box = el("div", { className: "box", title: `Bar ${barNumbers[p][i]}` });
      Object.assign(box.style, {
        left: `${(b.x0 / size.width) * 100}%`,
        width: `${((b.x1 - b.x0 + 1) / size.width) * 100}%`,
        top: `${((b.y0 - pad) / size.height) * 100}%`,
        height: `${((b.y1 - b.y0 + 1 + 2 * pad) / size.height) * 100}%`,
      });
      box.dataset.key = `${p}/${i}`;
      box.addEventListener("click", (e) => {
        if (e.shiftKey && !picking && current) extendTo([p, i]);
        // With ⌘ (elsewhere Ctrl), the press has done it already.
        else if (picking || !(e.metaKey || e.ctrlKey)) pickBar([p, i]);
      });
      pageElement(m.location.page).append(box);
    }),
  );
  updateBoxes();
}

/// Shows the scan, the score drawn over it, or both. The score is there
/// once the notes have been read into the bars.
function showBlend() {
  $("blend").hidden = step !== "notes";
  const amount = step === "notes" ? blend : 0;
  const pages = $("pages");
  pages.style.setProperty("--scan", String(Math.min(1, 2 * (1 - amount))));
  pages.style.setProperty("--rendered", String(Math.min(1, 2 * amount)));
  pages.classList.toggle("only-rendered", amount === 1);
  $<HTMLInputElement>("blend-amount").value = String(Math.round(100 * blend));
  $("blend-scan").ariaPressed = String(blend === 0);
  $("blend-rendered").ariaPressed = String(blend === 1);
}

function setBlend(amount: number) {
  const showed = blend > 0;
  blend = amount;
  showBlend();
  // While it shows, changes to the score are what has it drawn again.
  if (showed !== amount > 0) renderScore();
}

/// The measure after this one, if it goes on on the same line.
function nextOnLine(measures: Measure[], i: number): Measure | null {
  const next = measures[i + 1];
  return next?.location && !next.new_system && next.location.page === measures[i].location?.page ? next : null;
}

/// Where a measure's music goes on its page. Its box ends where the next
/// one on its line starts: with a wide barline, there are some columns
/// between the two.
function placeOfMeasure(measures: Measure[], i: number): PlacedBox {
  const { page, bounds } = measures[i].location!;
  const box: PlacedBox = { ...bounds, head: null };
  const staff = box.y1 - box.y0;
  const next = nextOnLine(measures, i);
  if (next) {
    const gap = next.location!.bounds.x0 - box.x1;
    if (gap > 0 && gap < staff) box.x1 += gap - 1;
  }
  if (i === 0 || measures[i].new_system) {
    // Room for a clef at least.
    const start = staffStart(page, bounds);
    if (box.x0 - start > staff) box.head = start;
  }
  return box;
}

/// Where the staff with a line's first bar starts on the page, by its
/// staff lines going on to the left of the bar's box.
function staffStart(page: number, { x0, y0, y1 }: Bounds): number {
  const id = [page, x0, y0, y1].join();
  let start = staffStarts.get(id);
  if (start === undefined) {
    const space = (y1 - y0) / 4;
    const { data, width } = pixels(page, 0, x0, y0 - 2, y1 + 3);
    const dark = (x: number, line: number) =>
      [0, 1, 2, 3, 4].some((d) => data[4 * ((Math.round(line * space) + d) * width + x)] < 128);
    start = x0;
    // Over gaps in the lines narrower than a space.
    for (let x = x0 - 1; x >= 0 && start - x <= space; x--) {
      if ([0, 1, 2, 3, 4].filter((line) => dark(x, line)).length >= 4) start = x;
    }
    staffStarts.set(id, start);
  }
  return start;
}
const staffStarts = new Map<string, number>();

/// Finds the measure on staff `k` of a line's bar: its id and its place.
type FindMeasure = (line: SystemBars, bar: Bar, k: number) => [string, PlacedBox] | null;

function measuresIn(boxes: Map<string, PlacedBox>): FindMeasure {
  const at = new Map<string, [string, PlacedBox]>();
  for (const [id, box] of boxes) {
    const [p, i] = id.split("/").map(Number);
    const { x0, y0 } = doc!.session.parts[p].measures[i].location!.bounds;
    at.set([p, x0, y0].join(), [id, box]);
  }
  return (line, bar, k) => at.get([partsOf(line)[k], columnsOn(bar, k)[0], line.staves[k][0]].join()) ?? null;
}

/// The endings (voltas) on a page: a piece for each line one is on, over
/// its top staff.
function endingsOn(page: number, find: FindMeasure): PlacedEnding[] {
  const all = allBars(doc!.structure);
  return endings(doc!.structure).flatMap(({ from, to, numbers, hook }) => {
    const lines = new Map<number, string[]>();
    for (const [i, j] of all.slice(from, to + 1)) {
      const line = doc!.structure.systems[i];
      const found = line.page === page && find(line, line.bars[j], 0);
      if (found) lines.set(i, [...(lines.get(i) ?? []), found[0]]);
    }
    return [...lines].map(([line, bars]) => ({
      line,
      bars,
      text: line === all[from][0] ? endingName(numbers) : null,
      hook: hook && line === all[to][0],
    }));
  });
}

/// The lines on a page with several staves: the staves, from where each
/// starts, and the measures on them, by their ids. Their
/// places are made to line up.
function systemsOn(page: number, find: FindMeasure): PlacedSystem[] {
  return doc!.structure.systems
    .filter((line) => line.page === page && line.staves.length > 1)
    .map((line) => {
      const placed = line.bars.map((bar) => line.staves.map((_, k) => find(line, bar, k)));
      const start = alignStaves(placed.map((staves) => staves.map((found) => found?.[1] ?? null)));
      return {
        staves: line.staves.map(([y0, y1]) => ({ x0: start ?? line.bars[0]?.x0 ?? 0, y0, y1 })),
        bars: placed.map((staves) => staves.map((found) => found?.[0] ?? null)),
      };
    });
}

let scoreTimer = 0;
/// Draws the score over the scan, if it shows, or what has changed in it:
/// once, after all the changes being made.
function renderScore() {
  clearTimeout(scoreTimer);
  scoreTimer = window.setTimeout(() => {
    if (!doc || step !== "notes" || blend === 0) {
      drawPages([]);
      return;
    }
    // It is on the first page with music.
    const first = Math.min(...doc.structure.systems.map((s) => s.page));
    const boxesOn = (page: number) =>
      new Map(
        doc!.session.parts.flatMap((part, p) =>
          part.measures.flatMap((m, i): [string, PlacedBox][] =>
            m.location?.page === page ? [[`${p}/${i}`, placeOfMeasure(part.measures, i)]] : [],
          ),
        ),
      );
    const all = doc.pages.map((_, i) => boxesOn(i));
    const placed = doc.pages.map(({ width, height }, i) => ({
      element: pageElement(i),
      width,
      height,
      heading: (i === first && doc!.session.heading?.lines) || [],
      systems: systemsOn(i, measuresIn(all[i])),
      endings: endingsOn(i, measuresIn(all[i])),
      bars: doc!.session.parts.flatMap((part, p) =>
        part.measures.flatMap((m, measure) =>
          m.location?.page === i
            ? [
                {
                  id: `${p}/${measure}`,
                  box: all[i].get(`${p}/${measure}`)!,
                  next: nextOnLine(part.measures, measure) ? `${p}/${measure + 1}` : null,
                  music: () => invoke<PlacedSnippet>("placed_musicxml", { part: p, measure }),
                },
              ]
            : [],
        ),
      ),
    }));
    drawPages(placed);
  });
}

/// The bars playing the same music as the current one, itself among
/// them.
function groupOfCurrent(): Set<number> {
  if (!current) return new Set();
  const [p] = current;
  const source = sourceOf(current);
  return new Set(doc!.session.parts[p].measures.map((_, m) => m).filter((m) => sourceOf([p, m]) === source));
}

/// Checked, itself or by the bar whose music it plays.
const isDone = (k: Key) => !isFlagged(k) && (measureAt(k).reviewed || measureAt([k[0], sourceOf(k)]).reviewed);

/// Highlights the bars. The fill says how far a bar is: orange to check,
/// green checked. The outline, always blue, is about the selected bar:
/// it, the bars playing the same, and (dashed) those that look like it.
/// The related ones are numbered and say which they are.
function updateBoxes() {
  const group = groupOfCurrent();
  const related = group.size + lookalikesOfCurrent.length > 1;
  document.querySelectorAll<HTMLElement>(".box:not(.bar-box)").forEach((box) => {
    const [p, i] = box.dataset.key!.split("/").map(Number);
    const several = writingBars.length > 1;
    const inRun = several && current?.[0] === p && writingBars.some((b) => b.measure === i);
    const isCurrent = several ? inRun : same(current, [p, i]);
    const here = !!current && current[0] === p;
    const linked = here && !isCurrent && group.has(i);
    const lookalike = here && lookalikesOfCurrent.includes(i);
    const [toCheck, done] = [isFlagged([p, i]), isDone([p, i])];
    box.classList.toggle("flagged", toCheck);
    box.classList.toggle("reviewed", done);
    box.classList.toggle("current", isCurrent);
    box.classList.toggle("active", inRun && writingBars.some((b) => b.measure === i && b.draft === draft));
    box.classList.toggle("linked", linked);
    box.classList.toggle("lookalike", lookalike);
    box.querySelectorAll(".bar-number, .relation").forEach((n) => n.remove());
    const n = barNumbers[p][i];
    if (related && (isCurrent || linked || lookalike)) box.append(el("span", { className: "bar-number" }, String(n)));
    if (linked || lookalike) box.append(el("span", { className: "relation" }, linked ? "same" : "similar"));
    const to = sourceOf([p, i]);
    const why = [
      toCheck ? "to check" : done ? "checked" : "",
      to !== i ? `plays the same as bar ${barNumbers[p][to]}${measureAt([p, i]).auto_linked ? " (linked automatically)" : ""}` : "",
      lookalike ? `looks like bar ${barNumbers[p][current![1]]}` : "",
    ].filter(Boolean);
    box.title = `Bar ${n}${why.length ? `: ${why.join(", ")}` : ""}`;
  });
  updateLegend();
}

/// What the highlights on the page mean: those there are.
function updateLegend() {
  const kinds: [string, string][] = [
    ["flagged", "To check"],
    ["reviewed", "Checked"],
    ["current", step === "bars" && selected !== "bar" ? "The bar shown" : "Selected"],
    ["linked", "Plays the same as the selected bar"],
    ["lookalike", "Looks similar to it"],
    ["differs", "Unlike the other parts"],
    ["missed", "Not read"],
    ["whole-line", selected === "line" ? "Selected line" : "Its line, all staves"],
    ["own-staff", selected === "staff" ? "Selected staff" : "Its staff"],
  ];
  $("legend").replaceChildren(
    ...kinds
      .filter(([kind]) => $("pages").querySelector(`.box.${kind}, .line-mark.${kind}, .${kind}.missed`))
      .map(([kind, label]) => el("span", { className: "legend-item" }, el("i", { className: `swatch ${kind}` }), label)),
  );
}

function updateStatus(compare = true) {
  const status = $("status");
  if (!doc || !$("loading").hidden) {
    status.textContent = "";
    return;
  }
  if (compare) partsChanged();
  updateSteps();
  $("to-export").hidden = step !== "notes";
  $("bars-done").hidden = step !== "bars";
  $("add-line").hidden = step !== "bars";
  if (step === "bars") {
    const total = barCount(bars);
    const unsure = allBars(bars).filter((k) => barAt(bars, k).flags.length > 0).length;
    const lines = bars.systems.length;
    const left = missedText(missed.all());
    // First, as a narrow window cuts the rest off.
    status.textContent = `${left ? `${left} not read · ` : ""}${total} bar${total === 1 ? "" : "s"} on ${lines} line${lines === 1 ? "" : "s"}${unsure ? ` · ${unsure} unsure` : ""}${differences.length ? ` · ${differences.length} unlike the other parts` : ""}`;
    ($("prev") as HTMLButtonElement).disabled = !unsureBar(-1);
    ($("next") as HTMLButtonElement).disabled = !unsureBar(1);
    return;
  }
  const all = allMeasures();
  const done = all.filter(isDone).length;
  status.textContent =
    done === all.length
      ? "All bars checked"
      : `${done} of ${all.length} bars checked${flagged.length ? ` · ${flagged.length} unsure` : ""}`;
  ($("prev") as HTMLButtonElement).disabled = !neighbour(-1);
  ($("next") as HTMLButtonElement).disabled = !neighbour(1);
}

/// The notes have been read into the bars as they are now.
const notesRead = () => doc!.bars_checked && !barsChanged;

/// Which step this is, in the header.
function updateSteps() {
  const at = $("export").hidden ? step : "export";
  for (const s of ["bars", "notes", "export"] as const) {
    const button = $<HTMLButtonElement>(`step-${s}`);
    if (s === at) button.setAttribute("aria-current", "step");
    else button.removeAttribute("aria-current");
  }
  // The notes are always seen before they're exported.
  const early = at === "bars" && !notesRead();
  const button = $<HTMLButtonElement>("step-export");
  button.disabled = early;
  button.title = early ? "Check the notes first" : "Save the score, or open it in MuseScore";
}

/// To the notes step, from either of the others, where it was left.
async function goToNotes() {
  if (step === "bars") await confirmBars();
  else if ($("review").hidden) show("review");
}

/// To the bars step, from either of the others.
function goToBars() {
  if (step === "bars" && !$("review").hidden) return;
  const at = current;
  enterBars();
  leftAt = at;
}

/// To the export, from either of the others.
async function goToExport() {
  if (!$("export").hidden) return;
  if (step === "bars") {
    if (!notesRead()) return;
    enterNotes(leftAt);
  }
  await showExport();
}

// ---- One measure ----

function select(key: Key) {
  clearTimeout(peekTimer);
  peekedFrom = null;
  closeEditor();
  setPicking(null);
  lookalikesOfCurrent = [];
  current = key;
  updateBoxes();
  showMeasure(key);
  updateStatus();
  const box = document.querySelector<HTMLElement>(`.box[data-key="${key[0]}/${key[1]}"]`);
  box?.scrollIntoView({ block: "center", behavior: "smooth" });
}

function showMeasure(key: Key | null) {
  $("panel-empty").hidden = key !== null;
  $("panel-measure").hidden = key === null;
  $("notes-sure").hidden = flagged.length > 0;
  $("notes-unsure").hidden = flagged.length === 0;
  if (!key) return;
  const [p, i] = key;
  const m = measureAt(key);
  const parts = doc!.session.parts;
  const bar = barNumbers[p][i];
  $("measure-title").textContent =
    m.count > 1 ? `Bars ${bar}–${bar + m.count - 1}` : `Bar ${bar}`;
  const where = [
    parts.length > 1 ? partNames(bars)[p] : "",
    m.location ? `page ${m.location.page + 1}` : "not found on the page",
  ];
  $("measure-where").textContent = where.filter(Boolean).join(" · ");

  const reasons = [...m.flags, ...m.readings[m.chosen].flags];
  $("reasons").replaceChildren(
    ...(m.reviewed
      ? [el("li", { className: "done" }, "Checked by you")]
      : reasons.length
        ? [...new Set(reasons)].map((f) => el("li", {}, reason(f)))
        : [el("li", { className: "ok" }, "Looks fine")]),
  );
  drawCrop(m);
  showMeasureSignatures(key);
  showMarkings(key);

  // Playing another bar's music: that's all there is to it.
  const to = sourceOf(key);
  $("choose").hidden = to !== i;
  showSameBars(key);
  if (to !== i) {
    $("readings").replaceChildren();
    return;
  }
  showReadings(key);
}

/// A measure's readings in the order they're listed and numbered: one
/// written by hand first, then as recognition ranks them.
function listed(m: Measure): number[] {
  const all = m.readings.map((_, i) => i);
  return [...all.filter((i) => m.readings[i].by_hand), ...all.filter((i) => !m.readings[i].by_hand)];
}

/// How many times wider than high a bar is that gets a row of its own.
const LONG_BAR = 4.5;

function showReadings(key: Key) {
  const m = measureAt(key);
  $("readings").replaceChildren(
    ...listed(m).map((ri, place) => {
      const r = m.readings[ri];
      const picked = m.reviewed && m.chosen === ri;
      const empty = r.voices.length === 0;
      const hint = r.by_hand
        ? "written by you"
        : [empty ? "empty bar" : ri === 0 ? "likeliest" : "", ...r.flags.map(reason)].filter(Boolean).join(" · ");
      const label = el(
        "div",
        { className: "reading-label" },
        el("span", { className: "key" }, empty && !r.by_hand ? "0" : String(place + 1)),
        el("span", { className: "hint", title: hint }, hint),
      );
      if (picked) label.append(el("span", { className: "tick", title: "Picked" }, "✓"));
      const music = el("div", { className: "notation" }, "Drawing…");
      const button = el("button", { className: `reading${picked ? " chosen" : ""}` }, label, music);
      button.addEventListener("click", () => choose(key, ri));
      renderReading(key, ri).then(
        (svg) => {
          if (!same(current, key)) return;
          music.innerHTML = svg;
          // A long bar would be too small to read in half the width.
          const box = music.querySelector("svg")?.viewBox.baseVal;
          if (box) button.parentElement?.classList.toggle("wide", box.width > LONG_BAR * box.height);
        },
        (e) => (music.textContent = `Couldn't draw this reading (${e})`),
      );
      return el("li", {}, button);
    }),
  );
}

/// Draws the readings listed again after a change to what's around their
/// notes; each picture stays until the new one is there.
function redrawReadings(key: Key) {
  const boxes = $("readings").querySelectorAll<HTMLElement>(".notation");
  listed(measureAt(key)).forEach((ri, place) => {
    const drawn = renderReading(key, ri);
    drawn.then(
      (svg) => {
        // Unless there's been another change, or another bar, since.
        if (notation.get(`${key.join("/")}/${ri}`) === drawn && boxes[place].isConnected) boxes[place].innerHTML = svg;
      },
      () => {},
    );
  });
}

function renderReading([p, i]: Key, r: number): Promise<string> {
  const id = `${p}/${i}/${r}`;
  let svg = notation.get(id);
  if (!svg) {
    svg = invoke<Snippet>("reading_musicxml", { part: p, measure: i, reading: r }).then(renderSnippet);
    notation.set(id, svg);
    svg.catch(() => notation.delete(id));
  }
  return svg;
}

function drawCrop(m: Measure) {
  const canvas = $<HTMLCanvasElement>("crop");
  canvas.style.maxHeight = "";
  const ctx = canvas.getContext("2d")!;
  if (!m.location) {
    canvas.width = 400;
    canvas.height = 60;
    ctx.fillStyle = "#fff";
    ctx.fillRect(0, 0, 400, 60);
    ctx.fillStyle = "#8a8f9c";
    ctx.font = "14px system-ui";
    ctx.fillText("This bar wasn't found on this staff.", 16, 36);
    return;
  }
  const b = m.location.bounds;
  drawPagePart(canvas, m.location.page, b, b.y1 - b.y0);
}

/// Part of a page onto `canvas`: the box `b`, with room for ledger lines
/// above and below (by the height of a staff) and a little either side.
function drawPagePart(canvas: HTMLCanvasElement, page: number, b: Bounds, staff: number) {
  const ctx = canvas.getContext("2d")!;
  const img = pageImages[page];
  const x0 = Math.max(0, b.x0 - staff * 0.4);
  const x1 = Math.min(img.naturalWidth, b.x1 + staff * 0.4);
  const y0 = Math.max(0, b.y0 - staff * 1.1);
  const y1 = Math.min(img.naturalHeight, b.y1 + staff * 1.1);
  canvas.width = x1 - x0;
  canvas.height = y1 - y0;
  ctx.drawImage(img, x0, y0, x1 - x0, y1 - y0, 0, 0, x1 - x0, y1 - y0);
}

async function choose(key: Key, reading: number) {
  try {
    flagged = await invoke<Key[]>("choose", { part: key[0], measure: key[1], reading });
  } catch (e) {
    toast(`Couldn't take that reading: ${e}`);
    return;
  }
  const m = measureAt(key);
  m.chosen = reading;
  m.reviewed = true;
  markChanged();
  onward();
}

const allMeasures = (): Key[] => doc!.session.parts.flatMap((part, p) => part.measures.map((_, i): Key => [p, i]));

/// The bars not settled yet, flagged or not: recognition can be wrong
/// without knowing it. A bar playing another's music is settled with that
/// one, unless it's flagged itself.
function unresolved(): Key[] {
  return doc!.session.parts.flatMap((part, p) =>
    part.measures
      .map((_, i): Key => [p, i])
      .filter((k) => isFlagged(k) || (!measureAt(k).reviewed && sourceOf(k) === k[1])),
  );
}

/// After a choice: the next unresolved bar, from the start again after
/// the last. With none left, stays on the bar.
function onward() {
  const open = unresolved();
  const next = neighbour(1, open) ?? open[0] ?? current;
  if (next) select(next);
}

/// The next (+1) or previous (-1) of `among` from the current one, in
/// page order. Unless given, those are the flagged bars, or once there
/// are none, the others not settled yet.
function neighbour(direction: 1 | -1, among: Key[] = flagged.length ? flagged : unresolved()): Key | null {
  if (among.length === 0) return null;
  if (!current) return direction === 1 ? among[0] : null;
  const after = (a: Key, b: Key) => a[0] > b[0] || (a[0] === b[0] && a[1] > b[1]);
  const candidates = direction === 1
    ? among.filter((k) => after(k, current!))
    : among.filter((k) => after(current!, k)).reverse();
  return candidates[0] ?? null;
}

// ---- The bars step ----

const BAR_REASONS: Record<string, string> = {
  missing_measure: "Not found on every staff",
  uncertain_barline: "Barlines unclear",
  multi_rest_count: "Unsure how many bars' rest",
  disputed_time: "Time signature unclear",
};

function enterBars() {
  setPicking(null);
  step = "bars";
  setDrawing(false);
  closeEditor();
  current = null;
  currentBar = null;
  splitting = false;
  $("panel-empty").hidden = true;
  $("panel-measure").hidden = true;
  show("review");
  renderOverlay();
  showBar(null);
}

const sameBar = (a: BarKey | null, b: BarKey | null) => !!a && !!b && a[0] === b[0] && a[1] === b[1];

/// Where a line's bars are on its page: across all its staves.
function lineBounds(system: number, bar: Bar): Bounds {
  const staves = bars.systems[system].staves;
  return { x0: bar.x0, x1: bar.x1, y0: staves[0][0], y1: staves[staves.length - 1][1] };
}

function renderBarBoxes() {
  const numbers = numberBars(bars);
  const over = endings(bars);
  // Among all lines' bars.
  let at = 0;
  bars.systems.forEach((system, i) => {
    const size = doc!.pages[system.page];
    const pad = margin(system);
    renderLineHandles(i);
    renderBracket(i);
    renderLineTab(i);
    renderOwnBarlines(i);
    system.bars.forEach((bar, j) => {
      const b = lineBounds(i, bar);
      const box = el("div", { className: "box bar-box" });
      Object.assign(box.style, {
        left: `${(b.x0 / size.width) * 100}%`,
        width: `${((b.x1 - b.x0 + 1) / size.width) * 100}%`,
        top: `${((b.y0 - pad) / size.height) * 100}%`,
        height: `${((b.y1 - b.y0 + 1 + 2 * pad) / size.height) * 100}%`,
      });
      box.dataset.key = `${i}/${j}`;
      const n = numbers[i][j];
      const label = span(bar) > 1 ? `${n}–${n + span(bar) - 1}` : String(n);
      const number = el("span", { className: "bar-number" }, label);
      const signs = signatures(bar, partsOf(system));
      if (signs) number.append(el("span", { className: "signatures" }, signs));
      box.append(number);
      // Its barlines: at a line break, a repeat's end is drawn at the end
      // of the line and its start at the start of the next.
      const last = j + 1 === system.bars.length;
      let closing = barlineAfter(bars, [i, j]);
      if (last) closing = closing === "repeat_both" ? "repeat_end" : closing === "repeat_start" ? "regular" : closing;
      if (closing !== "regular") box.append(barlineMark("end", closing));
      if (j === 0 && bar.structure.repeat_start) box.append(barlineMark("start", "repeat_start"));
      const ending = over.find((e) => e.from <= at && at <= e.to);
      if (ending) box.append(endingMark(ending, at));
      at++;
      box.addEventListener("click", (e) => clickBar([i, j], e));
      box.addEventListener("mousemove", (e) => moveGuide([i, j], e));
      box.addEventListener("mouseleave", () => ($("pages").querySelector<HTMLElement>(".split-guide")?.remove()));
      pageElement(system.page).append(box);

      // Its barlines, to drag: the one closing it (between it and the
      // next bar, or ending the line), and the line's first.
      const next = system.bars[j + 1];
      const edges: ["start" | "end", number][] = [["end", next ? next.x0 : bar.x1]];
      if (j === 0) edges.push(["start", bar.x0]);
      for (const [edge, x] of edges) {
        const handle = el("div", { className: "barline-handle", title: "Drag to move this barline" });
        handle.dataset.key = `${i}/${j}`;
        handle.dataset.edge = edge;
        Object.assign(handle.style, {
          left: `${(x / size.width) * 100}%`,
          top: box.style.top,
          height: box.style.height,
        });
        handle.addEventListener("mousedown", (e) => dragBarline([i, j], edge, e));
        pageElement(system.page).append(handle);
      }
    });
  });
  updateBarBoxes();
}

/// Puts an element over rows `y0` to `y1` of a line's bars.
function overLine(mark: HTMLElement, line: number, y0: number, y1: number) {
  const system = bars.systems[line];
  const size = doc!.pages[system.page];
  const [x0, x1] = [system.bars[0].x0, system.bars[system.bars.length - 1].x1];
  Object.assign(mark.style, {
    left: `${(x0 / size.width) * 100}%`,
    width: `${((x1 - x0 + 1) / size.width) * 100}%`,
    top: `${(y0 / size.height) * 100}%`,
    height: `${((y1 - y0 + 1) / size.height) * 100}%`,
  });
  // Under the bars, whose numbers stay readable.
  const page = pageElement(system.page);
  page.insertBefore(mark, page.querySelector(".box"));
}

/// A bracket down the left of a line with several staves: they are played
/// together.
function renderBracket(line: number) {
  const system = bars.systems[line];
  if (system.staves.length < 2 || system.bars.length === 0) return;
  const bracket = el("div", { className: "bracket" });
  overLine(bracket, line, system.staves[0][0], system.staves[system.staves.length - 1][1]);
}

/// The place to click for the whole line, left of it.
function renderLineTab(line: number) {
  const system = bars.systems[line];
  if (system.bars.length === 0) return;
  const tab = el("button", { className: "line-tab", title: "Select the whole line", ariaLabel: "Select the whole line", tabIndex: -1 });
  tab.addEventListener("click", () => selectLine(line));
  const over = el("div", { className: "line-side" }, tab);
  overLine(over, line, system.staves[0][0], system.staves[system.staves.length - 1][1]);
}

/// Where a staff has the barline closing bar `j` of a line, or the one
/// opening it.
function barlineOn(system: SystemBars, j: number, edge: "start" | "end", staff: number): number {
  const next = system.bars[j + 1];
  if (edge === "start") return columnsOn(system.bars[j], staff)[0];
  return next ? columnsOn(next, staff)[0] : columnsOn(system.bars[j], staff)[1];
}

/// Puts an element over a barline on one staff.
function staffBarline(className: string, line: number, j: number, edge: "start" | "end", staff: number) {
  const system = bars.systems[line];
  const size = doc!.pages[system.page];
  const [y0, y1] = system.staves[staff];
  const mark = el("div", { className });
  Object.assign(mark.style, {
    left: `${(barlineOn(system, j, edge, staff) / size.width) * 100}%`,
    top: `${(y0 / size.height) * 100}%`,
    height: `${((y1 - y0 + 1) / size.height) * 100}%`,
  });
  pageElement(system.page).append(mark);
  return mark;
}

/// Shows the barlines that aren't where the line's are.
function renderOwnBarlines(line: number) {
  const system = bars.systems[line];
  system.bars.forEach((bar, j) => {
    const next = system.bars[j + 1];
    system.staves.forEach((_, k) => {
      if (barlineOn(system, j, "end", k) !== (next ? next.x0 : bar.x1)) staffBarline("own-barline", line, j, "end", k);
      if (j === 0 && columnsOn(bar, k)[0] !== bar.x0) staffBarline("own-barline", line, j, "start", k);
    });
  });
}

/// Marks the selected bar's line, and on it each staff, with the key it is
/// in at that bar: the staves of a line can be in different ones.
function markLine() {
  document.querySelectorAll(".line-mark").forEach((mark) => mark.remove());
  const system = currentBar && bars.systems[currentBar[0]];
  if (!currentBar || !system || system.bars.length === 0) return;
  const [line] = currentBar;
  const count = system.staves.length;
  if (count > 1) {
    const { keys } = inForce(bars, currentBar);
    const parts = partsOf(system);
    const names = partNames(bars);
    system.staves.forEach(([y0, y1], k) => {
      // As far as halfway to the next staff.
      const gaps = [system.staves[k - 1] && y0 - system.staves[k - 1][1], system.staves[k + 1] && system.staves[k + 1][0] - y1];
      const pad = Math.max(0, Math.min(margin(system), ...gaps.filter((g) => g !== undefined).map((g) => g / 2 - 1)));
      const name = el("span", { className: "staff-name", title: `${names[parts[k]]}: select this staff` }, el("span", {}, names[parts[k]]), el("b", {}, keySign(keys[parts[k]] ?? 0)));
      name.addEventListener("click", () => selectStaff(k));
      // As wide as there is room for on the page, left of the line.
      const [x0, x1] = [system.bars[0].x0, system.bars[system.bars.length - 1].x1];
      name.style.maxWidth = `max(48px, calc(${(x0 / (x1 - x0 + 1)) * 100}% - 24px))`;
      const strip = el("div", { className: `line-mark staff-mark${k === currentStaff ? " own-staff" : ""}` }, name);
      overLine(strip, line, y0 - pad, y1 + pad);
    });
  }
  overLine(el("div", { className: "line-mark whole-line" }), line, ...lineEdges(system));
  if (count < 2) return;
  // The selected staff's own barlines, to drag apart from the others'.
  system.bars.forEach((_, j) => {
    for (const edge of j === 0 ? (["end", "start"] as const) : (["end"] as const)) {
      const handle = staffBarline("line-mark staff-barline", line, j, edge, currentStaff);
      handle.title = "Drag to move this barline on this staff only";
      handle.addEventListener("mousedown", (e) => dragBarline([line, j], edge, e, currentStaff));
    }
  });
}

/// Handles along the top and bottom of a line, to drag for its height.
function renderLineHandles(line: number) {
  const system = bars.systems[line];
  if (system.bars.length === 0) return;
  const size = doc!.pages[system.page];
  const [x0, x1] = [system.bars[0].x0, system.bars[system.bars.length - 1].x1];
  lineEdges(system).forEach((y, k) => {
    const edge = k === 0 ? "top" : "bottom";
    const handle = el("div", { className: `line-handle ${edge}`, title: "Drag to make this line taller or shorter" });
    handle.dataset.line = String(line);
    Object.assign(handle.style, {
      left: `${(x0 / size.width) * 100}%`,
      width: `${((x1 - x0 + 1) / size.width) * 100}%`,
      top: `${(y / size.height) * 100}%`,
    });
    handle.addEventListener("mousedown", (e) => dragLineEdge(line, edge, e));
    pageElement(system.page).append(handle);
  });
}

/// Drags the top or bottom of a line, its other edge staying where it
/// is. A click that doesn't move it is on the bar there.
function dragLineEdge(line: number, edge: "top" | "bottom", e: MouseEvent) {
  if (e.button !== 0) return;
  e.preventDefault();
  e.stopPropagation();
  const system = bars.systems[line];
  const before: SystemBars = { ...system, staves: system.staves };
  const [top, bottom] = lineEdges(before);
  const least = 16 * system.staves.length;
  const start = pageY(system.page, e);
  let moved = false;
  document.body.classList.add("dragging-line");
  const move = (ev: MouseEvent) => {
    const by = pageY(system.page, ev) - start;
    if (!moved && by === 0) return;
    moved = true;
    system.staves =
      edge === "top"
        ? stretched(before, Math.max(0, Math.min(bottom - least, top + by)), bottom)
        : stretched(before, top, Math.min(doc!.pages[system.page].height - 1, Math.max(top + least, bottom + by)));
    renderOverlay();
  };
  const up = (ev: MouseEvent) => {
    document.removeEventListener("mousemove", move);
    document.removeEventListener("mouseup", up);
    document.body.classList.remove("dragging-line");
    if (moved) {
      changed();
      return;
    }
    const x = pageX(system.page, ev);
    const at = system.bars.findIndex((bar) => x <= bar.x1);
    clickBar([line, at < 0 ? system.bars.length - 1 : at], ev);
  };
  document.addEventListener("mousemove", move);
  document.addEventListener("mouseup", up);
}

/// An ending's bracket over the bar at `at`, as far as it goes there.
function endingMark(ending: Ending, at: number) {
  const { from, to, numbers, hook } = ending;
  const mark = el("span", { className: "ending", title: `Ending ${endingName(numbers)}` });
  mark.classList.toggle("from", at === from);
  mark.classList.toggle("hook", at === to && hook);
  if (at === from) mark.append(endingName(numbers));
  return mark;
}

/// "1." or "1. 2.", as printed.
const endingName = (numbers: string) => endingNumbers(numbers)?.replace(/(\d+),?/g, "$1.") ?? numbers;

/// What there is to set of the ending over a bar: its number, and how far
/// it goes. With none there, a number starts one.
function showEnding(key: BarKey) {
  const all = allBars(bars);
  const at = all.findIndex((k) => sameBar(k, key));
  const ending = endingAt(bars, at);
  const own = ending ? endingNumbers(ending.numbers) ?? ending.numbers : null;
  const usual = ["1", "2", "3", "4"];
  const button = (label: string, title: string, on: boolean, use: () => void) => {
    const b = el("button", { className: on ? "on" : "", title }, label);
    b.addEventListener("click", () => changeBar(use));
    return b;
  };
  const other = el("input", {
    type: "text",
    ariaLabel: "Other numbers",
    title: "Other numbers, such as 1, 2",
    placeholder: "1, 2…",
    value: own && !usual.includes(own) ? own : "",
  });
  other.addEventListener("change", () => {
    const numbers = endingNumbers(other.value);
    if (numbers) changeBar(() => setEnding(bars, at, numbers));
    else {
      if (other.value.trim()) toast(`“${other.value}” isn't an ending's number: write it like 1 or 1, 2.`);
      showEnding(key);
    }
  });
  const rows: HTMLElement[] = [
    button("None", ending ? "Remove this ending" : "No ending here", !ending, () => dropEnding(bars, at)),
    ...usual.map((n) => button(`${n}.`, ending ? `Make it ending ${n}` : `Start ending ${n} here`, own === n, () => setEnding(bars, at, n))),
    other,
  ];
  if (ending) {
    const numbers = numberBars(bars);
    const nameOf = (k: number) => {
      const bar = barAt(bars, all[k]);
      return `bar ${numbers[all[k][0]][all[k][1]] + span(bar) - 1}`;
    };
    // As far as the next ending; two lines of music or so.
    const next = endings(bars).find((e) => e.from > ending.from);
    const last = Math.min((next?.from ?? all.length) - 1, Math.max(ending.from + 12, ending.to));
    const until = el(
      "select",
      { ariaLabel: "Bar the ending goes to", title: "Bar the ending goes to" },
      ...Array.from({ length: last - ending.from + 1 }, (_, n) =>
        option(String(ending.from + n), nameOf(ending.from + n), ending.from + n === ending.to),
      ),
    );
    until.addEventListener("change", () => {
      const to = Number(until.value);
      changeBar(() => endEnding(bars, at, to, ending.hook));
      // This bar is out of it now: the ending is still what's being set.
      if (to < at) selectBar(all[to]);
    });
    const closed = el("input", { type: "checkbox", checked: ending.hook });
    closed.addEventListener("change", () => changeBar(() => endEnding(bars, at, ending.to, closed.checked)));
    const [i, j] = all[ending.from];
    rows.push(
      el(
        "div",
        { className: "ending-extent" },
        `From bar ${numbers[i][j]} to`,
        until,
        el("label", { className: "check", title: "The bracket's end has a hook down, as before a repeat" }, closed, "Closed"),
      ),
    );
    if (at > ending.from) {
      const n = nextNumber(ending.numbers);
      rows.push(button(`Start ${n}. here`, "End this ending at the bar before, and start the next one here", false, () => setEnding(bars, at, n, true)));
    }
  }
  $("ending").replaceChildren(...rows);
}

function barlineMark(side: "start" | "end", kind: string) {
  const name = BARLINES.find(([k]) => k === kind)?.[1] ?? kind;
  return el("span", { className: `mark ${side} ${kind}`, title: `${name} barline` });
}

/// Drags a barline of a bar sideways, between its neighbours: the one
/// closing it, or (`start`, for a line's first bar) the one opening the
/// line. A click that doesn't move it selects the bar.
/// With `staff`, only on that one.
function dragBarline(key: BarKey, edge: "start" | "end", e: MouseEvent, staff?: number) {
  if (e.button !== 0) return;
  e.preventDefault();
  e.stopPropagation();
  const system = bars.systems[key[0]];
  const bar = system.bars[key[1]];
  const next = edge === "end" ? system.bars[key[1] + 1] : undefined;
  let moved = false;
  document.body.classList.add("dragging-barline");
  const move = (ev: MouseEvent) => {
    moved = true;
    moveBarline(system, key[1], edge, pageX(system.page, ev), doc!.pages[system.page].width, staff);
    renderOverlay();
  };
  const up = () => {
    document.removeEventListener("mousemove", move);
    document.removeEventListener("mouseup", up);
    document.body.classList.remove("dragging-barline");
    if (!moved) {
      selectBar(key);
      return;
    }
    bar.flags = [];
    if (next) next.flags = [];
    currentBar = key;
    selected = "bar";
    changed();
  };
  document.addEventListener("mousemove", move);
  document.addEventListener("mouseup", up);
}

function updateBarBoxes() {
  $("pages").dataset.selected = currentBar ? selected : "";
  document.querySelectorAll<HTMLElement>(".bar-box").forEach((box) => {
    const [i, j] = box.dataset.key!.split("/").map(Number);
    box.classList.toggle("flagged", barAt(bars, [i, j]).flags.length > 0);
    box.classList.toggle("current", sameBar(currentBar, [i, j]));
    box.classList.toggle("differs", differencesAt([i, j]).length > 0);
    box.classList.toggle("splitting", splitting && sameBar(currentBar, [i, j]));
  });
  markLine();
  updateLegend();
}

/// The page column under the pointer.
function pageX(page: number, e: MouseEvent): number {
  const rect = pageElement(page).getBoundingClientRect();
  return Math.round(((e.clientX - rect.left) / rect.width) * doc!.pages[page].width);
}

/// The page row under the pointer.
function pageY(page: number, e: MouseEvent): number {
  const rect = pageElement(page).getBoundingClientRect();
  return Math.round(((e.clientY - rect.top) / rect.height) * doc!.pages[page].height);
}

function clickBar(key: BarKey, e: MouseEvent) {
  if (splitting && sameBar(currentBar, key)) {
    const page = bars.systems[key[0]].page;
    const second = split(bars, key, pageX(page, e));
    if (second) {
      splitting = false;
      changed();
    }
    return;
  }
  // The staff nearest the pointer.
  const { page, staves } = bars.systems[key[0]];
  const y = pageY(page, e);
  const off = ([a, b]: [number, number]) => Math.max(a - y, y - b);
  currentStaff = staves.reduce((best, staff, k) => (off(staff) < off(staves[best]) ? k : best), 0);
  selectBar(key);
}

/// While adding a barline, a line where it would go.
function moveGuide(key: BarKey, e: MouseEvent) {
  if (!splitting || !sameBar(currentBar, key)) return;
  const system = bars.systems[key[0]];
  const page = pageElement(system.page);
  let guide = page.querySelector<HTMLElement>(".split-guide");
  if (!guide) {
    guide = el("div", { className: "split-guide" });
    page.append(guide);
  }
  const size = doc!.pages[system.page];
  const b = lineBounds(key[0], barAt(bars, key));
  const pad = margin(system);
  Object.assign(guide.style, {
    left: `${(pageX(system.page, e) / size.width) * 100}%`,
    top: `${((b.y0 - pad) / size.height) * 100}%`,
    height: `${((b.y1 - b.y0 + 1 + 2 * pad) / size.height) * 100}%`,
  });
}

function selectBar(key: BarKey | null) {
  missed.choose(null);
  currentBar = key;
  selected = "bar";
  renaming = null;
  if (key) currentStaff = Math.min(currentStaff, bars.systems[key[0]].staves.length - 1);
  splitting = false;
  $("pages").querySelector(".split-guide")?.remove();
  updateBarBoxes();
  showBar(key);
  updateStatus();
  if (key) {
    const box = document.querySelector<HTMLElement>(`.bar-box[data-key="${key[0]}/${key[1]}"]`);
    box?.scrollIntoView({ block: "center", behavior: "smooth" });
  }
}

/// Selects a whole line, at the bar selected on it, if any.
function selectLine(line: number) {
  selectBar(currentBar?.[0] === line ? currentBar : [line, 0]);
  selected = "line";
  updateBarBoxes();
  showBar(currentBar);
}

/// After a change to the bars: redraw them and the current one. It can be
/// undone, unless it's only a step of one (`whole`).
function changed(whole = true) {
  barsChanged = true;
  markChanged();
  if (whole) sendBars().catch((e) => toast(`Couldn't keep that change: ${e}`));
  renderOverlay();
  showBar(currentBar);
  updateStatus();
}

/// Changes the current bar; it counts as checked.
function changeBar(f: (bar: Bar) => void) {
  if (!currentBar) return;
  const bar = barAt(bars, currentBar);
  f(bar);
  bar.flags = [];
  changed();
}

function option(value: string, label: string, selected: boolean) {
  return el("option", { value, selected }, label);
}

/// A tile showing a signature as it's drawn, with a menu of pictures on a
/// click. It is empty but for its name where nothing changes; what is only
/// assumed is faint. One that is set has a cross to take it away, where
/// the menu has "No change".
function signatureTile(kind: "clef" | "key" | "time", name: string, drawn: string, assumed: boolean, menu: Menu) {
  const face = el("span", { className: "face" }, drawn ? "" : name.split(",")[0]);
  if (drawn) face.innerHTML = drawn;
  const state = menu.choices.find((c) => c.value === menu.current)?.name ?? "";
  const tile = el("button", { className: `signature ${kind}`, title: `${name}: ${state}\nHolds from this bar to the next change.` }, face);
  tile.ariaLabel = `${name}: ${state}`;
  tile.setAttribute("aria-haspopup", "menu");
  tile.dataset.value = menu.current;
  tile.classList.toggle("unchanged", !drawn);
  tile.classList.toggle("assumed", assumed);
  tile.addEventListener("click", () => openMenu(tile, menu));
  const slot = el("span", { className: "signature-slot" }, tile);
  const none = menu.choices.find((c) => c.value === "");
  if (menu.current && none) {
    const cross = el("button", { className: "signature-clear", title: none.name, ariaLabel: `${name}: ${none.name}` }, "×");
    cross.addEventListener("click", () => {
      closeMenu();
      menu.pick("");
    });
    slot.append(cross);
  }
  return slot;
}

/// Tiles for a bar's time signature and the clefs and keys of `parts`;
/// `change` is given what to do to the bar. "No change" says what's in
/// force from before; in the piece's first bar, there is no before, so
/// where nothing is set it's what is assumed.
function signatureTiles(key: BarKey, parts: number[], change: (f: (bar: Bar) => void) => void): HTMLElement[] {
  closeMenu();
  const all = allBars(bars);
  const previous = all[all.findIndex((k) => sameBar(k, key)) - 1];
  const before = previous ? inForce(bars, previous) : null;
  const bar = barAt(bars, key);
  /// The choice of nothing set.
  const unset = (was: string, assumed: string, set: boolean) => {
    const name = before ? `No change (${was})` : `Not read (${assumed} assumed)`;
    return before || !set ? [{ value: "", drawn: "", name, wide: true }] : [];
  };
  const named = (name: string, part: number) => (partCount(bars) > 1 ? `${name}, ${partNames(bars)[part]}` : name);

  const times = [...TIMES];
  if (bar.time && !times.some((t) => timeName(t) === timeName(bar.time!))) times.push(bar.time);
  const timeDrawn = bar.time ?? (before ? null : ([4, 4] as [number, number]));
  const timeTile = signatureTile("time", "Time", timeDrawn ? timePicture(timeDrawn) : "", !bar.time, {
    choices: [
      ...unset(timeName(before?.time ?? [4, 4]), "4/4", !!bar.time),
      ...times.map((t) => ({ value: timeName(t), drawn: timePicture(t), name: timeName(t), caption: "" })),
    ],
    columns: 6,
    current: bar.time ? timeName(bar.time) : "",
    pick: (value) => change((b) => (b.time = value ? parseTime(value) : null)),
    other: {
      label: "Another:",
      placeholder: "11/8",
      take: (typed) => {
        const t = parseTime(typed);
        if (t) change((b) => (b.time = t));
        else toast(`“${typed}” isn't a time signature: write it like 11/8.`);
      },
    },
  });

  const keyTiles = parts.map((part) => {
    const set = bar.keys[part] ?? null;
    const drawn = set ?? (before ? null : 0);
    // Sharps on one row, flats on the next.
    const keys = [0, ...[1, 2, 3, 4, 5, 6, 7], ...[-1, -2, -3, -4, -5, -6, -7]];
    return signatureTile("key", named("Key", part), drawn === null ? "" : keyPicture(drawn), set === null, {
      choices: [
        ...unset(keyName(before?.keys[part] ?? 0), "no sharps or flats", set !== null),
        ...keys.map((f) => ({ value: String(f), drawn: keyPicture(f), name: keyName(f), caption: majorName(f), wide: f === 0 })),
      ],
      columns: 7,
      current: set === null ? "" : String(set),
      pick: (value) =>
        change((b) => {
          while (b.keys.length <= part) b.keys.push(null);
          b.keys[part] = value === "" ? null : Number(value);
        }),
    });
  });
  const clefTiles = parts.map((part) => {
    const set = bar.clefs?.[part] ?? null;
    const earlier = before?.clefs[part];
    const drawn = set ?? (before ? null : "treble");
    return signatureTile("clef", named("Clef", part), drawn ? clefPicture(drawn) : "", set === null, {
      choices: [
        ...unset(earlier ? clefName(earlier) : "treble, not read", "treble", set !== null),
        ...CLEFS.map(([c, name]) => ({ value: c, drawn: clefPicture(c), name, caption: c === "percussion" ? "Perc." : name.split(",")[0] })),
      ],
      columns: 5,
      current: set ?? "",
      pick: (value) => change((b) => setClef(b, part, value === "" ? null : (value as ClefName))),
    });
  });
  return [...clefTiles, ...keyTiles, timeTile];
}

function showBar(key: BarKey | null) {
  $("panel-bars-empty").hidden = key !== null;
  $("panel-bar").hidden = key === null;
  showDifferences();
  if (!key) {
    missed.list();
    showLines();
    return;
  }
  const [i, j] = key;
  const system = bars.systems[i];
  const bar = barAt(bars, key);
  const n = numberBars(bars)[i][j];
  $("bar-title").textContent = span(bar) > 1 ? `Bars ${n}–${n + span(bar) - 1}` : `Bar ${n}`;
  const line = bars.systems.slice(0, i + 1).filter((s) => s.page === system.page).length;
  const staves = system.staves.length;
  $("bar-where").textContent =
    `page ${system.page + 1} · line ${line}` + (staves > 1 ? ` · ${partNames(bars)[partsOf(system)[currentStaff]]}` : "");
  $("bar-reasons").replaceChildren(
    ...(bar.flags.length
      ? bar.flags.map((f) => el("li", {}, BAR_REASONS[f] ?? reason(f)))
      : [el("li", { className: "ok" }, "Looks fine")]),
  );
  $("bar-ok").hidden = bar.flags.length === 0;
  drawPagePart($<HTMLCanvasElement>("bar-crop"), system.page, lineBounds(i, bar), system.staves[0][1] - system.staves[0][0]);

  // The clef and key are the selected staff's, the time everyone's.
  const part = partsOf(system)[currentStaff];
  $("bar-signatures").replaceChildren(...signatureTiles(key, [part], changeBar));
  $("signs-of").textContent = staves > 1 ? `Clef and key of ${partNames(bars)[part]}; time of all` : "";
  showStaves(i);

  const resting = bar.multi_rest !== null && bar.multi_rest >= 2;
  $<HTMLInputElement>("bar-rest").checked = resting;
  const count = $<HTMLInputElement>("bar-rest-count");
  count.disabled = !resting;
  count.value = resting ? String(bar.multi_rest) : "";
  // The barline before it is the one after the bar before it.
  const previous = allBars(bars)[allBars(bars).findIndex((k) => sameBar(k, key)) - 1] ?? null;
  for (const [id, at] of [["barline-before", previous], ["barline-after", key]] as const) {
    const current = barlineAfter(bars, at);
    $(id).replaceChildren(
      ...barlinesAfter(bars, at).map(([kind, name]) => {
        const b = el("button", { className: current === kind ? "on" : "", title: name, ariaLabel: name }, barlineIcon(kind));
        b.addEventListener("click", () => changeBar(() => setBarlineAfter(bars, at, kind)));
        return b;
      }),
    );
  }

  showEnding(key);
  $("remove-line").hidden = bars.systems.length < 2;
  const removes = (id: string, what: typeof selected, label: string) => {
    const button = $(id);
    button.ariaLabel = label;
    button.title = `${label}: it isn't music, or is there twice`;
    button.replaceChildren(icon("remove"), ...(selected === what ? [el("kbd", {}, "⌫")] : []));
  };
  removes("remove-line", "line", staves > 1 ? `Remove the whole line (${staves} staves)` : "Remove this line");
  $("bar-remove").hidden = system.bars.length < 2 && bars.systems.length < 2;
  removes("bar-remove", "bar", "Remove this bar");
  ($("bar-join-prev") as HTMLButtonElement).disabled = j === 0;
  ($("bar-join-next") as HTMLButtonElement).disabled = j + 1 >= system.bars.length;
  $("bar-split").classList.toggle("on", splitting);
  $("bar-split-hint").hidden = !splitting;
}

/// The staff whose part is being given a name, on the selected line.
let renaming: number | null = null;
/// The menu of its form last used, which keeps the focus.
let renamingAt = "";

/// What parts can be played on.
let choices: Choices = { instruments: [], transpositions: [] };

/// The staves of a line, by the part each is: that can be corrected where who
/// plays changes, and named, and the staves taken out or apart.
function showStaves(line: number) {
  const count = partCount(bars);
  const names = partNames(bars);
  const own = partsOf(bars.systems[line]);
  const list = $("line-parts");
  const scrolled = list.scrollTop;
  const tool = (name: IconName, label: string, title: string, use: () => void) => {
    const button = el("button", { className: name, title, ariaLabel: label }, icon(name));
    button.addEventListener("click", use);
    return button;
  };
  const rows = own.map((part, staff) => {
    // Nothing to tell the only one from.
    const known = count > 1 || playersOf(bars)[0].name || playersOf(bars)[0].instrument;
    const name = known ? names[part] : "Instrument not set";
    const row = el("li", { className: `staff-row${own.length === 1 ? " only" : staff === currentStaff ? " own" : ""}` });
    if (staff === renaming) {
      row.append(playerForm(part));
      return row;
    }
    const pick = el("button", { className: "staff-pick", title: `${name}: show it on the page` }, name);
    pick.addEventListener("click", () => selectStaff(staff));
    const tools = el("div", { className: "icon-tools" });
    if (staff > 0) {
      const title = "Separate here: the staves from this one down are a line of their own, played after those above";
      tools.append(
        tool("separate", "Separate here", title, () =>
          regroup("Made into two lines.", () => (splitLine(bars, line, staff), line)),
        ),
      );
    }
    tools.append(
      tool("rename", known ? `Name and instrument of ${name}` : "Name and instrument", "Name, instrument and transposition of this part", () => {
        renaming = staff;
        showStaves(line);
      }),
    );
    // A native menu, under its icon.
    const select = el("select", { ariaLabel: `Part of staff ${staff + 1}`, title: "Another part plays this staff" });
    for (let p = 0; p < count; p++) {
      if (p === part || !own.includes(p)) select.append(new Option(names[p], String(p), false, p === part));
    }
    select.append(new Option("A new part", "new"));
    select.addEventListener("change", () => {
      const to = select.value === "new" ? "new" : Number(select.value);
      if (!setPart(bars, line, staff, to)) return;
      // Nothing is known of a new one.
      if (to === "new") renaming = staff;
      changed();
    });
    if (count > 1) tools.append(el("span", { className: "icon-select" }, icon("swap"), select));
    if (part > 0 && own[staff - 1] === part - 1) {
      const joined = !!playersOf(bars)[part].joined;
      const title = joined
        ? "A part of its own again"
        : "The same instrument as the staff above: one part of several staves, as a piano's";
      const button = tool("brace", joined ? `Make ${name} a part of its own` : `${name}: same instrument as the staff above`, title, () => {
        if (setPlayerOf(bars, part, { ...playersOf(bars)[part], joined: !joined })) changed();
      });
      button.classList.toggle("on", joined);
      button.ariaPressed = String(joined);
      tools.append(button);
    }
    if (own.length > 1) {
      const key = staff === currentStaff && selected === "staff" ? " (⌫)" : "";
      tools.append(tool("remove", `Remove ${name}'s staff`, `Remove this staff${key}`, () => removeStaff(line, staff)));
    }
    row.append(pick, tools);
    return row;
  });
  list.replaceChildren(...rows);
  // The selected one is in view, in a list too long for its room.
  list.scrollTop = scrolled;
  const at = rows[Math.min(renaming ?? currentStaff, rows.length - 1)];
  const top = at.offsetTop - list.offsetTop;
  if (top < list.scrollTop) list.scrollTop = top;
  else if (top + at.offsetHeight > list.scrollTop + list.clientHeight) list.scrollTop = top + at.offsetHeight - list.clientHeight;
  // The field that was just changed, or the name.
  const field = list.querySelector<HTMLElement>(`[data-field="${renamingAt}"]`) ?? list.querySelector("input");
  field?.focus({ preventScroll: true });
  if (field instanceof HTMLInputElement) field.select();
  const join = (id: string, other: number) => {
    const button = $<HTMLButtonElement>(id);
    button.hidden = !canGroup(bars, line, other);
    button.onclick = () =>
      regroup("Made into one line.", () => {
        const base = betterBars(bars, line, other);
        return group(bars, base, base === line ? other : line);
      });
  };
  join("group-above", line - 1);
  join("group-below", line + 1);
  const resting = names.filter((_, p) => !own.includes(p));
  const also = sameParts(bars, line).length - 1;
  $("line-parts-hint").textContent = [
    resting.length > 3
      ? `The other ${resting.length} parts rest on this line.`
      : resting.length
        ? `${resting.join(", ").replace(/, ([^,]*)$/, " and $1")} rest${resting.length === 1 ? "s" : ""} on this line.`
        : "",
    also > 0 && count > 1 ? `Changing a part also counts for the next ${also === 1 ? "line" : `${also} lines`}, with the same parts.` : "",
  ].filter(Boolean).join(" ");
}

/// Fields for who plays part `part`, in the place of its row. For a further
/// staff of an instrument they are those of the whole of it.
function playerForm(of: number) {
  const part = headOf(playersOf(bars), of);
  const player = playersOf(bars)[part];
  const name = el("input", {
    type: "text",
    value: player.name ?? player.instrument ?? "",
    placeholder: player.instrument ?? "Name, such as Flute 1",
    ariaLabel: "Name of the part",
    spellcheck: false,
  });
  const instrument = instrumentMenu(choices, player.instrument);
  instrument.ariaLabel = "Instrument";
  const transposition = transpositionMenu(choices, player.instrument, player.transposition ?? null);
  transposition.ariaLabel = "Transposition";
  const use = (): boolean => {
    const now: Player = {
      ...player,
      name: name.value,
      instrument: instrument.value || null,
      transposition: transposition.value || null,
    };
    // Named after its instrument: after the new one, then.
    if (player.instrument && name.value.trim() === player.instrument) now.name = null;
    return setPlayerOf(bars, part, now);
  };
  const close = (keep: boolean) => {
    if (renaming === null) return;
    renaming = null;
    renamingAt = "";
    document.removeEventListener("pointerdown", outside, true);
    if (keep && use()) changed();
    else if (currentBar) showBar(currentBar);
  };
  // Menus and buttons don't take the focus everywhere, so a click is what
  // says that it's done.
  const outside = (e: Event) => {
    if (!form.isConnected) document.removeEventListener("pointerdown", outside, true);
    else if (!form.contains(e.target as Node)) close(true);
  };
  document.addEventListener("pointerdown", outside, true);
  for (const [field, select] of Object.entries({ instrument, transposition })) {
    select.dataset.field = field;
    select.addEventListener("change", () => {
      renamingAt = field;
      if (use()) changed();
    });
  }
  const done = el("button", {}, "Done");
  done.addEventListener("click", () => close(true));
  const form = el(
    "div",
    { className: "player-form" },
    name,
    el("label", {}, el("span", {}, "Instrument"), instrument),
    el("label", {}, el("span", {}, "Sounds in"), transposition),
    done,
  );
  form.addEventListener("keydown", (e) => {
    // A menu opens and closes by these.
    const typing = e.target === name && (e.key === "Enter" || e.key === "Escape");
    if (e.target !== done) e.stopPropagation();
    if (!typing) return;
    e.preventDefault();
    close(e.key === "Enter");
  });
  form.addEventListener("focusout", (e) => {
    const to = e.relatedTarget as Node | null;
    if (to && form.isConnected && !form.contains(to)) close(true);
  });
  return form;
}

function selectStaff(staff: number) {
  if (!currentBar || !bars.systems[currentBar[0]].staves[staff]) return;
  currentStaff = staff;
  renaming = null;
  // The only one is the line.
  selected = bars.systems[currentBar[0]].staves.length > 1 ? "staff" : "line";
  updateBarBoxes();
  showBar(currentBar);
}

/// Changes which staves and lines there are, and selects the line whose
/// index `f` returns, if any. It can be undone.
function regroup(message: string, f: () => number | null) {
  const [at, staff, what] = [currentBar, currentStaff, selected];
  const line = f();
  currentBar = line === null ? null : [line, Math.min(at?.[1] ?? 0, bars.systems[line].bars.length - 1)];
  currentStaff = line === null ? 0 : Math.min(staff, bars.systems[line].staves.length - 1);
  if (selected === "staff" && line !== null && bars.systems[line].staves.length < 2) selected = "line";
  splitting = false;
  changed();
  toastUndo(message, async () => {
    await undo();
    // With the same selected as then, too.
    if (step !== "bars" || !at || !bars.systems[at[0]]?.bars[at[1]]) return;
    selectBar(at);
    currentStaff = Math.min(staff, bars.systems[at[0]].staves.length - 1);
    selected = what;
    updateBarBoxes();
    showBar(currentBar);
  });
}

/// With no bar selected: each line's bars, to compare with the sheet.
function showLines() {
  const numbers = numberBars(bars);
  let line = 0;
  $("lines").replaceChildren(
    ...bars.systems.map((system, i) => {
      line = i > 0 && bars.systems[i - 1].page === system.page ? line + 1 : 1;
      const first = numbers[i][0];
      const last = first + system.bars.reduce((n, b) => n + span(b), 0) - 1;
      const unsure = system.bars.some((b) => b.flags.length > 0);
      const item = el(
        "button",
        { className: `line${unsure ? " unsure" : ""}` },
        el(
          "span",
          {},
          `Page ${system.page + 1}, line ${line}${system.staves.length > 1 ? ` · ${system.staves.length} staves` : ""}${system.added ? " (drawn in)" : ""}`,
        ),
        el("span", { className: "hint" }, first === last ? `bar ${first}` : `bars ${first}–${last}`),
      );
      item.addEventListener("click", () => selectLine(i));
      const remove = el("button", { className: "line-remove", title: "Remove this line", ariaLabel: "Remove this line" }, icon("remove"));
      remove.addEventListener("click", () => removeLine(i));
      return bars.systems.length > 1 ? el("li", {}, item, remove) : el("li", {}, item);
    }),
  );
}

/// The current bar is right as it is: on to the next one to check.
function barIsRight() {
  if (!currentBar || !barAt(bars, currentBar).flags.length) return;
  changeBar(() => {});
  const next = unsureBar(1);
  if (next) {
    next();
    return;
  }
  const first = allBars(bars).find((k) => barAt(bars, k).flags.length > 0);
  if (first) selectBar(first);
}

/// The next (+1) or previous (-1) bar recognition is unsure of, or that
/// differs from the other parts, or line it missed, and how to go there.
function unsureBar(direction: 1 | -1): (() => void) | null {
  const unsure = allBars(bars).filter((k) => barAt(bars, k).flags.length > 0 || differencesAt(k).length > 0);
  const after = (a: BarKey, b: BarKey) => a[0] > b[0] || (a[0] === b[0] && a[1] > b[1]);
  // What was missed comes between two lines.
  const between = (m: Missed): BarKey => [linesBefore(bars, m) - 0.5, m.staves[0][0]];
  const stops = [
    ...unsure.map((at) => ({ at, go: () => selectBar(at) })),
    ...missed.all().map((m) => ({ at: between(m), go: () => selectMissed(m) })),
  ].sort((a, b) => (after(a.at, b.at) ? 1 : -1));
  const now = missed.current();
  const here = now ? between(now) : currentBar;
  if (!here) return direction === 1 ? stops[0]?.go ?? null : null;
  const candidates = direction === 1
    ? stops.filter((s) => after(s.at, here))
    : stops.filter((s) => after(here, s.at)).reverse();
  return candidates[0]?.go ?? null;
}

/// The staves on the pages that aren't on any line.
const missed = startMissed({
  invoke,
  bars: () => bars,
  shown: () => step === "bars" && !!doc,
  pageElement: (page) => pageElement(page),
  pageSize: (page) => doc!.pages[page],
  add: addMissed,
  select: selectMissed,
  changed: () => {
    missed.render();
    if (step !== "bars") return;
    renderEmptyPages();
    missed.list();
    updateLegend();
    updateStatus(false);
  },
});

function selectMissed(m: Missed) {
  selectBar(null);
  missed.choose(m);
  updateStatus(false);
}

/// Adds what was missed, as a line drawn in there.
function addMissed({ page, x0, x1, staves, onto }: Missed) {
  const parts = linePlaced(bars, page, staves[0][0])?.parts;
  setDrawing(onto !== null, onto);
  takeLine(addLine(bars, page, x0, x1, staves, parts?.length === staves.length ? parts : undefined));
}

/// The bar next to the current one (+1 after, -1 before), on any line.
function nextBar(direction: 1 | -1): BarKey | null {
  const all = allBars(bars);
  if (!currentBar) return all[0] ?? null;
  const index = all.findIndex((k) => sameBar(k, currentBar));
  return all[index + direction] ?? null;
}

function joinBars(key: BarKey | null) {
  if (key && join(bars, key)) {
    currentBar = key;
    selected = "bar";
    barAt(bars, key).flags = [];
    changed();
  }
}

/// Reads the notes into `structure`'s bars. Bars checked before stay so,
/// unless they aren't the same any more.
async function readInto(structure: Structure) {
  const checked = () => doc!.session.parts.flatMap((p) => p.measures).filter((m) => m.reviewed).length;
  const marked = () => doc!.session.parts.flatMap((p) => p.measures).filter((m) => m.marked_by_hand).length;
  const before = checked();
  const markedBefore = marked();
  // Changed bars are read from the page again, which takes a moment:
  // nothing can be changed meanwhile.
  $("rereading-title").textContent = "Reading the notes…";
  $("rereading-detail").textContent = "";
  $("rereading").hidden = false;
  try {
    await sending;
    takeOpened(await invoke<Opened>("set_structure", { structure }));
  } finally {
    $("rereading").hidden = true;
  }
  markChanged();
  const lost = before - checked();
  const unmarked = markedBefore - marked();
  const messages: string[] = [];
  if (lost > 0) {
    messages.push(`${lost} bar${lost === 1 ? "" : "s"} you'd checked changed with this: check ${lost === 1 ? "it" : "them"} again.`);
  }
  if (unmarked > 0) {
    messages.push(`The dynamics and text you'd set in ${unmarked} bar${unmarked === 1 ? "" : "s"} are gone: the bars moved.`);
  }
  if (messages.length) toast(messages.join(" "));
}

/// The current measure's time and key, to change without going back to
/// the bars.
function showMeasureSignatures([p, i]: Key) {
  const at = doc!.session.parts[p].measures[i].location;
  const key = at && barOn(bars, at.page, p, at.bounds.x0, at.bounds.y0);
  $("measure-signatures").replaceChildren(
    ...(key ? signatureTiles(key, [p], (f) => changeSignature([p, i], key, f)) : []),
  );
}

/// Changes the time or key at a measure's bar and reads the notes again
/// with it, staying on that measure.
async function changeSignature(measure: Key, key: BarKey, f: (bar: Bar) => void) {
  const structure = structuredClone(bars);
  f(barAt(structure, key));
  try {
    await readInto(structure);
  } catch (e) {
    toast(`Couldn't change it: ${e}`);
    showMeasureSignatures(measure);
    return;
  }
  renderOverlay();
  select(measure);
}

/// The bars are right: the notes are read into them, unless they have
/// been already.
/// Those nobody has looked at are asked about first, unless `anyway`.
async function confirmBars(anyway = false) {
  if (notesRead()) {
    enterNotes(leftAt);
    return;
  }
  const looked = missed.goOn(async (looking) => {
    $("rereading-title").textContent = "Looking for lines not read…";
    $("rereading-detail").textContent = "";
    $("rereading").hidden = false;
    await looking;
    $("rereading").hidden = true;
  });
  if (!(await looked)) return;
  const unsure = allBars(bars).filter((k) => barAt(bars, k).flags.length > 0).length;
  if (unsure && !anyway) {
    $("unsure-bars-text").textContent =
      unsure === 1
        ? "transcribr isn't sure of one bar (orange), and you haven't checked it."
        : `transcribr isn't sure of ${unsure} bars (orange), and you haven't checked them.`;
    $("unsure-look").textContent = unsure === 1 ? "Look at it" : "Look at them";
    $<HTMLDialogElement>("unsure-bars").showModal();
    return;
  }
  clearTimeout(partsTimer);
  // Every bar counts as checked now.
  bars.systems.forEach((s) => s.bars.forEach((b) => (b.flags = [])));
  try {
    await readInto(bars);
  } catch (e) {
    toast(`Couldn't use these bars: ${e}`);
    return;
  }
  enterNotes();
}

/// Waits for a missed line to be shown, or (`onto`) a staff missing on that
/// line.
function setDrawing(on: boolean, onto: number | null = null) {
  drawing = on;
  drawingOnto = on ? onto : null;
  $("pages").querySelector(".ghost")?.remove();
  $("draw-what").textContent =
    onto === null
      ? "Click on the missed line, or drag a box over all its staves."
      : "Click on the missing staff, or drag a box over it.";
  $("add-staff").classList.toggle("on", on && onto !== null);
  splitting = false;
  $("pages").classList.toggle("drawing", on);
  $("draw-hint").hidden = !on;
  $("add-line").classList.toggle("on", on && onto === null);
  $("pages").querySelector(".split-guide")?.remove();
}

/// How dark a page is on average along each row from `y0` to `y1`,
/// between columns `x0` and `x1`: 0 to 1.
function darkness(page: number, x0: number, x1: number, y0: number, y1: number): number[] {
  const { data, width, height } = pixels(page, x0, x1, y0, y1);
  return Array.from({ length: height }, (_, y) => {
    let light = 0;
    for (let x = 0; x < width; x++) light += data[4 * (y * width + x)];
    return 1 - light / width / 255;
  });
}

/// Part of a page: columns `x0` to `x1` and rows `y0` to `y1`, the ends
/// left out.
function pixels(page: number, x0: number, x1: number, y0: number, y1: number): ImageData {
  const [width, height] = [Math.max(1, x1 - x0), Math.max(1, y1 - y0)];
  const canvas = el("canvas", { width, height });
  const ctx = canvas.getContext("2d", { willReadFrequently: true })!;
  // White beyond the page's edges.
  ctx.fillStyle = "#fff";
  ctx.fillRect(0, 0, width, height);
  ctx.drawImage(pageImages[page], -x0, -y0);
  return ctx.getImageData(0, 0, width, height);
}

/// `staves` moved up or down, by a staff's height at most, to where the
/// page has staff lines at their places and none between; as they are if
/// it has none there.
function onStaffLines(page: number, x0: number, x1: number, staves: [number, number][]): [number, number][] {
  const reach = staves[0][1] - staves[0][0];
  const top = staves[0][0] - reach - 2;
  const rows = darkness(page, x0, x1, top, staves[staves.length - 1][1] + reach + 3);
  // The darkest of three rows, the page may not be quite level, though
  // the middle one is best.
  const at = (y: number) => {
    const [above, middle, below] = [-1, 0, 1].map((d) => rows[Math.round(y) - top + d] ?? 0);
    return Math.max(above, middle, below) + 0.1 * middle;
  };
  let best = { score: 0.15, by: 0 };
  for (let by = -reach; by <= reach; by++) {
    const contrasts = staves.flatMap(([a, b]) => {
      const space = (b - a) / 4;
      const line = [0, 1, 2, 3, 4].map((k) => at(a + by + k * space));
      const gap = [0, 1, 2, 3].map((k) => rows[Math.round(a + by + (k + 0.5) * space) - top] ?? 0);
      return Math.min(...line) - gap.reduce((m, g) => m + g, 0) / 4;
    });
    const score = Math.min(...contrasts);
    if (score > best.score) best = { score, by };
  }
  return staves.map(([a, b]) => [a + best.by, b + best.by]);
}

/// The line likely missed at row `y`: like those around it if there's room,
/// else one staff. `null` if there is nothing to go by, or no room.
function lineAt(page: number, y: number) {
  const like = linePlaced(bars, page, y);
  if (!like) return null;
  const size = doc!.pages[page];
  const fits = (staves: [number, number][]) =>
    staves[0][0] >= 0 && staves[staves.length - 1][1] < size.height && !overlapping(bars, page, staves);
  const [x0, x1] = [Math.min(like.x0, size.width - 3), Math.min(like.x1, size.width - 1)];
  const height = like.staves[0][1] - like.staves[0][0];
  const top = Math.round(y - height / 2);
  const one: [number, number][] = [[top, top + height]];
  const found = (drawingOnto === null ? [like.staves, one] : [one])
    .map((staves) => onStaffLines(page, x0, x1, staves))
    .find(fits);
  return found ? { x0, x1, staves: found, parts: like.parts } : null;
}

/// Adds the line missed at a click.
function placeLine(page: number, y: number) {
  if (!linePlaced(bars, page, y)) {
    toast("There's no other line to go by: drag a box over this one.");
    return;
  }
  const at = lineAt(page, y);
  if (!at) {
    toast("There's no room for a line there: click in the middle of the missed one, or drag a box over it.");
    return;
  }
  takeLine(addLine(bars, page, at.x0, at.x1, at.staves, at.parts), y);
}

/// While drawing, the staff a click would start from.
let ghostRow = -1;
function moveGhost(e: MouseEvent) {
  if (!drawing || e.buttons) return;
  const pageEl = (e.target as HTMLElement).closest<HTMLElement>(".page");
  if (!pageEl) return;
  const page = Number(pageEl.dataset.page);
  const y = pageY(page, e);
  if (y === ghostRow && pageEl.querySelector(".ghost")) return;
  ghostRow = y;
  $("pages").querySelector(".ghost")?.remove();
  const at = lineAt(page, y);
  if (!at) return;
  const size = doc!.pages[page];
  const [top, bottom] = [at.staves[0][0], at.staves[at.staves.length - 1][1]];
  const ghost = el("div", { className: "draw-box ghost" });
  Object.assign(ghost.style, {
    left: `${(at.x0 / size.width) * 100}%`,
    width: `${((at.x1 - at.x0) / size.width) * 100}%`,
    top: `${(top / size.height) * 100}%`,
    height: `${((bottom - top) / size.height) * 100}%`,
  });
  pageEl.append(ghost);
}

/// Shows a line just added (at a click on row `clicked`, else in a box),
/// then finds its staves and bars on the page, with their clefs, keys and
/// times. It stays as drawn if none are found. Staves missing on a line
/// then go there.
async function takeLine(line: number, clicked: number | null = null) {
  const onto = drawingOnto === null ? null : drawingOnto + (line <= drawingOnto ? 1 : 0);
  setDrawing(false);
  currentBar = [line, 0];
  currentStaff = 0;
  changed(false);
  selectBar([line, 0]);
  const drawn = bars.systems[line].bars[0];
  // This takes a moment: nothing can be changed meanwhile.
  $("rereading-title").textContent = onto === null ? "Finding the staves and bars…" : "Finding the staff…";
  $("rereading-detail").textContent = "";
  $("rereading").hidden = false;
  try {
    const found = await invoke<Structure | null>("find_bars", { structure: bars, line, clicked });
    if (found) bars = found;
    const now = bars.systems[line];
    if (!found) {
      toast("Couldn't make out the staff lines there: it's one bar for now, so add its barlines yourself.");
    } else if (onto === null && now.bars.length === 1 && now.bars[0].x0 === drawn.x0 && now.bars[0].x1 === drawn.x1) {
      toast("Couldn't find any bars there: add the barlines yourself.");
    }
  } catch (e) {
    toast(`Couldn't find the line's bars: ${e}`);
  } finally {
    $("rereading").hidden = true;
  }
  let at = line;
  if (onto !== null) {
    const [top] = bars.systems[line].staves[0];
    if (canGroup(bars, onto, line)) {
      at = group(bars, onto, line);
      currentStaff = Math.max(0, bars.systems[at].staves.findIndex(([y0]) => y0 === top));
    } else {
      toast("That staff is beside the line, so it's a line of its own.");
    }
  }
  currentBar = [at, 0];
  changed();
  selectBar([at, 0]);
}

/// Adds a missed line where the page is clicked, or where a box is drawn
/// over it.
function drawLine(e: MouseEvent) {
  const pageEl = (e.target as HTMLElement).closest<HTMLElement>(".page");
  if (!drawing || !pageEl || e.button !== 0) return;
  e.preventDefault();
  const page = Number(pageEl.dataset.page);
  const size = doc!.pages[page];
  const start = { x: pageX(page, e), y: pageY(page, e) };
  pageEl.querySelector(".ghost")?.remove();
  const box = el("div", { className: "draw-box" });
  pageEl.append(box);
  let end = start;
  const place = () => {
    const [x0, x1] = [Math.min(start.x, end.x), Math.max(start.x, end.x)];
    const [y0, y1] = [Math.min(start.y, end.y), Math.max(start.y, end.y)];
    Object.assign(box.style, {
      left: `${(x0 / size.width) * 100}%`,
      width: `${((x1 - x0) / size.width) * 100}%`,
      top: `${(y0 / size.height) * 100}%`,
      height: `${((y1 - y0) / size.height) * 100}%`,
    });
    return { x0, x1, y0, y1 };
  };
  place();
  const move = (ev: MouseEvent) => {
    end = { x: Math.max(0, Math.min(size.width - 1, pageX(page, ev))), y: Math.max(0, Math.min(size.height - 1, pageY(page, ev))) };
    place();
  };
  const up = () => {
    document.removeEventListener("mousemove", move);
    document.removeEventListener("mouseup", up);
    box.remove();
    const { x0, x1, y0, y1 } = place();
    if (x1 - x0 < 20 && y1 - y0 < 10) placeLine(page, start.y);
    // Else too thin to be a line.
    else if (x1 - x0 >= 20 && y1 - y0 >= 10) {
      const { staves, parts } =
        drawingOnto === null ? evenStaves(bars, y0, y1) : { staves: [[y0, y1] as [number, number]], parts: undefined };
      takeLine(addLine(bars, page, x0, x1, staves, parts));
    }
  };
  document.addEventListener("mousemove", move);
  document.addEventListener("mouseup", up);
}

function removeLine(line: number) {
  if (bars.systems.length < 2) {
    toast("The only line can't be removed.");
    return;
  }
  regroup("Line removed.", () => (dropLine(bars, line), null));
}

function removeStaff(line: number, staff: number) {
  if (bars.systems[line].staves.length < 2) removeLine(line);
  else regroup(`${partNames(bars)[partsOf(bars.systems[line])[staff]]} removed from this line.`, () => (dropStaff(bars, line, staff), line));
}

/// Takes a bar out, and its line with its last one.
function removeBar([line, j]: BarKey) {
  const system = bars.systems[line];
  if (system.bars.length < 2) {
    removeLine(line);
    return;
  }
  const { width } = doc!.pages[system.page];
  regroup(`Bar ${numberBars(bars)[line][j]} removed.`, () => (dropBar(bars, [line, j], width), line));
}

function removeSelected() {
  if (!currentBar) return;
  if (selected === "line") removeLine(currentBar[0]);
  else if (selected === "staff") removeStaff(currentBar[0], currentStaff);
  else removeBar(currentBar);
}

function barKey(e: KeyboardEvent): boolean {
  const action = actionOf(e, "bars");
  if (drawing && e.key === "Escape") {
    setDrawing(false);
  } else if (action === "draw_line") {
    setDrawing(!drawing);
  } else if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
    const k = nextBar(e.key === "ArrowRight" ? 1 : -1);
    if (k) selectBar(k);
  } else if (currentBar && (e.key === "ArrowUp" || e.key === "ArrowDown")) {
    selectStaff(currentStaff + (e.key === "ArrowDown" ? 1 : -1));
  } else if (e.key === "Escape") {
    if (splitting) {
      splitting = false;
      $("pages").querySelector(".split-guide")?.remove();
      updateBarBoxes();
      showBar(currentBar);
    } else {
      selectBar(null);
    }
  } else if (action === "split" && currentBar) {
    splitting = !splitting;
    updateBarBoxes();
    showBar(currentBar);
  } else if ((e.key === "Backspace" || e.key === "Delete") && currentBar) {
    // One at a time, however long it's held.
    if (!e.repeat) removeSelected();
  } else if (action === "join") {
    joinBars(currentBar);
  } else if (e.key === "Enter" && !(e.target instanceof HTMLElement && e.target.closest("button, summary, a"))) {
    barIsRight();
  } else {
    return false;
  }
  return true;
}

// ---- Bars that are the same ----

/// The measure whose music a measure plays: the one it's the same as,
/// through any chain, or itself.
function sourceOf([p, i]: Key): number {
  const measures = doc!.session.parts[p].measures;
  let at = i;
  for (let n = 0; n < measures.length; n++) {
    const next = measures[at].same_as;
    if (next === null || next === undefined || !measures[next]) return at;
    at = next;
  }
  return i;
}

/// The bars following a measure: those playing the same as it.
function followersOf([p, i]: Key): number[] {
  return doc!.session.parts[p].measures.map((_, m) => m).filter((m) => m !== i && sourceOf([p, m]) === i);
}

function chip(label: string, title: string, onclick: () => void, className = "", key = "") {
  const b = el("button", { className: `chip-link ${className}`, title }, label);
  if (key) b.append(" ", el("kbd", {}, key));
  b.addEventListener("click", onclick);
  return b;
}

/// Where the pages were scrolled to before a chip's bar was shown, to go
/// back to; and what's about to scroll.
let peekedFrom: number | null = null;
let peekTimer = 0;

/// Scrolls to `box` if it's out of view, after a moment.
function peek(box: HTMLElement | null) {
  clearTimeout(peekTimer);
  if (!box) return;
  peekTimer = window.setTimeout(() => {
    const pages = $("pages");
    const [view, at] = [pages.getBoundingClientRect(), box.getBoundingClientRect()];
    if (at.top >= view.top && at.bottom <= view.bottom) return;
    peekedFrom ??= pages.scrollTop;
    box.scrollIntoView({ block: "center", behavior: "smooth" });
  }, 120);
}

/// Back to where the pages were, unless another chip is pointed at first.
function endPeek() {
  clearTimeout(peekTimer);
  if (peekedFrom === null) return;
  peekTimer = window.setTimeout(() => {
    if (peekedFrom !== null) $("pages").scrollTo({ top: peekedFrom, behavior: "smooth" });
    peekedFrom = null;
  }, 300);
}

/// A chip for a bar of the current part: hovering it highlights the bar
/// on the page, and scrolls to it for as long.
function barChip(p: number, m: number, label: string, title: string, onclick: () => void, className = "") {
  const b = chip(label, title, onclick, className);
  const box = () => document.querySelector<HTMLElement>(`.box[data-key="${p}/${m}"]`);
  b.addEventListener("mouseenter", () => {
    box()?.classList.add("hovered");
    peek(box());
  });
  b.addEventListener("mouseleave", () => {
    box()?.classList.remove("hovered");
    endPeek();
  });
  // The chip may be gone after it, without the mouse leaving it.
  b.addEventListener("click", endPeek);
  return b;
}

/// The button to pick a link on the page, on while doing so.
function pickButton(mode: "source" | "followers") {
  const [label, tip, key] =
    mode === "source"
      ? (["Copy another bar", "This bar plays the same as another: click that one on the page", "copy"] as const)
      : (["Reuse in other bars", "Other bars play the same as this one: click them on the page", "reuse"] as const);
  const kbd = el("kbd", {}, shown(keyOf(key)));
  kbd.dataset.key = key;
  const b = el("button", { className: `link-tool${picking === mode ? " on" : ""}`, title: `${tip} (${kbd.textContent})` }, label, kbd);
  Object.assign(b.dataset, { tip, tipKey: key });
  b.addEventListener("click", () => setPicking(picking === mode ? null : mode));
  b.dataset.pick = mode;
  return b;
}

/// The bar's links: what it plays the same as, or what follows it and
/// what looks like it, and the ways to change them.
async function showSameBars(key: Key) {
  const [p, i] = key;
  const body = $("same-body");
  const bar = (m: number) => barNumbers[p][m];
  const to = sourceOf(key);
  if (to !== i) {
    lookalikesOfCurrent = [];
    updateBoxes();
    const how = measureAt(key).auto_linked ? " Linked automatically: they read the same." : "";
    body.replaceChildren(
      el("p", {}, `Plays the same as bar ${bar(to)}.${how}`),
      el(
        "div",
        { className: "same-actions" },
        barChip(p, to, `Show bar ${bar(to)}`, "Go to the bar it plays", () => select([p, to])),
        chip("Unlink", "Play its own music again", () => unlinkBar(key)),
      ),
      el("div", { className: "link-tools" }, pickButton("source")),
    );
    return;
  }
  const followers = followersOf(key);
  let lookalikes: number[] = [];
  try {
    lookalikes = await invoke<number[]>("lookalikes", { part: p, measure: i });
  } catch {
    // No suggestions, then.
  }
  if (!same(current, key)) return;
  lookalikesOfCurrent = lookalikes;
  updateBoxes();
  const rows: Node[] = [];
  if (followers.length) {
    rows.push(
      el(
        "div",
        { className: "same-row" },
        el(
          "span",
          { className: "same-label", title: "The notes you pick go for them too; dynamics and text don't." },
          "Plays the same",
        ),
        ...followers.map((m) => {
          const auto = measureAt([p, m]).auto_linked ? " (linked automatically: they read the same)" : "";
          return barChip(p, m, `${bar(m)} ✕`, `Unlink bar ${bar(m)}${auto}`, () => unlinkBar([p, m]), "linked");
        }),
      ),
    );
  }
  if (lookalikes.length) {
    rows.push(
      el(
        "div",
        { className: "same-row" },
        el("span", { className: "same-label" }, "Looks similar"),
        ...lookalikes.map((m) => barChip(p, m, `${bar(m)} +`, `Make bar ${bar(m)} play the same as this one`, () => linkBars(p, [m]), "lookalike")),
        ...(lookalikes.length > 1
          ? [chip("Link all", "Make them all play the same as this one", () => linkBars(p, lookalikes))]
          : []),
      ),
    );
  }
  rows.push(
    el(
      "div",
      { className: "link-tools" },
      pickButton("source"),
      pickButton("followers"),
    ),
  );
  body.replaceChildren(...rows);
}

/// Makes each of part `p`'s `measures` play the same as the current bar.
async function linkBars(p: number, measures: number[]) {
  const target = current;
  if (!target) return;
  for (const m of measures) {
    try {
      flagged = await invoke<Key[]>("link", { part: p, measure: m, to: target[1] });
    } catch (e) {
      toast(`Can't link bar ${barNumbers[p][m]}: ${e}`);
      continue;
    }
    Object.assign(measureAt([p, m]), { same_as: sourceOf(target), auto_linked: false, reviewed: true });
    markChanged();
  }
  refreshLinks();
}

async function unlinkBar(key: Key) {
  try {
    flagged = await invoke<Key[]>("unlink", { part: key[0], measure: key[1] });
  } catch (e) {
    toast(String(e));
    return;
  }
  measureAt(key).same_as = null;
  markChanged();
  refreshLinks();
}

function refreshLinks() {
  updateBoxes();
  updateStatus();
  if (current) showMeasure(current);
}

const pickMode = (id: "copy" | "reuse") => (id === "copy" ? "source" : "followers");

function setPicking(mode: "source" | "followers" | null) {
  picking = mode && step === "notes" && current !== null ? mode : null;
  $("pages").classList.toggle("picking", picking !== null);
  $("pick-hint").hidden = picking === null;
  document.querySelectorAll<HTMLElement>("[data-pick]").forEach((b) => b.classList.toggle("on", b.dataset.pick === picking));
  if (!picking || !current) return;
  const bar = barNumbers[current[0]][current[1]];
  $("pick-text").textContent =
    picking === "source"
      ? `Click the bar to copy: bar ${bar} will play the same.`
      : `Click the bars that should play the same as bar ${bar}; click one again to unlink it.`;
  $("pick-done").textContent = picking === "source" ? "cancels." : "when done.";
}

/// A click on a measure's box: picking a link, or selecting it.
async function pickBar(key: Key) {
  if (!picking || !current) {
    select(key);
    return;
  }
  if (key[0] !== current[0]) {
    toast("Pick a bar of the same part.");
    return;
  }
  if (picking === "followers") {
    if (key[1] === current[1]) return;
    if (sourceOf(key) === current[1]) await unlinkBar(key);
    else await linkBars(key[0], [key[1]]);
    return;
  }
  // The current bar plays the same as the one clicked.
  const target = current;
  setPicking(null);
  try {
    flagged = await invoke<Key[]>("link", { part: target[0], measure: target[1], to: key[1] });
  } catch (e) {
    toast(`Can't link those: ${e}`);
    return;
  }
  Object.assign(measureAt(target), { same_as: sourceOf(key), auto_linked: false, reviewed: true });
  markChanged();
  onward();
}

// ---- Several bars at once ----

/// The first and last of the bars selected.
function runNow(): [number, number] {
  if (writingBars.length) return [writingBars[0].measure, writingBars[writingBars.length - 1].measure];
  return [current![1], current![1]];
}

/// Shift+click: the bars from the current one to this.
function extendTo([p, i]: Key) {
  if (!current) return;
  if (p !== current[0]) toast("Only bars on the same staff can be written together.");
  else openEditor(Math.min(i, current[1]), Math.max(i, current[1]));
}

/// ⌘+click (elsewhere Ctrl+click): takes in the bar next to those selected, or leaves out
/// the first or last of them.
function toggleBar([p, i]: Key) {
  if (!current) {
    select([p, i]);
    return;
  }
  const [first, last] = runNow();
  if (p !== current[0]) toast("Only bars on the same staff can be written together.");
  else if (i === first - 1) openEditor(i, last);
  else if (i === last + 1) openEditor(first, i);
  else if (first === last && i === first) return;
  else if (i === first) openEditor(first + 1, last);
  else if (i === last) openEditor(first, last - 1);
  else toast("Only bars next to each other can be written together.");
}

/// A press on the page in the notes step: with ⌘ (elsewhere Ctrl) it takes in
/// a bar or leaves it out, and dragged, it selects the bars in a box.
function pressPage(e: MouseEvent) {
  const target = e.target as HTMLElement;
  const pageEl = target.closest<HTMLElement>(".page");
  if (step !== "notes" || picking || !pageEl || e.button !== 0 || target.closest("button")) return;
  if (e.metaKey || e.ctrlKey) {
    // On a Mac, Ctrl+click is a right click.
    const takes = isMac ? e.metaKey : e.ctrlKey;
    const key = target.closest<HTMLElement>(".box")?.dataset.key;
    if (key && takes) toggleBar(key.split("/").map(Number) as Key);
    return;
  }
  // By where on the page it started, which may scroll meanwhile.
  const page = pageEl.getBoundingClientRect();
  const from = { x: (e.clientX - page.left) / page.width, y: (e.clientY - page.top) / page.height };
  let box: HTMLElement | null = null;
  let run: [part: number, first: number, last: number] | null = null;
  const move = (ev: MouseEvent) => {
    if (!box) {
      if (Math.hypot(ev.clientX - e.clientX, ev.clientY - e.clientY) < 5) return;
      box = el("div", { className: "draw-box" });
      pageEl.append(box);
    }
    const now = pageEl.getBoundingClientRect();
    const start = { x: now.left + from.x * now.width, y: now.top + from.y * now.height };
    const [x0, x1] = [Math.min(start.x, ev.clientX), Math.max(start.x, ev.clientX)];
    const [y0, y1] = [Math.min(start.y, ev.clientY), Math.max(start.y, ev.clientY)];
    Object.assign(box.style, {
      left: `${((x0 - now.left) / now.width) * 100}%`,
      width: `${((x1 - x0) / now.width) * 100}%`,
      top: `${((y0 - now.top) / now.height) * 100}%`,
      height: `${((y1 - y0) / now.height) * 100}%`,
    });
    run = barsIn(x0, y0, x1, y1);
    showTouched(run);
  };
  const up = () => {
    document.removeEventListener("mousemove", move);
    document.removeEventListener("mouseup", up);
    if (!box) return;
    box.remove();
    showTouched(null);
    // The click that ends the drag isn't one on a bar.
    const swallow = (ev: MouseEvent) => ev.stopPropagation();
    document.addEventListener("click", swallow, { capture: true, once: true });
    setTimeout(() => document.removeEventListener("click", swallow, { capture: true }));
    if (!run) return;
    const [p, first, last] = run;
    if (first === last) {
      select([p, first]);
      return;
    }
    // Bars of the run being written keep what's written in them.
    if (current?.[0] !== p) closeEditor();
    current = [p, first];
    openEditor(first, last);
  };
  document.addEventListener("mousemove", move);
  document.addEventListener("mouseup", up);
}

/// The bars in a box on the screen, from the first to the last of them: of
/// the part with the most in it. One the box barely touches isn't.
function barsIn(x0: number, y0: number, x1: number, y1: number): [number, number, number] | null {
  const parts = new Map<number, { area: number; bars: number[] }>();
  for (const box of document.querySelectorAll<HTMLElement>(".box[data-key]")) {
    const at = box.getBoundingClientRect();
    const [w, h] = [Math.min(x1, at.right) - Math.max(x0, at.left), Math.min(y1, at.bottom) - Math.max(y0, at.top)];
    if (w < Math.min(0.15 * at.width, 0.5 * (x1 - x0)) || h < Math.min(0.3 * at.height, 0.5 * (y1 - y0)) || w < 0 || h < 0) continue;
    const [p, i] = box.dataset.key!.split("/").map(Number);
    const part = parts.get(p) ?? { area: 0, bars: [] };
    parts.set(p, { area: part.area + (w + 1) * (h + 1), bars: [...part.bars, i] });
  }
  const [most] = [...parts].sort(([, a], [, b]) => b.area - a.area);
  return most ? [most[0], Math.min(...most[1].bars), Math.max(...most[1].bars)] : null;
}

/// Marks the bars letting go of the box would select.
function showTouched(run: [number, number, number] | null) {
  document.querySelectorAll<HTMLElement>(".box[data-key]").forEach((box) => {
    const [p, i] = box.dataset.key!.split("/").map(Number);
    box.classList.toggle("hovered", !!run && p === run[0] && i >= run[1] && i <= run[2]);
  });
}

// ---- Chords, dynamics, slurs, lyrics and text ----

/// The current bar's, as last sent or received; a text being added has
/// nothing in it yet and isn't sent.
let marked: BarMarkings | null = null;
/// The one being changed, among them.
let picked: Marking | null = null;
/// Where in the bar the next one goes.
let markAt: Fraction = { num: 0, den: 1 };
/// The verse whose lyrics are being written.
let verseNow = 1;

const markingsOf = ([part, measure]: Key) => invoke<BarMarkings>("markings", { part, measure });

/// Done when the current bar's are there.
let markingsShown: Promise<void> = Promise.resolve();
function showMarkings(key: Key): Promise<void> {
  return (markingsShown = readMarkings(key));
}

async function readMarkings(key: Key) {
  marked = null;
  picked = null;
  markAt = { num: 0, den: 1 };
  // The last bar's stay until this one's are here, out of use.
  $("markings-body").inert = true;
  try {
    const now = await markingsOf(key);
    if (!same(current, key)) return;
    marked = now;
    renderMarkings(key);
  } catch (e) {
    if (!same(current, key)) return;
    $("markings-summary").replaceChildren();
    $("markings-body").replaceChildren(el("p", { className: "same-note" }, `Couldn't read them: ${e}`));
  }
  $("markings-body").inert = false;
}

function renderMarkings(key: Key) {
  const now = marked!;
  const p = key[0];
  // One left with nothing in it is given up.
  now.markings = now.markings.filter((m) => m === picked || !isBlank(m));
  if (!document.getElementById("marking-tools")) {
    $("markings-body").replaceChildren(...["marking-from", "marking-tools", "marking-strip", "marking-row"].map((id) => el("div", { id })));
  }
  $("marking-from").replaceChildren(
    ...runningIn(now).map(([what, from]) =>
      el(
        "div",
        { className: "same-row" },
        el("span", {}, `A ${what} runs into this bar from `),
        barChip(p, from, `bar ${barNumbers[p][from]}`, "Go to the bar it starts in", () => select([p, from])),
      ),
    ),
  );
  showTools(markingTools(key));
  $("marking-row").replaceChildren(
    picked
      ? markingRow(key, picked)
      : el("p", { className: "same-note" }, "Click a beat, then what goes there. Drag one to move it, also above or below the staff."),
  );
  drawMarkings(key);
  // Keys go to the one picked, unless something is being written.
  if (picked && !isBlank(picked) && !(document.activeElement instanceof HTMLInputElement)) focusPicked();
}

/// The hairpins and slurs from earlier bars, and where they start.
const runningIn = (now: BarMarkings) => [
  ...now.hairpins_from.map((from) => ["hairpin", from] as const),
  ...now.slurs_from.map((from) => ["slur", from] as const),
];

/// The buttons already there stay, so that the one just clicked doesn't
/// blink, and become as `rows` has them.
function showTools(rows: HTMLElement[]) {
  const there = $("marking-tools").querySelectorAll<HTMLElement>(".mark-tool");
  if (!there.length) {
    $("marking-tools").replaceChildren(...rows);
    return;
  }
  rows.flatMap((row) => [...row.children] as HTMLElement[]).forEach((to, i) => {
    const b = there[i];
    b.className = to.className;
    b.title = to.title;
    b.setAttribute("aria-pressed", to.getAttribute("aria-pressed")!);
    b.onclick = to.onclick;
  });
}

const focusPicked = () => $("marking-strip").querySelector<HTMLElement>(".marker.on")?.focus({ preventScroll: true });

/// The strip with the bar's markings, and what they are in short.
function drawMarkings(key: Key) {
  const now = marked!;
  const [p, measure] = key;
  const shown = now.markings.filter((m) => !isBlank(m));
  $("markings-summary").replaceChildren(
    ...runningIn(now).map(([what, from]) => el("span", {}, `${what} from bar ${barNumbers[p][from]}`)),
    ...shown.filter((m) => !isLyric(m)).map(face),
    ...versesOf(shown).map((verse) => el("span", { className: "lyric" }, verse)),
  );
  const focused = $("marking-strip").contains(document.activeElement);
  $("marking-strip").replaceChildren(
    strip(
      { now, measure, length: measureAt(key).length, number: (m) => barNumbers[p][m], picked, at: markAt },
      {
        pick: (m) => pickMarking(key, m),
        place: (at) => {
          picked = null;
          markAt = at;
          renderMarkings(key);
        },
        move: (m, to) => {
          Object.assign(m, to);
          pickMarking(key, m);
          if (!isBlank(m)) saveMarkings(key);
        },
        remove: (m) => removeMarking(key, m),
      },
    ),
  );
  if (focused) focusPicked();
}

function pickMarking(key: Key, m: Marking) {
  picked = m;
  markAt = m.offset;
  if (isLyric(m)) verseNow = m.verse;
  renderMarkings(key);
  focusPicked();
}

/// The last marking of each kind removed from a bar, as it comes back if
/// one is added there again.
const removedMarkings = new Map<string, Marking>();
const removedId = ([p, i]: Key, kind: Marking["kind"]) => `${p}/${i}/${kind}`;

function removeMarking(key: Key, m: Marking) {
  marked!.markings = marked!.markings.filter((other) => other !== m);
  picked = null;
  markAt = m.offset;
  renderMarkings(key);
  // One with nothing in it was never sent.
  if (isBlank(m)) return;
  // A syllable is for its own note, not the next one written on.
  if (!isLyric(m)) removedMarkings.set(removedId(key, m.kind), { ...m });
  saveMarkings(key);
}

/// What there is to add at the place picked, or to change the one picked
/// into, drawn as it's printed. What's there already is on, and goes with
/// another click.
function markingTools(key: Key): HTMLElement[] {
  const now = marked!;
  /// The one of `kind` picked, or at the place picked.
  const there = (kind: Marking["kind"]) =>
    picked?.kind === kind ? picked : now.markings.find((m) => m.kind === kind && compare(m.offset, markAt) === 0);
  const add = (kind: Exclude<Marking["kind"], "slur" | "lyric">) => {
    const made = newMarking(kind, now, key[1], measureAt(key).length, markAt);
    const was = removedMarkings.get(removedId(key, kind));
    if (was) {
      // It comes back once; the next one is new.
      removedMarkings.delete(removedId(key, kind));
      const { offset, ...rest } = was;
      // A hairpin ends where it did only if it starts there too.
      Object.assign(made, was.kind !== "hairpin" || compare(offset, markAt) === 0 ? rest : { below: was.below });
    }
    now.markings.push(made);
    return made;
  };
  const tool = (what: Node | string, title: string, on: Marking | undefined, use: () => void) => {
    const b = el("button", { className: `mark-tool${on ? " on" : ""}`, title: on ? `${title}: click to remove it` : title, ariaLabel: title }, what);
    b.dataset.tool = title;
    b.setAttribute("aria-pressed", String(!!on));
    b.onclick = () => (on ? removeMarking(key, on) : use());
    return b;
  };
  const dynamic = (text: string) => {
    const m = there("dynamic");
    return tool(el("i", { className: "dynamic" }, text), text, m?.kind === "dynamic" && m.text === text ? m : undefined, () => {
      picked = Object.assign(m ?? add("dynamic"), { text });
      saveMarkings(key);
    });
  };
  const wedge = (crescendo: boolean) => {
    const m = there("hairpin");
    const name = crescendo ? "Crescendo" : "Diminuendo";
    return tool(hairpin(crescendo), name, m?.kind === "hairpin" && m.crescendo === crescendo ? m : undefined, () => {
      picked = Object.assign(m ?? add("hairpin"), { crescendo });
      saveMarkings(key);
    });
  };
  const slurred = there("slur");
  const slurTool = tool(slur(), "Slur", slurred, () => addSlur(key));
  /// One with something to write in it; what it said before comes back.
  const written = (kind: "words" | "rehearsal" | "tempo" | "chord", what: Node, title: string) =>
    tool(what, title, there(kind), () => {
      const again = removedMarkings.has(removedId(key, kind));
      picked = add(kind);
      renderMarkings(key);
      if (!again) $("markings-body").querySelector<HTMLInputElement>(".marking input")?.select();
      if (!isBlank(picked)) saveMarkings(key, false);
    });
  const sung = noteAt(sungOn(now), markAt);
  const lyric = picked && isLyric(picked) ? picked : sung && lyricAt(now, sung);
  const lyricTool = tool(el("span", { className: "lyric" }, "la-la"), "Lyrics", lyric, () => {
    if (sung) writeLyric(key, sung);
    else toast("There is no note in this bar to sing on.");
  });
  const tempo = el("span", { className: "tempo" });
  tempo.innerHTML = glyph(false, 2, 0);
  tempo.append("=");
  return [
    el("div", { className: "mark-tools" }, ...DYNAMICS.slice(0, 8).map(dynamic), wedge(true), wedge(false), slurTool),
    el(
      "div",
      { className: "mark-tools" },
      ...DYNAMICS.slice(8).map(dynamic),
      written("chord", chordFace("C7"), "Chord"),
      written("words", el("i", { className: "words" }, "Text"), "Text"),
      lyricTool,
      written("tempo", tempo, "Tempo"),
      written("rehearsal", el("span", { className: "rehearsal" }, "A"), "Rehearsal mark"),
    ),
  ];
}

/// A slur from the note at the place picked to the bar's last note, or
/// from that one, to the next bar's first.
async function addSlur(key: Key) {
  const now = marked!;
  const [p, measure] = key;
  const voice = Math.max(0, now.notes.findIndex((notes) => notes.length > 0));
  const notes = now.notes[voice] ?? [];
  const from = slurStart(notes, markAt);
  if (!from) return toast("There is no note in this bar for a slur to start at.");
  const already = now.markings.find((m) => m.kind === "slur" && m.voice === voice && compare(m.offset, from) === 0);
  if (already) return pickMarking(key, already);
  let to = { to_measure: measure, to: notes[notes.length - 1] };
  if (compare(to.to, from) <= 0) {
    const next = measure + 1 < doc!.session.parts[p].measures.length ? await markingsOf([p, measure + 1]).catch(() => null) : null;
    // Another bar may have been selected meanwhile.
    if (marked !== now || !same(current, key)) return;
    const first = next?.notes[voice]?.[0];
    if (!first) return toast("There is no note after this one for a slur to go to.");
    to = { to_measure: measure + 1, to: first };
  }
  picked = { kind: "slur", voice, offset: from, below: false, ...to };
  now.markings.push(picked);
  saveMarkings(key);
}

const isBlank = (m: Marking) => "text" in m && !m.text.trim();

/// The syllable at `at` of the verse being written, if there is one.
const lyricAt = (now: BarMarkings, at: Fraction) =>
  now.markings.find((m): m is Lyric => isLyric(m) && m.verse === verseNow && compare(m.offset, at) === 0);

/// Opens the syllable on the note at `at` to be written, a new one if
/// there's none.
function writeLyric(key: Key, at: Fraction) {
  const now = marked!;
  markAt = at;
  picked = lyricAt(now, at) ?? null;
  if (!picked) {
    picked = { kind: "lyric", verse: verseNow, text: "", then: "space", offset: at, below: true };
    now.markings.push(picked);
  }
  renderMarkings(key);
  $("markings-body").querySelector<HTMLInputElement>(".marking input")?.select();
}

/// Goes on from the note at `at` to the next one, in this bar or the
/// first later one with notes; after the last, stays.
async function nextLyric(key: Key, at: Fraction) {
  const [p, measure] = key;
  const next = sungOn(marked!).find((f) => compare(f, at) > 0);
  if (next) return writeLyric(key, next);
  const count = doc!.session.parts[p].measures.length;
  for (let i = measure + 1; i < count; i++) {
    const there = await markingsOf([p, i]).catch(() => null);
    if (!same(current, key)) return;
    if (!there || !sungOn(there).length) continue;
    select([p, i]);
    await markingsShown;
    // Another bar may have been selected meanwhile.
    const first = marked && sungOn(marked)[0];
    if (first && same(current, [p, i])) writeLyric([p, i], first);
    return;
  }
  focusPicked();
}

/// What can be set of the marking picked; it's saved at once.
function markingRow(key: Key, m: Marking): HTMLElement {
  const now = marked!;
  const save = () => saveMarkings(key);
  /// Whether what was written last could be saved.
  let saved: Promise<boolean> = Promise.resolve(true);
  const chord =
    m.kind === "chord"
      ? chordButtons(m, () => {
          $("marking-row").querySelector("input")!.value = chordTyped(m.text);
          chord!.refresh();
          saveMarkings(key, false);
        })
      : null;
  const input = (label: string, value: string, className: string, change: (value: string) => void) => {
    const field = el("input", { type: "text", ariaLabel: label, title: label, placeholder: label, value, className });
    field.addEventListener("change", () => {
      change(field.value.trim());
      // The fields aren't drawn again: another may just have been clicked.
      saved = saveMarkings(key, false);
      chord?.refresh();
    });
    field.addEventListener("keydown", async (e) => {
      if (m.kind === "chord" && e.key === " ") {
        // On to the next beat's chord.
        e.preventDefault();
        field.blur();
        if ((await saved) && same(current, key)) nextChord(key, m);
        return;
      }
      // Shift and space is a space: two words can share a note.
      const typed = isLyric(m) && !(e.shiftKey && e.key === " ") && !e.isComposing && AFTER.find(([, by]) => by === e.key);
      if (isLyric(m) && typed) {
        // On to the next note.
        e.preventDefault();
        // Going over what's there already leaves it as it is.
        const [then] = typed;
        const changes = field.value.trim() !== m.text || then !== "space";
        const other = changes && then !== m.then && field.value.trim() !== "";
        if (changes) m.then = then;
        const before = saved;
        field.blur();
        if (other && saved === before) saved = saveMarkings(key, false);
        if ((await saved) && same(current, key)) await nextLyric(key, m.offset);
        return;
      }
      if (e.key === "Enter" || e.key === "Escape") {
        field.blur();
        focusPicked();
      } else if (e.key === "Backspace" && !field.value) {
        // Nothing left to delete but the marking.
        e.preventDefault();
        removeMarking(key, m);
      }
    });
    return field;
  };

  const fields: (HTMLElement | string)[] = [];
  switch (m.kind) {
    case "dynamic":
      fields.push(face(m) as HTMLElement);
      break;
    case "hairpin":
      fields.push("until", ...hairpinEnd(key, m, save));
      break;
    case "slur":
      fields.push(...slurFields(key, m, save));
      break;
    case "tempo":
      fields.push(
        el(
          "span",
          { className: "beats" },
          ...BEATS.map(([den, dotted, name]) => {
            const b = el("button", { className: m.beat_den === den && m.dotted === dotted ? "on" : "", title: name, ariaLabel: name });
            b.innerHTML = glyph(false, Math.log2(den), dotted ? 1 : 0);
            b.addEventListener("click", () => {
              Object.assign(m, { beat_den: den, dotted });
              save();
            });
            return b;
          }),
        ),
        "=",
        input("Beats a minute", String(m.per_minute), "short", (v) => (m.per_minute = Math.round(Number(v)) || 0)),
      );
      break;
    case "words":
      fields.push(input("Text", m.text, "", (v) => (m.text = v)));
      break;
    case "rehearsal":
      fields.push(input("Rehearsal mark", m.text, "short", (v) => (m.text = v)));
      break;
    case "lyric": {
      const field = input("Syllable", m.text, "syllable", (v) => (m.text = v));
      field.title = "Space goes on to the next note's word, - to the next syllable, _ draws a line. ⇧Space: a space";
      const verse = el("select", { ariaLabel: "Verse", title: "Verse" });
      const last = Math.max(m.verse, ...now.markings.filter(isLyric).map((o) => o.verse));
      for (let v = 1; v <= Math.min(last + 1, MOST_VERSES); v++) {
        verse.append(el("option", { value: String(v), selected: v === m.verse }, `Verse ${v}`));
      }
      verse.addEventListener("change", () => {
        // To that verse's syllable on this note.
        verseNow = Number(verse.value);
        writeLyric(key, m.offset);
      });
      const after = AFTER.map(([then, , title, sign]) => {
        const b = el("button", { className: `mark-tool${m.then === then ? " on" : ""}`, title, ariaLabel: title }, sign);
        b.setAttribute("aria-pressed", String(m.then === then));
        b.addEventListener("click", () => {
          m.then = then;
          if (isBlank(m)) renderMarkings(key);
          else save();
        });
        return b;
      });
      fields.push(verse, field, el("span", { className: "after-syllable" }, ...after));
      break;
    }
    case "chord": {
      const field = input("Chord symbol", chordTyped(m.text), "chord", (v) => (m.text = chordText(v)));
      field.placeholder = "Cm7, F#dim, Bb/D";
      field.title = "Space goes on to the next beat";
      fields.push(field);
      break;
    }
  }
  const actions = el("span", { className: "marking-actions" }, el("span", { className: "at" }, placeName(m.offset, now.beat_den)));
  if (movable(m)) {
    actions.append(
      chip(m.below ? "Move above" : "Move below", "Put it on the other side of the staff", () => {
        m.below = !m.below;
        if (isBlank(m)) renderMarkings(key);
        else save();
      }),
    );
  }
  actions.append(chip("Remove", "Remove it (⌫)", () => removeMarking(key, m)));
  const row = el("div", { className: `marking of-${m.kind}` }, ...fields, actions);
  if (chord) row.append(...chord.rows);
  return row;
}

/// A chord symbol put together by its root and kind. `refresh` shows it
/// as it is after it was typed; the buttons stay, as one of them may be
/// what was clicked.
function chordButtons(m: { text: string }, save: () => void): { rows: HTMLElement[]; refresh: () => void } {
  // With no root yet, or for "N.C.", it's a C.
  const parts = () => {
    const { root, suffix, bass } = chordParts(m.text);
    return root ? { letter: root[0], sign: root.slice(1), suffix, bass } : { letter: "", sign: "", suffix: "", bass: "" };
  };
  type Parts = ReturnType<typeof parts>;
  const shown: (() => void)[] = [];
  /// One that changes some of the parts, on if they're so already.
  const button = (title: string, what: (now: Parts) => Node | string, to: (now: Parts) => Partial<Parts>, on: (now: Parts) => boolean) => {
    const b = el("button", { className: "mark-tool", title, ariaLabel: title });
    b.addEventListener("click", () => {
      const now = parts();
      const { letter, sign, suffix, bass } = { ...now, letter: now.letter || "C", ...to(now) };
      m.text = `${letter}${sign}${suffix}${bass}`;
      save();
    });
    shown.push(() => {
      const now = parts();
      b.replaceChildren(what(now));
      b.classList.toggle("on", on(now));
      b.setAttribute("aria-pressed", String(on(now)));
    });
    return b;
  };
  const rows = [
    el(
      "div",
      { className: "mark-tools" },
      ...[..."CDEFGAB"].map((letter) => button(`Root ${letter}`, () => letter, () => ({ letter }), (now) => now.letter === letter)),
      ...[["♭", "Flat"], ["♯", "Sharp"]].map(([sign, name]) =>
        button(name, () => sign, (now) => ({ sign: now.sign === sign ? "" : sign }), (now) => now.sign === sign),
      ),
    ),
    el(
      "div",
      { className: "mark-tools chord-kinds" },
      ...CHORDS.map(([suffix, name]) =>
        button(
          name,
          (now) => chordFace(`${now.letter || "C"}${now.sign}${suffix}`),
          () => ({ suffix }),
          (now) => now.letter !== "" && now.suffix === suffix,
        ),
      ),
    ),
  ];
  const refresh = () => shown.forEach((show) => show());
  refresh();
  return { rows, refresh };
}

/// A chord symbol as it's typed.
const chordTyped = (text: string) => text.replace(/♭/g, "b").replace(/♯/g, "#");

/// Goes on from a chord symbol to the one at the next beat, a new one if
/// there's none; after the last beat, stays.
function nextChord(key: Key, m: Marking) {
  const now = marked!;
  const next = now.places.find((f) => (f.num * now.beat_den) % f.den === 0 && compare(f, m.offset) > 0);
  if (!next) {
    focusPicked();
    return;
  }
  markAt = next;
  picked = now.markings.find((o) => o.kind === "chord" && compare(o.offset, next) === 0) ?? null;
  if (!picked) {
    picked = newMarking("chord", now, key[1], measureAt(key).length, next);
    now.markings.push(picked);
  }
  renderMarkings(key);
  $("markings-body").querySelector<HTMLInputElement>(".marking input")?.select();
}

/// Opens the chord symbol at `at` again with what was typed there, which
/// isn't one.
function chordRefused(key: Key, at: Fraction, typed: string) {
  const now = marked!;
  picked = now.markings.find((m) => m.kind === "chord" && compare(m.offset, at) === 0) ?? null;
  if (!picked) {
    picked = newMarking("chord", now, key[1], measureAt(key).length, at);
    now.markings.push(picked);
  }
  markAt = at;
  renderMarkings(key);
  const field = $("markings-body").querySelector<HTMLInputElement>(".marking input")!;
  field.value = typed;
  field.classList.add("refused");
  field.select();
}

/// A slur's voice, if there are several, and the note it ends at: the bar,
/// and which of the notes in it.
function slurFields(key: Key, m: Extract<Marking, { kind: "slur" }>, save: () => void): (HTMLElement | string)[] {
  const [p, i] = key;
  const now = marked!;
  /// The notes of `voice` it can end at in a bar.
  const endings = (to: BarMarkings, measure: number, voice: number, from: Fraction) =>
    (to.notes[voice] ?? []).filter((f) => measure > i || compare(f, from) > 0);
  const notesOf = async (measure: number) => (measure === i ? now : markingsOf([p, measure]));
  /// Changes it to end at the last note of `measure`, if there is one.
  const end = async (measure: number, voice = m.voice) => {
    const to = await notesOf(measure).catch(() => null);
    if (marked !== now || !now.markings.includes(m)) return;
    const offset = slurStart(now.notes[voice] ?? [], m.offset);
    const last = to && offset && endings(to, measure, voice, offset).pop();
    if (last) {
      Object.assign(m, { voice, offset, to_measure: measure, to: last });
      save();
    } else {
      toast("There is no note there for the slur to go to.");
      renderMarkings(key);
    }
  };
  const bar = endBar(key, m);
  bar.addEventListener("change", () => end(Number(bar.value)));
  const place = el("select", { ariaLabel: "Note it ends at in that bar", title: "Note it ends at in that bar" });
  notesOf(m.to_measure).then(
    (to) => {
      const all = endings(to, m.to_measure, m.voice, m.offset);
      if (!all.some((f) => compare(f, m.to) === 0)) all.push(m.to);
      place.replaceChildren(
        ...all.sort(compare).map((f) => option(placeValue(f), placeName(f, to.beat_den), compare(f, m.to) === 0)),
      );
    },
    () => {},
  );
  place.addEventListener("change", () => {
    m.to = placeOf(place.value);
    save();
  });
  const fields: (HTMLElement | string)[] = ["to the note in", bar, "at", place];
  if (now.notes.length > 1) {
    const voice = el(
      "select",
      { ariaLabel: "Voice it's over", title: "Voice it's over" },
      ...now.notes.map((_, v) => option(String(v), `voice ${v + 1}`, v === m.voice)),
    );
    voice.addEventListener("change", () => end(m.to_measure, Number(voice.value)));
    fields.unshift(voice);
  }
  return fields;
}

/// The bars a hairpin or slur can end in, to choose from.
function endBar([p, i]: Key, m: Line): HTMLSelectElement {
  const measures = doc!.session.parts[p].measures;
  // Two lines of music or so; further if it's there already.
  const last = Math.min(measures.length - 1, Math.max(i + 12, m.to_measure));
  return el(
    "select",
    { ariaLabel: "Bar it ends in", title: "Bar it ends in" },
    ...Array.from({ length: last - i + 1 }, (_, n) => {
      const to = i + n;
      return option(String(to), n === 0 ? "this bar" : `bar ${barNumbers[p][to]}`, to === m.to_measure);
    }),
  );
}

/// Where a hairpin ends: the bar, and the place in it. The places are
/// those of the bar it ends in.
function hairpinEnd(key: Key, m: Extract<Marking, { kind: "hairpin" }>, save: () => void): HTMLElement[] {
  const [p, i] = key;
  const measures = doc!.session.parts[p].measures;
  const bar = endBar(key, m);
  bar.addEventListener("change", () => {
    m.to_measure = Number(bar.value);
    m.to = measures[m.to_measure].length;
    save();
  });
  const place = el("select", { ariaLabel: "Where it ends in that bar", title: "Where it ends in that bar" });
  const fill = (to: BarMarkings) => {
    const end = measures[m.to_measure].length;
    const all = to.places.filter((f) => m.to_measure > i || compare(f, m.offset) > 0);
    if (compare(m.to, end) !== 0 && !all.some((f) => compare(f, m.to) === 0)) all.push(m.to);
    place.replaceChildren(
      ...all.sort(compare).map((f) => option(placeValue(f), placeName(f, to.beat_den), compare(f, m.to) === 0)),
      option(placeValue(end), "the end", compare(m.to, end) === 0),
    );
  };
  if (m.to_measure === i) fill(marked!);
  else markingsOf([p, m.to_measure]).then(fill, () => {});
  place.addEventListener("change", () => {
    m.to = placeOf(place.value);
    save();
  });
  return [bar, place];
}

/// Whether two are the same one, though a hairpin's end may have changed.
const sameMarking = (a: Marking, b: Marking) =>
  a.kind === b.kind &&
  a.below === b.below &&
  compare(a.offset, b.offset) === 0 &&
  (a.kind !== "slur" || b.kind !== "slur" || a.voice === b.voice) &&
  (a.kind !== "lyric" || b.kind !== "lyric" || a.verse === b.verse) &&
  (!("text" in a) || !("text" in b) || a.text === b.text);

/// Whether these are the same markings, in whatever order.
function sameAll(a: Marking[], b: Marking[]): boolean {
  const plain = (all: Marking[]) =>
    all.map((m) => JSON.stringify(Object.entries(m).sort(([x], [y]) => (x < y ? -1 : 1)).map(([k, v]) => [k, typeof v === "object" ? v.num / v.den : v]))).sort();
  return String(plain(a)) === String(plain(b));
}

let markingsSent = 0;
/// Saves the bar's markings and shows them as they came out (hairpins
/// can cut each other short), in the readings' notation too. False if
/// they can't be saved.
async function saveMarkings(key: Key, redraw = true): Promise<boolean> {
  const [part, measure] = key;
  const ticket = ++markingsSent;
  const blank = marked!.markings.filter((m) => isBlank(m) && m === picked);
  const markings = marked!.markings.filter((m) => !isBlank(m));
  const from = runningIn(marked!);
  if (redraw) renderMarkings(key);
  let now: BarMarkings;
  try {
    now = await invoke<BarMarkings>("set_markings", { part, measure, markings });
  } catch (e) {
    const chord = picked?.kind === "chord" && String(e).includes("chord symbol") ? { ...picked } : null;
    toast(chord ? `“${chord.text}” isn't a chord symbol transcribr knows.` : `Couldn't change that: ${e}`);
    if (ticket === markingsSent && same(current, key)) {
      await showMarkings(key);
      if (chord && marked && same(current, key)) chordRefused(key, chord.offset, chord.text);
    }
    return false;
  }
  measureAt(key).marked_by_hand = true;
  for (const m of now.markings) if (isLine(m)) measureAt([part, m.to_measure]).marked_by_hand = true;
  markChanged();
  if (ticket !== markingsSent || !same(current, key)) return true;
  if (sameAll(now.markings, markings) && String(runningIn(now)) === String(from)) {
    // As shown already, but for what was typed.
    if (!redraw) drawMarkings(key);
  } else if (redraw) {
    const was = picked;
    marked = { ...now, markings: [...now.markings, ...blank] };
    picked = was && (marked.markings.find((m) => m === was || sameMarking(m, was)) ?? null);
    if (picked) markAt = picked.offset;
    renderMarkings(key);
  } else {
    drawMarkings(key);
  }
  if (sourceOf(key) === measure) redrawReadings(key);
  return true;
}

// ---- Writing the rhythm by hand ----

/// What a measure's `reading` ties on into the next one, voice by voice.
const tiesOut = (reading: Reading | undefined): Pitch[][] =>
  (reading?.voices ?? []).map((v) => {
    const last = v.events[v.events.length - 1];
    return last?.kind === "notes" ? last.tied : [];
  });

/// `reading` as notes to change, in a measure of the part.
function draftOf([p, i]: Key, reading: Reading): Draft {
  const { measures } = doc!.session.parts[p];
  let clef: Clef | null = null;
  let key = 0;
  for (const earlier of measures.slice(0, i + 1)) {
    clef = earlier.attributes.clef ?? clef;
    key = earlier.attributes.key ?? key;
  }
  return new Draft(structuredClone(reading), measures[i].length, middleLine(clef), key);
}

const readingOf = ([p, i]: Key): Reading => {
  const m = measureAt([p, sourceOf([p, i])]);
  return m.readings[m.chosen] ?? m.readings[0];
};

/// "Bar 5", or "Bars 5–8" for a rest of several.
function barName([p, i]: Key): string {
  const [n, { count }] = [barNumbers[p][i], measureAt([p, i])];
  return count > 1 ? `Bars ${n}–${n + count - 1}` : `Bar ${n}`;
}

/// Opens the editor on the current bar, or on those of its part from
/// `first` to `last`. What has been written in any of them is kept.
function openEditor(first = current?.[1], last = first) {
  if (!current || first === undefined || last === undefined) return;
  const p = current[0];
  clearTimeout(peekTimer);
  peekedFrom = null;
  const before = new Map(writingBars.map((b) => [b.measure, b]));
  const at = writingBars.find((b) => b.draft === draft)?.measure;
  const several = last > first;
  const measures = Array.from({ length: last - first + 1 }, (_, k) => first + k);
  writingBars = measures.map((measure) => {
    const key: Key = [p, measure];
    const kept = before.get(measure);
    const own = draftOf(key, readingOf(key));
    const source = sourceOf(key);
    const chips = el("div", { className: "voices" });
    const fit = several ? el("span", { className: "fit" }) : $("fit");
    const row = el("div", { className: "draft-bar" });
    if (several) {
      const m = measureAt(key);
      const why = source !== measure
        ? [`same as bar ${barNumbers[p][source]}`]
        : m.reviewed ? ["checked"] : [...new Set([...m.flags, ...(m.readings[m.chosen]?.flags ?? [])])].map(reason);
      const about = el("span", { className: "hint", title: why.join(" · ") }, why.join(" · "));
      row.append(el("div", { className: "draft-head" }, el("b", {}, barName(key)), about, fit), scanOf(key), el("div", { className: "drawn" }));
    }
    row.append(chips);
    const bar: WrittenBar = {
      measure,
      draft: kept?.draft ?? own,
      start: kept?.start ?? JSON.stringify(own.reading()),
      follows: kept ? kept.follows : source !== measure ? source : null,
      row, chips, fit,
      music: several ? null : $("draft-notation"),
      drawn: "",
    };
    row.addEventListener("mousedown", (e) => {
      if (bar.draft !== draft && !(e.target as HTMLElement).closest("button")) edit(() => writeIn(bar));
    });
    return bar;
  });
  // The anchor a later Shift+click goes from stays, if it's among them.
  if (current[1] < first || current[1] > last) current = [p, Math.max(first, Math.min(last, current[1]))];
  draft = (writingBars.find((b) => b.measure === at) ?? writingBars[0]).draft;
  $("draft-notation").replaceChildren();
  $("draft-notation").classList.remove("stale");
  writtenLines = several ? linesOfRun(p) : [];
  $("chips").replaceChildren(
    ...(several
      ? writtenLines.map(({ bars, svg }) => el("div", { className: "draft-line" }, ...bars.map((b) => b.row), svg))
      : [writingBars[0].row]),
  );
  $("panel").classList.toggle("several", several);
  $("editor-title").textContent = several ? "Your bars" : "Your bar";
  $("use-what").textContent = several ? "Use these bars" : "Use this bar";
  // Down to one, or on from one: the rest of the panel is about them too.
  runShown = several || (before.size > 0 && runShown);
  if (runShown) {
    lookalikesOfCurrent = [];
    showRun(p, measures);
    updateBoxes();
  }
  $("choose").hidden = true;
  $("measure-signatures").hidden = true;
  $("markings").hidden = true;
  $("same-bars").hidden = true;
  $("editor").hidden = false;
  renderEditor();
  showHistory();
}

/// How high a staff is drawn in the editor of several bars, and the room
/// over and under it, in staves.
const RUN_STAFF = 28;
const RUN_ROOM = 1.1;

/// A bar as it is on the page, from barline to barline.
function scanOf([p, i]: Key): HTMLCanvasElement {
  const { measures } = doc!.session.parts[p];
  const canvas = el("canvas", { className: "scan" });
  const at = measures[i].location;
  if (!at) return canvas;
  const { x0, y0, x1, y1 } = placeOfMeasure(measures, i);
  const room = RUN_ROOM * (y1 - y0);
  Object.assign(canvas, { width: x1 - x0 + 1, height: y1 - y0 + 2 * room });
  const ctx = canvas.getContext("2d")!;
  ctx.fillStyle = "#fff";
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  ctx.drawImage(pageImages[at.page], -x0, room - y0);
  return canvas;
}

/// The bars being written, by the line of the score they are on.
function linesOfRun(p: number): WrittenLine[] {
  const lines: WrittenLine[] = [];
  const { measures } = doc!.session.parts[p];
  writingBars.forEach((bar, k) => {
    if (k === 0 || measures[bar.measure].new_system) {
      const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
      svg.classList.add("rendering");
      svg.setAttribute("aria-hidden", "true");
      lines.push({ bars: [], svg });
    }
    lines[lines.length - 1].bars.push(bar);
  });
  return lines;
}

/// Gives the bars of each line the widths they have in the score, or more
/// if their notes need it.
function spreadRun(p: number) {
  const { measures } = doc!.session.parts[p];
  for (const { bars } of writtenLines) {
    const places = bars.map((b) => (measures[b.measure].location ? placeOfMeasure(measures, b.measure) : null));
    const found = places.flatMap((b) => b ?? []);
    const scale = found.length ? RUN_STAFF / Math.max(1, found[0].y1 - found[0].y0) : 0;
    bars.forEach((bar, k) => {
      const b = places[k];
      bar.row.style.flexBasis = `${b ? Math.floor(scale * (b.x1 - b.x0 + 1)) : 200}px`;
    });
  }
}

/// Draws the bars being written on their lines, those that changed or have
/// another place now, and joins what goes over the barlines. Stops once
/// `late` says so.
async function drawRun(snippets: Map<WrittenBar, PlacedSnippet>, late: () => boolean) {
  for (const { bars, svg } of writtenLines) {
    const [first] = bars;
    const y0 = RUN_ROOM * RUN_STAFF;
    svg.style.top = `${first.row.querySelector<HTMLElement>(".drawn")!.offsetTop}px`;
    svg.style.width = `${bars.reduce((sum, b) => sum + b.row.offsetWidth, 0)}px`;
    for (const bar of bars) {
      const snippet = snippets.get(bar);
      if (!snippet) continue;
      const x0 = bar.row.offsetLeft;
      const box: PlacedBox = { x0, y0, x1: x0 + bar.row.offsetWidth - 1, y1: y0 + RUN_STAFF, head: null };
      const from = JSON.stringify([snippet, box]);
      if (from === bar.drawn) continue;
      const music = document.createElementNS("http://www.w3.org/2000/svg", "g");
      music.append(...(await renderPlaced(snippet, box)));
      if (late()) return;
      bar.music?.remove();
      svg.append(music);
      Object.assign(bar, { music, drawn: from });
    }
    const drawings = bars.map((b) => b.music ?? undefined);
    drawings.forEach((music, k) => joinTies(music, drawings[k + 1]));
    joinTies(undefined, drawings[0]);
    joinLines(drawings);
  }
}

/// The bars being written, in the head of the panel.
function showRun(p: number, measures: number[]) {
  const all = measures.map((i) => measureAt([p, i]));
  const last = all[all.length - 1];
  const [from, to] = [barNumbers[p][measures[0]], barNumbers[p][measures[measures.length - 1]] + Math.max(1, last.count) - 1];
  $("panel-empty").hidden = true;
  $("panel-measure").hidden = false;
  $("measure-title").textContent = from === to ? `Bar ${from}` : `Bars ${from}–${to}`;
  const pages = [...new Set(all.flatMap((m) => (m.location ? [m.location.page + 1] : [])))];
  const { parts } = doc!.session;
  $("measure-where").textContent = [
    parts.length > 1 ? partNames(bars)[p] : "",
    pages.length ? `page${pages.length > 1 ? "s" : ""} ${pages.join(", ")}` : "",
  ].filter(Boolean).join(" · ");
  $("reasons").replaceChildren();
  drawCrop(all[0]);
}

/// Leaves the editor, without what was written.
function closeEditor() {
  draft = null;
  writingBars = [];
  writtenLines = [];
  $("panel").classList.remove("several");
  $("choose").hidden = false;
  $("measure-signatures").hidden = false;
  $("markings").hidden = false;
  $("same-bars").hidden = false;
  $("editor").hidden = true;
  [written, unwritten] = [[], []];
  tellUnsaved();
  showHistory();
}

/// The bars being written, at some time.
type Written = { measure: number; state: string; follows: number | null; active: boolean }[];
/// Before each of the last changes to them, and after each of those undone.
let written: Written[] = [];
let unwritten: Written[] = [];

const writtenNow = (): Written =>
  writingBars.map((b) => ({ measure: b.measure, state: b.draft.state(), follows: b.follows, active: b.draft === draft }));

function undoWriting(again: boolean) {
  const [from, to] = again ? [unwritten, written] : [written, unwritten];
  const then = from.pop();
  if (!then) return;
  to.push(writtenNow());
  for (const { measure, state, follows, active } of then) {
    const bar = writingBars.find((b) => b.measure === measure);
    if (!bar) continue;
    bar.draft.restore(state);
    bar.follows = follows;
    if (active) draft = bar.draft;
  }
  renderEditor();
  showHistory();
}

/// Closes it; after several bars, back to the one it was opened from.
function cancelEditor() {
  closeEditor();
  if (current && runShown) select(current);
}

/// Has the keys and buttons go to `bar`, at its start or (`atEnd`) after
/// its last note, in the same voice if it has it.
function writeIn(bar: WrittenBar, atEnd = false) {
  const voice = draft?.voice ?? 0;
  draft = bar.draft;
  draft.setVoice(voice < draft.voices.length ? voice : 0);
  if (atEnd) draft.select(draft.notes.length);
}

/// ← and →, on into the next bar with this voice.
function moveNote(by: 1 | -1) {
  const d = draft!;
  const at = writingBars.findIndex((b) => b.draft === d);
  const others = by > 0 ? writingBars.slice(at + 1) : writingBars.slice(0, at).reverse();
  const beside = others.find((b) => d.voice < b.draft.voices.length);
  if (beside && (by < 0 ? d.selected === 0 : d.atEnd)) writeIn(beside, by < 0);
  else d.select(d.selected + by);
}

/// Writes a pitch; after the last note of a full bar, in the next one.
function writePitch(name: string) {
  const next = writingBars[writingBars.findIndex((b) => b.draft === draft) + 1];
  if (next && draft!.voice < next.draft.voices.length && draft!.atEnd && draft!.full) writeIn(next);
  draft!.write(name);
}

/// Brings the bars that depend on others up to date with them: those that
/// play the same as one being written, and ties over the barlines.
function followOthers() {
  const p = current![0];
  for (const bar of writingBars) {
    const source = writingBars.find((b) => b.measure === bar.follows);
    if (!source) continue;
    const reading = source.draft.reading();
    if (JSON.stringify(reading) !== JSON.stringify(bar.draft.reading())) {
      const active = bar.draft === draft;
      bar.draft = draftOf([p, bar.measure], reading);
      if (active) draft = bar.draft;
    }
  }
  writingBars.forEach(({ measure, draft: d }, k) => {
    d.tiedFrom = measure === 0 ? [] : tiesOut(k ? writingBars[k - 1].draft.reading() : readingOf([p, measure - 1]));
  });
}

/// The notes of a bar being written: of the voice chosen, or with several
/// bars, of all its voices, under each other.
function renderChips(bar: WrittenBar) {
  const { voices, voice } = bar.draft;
  const shown = writingBars.length > 1 ? voices.map((_, v) => v) : [voice];
  bar.chips.replaceChildren(...shown.map((v) => voiceChips(bar, v)));
}

function voiceChips(bar: WrittenBar, voice: number): HTMLElement {
  const { draft: d } = bar;
  const notes = d.voices[voice];
  const active = d === draft && d.voice === voice;
  const chips = el("div", { className: "chips" });
  const at = (i: number) =>
    edit(() => {
      if (bar.draft !== draft) writeIn(bar);
      if (draft!.voice !== voice) draft!.setVoice(voice);
      draft!.select(i);
    });
  // Notes in a tuplet are grouped under its number.
  let group: HTMLElement | null = null;
  notes.forEach((n, i) => {
    const chip = el("button", {
      className: `chip${active && i === d.selected ? " selected" : ""}${n.rest ? " rest" : ""}`,
      title: `${n.dots ? ["", "dotted ", "double-dotted "][n.dots] : ""}${VALUES[n.value]}${n.rest ? " rest" : ""}${n.marks.map((m) => `, ${markName(m).toLowerCase()}`).join("")}`,
    });
    chip.innerHTML =
      (i === 0 && d.tiedIn(voice).length ? `<span class="tie in" title="Tied from the bar before">‿</span>` : "") +
      glyph(n.rest, n.value, n.dots) +
      (n.tied.length ? `<span class="tie">‿</span>` : "");
    if (!n.rest && !n.slash) chip.append(el("span", { className: "pitch" }, n.pitches.map(pitchName).join(" ")));
    if (n.marks.length) {
      const marks = el("span", { className: "note-marks" });
      marks.innerHTML = n.marks.map((m) => markIcon(m, 13)).join("");
      chip.append(marks);
    }
    chip.addEventListener("click", () => at(i));
    if (n.tuplet === null) {
      group = null;
      chips.append(chip);
      return;
    }
    if (!group || notes[i - 1]?.tuplet !== n.tuplet) {
      group = el("span", { className: "tuplet" });
      group.dataset.actual = String(d.ratio(n).actual);
      chips.append(group);
    }
    group.append(chip);
  });
  // The end of the voice, where typing adds notes.
  const end = el("button", {
    className: `chip end${active && d.atEnd ? " selected" : ""}`,
    title: "After the last note: type A–G to add a note, 0 a rest",
  }, "+");
  end.addEventListener("click", () => at(notes.length));
  chips.append(end);
  return chips;
}

/// Shows the draft, then asks the Rust side whether it fits and draws it.
function renderEditor() {
  followOthers();
  tellUnsaved();
  const d = draft!;
  const add = el("button", { className: "voice-add", title: "Add a voice of rests to write in" }, "+ Voice");
  add.disabled = d.voices.length >= MAX_VOICES;
  add.addEventListener("click", () => edit(() => d.addVoice()));
  const remove = el("button", { className: "voice-remove", title: `Remove voice ${d.voice + 1}` }, "Remove voice");
  remove.hidden = d.voices.length < 2;
  remove.addEventListener("click", () => edit(() => d.removeVoice()));
  $("voice-tabs").replaceChildren(
    ...d.voices.map((_, v) => {
      const tab = el("button", { className: v === d.voice ? "on" : "" }, `Voice ${v + 1}`);
      tab.addEventListener("click", () => edit(() => d.setVoice(v)));
      return tab;
    }),
    add,
    remove,
  );

  for (const bar of writingBars) {
    renderChips(bar);
    bar.row.classList.toggle("on", bar.draft === d);
  }
  if (writingBars.length > 1) {
    spreadRun(current![0]);
    const { row } = writingBars.find((b) => b.draft === d)!;
    (row.querySelector(".chip.selected") ?? row).scrollIntoView({ block: "nearest", inline: "nearest" });
    document.querySelectorAll<HTMLElement>(".box.current").forEach((box) =>
      box.classList.toggle("active", writingBars.some((b) => b.draft === d && box.dataset.key === `${current![0]}/${b.measure}`)),
    );
  }

  const note = d.note;
  const value = note ?? d.next;
  document.querySelectorAll<HTMLElement>("#values button").forEach((b) => {
    b.classList.toggle("on", Number(b.dataset.value) === value.value);
  });
  $("t-dot").classList.toggle("on", value.dots === 1);
  $("t-double-dot").classList.toggle("on", value.dots === 2);
  $("t-rest").classList.toggle("on", !!note?.rest);
  // At the end, marks go to the last note, as arrows do.
  const marked = note ?? d.notes[d.notes.length - 1];
  document.querySelectorAll<HTMLButtonElement>("#tools button[data-mark]").forEach((b) => {
    const mark = b.dataset.mark as Mark;
    b.classList.toggle("on", !!marked?.marks.includes(mark));
    b.disabled = !marked || !fits(mark, marked.rest);
  });
  // One that's hidden isn't kept from sight if the note has it.
  if (value.dots === 2 || marked?.marks.some((m) => OTHERS.includes(m))) $("mark-row").hidden = false;
  $("t-marks").classList.toggle("on", !$("mark-row").hidden);
  $("t-tie").classList.toggle("on", !!note?.tied.length);
  ($("t-tie") as HTMLButtonElement).disabled = !note || note.rest;
  const { actual, normal } = note ? d.ratio(note) : { actual: 1, normal: 1 };
  const inTuplet = note?.tuplet != null;
  $("t-triplet").classList.toggle("on", inTuplet && actual === 3 && normal === 2);
  $("t-tuplet").classList.toggle("on", inTuplet && !(actual === 3 && normal === 2));
  $("t-tuplet").textContent = inTuplet ? `Tuplet ${actual}:${normal}` : "Tuplet…";
  ($("t-remove") as HTMLButtonElement).disabled = d.notes.length === 1;
  checkDraft();
}

let drawn = 0;
/// Whether the drafts add up, and their notation: of one that's short, with
/// the rests that using it will fill it up with. Answers to earlier drafts
/// that arrive late are dropped.
async function checkDraft() {
  const ticket = ++drawn;
  const rows = [...writingBars];
  const several = rows.length > 1;
  const use = $<HTMLButtonElement>("edit-use");
  const problems: string[] = [];
  const say = (bar: WrittenBar, what: string, ok: boolean) => {
    if (!ok) problems.push(`${barName([part, bar.measure])}: ${what.charAt(0).toLowerCase()}${what.slice(1)}`);
    // There is little room over one of several, and more under them.
    bar.fit.textContent = !several ? what : ok ? "✓" : "!";
    bar.fit.title = several ? what : "";
    bar.fit.className = `fit ${ok ? "ok" : "off"}`;
  };
  const part = current![0];
  const bars = rows.map(({ measure, draft: d }) => ({ measure, reading: d.reading(), padded: d.padded() }));
  let usable = true;
  try {
    const views = await invoke<DraftView[]>("draft_bars", { part, bars });
    if (ticket !== drawn) return;
    for (const [k, { snippet, error }] of views.entries()) {
      const bar = rows[k];
      const wrong = error && (typeof error === "string" ? error : describe(error, bar.draft.voices.length));
      if (!snippet) {
        say(bar, wrong ?? "", false);
        bar.music?.classList.add("stale");
        usable = false;
        continue;
      }
      if (!several) {
        const svg = await renderSnippet(snippet);
        if (ticket !== drawn) return;
        bar.music!.innerHTML = svg;
      }
      say(bar, wrong ? `${wrong}: rests will fill it` : "Adds up ✓", !wrong);
      bar.music?.classList.remove("stale");
    }
    if (several) {
      const snippets = views.flatMap(({ snippet }, k): [WrittenBar, PlacedSnippet][] => (snippet ? [[rows[k], snippet]] : []));
      await drawRun(new Map(snippets), () => ticket !== drawn);
      if (ticket !== drawn) return;
    }
  } catch (e) {
    if (ticket !== drawn) return;
    usable = false;
    problems.push(String(e));
    if (!several) say(rows[0], String(e), false);
  }
  use.disabled = !usable;
  if (!several) return;
  $("fit").textContent = problems.join(" · ") || "All bars add up ✓";
  $("fit").className = `fit ${problems.length ? "off" : "ok"}`;
}

/// Makes a change to the draft and shows it.
function edit(change: () => void) {
  if (!draft) return;
  // Keys go to the editor, not to the button last clicked.
  (document.activeElement as HTMLElement | null)?.blur();
  const followers = writingBars.filter((b) => b.follows !== null);
  const before = followers.map((b) => JSON.stringify(b.draft.reading()));
  const [music, all] = [JSON.stringify(writingBars.map((b) => b.draft.reading())), writtenNow()];
  change();
  // Going from note to note is nothing to undo.
  if (JSON.stringify(writingBars.map((b) => b.draft.reading())) !== music) {
    written.push(all);
    unwritten = [];
    showHistory();
  }
  // Written in, it no longer plays the same as another.
  followers.forEach((b, k) => {
    if (JSON.stringify(b.draft.reading()) !== before[k]) b.follows = null;
  });
  renderEditor();
}

async function useDraft() {
  if (!draft || !current) return;
  const part = current[0];
  const used = writingBars.map(({ measure, start, follows, draft: d }) => {
    // A bar that isn't full is filled up with rests. One nothing was
    // changed in is right as it is, and so is one that follows another.
    const reading = d.padded() ?? d.reading();
    const changed = follows === null && JSON.stringify(reading) !== start;
    return { measure, reading: changed ? reading : null };
  });
  let edited: Edited;
  try {
    edited = await invoke<Edited>("edit_bars", { part, bars: used });
  } catch (e) {
    const what = used.length > 1 ? "those bars" : "that bar";
    toast(`Couldn't use ${what}: ${typeof e === "string" ? e : describe(e as ReadingError, 1)}`);
    return;
  }
  used.forEach(({ measure, reading }, k) => {
    const m = measureAt([part, measure]);
    if (reading) {
      m.readings[edited.readings[k]] = { ...reading, cost: 0, flags: [], by_hand: true };
      m.same_as = null;
    }
    m.chosen = edited.readings[k];
    m.reviewed = true;
  });
  flagged = edited.flagged;
  current = [part, used[used.length - 1].measure];
  closeEditor();
  markChanged();
  onward();
}

/// Makes the note a tuplet of `actual` notes, or undoes that one.
function makeTuplet(actual: number, normal?: number) {
  edit(() => {
    const problem = draft!.makeTuplet(actual, normal);
    if (problem) toast(`${problem}.`);
  });
}

/// What the keys that can be changed do while writing a bar.
const WRITING: Partial<Record<ActionId, (d: Draft) => void>> = {
  add: (d) => d.add(),
  rest: (d) => d.toggleRest(),
  dot: (d) => d.toggleDot(),
  tie: (d) => d.toggleTie(),
  respell: (d) => d.respell(),
  longer: (d) => d.scaleValue(-1),
  shorter: (d) => d.scaleValue(1),
  next_longer: (d) => d.stepValue(-1),
  next_shorter: (d) => d.stepValue(1),
  staccato: (d) => d.toggleMark("staccato"),
  tenuto: (d) => d.toggleMark("tenuto"),
  accent: (d) => d.toggleMark("accent"),
  marcato: (d) => d.toggleMark("marcato"),
};

/// Keys while writing a bar, MuseScore's where it has them: [`WRITING`]'s,
/// and those that are always the same: 2–7 for 32nd to whole, 0 rest,
/// + tie, ⌘2–⌘9 a tuplet, A–G a pitch (with Shift, added to the chord), ↑↓ a
/// semitone, ⌘↑↓ an octave.
function editorKey(e: KeyboardEvent): boolean {
  const d = draft!;
  const act = WRITING[actionOf(e, "writing")!];
  if (act) {
    edit(() => act(d));
    return true;
  }
  const value = "765432".indexOf(e.key);
  if (e.metaKey || e.ctrlKey) {
    if (e.key === "ArrowUp" || e.key === "ArrowDown") edit(() => d.moveOctave(e.key === "ArrowUp" ? 1 : -1));
    else if (/^[2-9]$/.test(e.key)) makeTuplet(Number(e.key));
    else return false;
    return true;
  }
  if (value >= 0) edit(() => d.setValue(value));
  else if (/^[a-g]$/i.test(e.key)) {
    const step = e.key.toUpperCase();
    edit(() => (e.shiftKey ? d.addToChord(step) : writePitch(step)));
  } else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
    edit(() => d.transpose(e.key === "ArrowUp" ? 1 : -1));
  }
  else if (e.key === "0") edit(() => d.toggleRest());
  else if (e.key === "+" || e.key === "=") edit(() => d.toggleTie());
  else if (e.key === "Backspace" || e.key === "Delete") edit(() => d.remove());
  else if (e.key === "ArrowLeft") edit(() => moveNote(-1));
  else if (e.key === "ArrowRight") edit(() => moveNote(1));
  else if (e.key === "Enter") useDraft();
  else if (e.key === "Escape") cancelEditor();
  else return false;
  return true;
}

// ---- Export ----

async function showExport() {
  try {
    await refreshParts();
    showPlayers(await invoke<PlayerView[]>("players"));
  } catch (e) {
    toast(String(e));
    return;
  }
  const many = together();
  const bars = Math.max(0, ...project.parts.map((p) => p.bars));
  const total = project.parts.reduce((n, p) => n + p.measures, 0);
  const checked = project.parts.reduce((n, p) => n + p.checked, 0);
  const left = project.parts.reduce((n, p) => n + p.flagged, 0);
  const open = project.parts.filter((p) => !p.bars_checked).length;
  const parts = scoreParts;
  $("export-title").textContent = left || (many && open) ? "Export with bars still to check" : "Ready to export";
  $("export-summary").textContent = [
    `${bars} bar${bars === 1 ? "" : "s"}`,
    parts > 1 ? `${parts} parts` : "",
    `${checked === total ? "all" : checked || "none"} checked by you`,
  ]
    .filter(Boolean)
    .join(" · ");
  $("export-note").textContent = left
    ? `${left} bar${left === 1 ? " is" : "s are"} still unchecked. They get a red “?” in MuseScore so you can find them there.`
    : many && open
      ? "The bars of some parts haven't been checked."
      : checked === total
        ? "You have checked every bar."
        : "transcribr was sure of the notes in the bars you haven't checked, but it can be wrong: compare them with the page.";
  $("export-result").textContent = "";
  $("export-warnings").replaceChildren();
  // Of this score, once it's known.
  $("making").hidden = true;
  void plan();
  $("export-parts").hidden = !many;
  $("export-parts").replaceChildren(
    ...(many
      ? project.parts.map((part, index) => {
          const only = playerOf(part);
          const instrument = only?.instrument;
          const name = instrument && !inPart(part, instrument) ? `${part.label} (${instrument})` : part.label;
          const { text, done } = progressOf(part);
          const button = el(
            "button",
            { className: `part${done ? " done" : ""}` },
            el("span", { className: "part-name" }, name),
            el("span", { className: "hint" }, instrument || !only ? text : `${text} · instrument not set`),
          );
          button.addEventListener("click", () => selectPart(index));
          return el("li", {}, button);
        })
      : []),
  );
  show("export");
}

/// How many parts the score has; the staves of one instrument are one.
let scoreParts = 0;

/// Who plays each part, to be changed: a name for it, its instrument and how
/// that sounds. Staves under each other in a sheet can be one instrument's.
function showPlayers(players: PlayerView[]) {
  // Where the focus is stays, though the fields are new.
  const focused = document.activeElement instanceof HTMLElement ? document.activeElement.dataset.player : undefined;
  scoreParts = players.filter((p) => !p.joined).length;
  $("players").replaceChildren(
    ...players.map((p, i) => {
      const join = () => {
        const label = p.joined ? "Separate" : "Same instrument as above";
        const button = el("button", { className: "link", ariaLabel: `Part ${i + 1}: ${label}` }, label);
        button.dataset.player = `${i}/joined`;
        button.addEventListener("click", () => setPlayer(p, { joined: !p.joined }));
        return button;
      };
      if (p.joined) {
        const head = headOf(players, i);
        return el("li", { className: "joined" }, el("span", {}, `Staff ${i - head + 1} of ${players[head].name}`), join());
      }
      const name = el("input", { type: "text", value: p.name, placeholder: "Name", ariaLabel: `Name of part ${i + 1}`, spellcheck: false });
      name.dataset.player = `${i}/name`;
      name.addEventListener("change", () => setPlayer(p, { name: name.value }));
      name.addEventListener("keydown", (e) => {
        if (e.key === "Enter") name.blur();
      });
      const instrument = instrumentMenu(choices, p.instrument);
      instrument.ariaLabel = `Instrument of part ${i + 1}`;
      instrument.dataset.player = `${i}/instrument`;
      instrument.addEventListener("change", () => setPlayer(p, { instrument: instrument.value || null }));
      const transposition = transpositionMenu(choices, p.instrument, p.transposition);
      transposition.ariaLabel = `Transposition of part ${i + 1}`;
      transposition.title = "How it sounds, from what is written";
      transposition.dataset.player = `${i}/transposition`;
      transposition.addEventListener("change", () => setPlayer(p, { transposition: transposition.value || null }));
      return el("li", {}, name, instrument, transposition, ...(p.part > 0 ? [join()] : []));
    }),
  );
  if (focused) document.querySelector<HTMLElement>(`[data-player="${focused}"]`)?.focus();
  const own = players.filter((p) => !p.joined);
  const unset = own.filter((p) => p.instrument === null).length;
  $("players-hint").textContent =
    (unset ? `${unset === own.length ? "The sheet didn't say who plays." : `${unset} of them couldn't be told from the sheet.`} ` : "Found in the sheet. ") +
    "The name is what's printed, the instrument sets the sound, and the last menu how far from what is written it sounds.";
}

/// Changes who plays a part. A `name` is as typed; without one, a part
/// called after its instrument still is.
async function setPlayer(p: PlayerView, change: Partial<Player>) {
  const { doc: at, part, transposition, joined, instrument } = p;
  const player: Player = { name: p.named ? p.name : null, instrument, transposition, joined, ...change };
  try {
    const now = await invoke<PlayerView[]>("set_player", { doc: at, part, player });
    showPlayers(now);
    takePlayers(at, now);
    markChanged();
    $("export-result").textContent = "";
    void plan();
    await refreshParts();
  } catch (e) {
    toast(String(e));
    showPlayers(await invoke<PlayerView[]>("players"));
  }
}

let planned = 0;

/// Shows which files exporting makes and what is mended in them, after
/// changing how if `making` says.
async function plan(making: Making | null = null) {
  const own = ++planned;
  // One part has none to fit with.
  if (!making && scoreParts < 2) {
    $("making").hidden = true;
    return;
  }
  try {
    const made = await invoke<Plan>("export_plan", { making });
    if (making) {
      markChanged();
      $("export-result").textContent = "";
      $("export-warnings").replaceChildren();
    }
    // Something was changed since.
    if (own === planned) showPlan(made);
  } catch (e) {
    toast(String(e));
  }
}

function showPlan({ making, files, mended }: Plan) {
  $("making").hidden = false;
  for (const radio of document.querySelectorAll<HTMLInputElement>('input[name="files"]')) radio.checked = radio.value === making.files;
  $<HTMLInputElement>("write-out-repeats").checked = making.write_out_repeats;
  $<HTMLInputElement>("same-keys").checked = making.same_keys;
  const list = (names: string[]) => names.join(", ").replace(/, ([^,]*)$/, " and $1");
  $("plan-files").hidden = files.length < 2;
  $("plan-files").replaceChildren(
    ...files.map((f) => el("li", {}, el("b", {}, f.name), `: ${list(f.parts)} · ${f.bars} bar${f.bars === 1 ? "" : "s"}`)),
  );
  const warnings = files.flatMap((f) => f.warnings);
  $("plan-notes").replaceChildren(
    ...mended.map((m) => el("li", { className: "mended" }, m)),
    ...warnings.map((w) => el("li", {}, w)),
  );
}

function makingNow(): Making {
  return {
    files: document.querySelector<HTMLInputElement>('input[name="files"]:checked')!.value as Making["files"],
    write_out_repeats: $<HTMLInputElement>("write-out-repeats").checked,
    same_keys: $<HTMLInputElement>("same-keys").checked,
  };
}
$("making").addEventListener("change", () => plan(makingNow()));

function showExported(done: string, { blank, warnings, note }: Exported) {
  const lost =
    blank.length === 0
      ? ""
      : together()
        ? ` The music of ${blank.join(", ")} didn't pass the final check, so it's blank there.`
        : " The music didn't pass the final check, so it's an empty score of the same shape.";
  $("export-result").textContent = [done + lost, note].filter(Boolean).join(" ");
  $("export-warnings").replaceChildren(
    ...(warnings.length ? [el("li", { className: "hint" }, warningNote(warnings.length))] : []),
    ...warnings.map((w) => el("li", {}, w)),
  );
}

/// The file, or how many and what they are called.
const filesSaved = (paths: string[], name: (path: string) => string) =>
  paths.length === 1 ? name(paths[0]) : `${paths.length} files: ${paths.map(baseName).join(", ")}`;

async function save() {
  const button = $<HTMLButtonElement>("save");
  button.disabled = true;
  try {
    const saved = await invoke<Exported | null>("export");
    if (saved) showExported(`Saved ${filesSaved(saved.paths, (p) => p)}.`, saved);
  } catch (e) {
    toast(String(e));
  } finally {
    button.disabled = false;
  }
}

let savingWork = false;
/// Saves the work so far to a file that opens where it was left.
/// Returns whether it did.
async function saveWork(): Promise<boolean> {
  // One at a time: the first may still be asking where.
  if (savingWork || !doc || replacing) return false;
  savingWork = true;
  try {
    // Between two parts, the bars here may not be the selected one's.
    await switching;
    const saving = changes;
    await sendBars();
    const path = await invoke<string | null>("save_work");
    if (path) {
      savedChanges = saving;
      tellUnsaved();
      const unfinished = !draft ? "" : writingBars.length > 1 ? " The bars you're writing are saved once you use them." : " The bar you're writing is saved once you use it.";
      toast(`Saved ${baseName(path)}. Open it to go on from here.${unfinished}`, "done");
    }
    return path !== null;
  } catch (e) {
    toast(String(e));
    return false;
  } finally {
    savingWork = false;
  }
}

async function openInMuseScore() {
  const button = $<HTMLButtonElement>("musescore");
  button.disabled = true;
  try {
    // `null`: it had to be saved first, and they changed their mind.
    const opened = await invoke<Exported | null>("open_in_musescore");
    if (opened) showExported(`Opening ${filesSaved(opened.paths, baseName)} in MuseScore…`, opened);
  } catch (e) {
    toast(String(e));
  } finally {
    button.disabled = false;
  }
}

// ---- Wiring ----

$("open").addEventListener("click", () => pickAndOpen(false));
$("open-another").addEventListener("click", () => pickAndOpen(false));
$("add-part").addEventListener("click", () => pickAndOpen(true));
$("export-add-part").addEventListener("click", () => pickAndOpen(true));
/// To the next (+1) or previous (-1) bar to check.
function goToUnsure(direction: 1 | -1) {
  if (step === "bars") {
    unsureBar(direction)?.();
    return;
  }
  const k = neighbour(direction);
  if (k) select(k);
}
$("prev").addEventListener("click", () => goToUnsure(-1));
$("next").addEventListener("click", () => goToUnsure(1));
$("step-bars").addEventListener("click", goToBars);
$("step-notes").addEventListener("click", goToNotes);
$("step-export").addEventListener("click", goToExport);
$("bars-done").addEventListener("click", () => confirmBars());
$("bar-ok").addEventListener("click", barIsRight);
$("unsure-go-on").addEventListener("click", () => {
  $<HTMLDialogElement>("unsure-bars").close();
  confirmBars(true);
});
$("unsure-look").addEventListener("click", () => {
  $<HTMLDialogElement>("unsure-bars").close();
  const first = allBars(bars).find((k) => barAt(bars, k).flags.length > 0);
  if (first) selectBar(first);
});
$("undo").addEventListener("click", () => undo());
$("redo").addEventListener("click", () => undo(true));
$("loading-cancel").addEventListener("click", cancelReading);
$("bar-rest").addEventListener("change", () =>
  changeBar((b) => (b.multi_rest = $<HTMLInputElement>("bar-rest").checked ? Math.max(2, b.multi_rest ?? 2) : null)),
);
$("bar-rest-count").addEventListener("change", () => {
  const n = Math.round(Number($<HTMLInputElement>("bar-rest-count").value));
  changeBar((b) => (b.multi_rest = n >= 2 ? n : null));
});
$("bar-split").addEventListener("click", () => {
  splitting = !splitting;
  updateBarBoxes();
  showBar(currentBar);
});
$("bar-join-next").addEventListener("click", () => joinBars(currentBar));
$("add-line").addEventListener("click", () => setDrawing(!drawing));
$("bar-remove").addEventListener("click", () => currentBar && removeBar(currentBar));
$("remove-line").addEventListener("click", () => currentBar && removeLine(currentBar[0]));
$("add-staff").addEventListener("click", () => {
  if (currentBar) setDrawing(!(drawing && drawingOnto !== null), currentBar[0]);
});
$("pages").addEventListener("mousemove", moveGhost);
$("pages").addEventListener("mousedown", drawLine);
$("pages").addEventListener("mousedown", pressPage);
/// The page and the panel have other widths now.
const resized = () => {
  if (writingBars.length > 1) renderEditor();
};
window.addEventListener("resize", resized);
startPanel(resized);
startZoom();
startShortcuts();
placeIcons();
$("bar-join-prev").addEventListener("click", () => {
  if (currentBar && currentBar[1] > 0) joinBars([currentBar[0], currentBar[1] - 1]);
});
$("to-export").addEventListener("click", goToExport);
$("blend-amount").addEventListener("input", () => setBlend(Number($<HTMLInputElement>("blend-amount").value) / 100));
$("blend-scan").addEventListener("click", () => setBlend(0));
$("blend-rendered").addEventListener("click", () => setBlend(1));
$("save").addEventListener("click", save);
$("save-work").addEventListener("click", saveWork);
$("musescore").addEventListener("click", openInMuseScore);
$("edit-rhythm").addEventListener("click", () => openEditor());
$("edit-cancel").addEventListener("click", cancelEditor);
$("edit-use").addEventListener("click", useDraft);
$("values").replaceChildren(
  ...VALUES.slice(0, 6).map((name, value) => {
    const b = el("button", { title: `${name} (${7 - value})` });
    b.dataset.value = String(value);
    b.innerHTML = `${glyph(false, value, 0)}<kbd>${7 - value}</kbd>`;
    b.addEventListener("click", () => edit(() => draft!.setValue(value)));
    return b;
  }),
);
const tools: [string, () => void][] = [
  ["t-dot", () => draft!.toggleDot()],
  ["t-double-dot", () => draft!.toggleDot(2)],
  ["t-rest", () => draft!.toggleRest()],
  ["t-tie", () => draft!.toggleTie()],
  ["t-add", () => draft!.add()],
  ["t-remove", () => draft!.remove()],
];
for (const [id, change] of tools) $(id).addEventListener("click", () => edit(change));
for (const [row, marks] of [["usual-marks", USUAL], ["mark-row", OTHERS]] as const) {
  $(row).append(
    ...marks.map((mark) => {
      const b = el("button", { title: markName(mark) });
      if (mark in WRITING) Object.assign(b.dataset, { tip: markName(mark), tipKey: mark });
      b.dataset.mark = mark;
      b.setAttribute("aria-label", markName(mark));
      b.innerHTML = markIcon(mark);
      b.addEventListener("click", () => edit(() => draft!.toggleMark(mark)));
      return b;
    }),
  );
}
$("t-marks").addEventListener("click", () => {
  $("mark-row").hidden = !$("mark-row").hidden;
  $("t-marks").classList.toggle("on", !$("mark-row").hidden);
});
$("t-triplet").addEventListener("click", () => makeTuplet(3));
$("t-tuplet").addEventListener("click", () => ($("tuplet-row").hidden = !$("tuplet-row").hidden));
for (const n of [2, 4, 5, 6, 7]) {
  const b = el("button", { title: `${n} notes in this one's time (${shown(`Mod+${n}`)})` }, String(n));
  b.addEventListener("click", () => makeTuplet(n));
  $("tuplet-usual").append(b);
}
const ratioFields = [$<HTMLInputElement>("tuplet-actual"), $<HTMLInputElement>("tuplet-normal")];
function customTuplet() {
  const [actual, normal] = ratioFields.map((f) => Number(f.value));
  if ([actual, normal].every((n) => Number.isInteger(n) && n >= 1 && n <= 64)) makeTuplet(actual, normal);
  else toast("Write the ratio as two whole numbers, like 7:4.");
}
$("tuplet-make").addEventListener("click", customTuplet);
for (const field of ratioFields) {
  field.addEventListener("keydown", (e) => {
    if (e.key === "Enter") customTuplet();
    else if (e.key === "Escape") field.blur();
    else return;
    e.preventDefault();
    e.stopPropagation();
  });
}
$("back-to-review").addEventListener("click", goToNotes);

/// Files dropped on an open piece: more parts of it, or another one?
let dropped: string[] = [];
function dropFiles(paths: string[]) {
  // Saved work is a piece of its own; to add its parts, use Add part.
  if (!doc || paths.every((p) => /\.transcribr$/i.test(p))) {
    openSomewhere(paths);
    return;
  }
  dropped = paths;
  const what = paths.length === 1 ? baseName(paths[0]) : `these ${paths.length} files`;
  $("drop-choice-text").textContent = `Add ${what} to “${project.title}”, or open ${paths.length === 1 ? "it" : "them"} on ${paths.length === 1 ? "its" : "their"} own?`;
  const dialog = $<HTMLDialogElement>("drop-choice");
  if (!dialog.open) dialog.showModal();
}
for (const [id, act] of [
  ["drop-cancel", () => {}],
  ["drop-new", () => newWindow(dropped)],
  ["drop-add", () => openFiles(dropped, true)],
] as const) {
  $(id).addEventListener("click", () => {
    $<HTMLDialogElement>("drop-choice").close();
    act();
  });
}

/// Undoes what was typed in the field the focus is in, or else what was
/// done to the page being adjusted, or else [`undo`]. Behind any other
/// dialog nothing changes.
function undoTyped(again: boolean) {
  const at = document.activeElement;
  if (at instanceof HTMLInputElement && ["text", "number"].includes(at.type)) document.execCommand(again ? "redo" : "undo");
  else if (!undoAdjust(again) && !document.querySelector("dialog[open]")) undo(again);
}

document.addEventListener("keydown", (e) => {
  if (!$("rereading").hidden) {
    e.preventDefault();
    return;
  }
  const key = pressed(e);
  const undoes = key === "Mod+Z" || key === "Mod+Shift+Z" || (key === "Mod+Y" && !isMac);
  if (document.querySelector("dialog[open]")) {
    if (undoes && undoAdjust(key !== "Mod+Z")) e.preventDefault();
    return;
  }
  if (!$("loading").hidden) {
    if (e.key === "Escape" && !$("loading-cancel").hidden) cancelReading();
    return;
  }
  const typing = e.target instanceof HTMLInputElement && e.target.type === "text";
  if (undoes) {
    e.preventDefault();
    undoTyped(key !== "Mod+Z");
    return;
  }
  if (!$("review").hidden && zoomKey(key)) {
    e.preventDefault();
    return;
  }
  if (e.key === "?" && !typing) {
    e.preventDefault();
    showShortcuts();
    return;
  }
  const anywhere = APP_ACTIONS[actionOf(e, "app")!];
  if (anywhere) {
    e.preventDefault();
    if (!e.repeat) anywhere();
    return;
  }
  if ($("review").hidden || e.altKey) return;
  const action = actionOf(e, step === "bars" ? "bars" : draft ? "writing" : "notes");
  // ⌘↑↓ moves a note an octave and ⌘2–⌘9 makes a tuplet while writing a
  // bar; other shortcuts with ⌘ or Ctrl, but for those set, are the
  // system's.
  if ((e.metaKey || e.ctrlKey) && !action && !(draft && /^(Arrow(Up|Down)|[2-9])$/.test(e.key))) return;
  // Wherever the focus is, but for a text being written.
  if (
    (e.key === "Backspace" || e.key === "Delete") &&
    step === "notes" && !draft && current && picked && $<HTMLDetailsElement>("markings").open &&
    !(e.target instanceof HTMLInputElement)
  ) {
    removeMarking(current, picked);
    e.preventDefault();
    return;
  }
  // Typing in a field isn't a shortcut. The slider takes only the keys
  // that move it.
  const slider = e.target === $("blend-amount");
  if (slider && /^(Arrow|Page|Home|End)/.test(e.key)) return;
  if ((e.target instanceof HTMLInputElement && !slider) || e.target instanceof HTMLSelectElement) return;
  if (action === "next_unsure" || action === "previous_unsure") {
    goToUnsure(action === "next_unsure" ? 1 : -1);
    e.preventDefault();
    return;
  }
  if (step === "bars") {
    if (barKey(e)) e.preventDefault();
    return;
  }
  if (draft) {
    if (editorKey(e)) e.preventDefault();
    return;
  }
  if (action === "blend") {
    setBlend(blend === 1 ? 0 : 1);
    e.preventDefault();
  } else if (picking && e.key === "Escape") {
    setPicking(null);
    e.preventDefault();
  } else if ((action === "copy" || action === "reuse") && document.querySelector(`[data-pick="${pickMode(action)}"]`)) {
    const mode = pickMode(action);
    setPicking(picking === mode ? null : mode);
    e.preventDefault();
  } else if (action === "write" && current && sourceOf(current) === current[1]) {
    openEditor();
    e.preventDefault();
  } else if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
    const k = neighbour(e.key === "ArrowRight" ? 1 : -1, allMeasures());
    if (k) select(k);
    e.preventDefault();
  } else if (current && e.key === "0") {
    // The empty bar.
    const empty = measureAt(current).readings.findIndex((r) => r.voices.length === 0 && !r.by_hand);
    if (empty >= 0) choose(current, empty);
  } else if (current && /^[1-9]$/.test(e.key)) {
    const r = listed(measureAt(current))[Number(e.key) - 1];
    if (r !== undefined) choose(current, r);
  }
});

const thisWindow = tauri.webviewWindow.getCurrentWebviewWindow();
thisWindow.listen<{ message: string; done: number | null }>("progress", (e) => {
  $("loading-detail").textContent = e.payload.message;
  if (e.payload.done !== null) $<HTMLProgressElement>("loading-done").value = e.payload.done;
  $("rereading-detail").textContent = e.payload.message;
});

// Closing was put off: there is unsaved work.
thisWindow.listen("closing", async () => {
  if (await mayLeave()) await invoke("close_window");
});

tauri.webview.getCurrentWebview().onDragDropEvent((e) => {
  const hint = $("drop-hint");
  switch (e.payload.type) {
    case "enter":
    case "over":
      hint.hidden = $("loading").hidden === false;
      break;
    case "drop":
      hint.hidden = true;
      if ($("loading").hidden && $("rereading").hidden && e.payload.paths?.length) dropFiles(e.payload.paths);
      break;
    default:
      hint.hidden = true;
  }
});

// Once: the work itself is as it was.
thisWindow.listen<string>("not_copied", (e) => {
  toast(`Unsaved work can't be kept in case of a crash, so save your progress now and then. (${e.payload})`);
});

thisWindow.listen<ActionId | "undo" | "redo">("menu", (e) => {
  if (e.payload === "undo" || e.payload === "redo") {
    if ($("rereading").hidden) undoTyped(e.payload === "redo");
    return;
  }
  if ($("rereading").hidden && !document.querySelector("dialog[open]")) APP_ACTIONS[e.payload]?.();
});
$("app-menu").addEventListener("click", () => {
  const items: [ActionId, string][] = [["new_window", "New window"], ["open", "Open…"], ["settings", "Settings…"]];
  const choices = items.map(([value, label]) => ({ value: value as string, drawn: "", name: label, caption: shown(keyOf(value)), wide: true }));
  openMenu($("app-menu"), {
    choices: [...choices, { value: "shortcuts", drawn: "", name: "Keys", caption: "?", wide: true }],
    columns: 4,
    current: "",
    pick: (value) => (value === "shortcuts" ? showShortcuts() : APP_ACTIONS[value as ActionId]?.()),
  });
});

// ---- Settings ----

const settingsChanged = (settings: Settings) => {
  takeSettings(settings);
  showRecent(settings);
};
startSettings(invoke);
startAdjust();
labelKeys();
tauri.event.listen<Settings>("settings", (e) => settingsChanged(e.payload));
invoke<Settings>("settings").then(settingsChanged);
invoke<Choices>("instruments").then((all) => (choices = all));

invoke<string[]>("initial_files").then((paths) => {
  if (paths.length) openFiles(paths);
});
invoke<Recovered[]>("recovered").then(showRecovered, (e) => console.error(e));

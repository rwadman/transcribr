// The transcribr window: open a sheet, check the bars recognition is
// unsure of by picking among its readings, export. All the music work is
// done by the Rust commands; this only shows it.

import { renderMusicXml } from "./notation.js";
import {
  Clef,
  Draft,
  describe,
  Fraction,
  glyph,
  middleLine,
  Reading,
  ReadingError,
  VALUES,
} from "./rhythm.js";

// ---- Types sent by the Rust side (see transcribr_sanitize::Session) ----

interface Bounds {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

interface Measure {
  location: { page: number; bounds: Bounds } | null;
  attributes: { clef: Clef | null };
  length: Fraction;
  count: number;
  flags: string[];
  readings: Reading[];
  chosen: number;
  reviewed: boolean;
}

interface Session {
  parts: { name: string; measures: Measure[] }[];
  instrument: string | null;
}

interface Opened {
  title: string;
  pages: { width: number; height: number }[];
  session: Session;
  flagged: [number, number][];
  instruments: string[];
}

interface Edited {
  reading: number;
  flagged: Key[];
}

interface Exported {
  path: string;
  fell_back_to_skeleton: boolean;
}

type Key = [part: number, measure: number];

// ---- Tauri, from the global it injects (`app.withGlobalTauri`) ----

interface TauriGlobal {
  core: { invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> };
  event: { listen<T>(name: string, f: (e: { payload: T }) => void): Promise<unknown> };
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
  padded_voice: "Rhythm didn't add up; filled with rests",
  rest_fallback: "Couldn't read the notes; shown as a rest",
  guessed_rhythm: "Rhythm didn't add up; note lengths guessed",
  nothing_recognized: "Nothing recognized",
};

const reason = (flag: string) => REASONS[flag] ?? flag.replace(/_/g, " ");

// ---- State ----

let doc: Opened | null = null;
/// The instrument was picked by hand rather than guessed.
let instrumentPicked = false;
let flagged: Key[] = [];
let current: Key | null = null;
/// Page images, loaded for drawing crops.
let pageImages: HTMLImageElement[] = [];
/// Bar numbers (counting multi-bar rests) of each part's measures.
let barNumbers: number[][] = [];
/// Rendered notation by "part/measure/reading".
const notation = new Map<string, Promise<string>>();
/// The rhythm being written for the current measure, if any.
let draft: Draft | null = null;

// ---- DOM helpers ----

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<HTMLElementTagNameMap[K]> & { className?: string } = {},
  ...children: (Node | string)[]
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  Object.assign(node, props);
  node.append(...children);
  return node;
}

type Screen = "start" | "loading" | "review" | "export";

function show(screen: Screen) {
  for (const s of ["start", "loading", "review", "export"] as Screen[]) {
    $(s).hidden = s !== screen;
  }
  $("review-actions").hidden = screen !== "review";
  updateStatus();
}

let toastTimer = 0;
function toast(message: string) {
  const t = $("toast");
  t.textContent = message;
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => (t.hidden = true), 7000);
}

const same = (a: Key | null, b: Key | null) => !!a && !!b && a[0] === b[0] && a[1] === b[1];
const isFlagged = (k: Key) => flagged.some((f) => same(f, k));
const measureAt = (k: Key) => doc!.session.parts[k[0]].measures[k[1]];

// ---- Opening ----

async function openFiles(paths: string[]) {
  if (paths.length === 0) return;
  $("loading-title").textContent = `Reading ${baseName(paths[0])}…`;
  $("loading-detail").textContent = "Finding staves, bars and notes";
  show("loading");
  try {
    const opened = await invoke<Opened>("open_files", { paths });
    await load(opened);
  } catch (e) {
    show(doc ? "review" : "start");
    toast(`Couldn't read that file: ${e}`);
  }
}

async function pickAndOpen() {
  const paths = await invoke<string[] | null>("pick_files");
  if (paths) await openFiles(paths);
}

async function load(opened: Opened) {
  doc = opened;
  instrumentPicked = false;
  flagged = opened.flagged;
  current = null;
  notation.clear();
  pageImages.forEach((img) => URL.revokeObjectURL(img.src));
  pageImages = await Promise.all(opened.pages.map((_, i) => loadPage(i)));
  barNumbers = opened.session.parts.map((part) => {
    let bar = 1;
    return part.measures.map((m) => {
      const n = bar;
      bar += Math.max(1, m.count);
      return n;
    });
  });
  $("doc-title").textContent = opened.title;
  renderPages();
  showMeasure(null);
  if (flagged.length === 0) {
    showExport();
  } else {
    show("review");
    select(flagged[0]);
  }
}

async function loadPage(index: number): Promise<HTMLImageElement> {
  const bytes = await invoke<ArrayBuffer>("page_image", { index });
  const img = new Image();
  img.src = URL.createObjectURL(new Blob([bytes], { type: "image/png" }));
  await img.decode();
  return img;
}

function baseName(path: string) {
  return path.split(/[\\/]/).pop() ?? path;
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
    pages.append(page);
  });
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
      box.addEventListener("click", () => select([p, i]));
      pages.querySelector<HTMLElement>(`[data-page="${m.location.page}"]`)!.append(box);
    }),
  );
  updateBoxes();
}

function updateBoxes() {
  document.querySelectorAll<HTMLElement>(".box").forEach((box) => {
    const [p, i] = box.dataset.key!.split("/").map(Number);
    const m = measureAt([p, i]);
    box.classList.toggle("flagged", isFlagged([p, i]));
    box.classList.toggle("reviewed", m.reviewed);
    box.classList.toggle("current", same(current, [p, i]));
  });
}

function updateStatus() {
  const status = $("status");
  if (!doc || !$("loading").hidden) {
    status.textContent = "";
    return;
  }
  const reviewed = doc.session.parts.flatMap((p) => p.measures).filter((m) => m.reviewed).length;
  status.textContent =
    flagged.length === 0
      ? `All bars checked${reviewed ? ` · ${reviewed} picked by you` : ""}`
      : `${flagged.length} bar${flagged.length === 1 ? "" : "s"} to check · ${reviewed} done`;
  ($("prev") as HTMLButtonElement).disabled = !neighbour(-1);
  ($("next") as HTMLButtonElement).disabled = !neighbour(1);
}

// ---- One measure ----

function select(key: Key) {
  closeEditor();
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
  if (!key) return;
  const [p, i] = key;
  const m = measureAt(key);
  const parts = doc!.session.parts;
  const bar = barNumbers[p][i];
  $("measure-title").textContent =
    m.count > 1 ? `Bars ${bar}–${bar + m.count - 1}` : `Bar ${bar}`;
  const where = [
    parts.length > 1 ? parts[p].name : "",
    m.location ? `page ${m.location.page + 1}` : "not found on the page",
  ];
  $("measure-where").textContent = where.filter(Boolean).join(" · ");

  const reasons = [...m.flags, ...m.readings[m.chosen].flags];
  $("reasons").replaceChildren(
    ...(m.reviewed
      ? [el("li", { className: "ok" }, "Checked by you")]
      : reasons.length
        ? [...new Set(reasons)].map((f) => el("li", {}, reason(f)))
        : [el("li", { className: "ok" }, "Looks fine")]),
  );
  drawCrop(m);

  $("readings").replaceChildren(
    ...m.readings.map((r, ri) => {
      const picked = m.reviewed && m.chosen === ri;
      const hint = r.by_hand
        ? "written by you"
        : [ri === 0 ? "likeliest" : "", ...r.flags.map(reason)].filter(Boolean).join(" · ");
      const label = el(
        "div",
        { className: "reading-label" },
        el("span", { className: "key" }, String(ri + 1)),
        el("span", { className: "hint" }, hint),
      );
      if (picked) label.append(el("span", { className: "tick" }, "✓ Picked"));
      const music = el("div", { className: "notation" }, "Drawing…");
      const button = el("button", { className: `reading${picked ? " chosen" : ""}` }, label, music);
      button.addEventListener("click", () => choose(key, ri));
      renderReading(key, ri).then(
        (svg) => {
          if (same(current, key)) music.innerHTML = svg;
        },
        (e) => (music.textContent = `Couldn't draw this reading (${e})`),
      );
      return el("li", {}, button);
    }),
  );
}

function renderReading([p, i]: Key, r: number): Promise<string> {
  const id = `${p}/${i}/${r}`;
  let svg = notation.get(id);
  if (!svg) {
    svg = invoke<string>("reading_musicxml", { part: p, measure: i, reading: r }).then(renderMusicXml);
    notation.set(id, svg);
    svg.catch(() => notation.delete(id));
  }
  return svg;
}

function drawCrop(m: Measure) {
  const canvas = $<HTMLCanvasElement>("crop");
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
  const img = pageImages[m.location.page];
  const b = m.location.bounds;
  const staff = b.y1 - b.y0;
  // Room for ledger lines above and below, and a little either side.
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
  onward();
}

/// After a choice: the next bar to check, or export if none is left.
function onward() {
  if (flagged.length === 0) {
    updateBoxes();
    showExport();
    return;
  }
  const next = neighbour(1) ?? flagged[0];
  select(next);
}

/// The next (+1) or previous (-1) flagged bar from the current one, in
/// page order.
function neighbour(direction: 1 | -1): Key | null {
  if (flagged.length === 0) return null;
  if (!current) return direction === 1 ? flagged[0] : null;
  const after = (a: Key, b: Key) => a[0] > b[0] || (a[0] === b[0] && a[1] > b[1]);
  const candidates = direction === 1
    ? flagged.filter((f) => after(f, current!))
    : flagged.filter((f) => after(current!, f)).reverse();
  return candidates[0] ?? null;
}

// ---- Writing the rhythm by hand ----

function openEditor() {
  if (!current) return;
  const [p, i] = current;
  const m = measureAt(current);
  let clef: Clef | null = null;
  for (const earlier of doc!.session.parts[p].measures.slice(0, i + 1)) {
    clef = earlier.attributes.clef ?? clef;
  }
  draft = new Draft(structuredClone(m.readings[m.chosen]), m.length, middleLine(clef));
  $("choose").hidden = true;
  $("editor").hidden = false;
  $("draft-notation").replaceChildren();
  renderEditor();
}

function closeEditor() {
  draft = null;
  $("choose").hidden = false;
  $("editor").hidden = true;
}

/// Shows the draft, then asks the Rust side whether it fits and draws it.
function renderEditor() {
  const d = draft!;
  $("voice-tabs").hidden = d.voices.length < 2;
  $("voice-tabs").replaceChildren(
    ...d.voices.map((_, v) => {
      const tab = el("button", { className: v === d.voice ? "on" : "" }, `Voice ${v + 1}`);
      tab.addEventListener("click", () => edit(() => d.setVoice(v)));
      return tab;
    }),
  );

  // Notes in a tuplet are grouped under its number.
  const chips = $("chips");
  chips.replaceChildren();
  let group: HTMLElement | null = null;
  d.notes.forEach((n, i) => {
    const chip = el("button", {
      className: `chip${i === d.selected ? " selected" : ""}${n.rest ? " rest" : ""}`,
      title: `${n.dots ? ["", "dotted ", "double-dotted "][n.dots] : ""}${VALUES[n.value]}${n.rest ? " rest" : ""}`,
    });
    chip.innerHTML = glyph(n.rest, n.value, n.dots) + (n.tied.length ? `<span class="tie">‿</span>` : "");
    chip.addEventListener("click", () => edit(() => d.select(i)));
    if (n.tuplet === null) {
      group = null;
      chips.append(chip);
      return;
    }
    if (!group || d.notes[i - 1]?.tuplet !== n.tuplet) {
      group = el("span", { className: "tuplet" });
      group.dataset.actual = String(d.ratio(n).actual);
      chips.append(group);
    }
    group.append(chip);
  });

  const note = d.note;
  document.querySelectorAll<HTMLElement>("#values button").forEach((b) => {
    b.classList.toggle("on", Number(b.dataset.value) === note.value);
  });
  $("t-dot").classList.toggle("on", note.dots > 0);
  $("t-rest").classList.toggle("on", note.rest);
  $("t-tie").classList.toggle("on", note.tied.length > 0);
  ($("t-tie") as HTMLButtonElement).disabled = note.rest;
  $("t-triplet").classList.toggle("on", note.tuplet !== null);
  ($("t-remove") as HTMLButtonElement).disabled = d.notes.length === 1;
  checkDraft();
}

let drawn = 0;
/// Whether the draft adds up, and the notation if it does. Answers to
/// earlier drafts that arrive late are dropped.
async function checkDraft() {
  const ticket = ++drawn;
  const [part, measure] = current!;
  const fit = $("fit");
  const music = $("draft-notation");
  const use = $<HTMLButtonElement>("edit-use");
  try {
    const xml = await invoke<string>("draft_musicxml", { part, measure, reading: draft!.reading() });
    const svg = await renderMusicXml(xml);
    if (ticket !== drawn) return;
    fit.textContent = "Adds up ✓";
    fit.className = "fit ok";
    music.innerHTML = svg;
    music.classList.remove("stale");
    use.disabled = false;
  } catch (e) {
    if (ticket !== drawn) return;
    fit.textContent = typeof e === "string" ? e : describe(e as ReadingError, draft!.voices.length);
    fit.className = "fit off";
    music.classList.add("stale");
    use.disabled = true;
  }
}

/// Makes a change to the draft and shows it.
function edit(change: () => void) {
  if (!draft) return;
  // Keys go to the editor, not to the button last clicked.
  (document.activeElement as HTMLElement | null)?.blur();
  change();
  renderEditor();
}

async function useDraft() {
  if (!draft || !current) return;
  const key = current;
  const [part, measure] = key;
  let edited: Edited;
  try {
    edited = await invoke<Edited>("edit", { part, measure, reading: draft.reading() });
  } catch (e) {
    toast(`Couldn't use that rhythm: ${typeof e === "string" ? e : describe(e as ReadingError, draft.voices.length)}`);
    return;
  }
  const m = measureAt(key);
  m.readings[edited.reading] = { ...draft.reading(), cost: 0, flags: [], by_hand: true };
  m.chosen = edited.reading;
  m.reviewed = true;
  notation.delete(`${part}/${measure}/${edited.reading}`);
  flagged = edited.flagged;
  closeEditor();
  onward();
}

/// Keys while writing a rhythm, MuseScore's where it has them: 2–7 for
/// 32nd to whole, "." dot, 0 rest, + tie.
function editorKey(e: KeyboardEvent): boolean {
  const d = draft!;
  const value = "765432".indexOf(e.key);
  if (value >= 0) edit(() => d.setValue(value));
  else if (e.key === ".") edit(() => d.toggleDot());
  else if (e.key === "0" || e.key === "r") edit(() => d.toggleRest());
  else if (e.key === "+" || e.key === "=") edit(() => d.toggleTie());
  else if (e.key === "t") edit(() => d.toggleTriplet());
  else if (e.key === "n") edit(() => d.add());
  else if (e.key === "Backspace" || e.key === "Delete") edit(() => d.remove());
  else if (e.key === "ArrowLeft") edit(() => d.select(d.selected - 1));
  else if (e.key === "ArrowRight") edit(() => d.select(d.selected + 1));
  else if (e.key === "Enter") useDraft();
  else if (e.key === "Escape") closeEditor();
  else return false;
  return true;
}

// ---- Export ----

function showExport() {
  const all = doc!.session.parts.flatMap((p) => p.measures);
  const bars = barNumbers.reduce((n, part, p) => {
    const ms = doc!.session.parts[p].measures;
    return Math.max(n, part.length ? part[part.length - 1] + Math.max(1, ms[ms.length - 1].count) - 1 : 0);
  }, 0);
  const reviewed = all.filter((m) => m.reviewed).length;
  const parts = doc!.session.parts.length;
  $("export-title").textContent = flagged.length ? "Export with bars still to check" : "Ready to export";
  $("export-summary").textContent = [
    `${bars} bar${bars === 1 ? "" : "s"}`,
    parts > 1 ? `${parts} parts` : "",
    reviewed ? `${reviewed} picked by you` : "",
  ]
    .filter(Boolean)
    .join(" · ");
  $("export-note").textContent = flagged.length
    ? `${flagged.length} bar${flagged.length === 1 ? " is" : "s are"} still unchecked. They get a red “?” in MuseScore so you can find them there.`
    : reviewed
      ? "Every bar transcribr was unsure of has been checked."
      : "transcribr was sure of every bar.";
  $("export-result").textContent = "";
  showInstrument();
  $("back-to-review").hidden = all.every((m) => !m.location);
  show("export");
}

function showInstrument() {
  const field = $("instrument-field");
  field.hidden = doc!.instruments.length === 0;
  if (field.hidden) return;
  const select = $<HTMLSelectElement>("instrument");
  const current = doc!.session.instrument;
  select.replaceChildren(
    el("option", { value: "", selected: current === null }, "Not set (concert pitch)"),
    ...doc!.instruments.map((name) => el("option", { value: name, selected: name === current }, name)),
  );
  const why = instrumentPicked
    ? ""
    : current
      ? " Guessed from the file name."
      : " The file name didn't say.";
  $("instrument-hint").textContent = `So a B♭ or E♭ part sounds at the right pitch in MuseScore.${why}`;
}

async function setInstrument() {
  const select = $<HTMLSelectElement>("instrument");
  try {
    doc!.session.instrument = await invoke<string | null>("set_instrument", {
      name: select.value || null,
    });
    instrumentPicked = true;
    showInstrument();
    $("export-result").textContent = "";
  } catch (e) {
    toast(String(e));
    showInstrument();
  }
}

async function save() {
  try {
    const saved = await invoke<Exported | null>("export");
    if (!saved) return;
    $("export-result").textContent = saved.fell_back_to_skeleton
      ? `Saved ${saved.path}, but the music didn't pass the final check, so it's an empty score of the same shape.`
      : `Saved ${saved.path}`;
  } catch (e) {
    toast(String(e));
  }
}

async function openInMuseScore() {
  try {
    const path = await invoke<string>("open_in_musescore");
    $("export-result").textContent = `Opening ${baseName(path)} in MuseScore…`;
  } catch (e) {
    toast(String(e));
  }
}

// ---- Wiring ----

$("open").addEventListener("click", pickAndOpen);
$("open-another").addEventListener("click", pickAndOpen);
$("prev").addEventListener("click", () => {
  const k = neighbour(-1);
  if (k) select(k);
});
$("next").addEventListener("click", () => {
  const k = neighbour(1);
  if (k) select(k);
});
$("to-export").addEventListener("click", showExport);
$("save").addEventListener("click", save);
$("instrument").addEventListener("change", setInstrument);
$("musescore").addEventListener("click", openInMuseScore);
$("edit-rhythm").addEventListener("click", openEditor);
$("edit-cancel").addEventListener("click", closeEditor);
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
  ["t-rest", () => draft!.toggleRest()],
  ["t-tie", () => draft!.toggleTie()],
  ["t-triplet", () => draft!.toggleTriplet()],
  ["t-add", () => draft!.add()],
  ["t-remove", () => draft!.remove()],
];
for (const [id, change] of tools) $(id).addEventListener("click", () => edit(change));
$("back-to-review").addEventListener("click", () => {
  show("review");
  if (!current && flagged.length) select(flagged[0]);
});

document.addEventListener("keydown", (e) => {
  if ($("review").hidden || e.metaKey || e.ctrlKey || e.altKey) return;
  if (draft) {
    if (editorKey(e)) e.preventDefault();
    return;
  }
  if (e.key === "e" && current) {
    openEditor();
    e.preventDefault();
  } else if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
    const k = neighbour(e.key === "ArrowRight" ? 1 : -1);
    if (k) select(k);
    e.preventDefault();
  } else if (current && /^[1-9]$/.test(e.key)) {
    const r = Number(e.key) - 1;
    if (r < measureAt(current).readings.length) choose(current, r);
  }
});

tauri.event.listen<{ message: string }>("progress", (e) => {
  $("loading-detail").textContent = e.payload.message;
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
      if ($("loading").hidden && e.payload.paths?.length) openFiles(e.payload.paths);
      break;
    default:
      hint.hidden = true;
  }
});

invoke<string[]>("initial_files").then((paths) => {
  if (paths.length) openFiles(paths);
});

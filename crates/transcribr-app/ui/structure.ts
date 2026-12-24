// The bars of the sheet as the Bars step edits them (see
// transcribr_sanitize::Structure): where each bar is on its page, its
// barlines, and where the time, key and multi-bar rests change. The Rust
// side divides the notes among the bars once they're checked.

/// A bar's repeats, barline, ending and jumps (transcribr_sanitize::
/// RawStructure); what isn't set is left out.
export interface BarForm {
  repeat_start?: boolean;
  repeat_end?: boolean;
  double_bar?: boolean;
  final_bar?: boolean;
  ending_start?: string;
  ending_stop?: [string, boolean];
  segno?: boolean;
  coda?: boolean;
  jumps?: string[];
}

/// The parts of a bar's form at its start: they stay with the first half
/// when it's split.
const START: (keyof BarForm)[] = ["repeat_start", "ending_start", "segno", "coda"];

function formPart(form: BarForm, start: boolean): BarForm {
  const part: BarForm = {};
  for (const key of Object.keys(form) as (keyof BarForm)[]) {
    if (START.includes(key) === start) Object.assign(part, { [key]: form[key] });
  }
  return part;
}

export interface Bar {
  x0: number;
  x1: number;
  /// The time signature, where it changes.
  time: [number, number] | null;
  /// Each part's key (sharps positive, flats negative), where it changes.
  keys: (number | null)[];
  /// Each part's clef, where it changes; on the piece's first bar, the
  /// one it starts in (`null` there: none was read). Missing or empty in
  /// bars saved before clefs could be set.
  clefs?: (ClefName | null)[];
  multi_rest: number | null;
  structure: BarForm;
  /// Why recognition was unsure of it; cleared once it's been edited.
  flags: string[];
}

/// A clef as recognition names it (transcribr_sanitize::RawClef).
export type ClefName = "treble" | "treble8vb" | "bass" | "bass8vb" | "percussion";

export const CLEFS: [ClefName, string][] = [
  ["treble", "Treble"],
  ["treble8vb", "Treble, octave lower"],
  ["bass", "Bass"],
  ["bass8vb", "Bass, octave lower"],
  ["percussion", "Percussion"],
];

export const clefName = (clef: ClefName) => CLEFS.find(([c]) => c === clef)?.[1] ?? clef;

/// Sets part `part`'s clef at a bar (`null`: no change there).
export function setClef(bar: Bar, part: number, clef: ClefName | null) {
  const clefs = bar.clefs ?? [];
  while (clefs.length < Math.max(bar.keys.length, part + 1)) clefs.push(null);
  clefs[part] = clef;
  bar.clefs = clefs;
}

export interface SystemBars {
  page: number;
  system: number;
  /// Drawn in by hand: a line recognition missed.
  added?: boolean;
  /// Each staff's top and bottom line, in page pixels.
  staves: [number, number][];
  /// The part each staff belongs to; missing or empty: staff n is part n.
  /// Parts with no staff here rest.
  parts?: number[];
  bars: Bar[];
}

export interface Structure {
  systems: SystemBars[];
}

/// The part of each staff of a line.
export const partsOf = (line: SystemBars): number[] =>
  line.parts?.length === line.staves.length ? line.parts : line.staves.map((_, k) => k);

/// How many parts the piece has.
export const partCount = (s: Structure): number =>
  Math.max(1, ...s.systems.map((l) => Math.max(...partsOf(l)) + 1));

/// The lines from `line` on that have the same parts as it does.
export function sameParts(s: Structure, line: number): number[] {
  const own = partsOf(s.systems[line]).join();
  const lines = [];
  for (let i = line; i < s.systems.length && partsOf(s.systems[i]).join() === own; i++) lines.push(i);
  return lines;
}

/// Makes staff `staff` of line `line`, and of the lines after it with the
/// same parts, part `part`, or a part of its own (`"new"`), which goes next
/// to the one it was: under it if that plays on a line before. The staves keep their keys and clefs, and parts left with
/// no staff are gone. Returns whether anything changed.
export function setPart(s: Structure, line: number, staff: number, part: number | "new"): boolean {
  const was = partsOf(s.systems[line])[staff];
  if (part !== "new" && partsOf(s.systems[line]).includes(part)) return false;
  const lines = sameParts(s, line);
  const added = s.systems.slice(0, line).some((l) => partsOf(l).includes(was)) ? was + 1 : was;

  // Each staff's key and clef in every bar, to state the changes again.
  type Signs = { keys: (number | null)[]; clefs: (ClefName | null)[] };
  const now: Signs = { keys: [], clefs: [] };
  const inForceAt = s.systems.map((l) =>
    l.bars.map((bar): Signs => {
      bar.keys.forEach((k, p) => (now.keys[p] = k ?? now.keys[p] ?? null));
      (bar.clefs ?? []).forEach((c, p) => (now.clefs[p] = c ?? now.clefs[p] ?? null));
      const parts = partsOf(l);
      return { keys: parts.map((p) => now.keys[p] ?? null), clefs: parts.map((p) => now.clefs[p] ?? null) };
    }),
  );

  const placed = s.systems.map((l, i) =>
    partsOf(l).map((p, k) => {
      if (lines.includes(i) && k === staff) return part === "new" ? added : part;
      return part === "new" && p >= added ? p + 1 : p;
    }),
  );
  const used = [...new Set(placed.flat())].sort((a, b) => a - b);
  s.systems.forEach((l, i) => (l.parts = placed[i].map((p) => used.indexOf(p))));

  // The piece's first bar states what every part starts in.
  const hasClefs = s.systems.some((l) => l.bars.some((b) => b.clefs?.length));
  const keys: (number | null)[] = used.map(() => null);
  const clefs: (ClefName | null)[] = used.map(() => null);
  s.systems.forEach((l, i) =>
    l.parts!.forEach((p, k) => {
      for (const signs of inForceAt[i]) {
        keys[p] ??= signs.keys[k];
        clefs[p] ??= signs.clefs[k];
      }
    }),
  );
  let first = true;
  s.systems.forEach((l, i) =>
    l.bars.forEach((bar, j) => {
      bar.keys = first ? keys.map((k) => k ?? 0) : used.map(() => null);
      const barClefs: (ClefName | null)[] = first ? [...clefs] : used.map(() => null);
      l.parts!.forEach((p, k) => {
        const signs = inForceAt[i][j];
        if (signs.keys[k] !== null && signs.keys[k] !== (keys[p] ?? 0)) bar.keys[p] = keys[p] = signs.keys[k];
        if (signs.clefs[k] !== null && signs.clefs[k] !== clefs[p]) barClefs[p] = clefs[p] = signs.clefs[k];
      });
      if (hasClefs) bar.clefs = barClefs;
      first = false;
    }),
  );
  return true;
}

/// A bar, by system and its place in it.
export type BarKey = [system: number, bar: number];

/// A barline as drawn: the style closing the bar before it, and whether
/// the bar after it starts a repeat.
export type Barline = "regular" | "double" | "final" | "repeat_start" | "repeat_end" | "repeat_both";

export const BARLINES: [Barline, string][] = [
  ["regular", "Single"],
  ["double", "Double"],
  ["final", "Final"],
  ["repeat_start", "Start repeat"],
  ["repeat_end", "End repeat"],
  ["repeat_both", "End + start repeat"],
];

/// The bar after `key` in the piece (the next line's first after a
/// line's last), or the first bar for `null`.
export function after(s: Structure, key: BarKey | null): BarKey | null {
  const all = keys(s);
  if (!key) return all[0] ?? null;
  const index = all.findIndex(([i, j]) => i === key[0] && j === key[1]);
  return all[index + 1] ?? null;
}

/// The barline between bar `key` and the next bar in the piece (`null`:
/// the one before the first bar).
export function barlineAfter(s: Structure, key: BarKey | null): Barline {
  const form = key ? barAt(s, key).structure : {};
  const next = after(s, key);
  const starts = !!next && !!barAt(s, next).structure.repeat_start;
  if (form.repeat_end) return starts ? "repeat_both" : "repeat_end";
  if (starts) return "repeat_start";
  return form.final_bar ? "final" : form.double_bar ? "double" : "regular";
}

/// The barline styles that fit there: nothing closes before the first
/// bar, and nothing starts after the last.
export function barlinesAfter(s: Structure, key: BarKey | null): [Barline, string][] {
  const next = after(s, key);
  return BARLINES.filter(([kind]) => {
    if (!key) return kind === "regular" || kind === "repeat_start";
    if (!next) return kind !== "repeat_start" && kind !== "repeat_both";
    return true;
  });
}

export function setBarlineAfter(s: Structure, key: BarKey | null, kind: Barline) {
  const next = after(s, key);
  if (key) {
    const form = barAt(s, key).structure;
    const set = (field: "repeat_end" | "double_bar" | "final_bar", on: boolean) => {
      if (on) form[field] = true;
      else delete form[field];
    };
    set("repeat_end", kind === "repeat_end" || kind === "repeat_both");
    set("double_bar", kind === "double");
    set("final_bar", kind === "final");
  }
  if (next) {
    const form = barAt(s, next).structure;
    if (kind === "repeat_start" || kind === "repeat_both") form.repeat_start = true;
    else delete form.repeat_start;
  }
}

/// A numbered ending (a volta, or house): the bars its bracket is over, by
/// their places among those of all lines.
export interface Ending {
  from: number;
  to: number;
  /// Its numbers, comma-separated.
  numbers: string;
  /// Whether its bracket ends with a hook down.
  hook: boolean;
}

/// The endings in order. One that isn't ended is over just its first bar.
export function endings(s: Structure): Ending[] {
  const all: Ending[] = [];
  let open = false;
  keys(s).forEach((key, at) => {
    const { ending_start, ending_stop } = barAt(s, key).structure;
    if (ending_start !== undefined) {
      all.push({ from: at, to: at, numbers: ending_start, hook: false });
      open = true;
    }
    if (ending_stop && open) {
      Object.assign(all[all.length - 1], { to: at, hook: ending_stop[1] });
      open = false;
    }
  });
  return all;
}

export const endingAt = (s: Structure, at: number): Ending | null =>
  endings(s).find((e) => e.from <= at && at <= e.to) ?? null;

/// Puts these endings in place of those there are.
function putEndings(s: Structure, all: Ending[]) {
  const bars = keys(s).map((key) => barAt(s, key).structure);
  for (const form of bars) {
    delete form.ending_start;
    delete form.ending_stop;
  }
  for (const { from, to, numbers, hook } of all) {
    bars[from].ending_start = numbers;
    bars[to].ending_stop = [numbers, hook];
  }
}

/// How far to look for the repeat that a first ending goes to.
const LONGEST_ENDING = 8;

/// Gives the ending over the bar at `at` these numbers. If there is none,
/// or it is to be `another`, one starts there, and what was there ends
/// before it: to the repeat it leads to, if it's the first of its endings,
/// else over just that bar.
export function setEnding(s: Structure, at: number, numbers: string, another = false) {
  const all = endings(s);
  const there = all.find((e) => e.from <= at && at <= e.to);
  if (there && !(another && at > there.from)) {
    there.numbers = numbers;
    putEndings(s, all);
    return;
  }
  const bars = keys(s).map((key) => barAt(s, key).structure);
  let to = at;
  let hook = !!bars[at].repeat_end;
  if (there) {
    // The rest of what it was over.
    ({ to, hook } = there);
    Object.assign(there, { to: at - 1, hook: true });
  } else if (!all.some((e) => e.to === at - 1)) {
    const next = all.find((e) => e.from > at)?.from ?? bars.length;
    for (let i = at; i < Math.min(next, at + LONGEST_ENDING); i++) {
      if (i > at && bars[i].repeat_start) break;
      if (bars[i].repeat_end) {
        [to, hook] = [i, true];
        break;
      }
    }
  }
  all.push({ from: at, to, numbers, hook });
  putEndings(s, all);
}

/// Has the ending over the bar at `at` go to the bar at `to`.
export function endEnding(s: Structure, at: number, to: number, hook: boolean) {
  const all = endings(s);
  const there = all.find((e) => e.from <= at && at <= e.to);
  if (there) Object.assign(there, { to, hook });
  putEndings(s, all);
}

export function dropEnding(s: Structure, at: number) {
  putEndings(s, endings(s).filter((e) => at < e.from || e.to < at));
}

/// An ending's numbers as typed or read ("1. 2.", "1-3"), comma-separated:
/// "1, 2", "1, 2, 3". `null` if there are none.
export function endingNumbers(text: string): string | null {
  const numbers = text
    .replace(/(\d+)\.?\s*[-–]\s*(\d+)/g, (range, a, b) =>
      Number(a) < Number(b) && Number(b) < 100 ? Array.from({ length: b - a + 1 }, (_, i) => Number(a) + i).join() : range,
    )
    .match(/\d+/g);
  return numbers && numbers.every((n) => Number(n) >= 1 && Number(n) < 100) ? numbers.map(Number).join(", ") : null;
}

/// The number of the ending after one with these.
export const nextNumber = (numbers: string) => String(Math.max(0, ...(numbers.match(/\d+/g) ?? []).map(Number)) + 1);

export const TIMES: [number, number][] = [
  [2, 4], [3, 4], [4, 4], [5, 4], [6, 4], [7, 4],
  [2, 2], [3, 2],
  [3, 8], [5, 8], [6, 8], [7, 8], [9, 8], [12, 8],
];

export const timeName = ([beats, type]: [number, number]) => `${beats}/${type}`;

/// A time signature as typed ("11/8"), if it can be one: up to 32 beats
/// of a whole note to a 32nd.
export function parseTime(text: string): [number, number] | null {
  const match = /^\s*(\d+)\s*\/\s*(\d+)\s*$/.exec(text);
  if (!match) return null;
  const [beats, type] = [Number(match[1]), Number(match[2])];
  return beats >= 1 && beats <= 32 && [1, 2, 4, 8, 16, 32].includes(type) ? [beats, type] : null;
}

/// The bar where the staff of part `part` is over these columns of a page, with that
/// staff's top line at `y0`: where a measure of the notes step is.
export function barOn(s: Structure, page: number, part: number, x0: number, y0: number): BarKey | null {
  return (
    keys(s).find(([i, j]) => {
      const line = s.systems[i];
      return line.page === page && line.staves[partsOf(line).indexOf(part)]?.[0] === y0 && line.bars[j].x0 === x0;
    }) ?? null
  );
}

/// The time and the keys of `parts`, those on its line, that a bar changes
/// to, in short ("3/4 2♭"), or "". Keys
/// that differ between staves are all given, once each.
export function signatures(bar: Bar, parts: number[]): string {
  const on = <T>(signs: (T | null)[]) => [...new Set(parts.map((p) => signs[p] ?? null).filter((s) => s !== null))] as T[];
  const [changes, clefs] = [on(bar.keys), on(bar.clefs ?? [])];
  return [...clefs.map(clefSign), bar.time ? timeName(bar.time) : "", ...changes.map(keySign)].filter(Boolean).join(" ");
}

const clefSign = (clef: ClefName) =>
  ({ treble: "𝄞", treble8vb: "𝄞₈", bass: "𝄢", bass8vb: "𝄢₈", percussion: "𝄥" })[clef];

/// How many bars a bar stands for: a multi-bar rest's count, else one.
export const span = (bar: Bar) => (bar.multi_rest !== null && bar.multi_rest >= 2 ? bar.multi_rest : 1);

/// Each bar's number in the piece, counting multi-bar rests in full.
export function barNumbers(s: Structure): number[][] {
  let n = 1;
  return s.systems.map((system) =>
    system.bars.map((bar) => {
      const number = n;
      n += span(bar);
      return number;
    }),
  );
}

export function barCount(s: Structure): number {
  return s.systems.reduce((n, system) => n + system.bars.reduce((m, bar) => m + span(bar), 0), 0);
}

/// Every bar in order.
export function keys(s: Structure): BarKey[] {
  return s.systems.flatMap((system, i) => system.bars.map((_, j): BarKey => [i, j]));
}

export const barAt = (s: Structure, [i, j]: BarKey): Bar => s.systems[i].bars[j];

/// The time and each part's key and clef in force at a bar (a clef
/// missing: none was read or set).
export function inForce(s: Structure, [i, j]: BarKey) {
  let time: [number, number] = [4, 4];
  const keys: number[] = [];
  const clefs: (ClefName | undefined)[] = [];
  for (const [si, system] of s.systems.entries()) {
    for (const [bi, bar] of system.bars.entries()) {
      if (si > i || (si === i && bi > j)) return { time, keys, clefs };
      if (bar.time) time = bar.time;
      bar.keys.forEach((k, staff) => {
        if (k !== null) keys[staff] = k;
      });
      (bar.clefs ?? []).forEach((c, staff) => {
        if (c !== null) clefs[staff] = c;
      });
    }
  }
  return { time, keys, clefs };
}

/// Splits a bar in two at column `x`: the first half keeps what starts
/// the bar, the second half what ends it. Returns the second half.
export function split(s: Structure, [i, j]: BarKey, x: number): BarKey | null {
  const bar = barAt(s, [i, j]);
  if (x <= bar.x0 || x >= bar.x1) return null;
  const second: Bar = {
    x0: x,
    x1: bar.x1,
    time: null,
    keys: bar.keys.map(() => null),
    clefs: bar.clefs?.map(() => null),
    multi_rest: null,
    structure: formPart(bar.structure, false),
    flags: [],
  };
  Object.assign(bar, { x1: x - 1, structure: formPart(bar.structure, true), multi_rest: null, flags: [] });
  s.systems[i].bars.splice(j + 1, 0, second);
  return [i, j + 1];
}

/// Removes the barline between a bar and the next one on its line.
export function join(s: Structure, [i, j]: BarKey): boolean {
  const bars = s.systems[i].bars;
  if (j + 1 >= bars.length) return false;
  const [bar, next] = [bars[j], bars[j + 1]];
  const structure = { ...formPart(bar.structure, true), ...formPart(next.structure, false) };
  Object.assign(bar, { x1: next.x1, structure, multi_rest: null, flags: [] });
  bars.splice(j + 1, 1);
  return true;
}

/// How far a line's box reaches above and below its staves.
export const margin = (line: SystemBars) => (line.staves[0][1] - line.staves[0][0]) * 0.45;

/// The top and bottom of a line's box.
export function lineEdges(line: SystemBars): [number, number] {
  const pad = margin(line);
  return [line.staves[0][0] - pad, line.staves[line.staves.length - 1][1] + pad];
}

/// The staves of `line` with its box from `top` to `bottom` instead: they
/// keep their places in it.
export function stretched(line: SystemBars, top: number, bottom: number): [number, number][] {
  const [y0, y1] = lineEdges(line);
  const at = (y: number) => Math.round(top + ((y - y0) * (bottom - top)) / (y1 - y0));
  return line.staves.map(([a, b]): [number, number] => [at(a), at(b)]);
}

/// Staves dividing `y0..y1` evenly, as many as the line has that is most
/// nearly as tall, and their parts.
export function evenStaves(s: Structure, y0: number, y1: number): { staves: [number, number][]; parts?: number[] } {
  const off = (l: SystemBars) => Math.abs(bottom(l) - top(l) - (y1 - y0));
  const like = s.systems.filter((l) => !l.added).sort((a, b) => off(a) - off(b))[0];
  const count = Math.max(1, like?.staves.length ?? 1);
  const height = (y1 - y0) / count;
  const staves = Array.from({ length: count }, (_, k): [number, number] => [
    Math.round(y0 + k * height),
    Math.round(y0 + (k + 1) * height) - 1,
  ]);
  return { staves, parts: like?.parts };
}

const top = (l: SystemBars) => l.staves[0][0];
const bottom = (l: SystemBars) => l.staves[l.staves.length - 1][1];

/// Where a line missed around row `y` of a page likely is, going by the
/// lines above and below it: the columns of the longer one, and the
/// staves of the nearer one with their middle at `y`. On a page with no
/// lines, by the nearest page that has some; `null` if there are none.
export function linePlaced(s: Structure, page: number, y: number) {
  const all = s.systems.filter((l) => l.bars.length > 0);
  const pages = [...new Set(all.map((l) => l.page))].sort((a, b) => Math.abs(a - page) - Math.abs(b - page));
  if (pages.length === 0) return null;
  const middle = (l: SystemBars) => (top(l) + bottom(l)) / 2;
  const there = all.filter((l) => l.page === pages[0]);
  const near = pages[0] === page ? there.sort((a, b) => Math.abs(middle(a) - y) - Math.abs(middle(b) - y)) : there;
  const above = near.find((l) => middle(l) <= y);
  const below = near.find((l) => middle(l) > y);
  const neighbours = pages[0] === page ? [above, below].filter((l): l is SystemBars => !!l) : near;
  const columns = neighbours.map((l) => ({ x0: l.bars[0].x0, x1: l.bars[l.bars.length - 1].x1 }));
  const longest = columns.reduce((a, b) => (b.x1 - b.x0 > a.x1 - a.x0 ? b : a));
  const by = Math.round(y - middle(near[0]));
  return { ...longest, staves: near[0].staves.map(([a, b]): [number, number] => [a + by, b + by]), parts: near[0].parts };
}

/// Whether `staves` lie over a line that is there already.
export function overlapping(s: Structure, page: number, staves: [number, number][]): boolean {
  const [y0, y1] = [staves[0][0], staves[staves.length - 1][1]];
  return s.systems.some((l) => l.page === page && l.bars.length > 0 && top(l) <= y1 && bottom(l) >= y0);
}

/// Draws in a line recognition missed: one bar over columns `x0..x1` of
/// `staves` (of these `parts`, else the first ones), placed in reading
/// order. Returns its index.
export function addLine(
  s: Structure,
  page: number,
  x0: number,
  x1: number,
  staves: [number, number][],
  parts?: number[],
): number {
  const y0 = staves[0][0];
  const every = Array.from({ length: Math.max(partCount(s), staves.length) }, () => null);
  const line: SystemBars = {
    page,
    system: 0,
    added: true,
    staves,
    parts: parts ? [...parts] : [],
    bars: [
      {
        x0,
        x1,
        time: null,
        keys: [...every],
        clefs: [...every],
        multi_rest: null,
        structure: {},
        flags: [],
      },
    ],
  };
  const before = (l: SystemBars) => l.page < page || (l.page === page && l.staves[0][0] <= y0);
  let at = 0;
  s.systems.forEach((l, i) => {
    if (before(l)) at = i + 1;
  });
  // The first line states the time, key and clef: it takes them over from
  // the line that was first.
  const first = s.systems[at]?.bars[0];
  if (at === 0 && first && first.keys.length === every.length) {
    const { time, keys, clefs } = first;
    Object.assign(line.bars[0], { time, keys, clefs });
    Object.assign(first, { time: null, keys: keys.map(() => null), clefs: clefs?.map(() => null) });
  }
  s.systems.splice(at, 0, line);
  return at;
}

/// Removes a line. If it was the first, the next one states the time, keys
/// and clefs in force there.
export function dropLine(s: Structure, line: number) {
  const next = s.systems[line + 1]?.bars[0];
  if (line === 0 && next) {
    const { time, keys, clefs } = inForce(s, [1, 0]);
    next.time = time;
    next.keys = next.keys.map((_, k) => keys[k] ?? null);
    if (next.clefs) next.clefs = next.clefs.map((_, k) => clefs[k] ?? null);
  }
  s.systems.splice(line, 1);
}

const MAJOR = ["C♭", "G♭", "D♭", "A♭", "E♭", "B♭", "F", "C", "G", "D", "A", "E", "B", "F♯", "C♯"];

/// "2♭", or "♮" for no sharps or flats.
const keySign = (fifths: number) => (fifths === 0 ? "♮" : `${Math.abs(fifths)}${fifths < 0 ? "♭" : "♯"}`);

const staffLines = [12, 16, 20, 24, 28].map((y) => `<path d="M3 ${y}H41"/>`).join("");
const picture = (what: string) => `<svg viewBox="0 0 44 40" aria-hidden="true">${what}</svg>`;

/// A key signature as drawn, on a treble staff.
export function keyPicture(fifths: number): string {
  const [sign, rows] = fifths > 0 ? ["♯", [12, 18, 10, 16, 22, 14, 20]] : ["♭", [20, 14, 22, 16, 24, 18, 26]];
  const count = Math.abs(fifths);
  const signs = rows
    .slice(0, count)
    .map((y, i) => `<text x="${22 + (i - (count - 1) / 2) * 5}" y="${y + 6}" font-size="19">${sign}</text>`);
  return picture(staffLines + (count ? signs.join("") : '<text x="22" y="28" font-size="24">♮</text>'));
}

export function clefPicture(clef: ClefName): string {
  if (clef === "percussion") return picture(staffLines + '<rect x="17" y="16" width="3.5" height="8"/><rect x="23.5" y="16" width="3.5" height="8"/>');
  const [sign, low] = [...clefSign(clef)];
  return picture(
    `${staffLines}<text x="22" y="${clef.startsWith("treble") ? 31 : 29}" font-size="${clef.startsWith("treble") ? 34 : 30}">${sign}</text>` +
      (low ? '<text x="34" y="38" font-size="11">8</text>' : ""),
  );
}

export function timePicture([beats, type]: [number, number]): string {
  return picture(
    [beats, type].map((n, i) => `<text class="time-digit" x="22" y="${18 + 16 * i}" font-size="19">${n}</text>`).join(""),
  );
}

/// "B♭": the major key with these sharps or flats.
export const majorName = (fifths: number) => MAJOR[fifths + 7];

/// "2♭ (B♭ major)".
export function keyName(fifths: number): string {
  const sign = fifths === 0 ? "No sharps or flats" : keySign(fifths);
  return `${sign} (${majorName(fifths)} major)`;
}

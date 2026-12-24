// Draws single measures of MusicXML as SVG with Verovio (its wasm
// build, loaded once, the first time it's needed).

import { drawSlides, takeSlides } from "./slides.js";

/// A measure to draw: MusicXML, and which of its measures it is (from 1).
/// Any others are there for the ties across its barlines.
export interface Snippet {
  musicxml: string;
  measure: number;
}

interface Toolkit {
  select(selection: Record<string, unknown>): boolean;
  setOptions(options: Record<string, unknown>): void;
  loadData(data: string): boolean;
  getMEI(): string;
  renderToSVG(page: number): string;
}

/// A measure to draw where it is on the page. The MusicXML always states
/// its clef, key and time; these are the ones to be seen.
export interface PlacedSnippet extends Snippet {
  /// More than one: it is a rest of so many bars.
  bars: number;
  clef: boolean;
  key: boolean;
  time: boolean;
  /// Whether a hairpin goes on into it from the bar before, and from it
  /// into the next.
  hairpins: [boolean, boolean];
}

/// Verovio's module, and its class to make toolkits with.
interface Verovio {
  module: unknown;
  Toolkit: new (module: unknown) => Toolkit;
}

let verovio: Promise<Verovio> | null = null;
let toolkit: Promise<Toolkit> | null = null;
let placing: Promise<Toolkit> | null = null;

function loadVerovio(): Promise<Verovio> {
  // Paths kept in variables so TypeScript leaves the vendored modules
  // (copied into dist/vendor by scripts/copy-assets.mjs) alone.
  const wasm = "./vendor/verovio-module.mjs";
  const esm = "./vendor/verovio.mjs";
  verovio ??= Promise.all([import(wasm), import(esm)]).then(async ([w, e]) => ({
    module: await w.default(),
    Toolkit: e.VerovioToolkit,
  }));
  return verovio;
}

/// A toolkit of its own for each way of drawing.
async function load(options: Record<string, unknown>): Promise<Toolkit> {
  const { module, Toolkit } = await loadVerovio();
  const tk = new Toolkit(module);
  tk.setOptions({ svgViewBox: true, adjustPageHeight: true, header: "none", footer: "none", ...options });
  return tk;
}

/// The measure as SVG; a tie from or to another is left open, as at a
/// line break.
export async function renderSnippet(snippet: Snippet): Promise<string> {
  toolkit ??= load({
    adjustPageWidth: true,
    breaks: "none",
    scale: 50,
    pageMarginTop: 10,
    pageMarginBottom: 10,
    pageMarginLeft: 5,
    pageMarginRight: 5,
  });
  const tk = await toolkit;
  const { musicxml, slides } = takeSlides(snippet.musicxml);
  tk.select({ measureRange: String(snippet.measure) });
  if (!tk.loadData(musicxml)) throw new Error("Verovio couldn't read it");
  const drawn = tk.renderToSVG(1);
  if (!slides.length) return drawn;
  const svg = parse(drawn);
  drawSlides(svg, slides);
  return new XMLSerializer().serializeToString(svg);
}

const parse = (svg: string) =>
  new DOMParser().parseFromString(svg, "image/svg+xml").documentElement as unknown as SVGSVGElement;

/// Half the distance between two staff lines, in Verovio's units, and
/// the height of a staff.
const UNIT = 10;
const STAFF = 8 * UNIT;
/// The narrowest page Verovio takes.
const NARROWEST = 100;

/// A measure's place on the page, in pixels: from barline to barline, and
/// from the staff's top line to its bottom one.
export interface PlacedBox {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
  /// Where its staff starts, if its clef, key and time are to the left of
  /// the box: before the repeat a line opens with.
  head: number | null;
}

/// The measure as SVG elements to put in one of the page's pixels: its
/// staff lines and barlines are on the edges of `box`, and its notes
/// spread over the width between.
export async function renderPlaced(snippet: PlacedSnippet, box: PlacedBox): Promise<SVGElement[]> {
  if (box.head === null) return [await renderInto(snippet, box)];
  const head = await renderInto(snippet, { ...box, x0: box.head });
  const signs = ".clef, .keySig, .meterSig";
  // Ties from the bar before are next to the measure, not in it.
  const others = [...head.querySelectorAll("g.system > *, g.measure > *, g.staff > g, g.layer > *")].filter(
    (g) => !g.matches(signs) && !g.querySelector(signs),
  );
  others.forEach((g) => g.remove());
  return [head, await renderInto({ ...snippet, clef: false, key: false, time: false }, box)];
}

async function renderInto(snippet: PlacedSnippet, box: Omit<PlacedBox, "head">): Promise<SVGSVGElement> {
  placing ??= load({
    breaks: "auto",
    scale: 100,
    unit: UNIT,
    mnumInterval: 0,
    // For joinTies and joinLines.
    svgAdditionalAttribute: [
      "note@pname", "note@oct", "tie@startid", "tie@endid", "slur@startid", "slur@endid", "hairpin@form",
    ],
    // However little or much there is in it, it fills the line.
    minLastJustification: 0,
    pageMarginTop: 0,
    pageMarginBottom: 0,
    pageMarginLeft: 0,
    pageMarginRight: 0,
    pageHeight: 60000,
  });
  const tk = await placing;
  let { musicxml, slides } = takeSlides(snippet.musicxml);
  for (const sign of ["clef", "key", "time"] as const) {
    if (!snippet[sign]) musicxml = musicxml.replace(new RegExp(`<${sign}(?=[ >])`, "g"), `<${sign} print-object="no"`);
  }
  // Endings are drawn over all their bars at once (see rendering.ts).
  musicxml = musicxml.replace(/<ending\b[^>]*?(\/>|>[^<]*<\/ending>)/g, "");
  const width = box.x1 - box.x0 + 1;
  const scale = Math.max(1, box.y1 - box.y0) / STAFF;
  tk.setOptions({ pageWidth: Math.max(NARROWEST, Math.round(width / scale)) });
  tk.select({ measureRange: String(snippet.measure) });
  const read = (data: string) => {
    if (!tk.loadData(data)) throw new Error("Verovio couldn't read it");
  };
  read(musicxml);
  if (snippet.bars > 1) {
    // From MusicXML, Verovio leaves out the texts and the opening repeat
    // of a multi-bar rest, so it's made one here.
    const mei = tk.getMEI().replace(/<mRest\b[^>]*>/, `<multiRest num="${snippet.bars}"/>`);
    tk.select({});
    read(mei);
  }
  const svg = parse(tk.renderToSVG(1));
  drawSlides(svg, slides);
  // There is never more than one hairpin at a time.
  const hairpins = [...svg.querySelectorAll<SVGElement>(".hairpin")].sort((a, b) => hairpinSpan(a).x0 - hairpinSpan(b).x0);
  if (snippet.hairpins[0] && hairpins.length) hairpins[0].dataset.into = "";
  if (snippet.hairpins[1] && hairpins.length) hairpins[hairpins.length - 1].dataset.on = "";
  // Its number is the snippet's, not the page's.
  svg.querySelectorAll(".mNum").forEach((g) => g.remove());
  // Texts may run on past the bar.
  svg.querySelector(".definition-scale")?.setAttribute("overflow", "visible");
  // The staff's top line is where the drawing's own coordinates (ten to
  // a unit) have it.
  const line = svg.querySelector(".staff > path")?.getAttribute("d")?.match(/^M\S+ (\S+)/);
  if (!line) throw new Error("Verovio drew no staff");
  const height = Number(svg.getAttribute("viewBox")!.split(" ")[3]);
  const place = {
    x: box.x0,
    y: box.y0 - (Number(line[1]) / 10) * scale,
    width,
    height: height * scale,
    preserveAspectRatio: "none",
    overflow: "visible",
  };
  for (const [name, value] of Object.entries(place)) svg.setAttribute(name, String(value));
  return document.importNode(svg, true);
}

/// A tie that a bar's drawing leaves open at its barline.
interface OpenTie {
  path: SVGPathElement;
  /// Of the note it is on, in this bar.
  pitch: string;
  /// The drawing it is in.
  svg: SVGElement;
}

/// The ties open at the end of a drawn bar, or at its start.
function openTies(bar: Element | undefined, side: "start" | "end"): OpenTie[] {
  const [here, there] = side === "end" ? ["startid", "endid"] : ["endid", "startid"];
  return [...(bar?.querySelectorAll<SVGGElement>("g.tie") ?? [])].flatMap((tie) => {
    const svg = tie.closest<SVGElement>(".definition-scale")?.parentElement as SVGElement | null | undefined;
    const path = tie.querySelector("path");
    const note = svg?.querySelector<SVGElement>(`[id="${tie.dataset[here]?.slice(1)}"]`);
    if (!svg || !path || !note || svg.querySelector(`[id="${tie.dataset[there]?.slice(1)}"]`)) return [];
    return [{ path, pitch: `${note.dataset.pname}${note.dataset.oct}`, svg }];
  });
}

/// From a drawing's own coordinates (ten to a unit of its view box) to
/// the page's pixels.
function onPage(svg: SVGElement) {
  const [x, y, width, height] = ["x", "y", "width", "height"].map((name) => Number(svg.getAttribute(name)));
  const [, , w, h] = svg.getAttribute("viewBox")!.split(" ").map(Number);
  return { x, y, sx: width / w / 10, sy: height / h / 10 };
}

/// Makes one curve of each tie from a drawn bar into the one drawn after
/// it, where each has its half: the first bar's goes on to the note in the
/// second, whose own is hidden. Without a bar on the other side, or a note
/// there to go to, a tie is left open, as at a line break.
export function joinTies(before: Element | undefined, after: Element | undefined) {
  const out = openTies(before, "end");
  const into = openTies(after, "start");
  // As they were drawn, if they have been joined before.
  for (const { path } of out) {
    path.dataset.open ??= path.getAttribute("d")!;
    path.setAttribute("d", path.dataset.open);
  }
  for (const { path } of into) path.removeAttribute("display");

  for (const { path, pitch, svg } of out) {
    const i = into.findIndex((t) => t.pitch === pitch);
    if (i < 0) continue;
    // Verovio's curve: there along its inner edge, back along its outer.
    const points = (p: SVGPathElement) => p.getAttribute("d")!.match(/-?[\d.]+/g)!.map(Number);
    const a = points(path);
    const b = points(into[i].path);
    if (a.length !== 14 || b.length !== 14) continue;
    const [half] = into.splice(i, 1);
    const from = onPage(svg);
    const to = onPage(half.svg);
    const [x0, y0] = a;
    const x1 = (to.x + b[6] * to.sx - from.x) / from.sx;
    const inner = a[3] - y0;
    const outer = a[9] - y0;
    // One that curves the other way ends on the other side of its note:
    // this one ends level with its start.
    const y1 = Math.sign(b[3] - b[7]) === Math.sign(inner) ? (to.y + b[7] * to.sy - from.y) / from.sy : y0;
    const bend = (x1 - x0) / 4;
    path.setAttribute(
      "d",
      `M${x0},${y0} C${x0 + bend},${y0 + inner} ${x1 - bend},${y1 + inner} ${x1},${y1} ` +
        `C${x1 - bend},${y1 + outer} ${x0 + bend},${y0 + outer} ${x0},${y0}`,
    );
    half.path.setAttribute("display", "none");
  }
}

const numbersIn = (text: string | null) => (text?.match(/-?[\d.]+/g) ?? []).map(Number);

/// A drawn bar's barlines, left to right, in the page's pixels.
export function barlinesOf(bar: Element | undefined): { x: number; width: number }[] {
  return [...(bar?.querySelectorAll<SVGPathElement>("g.barLine path") ?? [])]
    .map((path) => {
      const { x, sx } = onPage(path.closest(".definition-scale")!.parentElement as unknown as SVGElement);
      return { x: x + numbersIn(path.getAttribute("d"))[0] * sx, width: Number(path.getAttribute("stroke-width")) * sx };
    })
    .sort((a, b) => a.x - b.x);
}

/// One bar's piece of a slur or hairpin.
interface Piece {
  element: SVGElement;
  /// The drawing it is in, and the bar's place among those given.
  svg: SVGElement;
  bar: number;
  /// Whether it comes from the bar before, and goes on into the next.
  into: boolean;
  on: boolean;
}

/// The drawing an element is in.
const drawingOf = (element: Element) => element.closest(".definition-scale")!.parentElement as unknown as SVGElement;

function pieces(bar: Element, at: number, kind: "slur" | "hairpin"): Piece[] {
  return [...bar.querySelectorAll<SVGElement>(`g.${kind}`)].flatMap((element) => {
    if (!element.querySelector("path, polyline")) return [];
    const svg = drawingOf(element);
    const out = (id?: string) => !svg.querySelector(`[id="${id?.slice(1)}"]`);
    const { startid, endid, into, on } = element.dataset;
    return [
      kind === "slur"
        ? { element, svg, bar: at, into: out(startid), on: out(endid) }
        : { element, svg, bar: at, into: into !== undefined, on: on !== undefined },
    ];
  });
}

/// The pieces that are one slur or hairpin, over bars next to each other.
function chains(bars: (Element | undefined)[], kind: "slur" | "hairpin"): Piece[][] {
  const all: Piece[][] = [];
  let open: Piece[][] = [];
  bars.forEach((bar, i) => {
    const here = bar ? pieces(bar, i, kind) : [];
    const next: Piece[][] = [];
    // Those from the bar before come in the same order in both.
    for (const piece of [...here.filter((p) => p.into), ...here.filter((p) => !p.into)]) {
      let chain = piece.into ? open.shift() : undefined;
      if (chain) chain.push(piece);
      else all.push((chain = [piece]));
      if (piece.on) next.push(chain);
    }
    open = next;
  });
  return all;
}

/// Makes one of each slur and hairpin over several of these bars, which
/// follow each other on a line (`undefined`: not drawn yet) and each have
/// their own piece of it. One that comes from the line before or goes on to
/// the next is left open there.
export function joinLines(bars: (Element | undefined)[]) {
  for (const bar of bars) {
    // As they were drawn, if they have been joined before.
    bar?.querySelectorAll(".joined-part").forEach((part) => part.remove());
    bar?.querySelectorAll<SVGElement>("g.slur > path, g.hairpin > polyline").forEach((line) => {
      const name = line.localName === "path" ? "d" : "points";
      if (line.dataset.open !== undefined) line.setAttribute(name, line.dataset.open);
      line.removeAttribute("display");
    });
  }
  for (const chain of chains(bars, "slur")) if (chain.length > 1) joinSlur(chain, bars);
  for (const chain of chains(bars, "hairpin")) joinHairpin(chain, bars);
}

/// Has the first piece's line be `value`, and hides the others.
function redraw(chain: Piece[], name: "d" | "points", value: string) {
  chain.forEach(({ element }, i) => {
    const line = element.querySelector<SVGElement>("path, polyline")!;
    if (i > 0) {
      line.setAttribute("display", "none");
      return;
    }
    line.dataset.open ??= line.getAttribute(name)!;
    line.setAttribute(name, value);
  });
}

/// The top and bottom line of the staff in a drawing, in the page's pixels.
function staffIn(svg: SVGElement): { top: number; bottom: number } {
  const { y, sy } = onPage(svg);
  const lines = [...svg.querySelectorAll(".staff > path")].slice(0, 5).map((p) => y + numbersIn(p.getAttribute("d"))[1] * sy);
  return { top: Math.min(...lines), bottom: Math.max(...lines) };
}

/// The boxes of what matches `parts` in a bar, in the page's pixels.
function boxesIn(bar: Element | undefined, parts: string) {
  return [...(bar?.querySelectorAll<SVGGraphicsElement>(parts) ?? [])].flatMap((part) => {
    const { x, y, sx, sy } = onPage(drawingOf(part));
    const box = part.getBBox();
    if (!box.width && !box.height) return [];
    return [{ x0: x + box.x * sx, x1: x + (box.x + box.width) * sx, y0: y + box.y * sy, y1: y + (box.y + box.height) * sy }];
  });
}

/// The top of all that is drawn of a bar, or of what goes over it.
export function contentTop(bar: Element | undefined): number {
  const all = `${NOTES}, .harm, .dir, .dynam, .tempo, .reh, .fermata, .trill, .mordent, .turn, ` +
    ".slur > path:not([display]), .tie > path:not([display]), .hairpin > polyline:not([display])";
  return Math.min(...boxesIn(bar, all).map((box) => box.y0));
}

/// A bar's notes, with what is on them.
const NOTES = ".notehead, .stem, .accid, .artic, .rest, .beam > polygon, .tupletNum";

/// Whether a bar has a note whose stem goes down.
const hasStemDown = (bar: Element | undefined) =>
  [...(bar?.querySelectorAll<SVGGraphicsElement>(".stem") ?? [])].some((stem) => {
    const head = stem.parentElement?.querySelector<SVGGraphicsElement>(".notehead")?.getBBox();
    const { y, height } = stem.getBBox();
    return !!head && height > 0 && y + height / 2 > head.y + head.height / 2;
  });

function joinSlur(chain: Piece[], bars: (Element | undefined)[]) {
  const [first, last] = [chain[0], chain[chain.length - 1]];
  // Verovio's curve: there along its inner edge, back along its outer.
  const curve = ({ element, svg }: Piece) => {
    const p = numbersIn(element.querySelector("path")!.getAttribute("d"));
    const { x, y, sx, sy } = onPage(svg);
    return p.length === 14
      ? { above: p[3] < p[1], x0: x + p[0] * sx, y0: y + p[1] * sy, x1: x + p[6] * sx, y1: y + p[7] * sy }
      : null;
  };
  const [start, end] = [curve(first), curve(last)];
  if (!start || !end) return;
  const { top, bottom } = staffIn(first.svg);
  const space = (bottom - top) / 4;
  const over = bars.slice(first.bar, last.bar + 1);
  const notes = over.flatMap((bar) => boxesIn(bar, NOTES));
  // One whose ends are on different sides goes above, unless all the
  // stems do.
  const above = start.above === end.above ? start.above : over.some(hasStemDown);
  /// Up, for one above; down, for one below.
  const out = above ? -1 : 1;
  const gap = 0.5 * space;
  const edge = (n: { y0: number; y1: number }) => (above ? n.y0 : n.y1);
  /// An end on the other side than Verovio has it: past the notes there.
  const across = (x: number) => {
    const there = notes.filter((n) => n.x0 < x + space && n.x1 > x - space).map((n) => out * edge(n));
    return out * (Math.max(...there, out * (above ? top : bottom)) + gap);
  };
  let y0 = start.above === above ? start.y0 : across(start.x0);
  let y1 = end.above === above ? end.y1 : across(end.x1);
  const [x0, x1] = [start.x0, end.x1];

  // As high as it takes to clear the notes under it, up to a point: from
  // there on, its ends move out as well.
  let height = Math.min(3 * space, Math.max(1.3 * space, 0.08 * (x1 - x0)));
  const highest = 6 * space;
  const needs: { rise: number; need: number }[] = [];
  for (let i = 3; i <= 57; i++) {
    const t = i / 60;
    const rise = 3 * t * (1 - t);
    const along = 0.75 * t * (1 - t) ** 2 + 2.25 * t * t * (1 - t) + t ** 3;
    const x = x0 + along * (x1 - x0);
    const y = y0 + along * (y1 - y0);
    for (const n of notes) {
      // The notes it is on are cleared by its ends.
      if (n.x0 < x0 + space || n.x1 > x1 - space || x < n.x0 - gap || x > n.x1 + gap) continue;
      needs.push({ rise, need: out * (edge(n) - y) + gap });
    }
  }
  height = Math.min(highest, Math.max(height, ...needs.map(({ rise, need }) => need / rise)));
  const lift = Math.max(0, ...needs.map(({ rise, need }) => need - rise * height));
  y0 += out * lift;
  y1 += out * lift;

  const { x, y, sx, sy } = onPage(first.svg);
  const at = (px: number, py: number) => `${((px - x) / sx).toFixed(1)},${((py - y) / sy).toFixed(1)}`;
  const bend = (x1 - x0) / 4;
  const slope = (y1 - y0) / 4;
  const edges = [height, height + 0.33 * space].map((h) => [at(x0 + bend, y0 + slope + out * h), at(x1 - bend, y1 - slope + out * h)]);
  redraw(
    chain,
    "d",
    `M${at(x0, y0)} C${edges[0][0]} ${edges[0][1]} ${at(x1, y1)} C${edges[1][1]} ${edges[1][0]} ${at(x0, y0)}`,
  );
}

/// Where a hairpin's drawing goes from and to.
function hairpinSpan(hairpin: Element) {
  const p = numbersIn(hairpin.querySelector("polyline")?.getAttribute("points") ?? null);
  const [xs, ys] = [0, 1].map((k) => p.filter((_, i) => i % 2 === k));
  return { x0: Math.min(...xs), x1: Math.max(...xs), y0: Math.min(...ys), y1: Math.max(...ys) };
}

function joinHairpin(chain: Piece[], bars: (Element | undefined)[]) {
  const spans = chain.map(({ element, svg }) => {
    const s = hairpinSpan(element);
    const { x, y, sx, sy } = onPage(svg);
    return { x0: x + s.x0 * sx, x1: x + s.x1 * sx, middle: y + ((s.y0 + s.y1) / 2) * sy, half: ((s.y1 - s.y0) / 2) * sy };
  });
  const [first, last] = [chain[0], chain[chain.length - 1]];
  const { top, bottom } = staffIn(first.svg);
  const middles = spans.map((s) => s.middle);
  // Level, as far from the staff as the farthest piece.
  const below = middles[0] > (top + bottom) / 2;
  let middle = below ? Math.max(...middles) : Math.min(...middles);
  const half = Math.max(...spans.map((s) => s.half));
  const crescendo = first.element.dataset.form === "cres";
  const [x0, x1] = [spans[0].x0, spans[spans.length - 1].x1];
  // Outside the slurs on its side.
  const gap = half + (bottom - top) / 8;
  let clear = true;
  for (const slur of bars.flatMap((bar) => boxesIn(bar, "g.slur > path:not([display])"))) {
    if (slur.x1 < x0 || slur.x0 > x1 || (slur.y0 + slur.y1 > top + bottom) !== below) continue;
    if (below ? middle - gap >= slur.y1 : middle + gap <= slur.y0) continue;
    middle = below ? slur.y1 + gap : slur.y0 - gap;
    clear = false;
  }
  if (chain.length === 1 && clear) return;
  // Not closed where the rest of it is on another line.
  const cut = half / 3;
  const [from, to] = crescendo ? [first.into ? cut : 0, half] : [half, last.on ? cut : 0];
  const { x, y, sx, sy } = onPage(first.svg);
  const at = (px: number, py: number) => `${((px - x) / sx).toFixed(1)},${((py - y) / sy).toFixed(1)}`;
  const edge = (side: number) => [at(x0, middle + side * from), at(x1, middle + side * to)];
  const [upper, lower] = [edge(-1), edge(1)];
  if (from && to) {
    redraw(chain, "points", upper.join(" "));
    const line = first.element.querySelector("polyline")!;
    const other = line.cloneNode() as SVGElement;
    other.classList.add("joined-part");
    other.setAttribute("points", lower.join(" "));
    line.after(other);
  } else {
    redraw(chain, "points", (crescendo ? [upper[1], upper[0], lower[1]] : [upper[0], upper[1], lower[0]]).join(" "));
  }
}

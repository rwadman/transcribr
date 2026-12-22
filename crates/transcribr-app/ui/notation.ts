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
    // For joinTies.
    svgAdditionalAttribute: ["note@pname", "note@oct", "tie@startid", "tie@endid"],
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

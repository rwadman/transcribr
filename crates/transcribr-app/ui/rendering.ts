// The score drawn over the scan: every bar as it is read now, where it is
// on the page. Bars are drawn one at a time, those on the pages in view
// first, and again only when their music changes.

import { barlinesOf, contentTop, joinLines, joinTies, PlacedBox, PlacedSnippet, renderPlaced } from "./notation.js";

export interface PlacedBar {
  /// Tells it from the others on its page.
  id: string;
  box: PlacedBox;
  /// The bar right after it on its line, if any.
  next: string | null;
  /// Its music as it is now.
  music: () => Promise<PlacedSnippet>;
}

export interface PlacedPage {
  element: HTMLElement;
  width: number;
  height: number;
  bars: PlacedBar[];
  /// Its lines with several staves.
  systems: PlacedSystem[];
  endings: PlacedEnding[];
  /// The titles, names and part name over the music.
  heading: PlacedText[];
}

/// Staves played together, top one first.
export interface PlacedSystem {
  /// Where each starts, and its top and bottom line.
  staves: { x0: number; y0: number; y1: number }[];
  /// The ids of each bar on every staff (`null`: there is none).
  bars: (string | null)[][];
}

/// An ending (volta) as far as it goes on one line, over these bars next to
/// each other.
export interface PlacedEnding {
  /// Tells the lines apart: those on one are level.
  line: number;
  bars: string[];
  /// "1.", where it starts; `null`: it goes on from the line before.
  text: string | null;
  /// Whether it is closed at its end.
  hook: boolean;
}

/// A line of text, and its box on the page.
export interface PlacedText {
  text: string;
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

const SVG = "http://www.w3.org/2000/svg";

/// What is drawn on a page: each bar's drawing, and what it was drawn
/// from.
interface Layer {
  svg: SVGSVGElement;
  drawn: Map<string, { from: string; svg: SVGElement }>;
  heading: SVGGElement;
  systems: SVGGElement;
  endings: SVGGElement;
}
const layers = new WeakMap<HTMLElement, Layer>();

let pages: PlacedPage[] = [];
/// The bars that may have changed since they were drawn, by page.
let stale = new Map<HTMLElement, PlacedBar[]>();
let working = false;

const inView = new Set<Element>();
const observer = new IntersectionObserver(
  (entries) => {
    for (const e of entries) {
      if (e.isIntersecting) inView.add(e.target);
      else inView.delete(e.target);
    }
    work();
  },
  { rootMargin: "50% 0px" },
);

/// Draws these pages, or what has changed on them. With none, stops.
export function drawPages(now: PlacedPage[]) {
  const elements = new Set<Element>(now.map((p) => p.element));
  for (const { element } of pages) {
    if (elements.has(element)) continue;
    observer.unobserve(element);
    inView.delete(element);
  }
  pages = now;
  stale = new Map(now.map((p) => [p.element, [...p.bars]]));
  for (const page of now) {
    const { drawn, heading } = layerOf(page);
    heading.replaceChildren(...page.heading.map(drawText));
    const ids = new Set(page.bars.map((b) => b.id));
    for (const [id, { svg }] of drawn) {
      if (ids.has(id)) continue;
      svg.remove();
      drawn.delete(id);
    }
    // Which bars are next to each other may have changed.
    for (const bar of page.bars) joinAround(page, bar);
    for (const line of linesOf(page)) joinLines(line.map((b) => drawn.get(b.id)?.svg));
    connectStaves(page);
    drawEndings(page);
    observer.observe(page.element);
  }
  work();
}

function layerOf(page: PlacedPage): Layer {
  let layer = layers.get(page.element);
  if (!layer) {
    const svg = document.createElementNS(SVG, "svg");
    svg.classList.add("rendering");
    svg.setAttribute("viewBox", `0 0 ${page.width} ${page.height}`);
    svg.setAttribute("aria-hidden", "true");
    // Over the scan, under the bars' boxes.
    page.element.querySelector("img")!.after(svg);
    const heading = document.createElementNS(SVG, "g");
    heading.classList.add("heading");
    const systems = document.createElementNS(SVG, "g");
    systems.classList.add("systems");
    const endings = document.createElementNS(SVG, "g");
    endings.classList.add("endings");
    svg.append(heading, systems, endings);
    layer = { svg, drawn: new Map(), heading, systems, endings };
    layers.set(page.element, layer);
  }
  return layer;
}

/// Joins a bar's ties with those of the bars next to it, as far as they
/// are drawn.
function joinAround(page: PlacedPage, bar: PlacedBar) {
  const { drawn } = layerOf(page);
  const before = page.bars.find((b) => b.next === bar.id);
  const svg = drawn.get(bar.id)?.svg;
  joinTies(before && drawn.get(before.id)?.svg, svg);
  joinTies(svg, bar.next === null ? undefined : drawn.get(bar.next)?.svg);
}

/// The page's bars, each staff of a line by itself, in order.
function linesOf(page: PlacedPage): PlacedBar[][] {
  const byId = new Map(page.bars.map((b) => [b.id, b]));
  const later = new Set(page.bars.map((b) => b.next));
  return page.bars
    .filter((b) => !later.has(b.id))
    .map((first) => {
      const line = [first];
      for (let b = first; b.next !== null && byId.has(b.next); line.push(b)) b = byId.get(b.next)!;
      return line;
    });
}

/// The one in the middle; of two, the greater.
const middleOf = (all: number[]) => [...all].sort((a, b) => a - b)[Math.floor(all.length / 2)];

/// Has the staves of a line start, and each of its bars (every staff's
/// place, `null`: it has none) begin and end, at the same columns: where
/// most have it on the scan. Returns where the line starts.
export function alignStaves(bars: (PlacedBox | null)[][]): number | null {
  const placed = bars.map((staves) => staves.flatMap((box) => box ?? []));
  const firsts = placed[0] ?? [];
  if (!firsts.length) return null;
  const start = middleOf(firsts.map((box) => box.head ?? box.x0));
  for (const boxes of placed) {
    const [x0, x1] = [middleOf(boxes.map((b) => b.x0)), middleOf(boxes.map((b) => b.x1))];
    for (const box of boxes) Object.assign(box, { x0, x1 });
  }
  // Room for a clef at least.
  const { x0, y0, y1 } = firsts[0];
  const head = x0 - start > y1 - y0 ? start : null;
  for (const box of firsts) box.head = head;
  return head ?? x0;
}

/// Connects the staves of each line: a bracket and a line where they start,
/// and the barlines, as they are drawn on the staves, on through the gaps
/// between them.
function connectStaves(page: PlacedPage) {
  const { drawn, systems } = layerOf(page);
  const path = (d: string, width: number) => {
    const line = document.createElementNS(SVG, "path");
    line.setAttribute("d", d);
    line.setAttribute("stroke-width", String(width));
    return line;
  };
  systems.replaceChildren(
    ...page.systems.map(({ staves, bars }) => {
      const group = document.createElementNS(SVG, "g");
      group.classList.add("system-lines");
      const [top, bottom] = [staves[0], staves[staves.length - 1]];
      const space = (top.y1 - top.y0) / 4;
      group.append(path(`M${staves.map((s) => `${s.x0},${s.y0} L${s.x0},${s.y1}`).join(" L")}`, 0.16 * space));
      // The bracket, with its tips.
      const x = Math.min(...staves.map((s) => s.x0)) - 0.9 * space;
      const [y0, y1] = [top.y0 - 0.4 * space, bottom.y1 + 0.4 * space];
      const bracket = path(`M${x},${y0} L${x},${y1}`, 0.5 * space);
      const tip = (y: number, up: number) =>
        path(`M${x - 0.25 * space},${y} Q${x + 0.8 * space},${y} ${x + 1.4 * space},${y - up * 0.7 * space}`, 0.2 * space);
      bracket.classList.add("bracket-line");
      group.append(bracket, tip(y0, 1), tip(y1, -1));
      for (const ids of bars) {
        const lines = ids.map((id) => barlinesOf(id === null ? undefined : drawn.get(id)?.svg));
        for (let k = 0; k + 1 < staves.length; k++) {
          const [upper, lower] = [lines[k], lines[k + 1]];
          // Bars that don't end alike aren't joined: one isn't drawn yet.
          if (upper.length !== lower.length) continue;
          upper.forEach(({ x, width }, i) => {
            // Nor are those that aren't over each other.
            if (Math.abs(lower[i].x - x) > 1.5 * space) return;
            const through = path(`M${x},${staves[k].y1} L${lower[i].x},${staves[k + 1].y0}`, width);
            through.classList.add("through");
            group.append(through);
          });
        }
      }
      return group;
    }),
  );
}

/// Draws the brackets of the endings, over all that is over their bars.
function drawEndings(page: PlacedPage) {
  const { drawn, endings } = layerOf(page);
  const boxes = new Map(page.bars.map((b) => [b.id, b.box]));
  const placed = page.endings.flatMap((ending) => {
    const over = ending.bars.flatMap((id) => boxes.get(id) ?? []);
    if (!over.length) return [];
    const [first, last] = [over[0], over[over.length - 1]];
    const space = (first.y1 - first.y0) / 4;
    const tops = ending.bars.map((id) => contentTop(drawn.get(id)?.svg));
    const y = Math.min(first.y0 - 1.5 * space, ...tops.map((top) => top - 0.4 * space)) - 2 * space;
    return [{ ...ending, x0: first.x0, x1: last.x1, y, space }];
  });
  endings.replaceChildren(
    ...placed.flatMap(({ line, text, hook, x0, x1, space }) => {
      const y = Math.max(0.2 * space, Math.min(...placed.filter((e) => e.line === line).map((e) => e.y)));
      const down = y + 2 * space;
      // Clear of one that starts right after it.
      const end = x1 - 0.4 * space;
      const bracket = document.createElementNS(SVG, "path");
      bracket.setAttribute("d", `M${text === null ? "" : `${x0},${down} L`}${x0},${y} L${end},${y}${hook ? ` L${end},${down}` : ""}`);
      bracket.setAttribute("stroke-width", String(0.16 * space));
      if (text === null) return [bracket];
      const number = document.createElementNS(SVG, "text");
      number.textContent = text;
      number.setAttribute("x", String(x0 + 0.5 * space));
      number.setAttribute("y", String(y + 1.7 * space));
      number.setAttribute("font-family", FONT);
      number.setAttribute("font-size", String(1.9 * space));
      return [bracket, number];
    }),
  );
}

/// The font Verovio's texts are in.
const FONT = "Times, serif";
const measuring = document.createElement("canvas").getContext("2d")!;

/// A line of text in the middle of its box, as large as fits there.
function drawText({ text, x0, y0, x1, y1 }: PlacedText): SVGElement {
  measuring.font = `100px ${FONT}`;
  const { width, actualBoundingBoxAscent: up, actualBoundingBoxDescent: down } = measuring.measureText(text);
  const scale = Math.min((x1 - x0) / Math.max(1, width), (y1 - y0) / Math.max(1, up + down));
  const line = document.createElementNS(SVG, "text");
  line.textContent = text;
  line.setAttribute("x", String((x0 + x1) / 2));
  line.setAttribute("y", String((y0 + y1) / 2 + ((up - down) / 2) * scale));
  line.setAttribute("text-anchor", "middle");
  line.setAttribute("font-family", FONT);
  line.setAttribute("font-size", String(100 * scale));
  return line;
}

async function work() {
  if (working) return;
  working = true;
  for (;;) {
    const page = pages.find((p) => inView.has(p.element) && stale.get(p.element)?.length);
    if (!page) break;
    const round = stale;
    const bar = round.get(page.element)!.shift()!;
    const { svg: layer, drawn } = layerOf(page);
    const before = drawn.get(bar.id);
    let from = "";
    let svg: SVGElement;
    try {
      const music = await bar.music();
      from = JSON.stringify([music, bar.box]);
      if (before?.from === from) continue;
      svg = document.createElementNS(SVG, "g");
      svg.append(...(await renderPlaced(music, bar.box)));
    } catch (e) {
      console.error(e);
      svg = failed(bar);
    }
    // Asked for again meanwhile: it may be out of date.
    if (stale !== round) continue;
    before?.svg.remove();
    layer.append(svg);
    drawn.set(bar.id, { from, svg });
    joinAround(page, bar);
    const line = linesOf(page).find((l) => l.includes(bar));
    joinLines(line?.map((b) => drawn.get(b.id)?.svg) ?? []);
    connectStaves(page);
    drawEndings(page);
  }
  working = false;
}

/// In place of a bar that can't be drawn, so that it isn't taken for an
/// empty one.
function failed({ box }: PlacedBar): SVGElement {
  const text = document.createElementNS(SVG, "text");
  const size = (box.y1 - box.y0) / 3;
  text.textContent = "Couldn't draw this bar";
  text.setAttribute("x", String((box.x0 + box.x1) / 2));
  text.setAttribute("y", String((box.y0 + box.y1) / 2 + size / 3));
  text.setAttribute("text-anchor", "middle");
  text.setAttribute("font-size", String(size));
  return text;
}

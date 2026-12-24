// The score drawn over the scan: every bar as it is read now, where it is
// on the page. Bars are drawn one at a time, those on the pages in view
// first, and again only when their music changes.

import { joinTies, PlacedBox, PlacedSnippet, renderPlaced } from "./notation.js";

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
  /// The titles, names and part name over the music.
  heading: PlacedText[];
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
    svg.append(heading);
    layer = { svg, drawn: new Map(), heading };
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

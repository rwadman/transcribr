// Putting a page straight by hand, where it wasn't found out how: turning
// it, and showing where its corners are. It is shown as it was scanned.

import { el } from "./dom.js";

export type Point = [x: number, y: number];

/// As the Rust side has it (`Adjust` in transcribr-pipeline).
export interface Adjust {
  /// Quarter turns clockwise.
  turns: number;
  /// Top left, top right, bottom right and bottom left, as shares of the
  /// turned page's width and height.
  corners: [Point, Point, Point, Point] | null;
  flatten: boolean;
}

interface State {
  turns: number;
  corners: Point[];
  flatten: boolean;
}

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
const CORNERS = ["Top left", "Top right", "Bottom right", "Bottom left"];
const WHOLE: Point[] = [[0, 0], [1, 0], [1, 1], [0, 1]];

let image: HTMLImageElement;
let turns = 0;
let corners: Point[] = [];
let flatten = true;
/// How it was before each of the last changes, and after each of those
/// undone.
let past: State[] = [];
let undone: State[] = [];
/// While a corner is being dragged.
let dragging = false;
let done: ((adjust: Adjust | null) => void) | null = null;

const dialog = () => $<HTMLDialogElement>("adjust");
const state = (): State => ({ turns, corners: corners.map((c) => [...c]), flatten });
const whole = () => corners.every((c, i) => c[0] === WHOLE[i][0] && c[1] === WHOLE[i][1]);

/// Whether these are a page's corners, in order: each is a turn to the
/// right.
export function isPage(points: Point[]): boolean {
  return points.every((a, i) => {
    const [b, c] = [points[(i + 1) % 4], points[(i + 2) % 4]];
    return (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]) > 0.001;
  });
}

/// Where a place on the page goes when it is turned a quarter clockwise.
const turned = ([x, y]: Point): Point => [1 - y, x];

export function startAdjust() {
  $("adjust-left").addEventListener("click", () => turn(3));
  $("adjust-right").addEventListener("click", () => turn(1));
  $("adjust-undo").addEventListener("click", () => undoAdjust(false));
  $("adjust-redo").addEventListener("click", () => undoAdjust(true));
  $("adjust-flatten").addEventListener("change", () => {
    remember(state());
    flatten = $<HTMLInputElement>("adjust-flatten").checked;
  });
  $("adjust-reset").addEventListener("click", () => {
    remember(state());
    corners = WHOLE.map((c) => [...c]);
    render();
  });
  $("adjust-cancel").addEventListener("click", () => dialog().close());
  $("adjust-done").addEventListener("click", () => {
    finish({ turns, corners: whole() ? null : (corners as Adjust["corners"]), flatten });
    dialog().close();
  });
  dialog().addEventListener("close", () => finish(null));
  window.addEventListener("resize", () => dialog().open && render());
}

function finish(adjust: Adjust | null) {
  done?.(adjust);
  done = null;
}

/// Asks how to put `page`, a picture of it as it was scanned, straight.
/// `null`: leave it. `before` is what was said last time.
export function askAdjust(page: HTMLImageElement, before: Adjust | null): Promise<Adjust | null> {
  image = page;
  turns = before?.turns ?? 0;
  corners = (before?.corners ?? WHOLE).map((c) => [...c] as Point);
  flatten = before?.flatten ?? true;
  past = [];
  undone = [];
  dragging = false;
  dialog().showModal();
  render();
  return new Promise((resolve) => (done = resolve));
}

/// It was `before` until the change being made.
function remember(before: State) {
  past.push(before);
  undone = [];
  showSteps();
}

function showSteps() {
  $<HTMLButtonElement>("adjust-undo").disabled = !past.length;
  $<HTMLButtonElement>("adjust-redo").disabled = !undone.length;
}

/// Undoes the last change made here, or makes it `again`. False if no page
/// is being adjusted.
export function undoAdjust(again: boolean): boolean {
  if (!dialog().open) return false;
  const [from, to] = again ? [undone, past] : [past, undone];
  if (dragging || !from.length) return true;
  to.push(state());
  ({ turns, corners, flatten } = from.pop()!);
  // The corners are drawn anew: the one the arrow keys move stays that.
  const focused = handles().indexOf(document.activeElement as HTMLElement);
  render();
  handles()[focused]?.focus();
  return true;
}

function turn(by: number) {
  remember(state());
  turns = (turns + by) % 4;
  for (let i = 0; i < by; i++) {
    // The bottom left corner becomes the top left one.
    corners = [corners[3], corners[0], corners[1], corners[2]].map(turned);
  }
  render();
}

function render() {
  const stage = $("adjust-stage");
  const canvas = $<HTMLCanvasElement>("adjust-page");
  const [w, h] = turns % 2 ? [image.naturalHeight, image.naturalWidth] : [image.naturalWidth, image.naturalHeight];
  const scale = Math.min(stage.clientWidth / w, stage.clientHeight / h);
  const [width, height] = [Math.round(w * scale), Math.round(h * scale)];
  const dense = window.devicePixelRatio || 1;
  canvas.width = Math.round(width * dense);
  canvas.height = Math.round(height * dense);
  const context = canvas.getContext("2d")!;
  context.translate(canvas.width / 2, canvas.height / 2);
  context.rotate((turns * Math.PI) / 2);
  const by = scale * dense;
  context.imageSmoothingQuality = "high";
  context.drawImage(image, (-image.naturalWidth * by) / 2, (-image.naturalHeight * by) / 2, image.naturalWidth * by, image.naturalHeight * by);
  const frame = $("adjust-frame");
  Object.assign(frame.style, { width: `${width}px`, height: `${height}px` });
  handles().forEach((c) => c.remove());
  frame.append(...corners.map((_, i) => handle(i)));
  $<HTMLInputElement>("adjust-flatten").checked = flatten;
  showSteps();
  outline();
}

const handles = () => [...$("adjust-frame").querySelectorAll<HTMLElement>(".corner")];

/// The lines between the corners, and whether they make a page.
function outline() {
  const points = corners.map(([x, y]) => `${100 * x},${100 * y}`).join(" ");
  $("adjust-outline").innerHTML = `<polygon points="${points}" />`;
  const fits = isPage(corners);
  $("adjust-frame").classList.toggle("wrong", !fits);
  $<HTMLButtonElement>("adjust-done").disabled = !fits;
  $<HTMLButtonElement>("adjust-reset").disabled = whole();
}

function handle(i: number): HTMLElement {
  const label = `${CORNERS[i]} corner of the page`;
  const corner = el("button", { className: "corner", title: "Drag it to the corner of the page", ariaLabel: label });
  const place = () => {
    corner.style.left = `${100 * corners[i][0]}%`;
    corner.style.top = `${100 * corners[i][1]}%`;
    outline();
  };
  const move = (x: number, y: number) => {
    const inside = (v: number) => Math.min(1, Math.max(0, v));
    corners[i] = [inside(x), inside(y)];
    place();
  };
  corner.addEventListener("pointerdown", (e) => {
    e.preventDefault();
    corner.focus();
    corner.setPointerCapture(e.pointerId);
    const frame = $("adjust-frame").getBoundingClientRect();
    // It stays where it was taken hold of.
    const off = [e.clientX - frame.left - corners[i][0] * frame.width, e.clientY - frame.top - corners[i][1] * frame.height];
    const before = state();
    dragging = true;
    const drag = (e: PointerEvent) =>
      move((e.clientX - frame.left - off[0]) / frame.width, (e.clientY - frame.top - off[1]) / frame.height);
    corner.addEventListener("pointermove", drag);
    const stop = () => {
      if (!dragging) return;
      dragging = false;
      corner.removeEventListener("pointermove", drag);
      const [x, y] = before.corners[i];
      if (corners[i][0] !== x || corners[i][1] !== y) remember(before);
    };
    corner.addEventListener("pointerup", stop, { once: true });
    corner.addEventListener("pointercancel", stop, { once: true });
  });
  corner.addEventListener("keydown", (e) => {
    const way = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
    if (!way) return;
    e.preventDefault();
    // Held down, it's one change.
    if (!e.repeat) remember(state());
    const by = e.shiftKey ? 0.02 : 0.002;
    move(corners[i][0] + way[0] * by, corners[i][1] + way[1] * by);
  });
  place();
  return corner;
}

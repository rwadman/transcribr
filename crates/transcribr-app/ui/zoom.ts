// How large the pages are shown. What was in the middle of the view, or
// under the pointer, stays there.

import { isMac } from "./keys.js";

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;

/// 1: a page is as wide as there is room for, up to a comfortable size.
const [LEAST, MOST] = [0.5, 4];
const STEP = 1.25;

let zoom = 1;

/// Zooms to `to`, keeping the point of the window at `x`, `y` in place.
function zoomTo(to: number, x?: number, y?: number) {
  to = Math.max(LEAST, Math.min(MOST, to));
  // Not almost its usual size.
  if (Math.abs(to - 1) < 0.02) to = 1;
  const pages = $("pages");
  const view = pages.getBoundingClientRect();
  const at = { x: x ?? view.left + view.width / 2, y: y ?? view.top + view.height / 2 };
  // By the page there: the gaps between them don't grow.
  const all = [...pages.querySelectorAll<HTMLElement>(".page")];
  const off = (page: HTMLElement) => {
    const { top, bottom } = page.getBoundingClientRect();
    return Math.max(top - at.y, at.y - bottom, 0);
  };
  const page = all.length ? all.reduce((best, p) => (off(p) < off(best) ? p : best)) : null;
  const before = page?.getBoundingClientRect();
  zoom = to;
  pages.style.setProperty("--zoom", String(zoom));
  $("zoom-usual").textContent = `${Math.round(zoom * 100)}%`;
  $<HTMLButtonElement>("zoom-out").disabled = zoom <= LEAST;
  $<HTMLButtonElement>("zoom-in").disabled = zoom >= MOST;
  if (!page || !before?.width) return;
  const now = page.getBoundingClientRect();
  const grown = now.width / before.width;
  pages.scrollLeft += now.left + (at.x - before.left) * grown - at.x;
  pages.scrollTop += now.top + (at.y - before.top) * grown - at.y;
}

/// ⌘+, ⌘- and ⌘0, as they're written in keys.ts. False for other keys.
export function zoomKey(key: string | null): boolean {
  if (key === "Mod++") zoomTo(zoom * STEP);
  else if (key === "Mod+-") zoomTo(zoom / STEP);
  else if (key === "Mod+0") zoomTo(1);
  else return false;
  return true;
}

export function startZoom() {
  const mod = isMac ? "⌘" : "Ctrl+";
  $("zoom-in").title = `Larger (${mod}+)`;
  $("zoom-out").title = `Smaller (${mod}-)`;
  $("zoom-usual").title = `Back to the usual size (${mod}0)`;
  $("zoom-in").addEventListener("click", () => zoomTo(zoom * STEP));
  $("zoom-out").addEventListener("click", () => zoomTo(zoom / STEP));
  $("zoom-usual").addEventListener("click", () => zoomTo(1));
  const pages = $("pages");
  // A pinch comes as this too, but for macOS's webview.
  pages.addEventListener(
    "wheel",
    (e) => {
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();
      zoomTo(zoom * Math.exp(-Math.max(-50, Math.min(50, e.deltaY)) * 0.01), e.clientX, e.clientY);
    },
    { passive: false },
  );
  // There it has events of its own.
  type Gesture = UIEvent & { scale: number; clientX: number; clientY: number };
  let from = 1;
  pages.addEventListener("gesturestart", (e) => {
    e.preventDefault();
    from = zoom;
  });
  pages.addEventListener("gesturechange", (e) => {
    e.preventDefault();
    const { scale, clientX, clientY } = e as Gesture;
    zoomTo(from * scale, clientX, clientY);
  });
}

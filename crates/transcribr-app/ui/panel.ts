// The panel beside the page: its edge can be dragged, and the width it's given
// is kept for the next time.

const KEPT = "panel-width";
const STEP = 24;

const $ = (id: string) => document.getElementById(id)!;

/// Gives the panel a width, as far as the window has room for it (the
/// stylesheet sees to that); null is the usual one. What is in the middle of
/// the page stays there, though the page gets another size.
function widen(width: number | null, resized: () => void) {
  const pages = $("pages");
  const middle = (pages.scrollTop + pages.clientHeight / 2) / Math.max(1, pages.scrollHeight);
  const { style } = $("review");
  if (width === null) style.removeProperty("--panel-width");
  else style.setProperty("--panel-width", `${Math.round(width)}px`);
  pages.scrollTop = middle * pages.scrollHeight - pages.clientHeight / 2;
  resized();
}

const widthNow = () => $("panel").getBoundingClientRect().width;

function keep(width: number | null) {
  if (width === null) localStorage.removeItem(KEPT);
  else localStorage.setItem(KEPT, String(Math.round(width)));
}

export function startPanel(resized: () => void) {
  const edge = $("panel-edge");
  const kept = Number(localStorage.getItem(KEPT));
  if (kept > 0) widen(kept, resized);

  edge.addEventListener("mousedown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const [from, width] = [e.clientX, widthNow()];
    let moved = false;
    edge.classList.add("dragged");
    const move = (e: MouseEvent) => {
      moved ||= e.clientX !== from;
      if (moved) widen(width + from - e.clientX, resized);
    };
    const up = () => {
      document.removeEventListener("mousemove", move);
      document.removeEventListener("mouseup", up);
      edge.classList.remove("dragged");
      // As wide as it got, not as far as the mouse went.
      if (moved) {
        widen(widthNow(), resized);
        keep(widthNow());
      }
    };
    document.addEventListener("mousemove", move);
    document.addEventListener("mouseup", up);
  });
  edge.addEventListener("dblclick", () => {
    widen(null, resized);
    keep(null);
  });
  edge.addEventListener("keydown", (e) => {
    const by = { ArrowLeft: STEP, ArrowRight: -STEP }[e.key];
    if (!by || e.metaKey || e.ctrlKey || e.altKey) return;
    // Not to the next bar as well.
    e.preventDefault();
    e.stopPropagation();
    widen(widthNow() + by, resized);
    keep(widthNow());
  });
}

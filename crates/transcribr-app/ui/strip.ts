// The bar as a strip with its dynamics and text at their beats, above and
// below a staff, and its lyrics under it all: click where to add, drag to
// move.

import { el } from "./dom.js";
import { BarMarkings, BEATS, chordParts, compare, isLine, isLyric, Marking, placeName, sungOn } from "./markings.js";
import { Fraction, glyph } from "./rhythm.js";

export interface StripView {
  now: BarMarkings;
  measure: number;
  length: Fraction;
  /// The number of a measure's bar.
  number: (measure: number) => number;
  picked: Marking | null;
  /// Where the next one is added.
  at: Fraction;
}

export interface StripActions {
  pick(m: Marking): void;
  /// A click where there's none.
  place(at: Fraction): void;
  /// `m` is changed to be as `to`.
  move(m: Marking, to: Marking): void;
  remove(m: Marking): void;
}

/// Whether it can go below the staff too: chord symbols, rehearsal and
/// tempo marks can't, lyrics are nowhere else, and a slur goes by its
/// notes' stems.
export const movable = (m: Marking) => !["rehearsal", "tempo", "chord", "slur", "lyric"].includes(m.kind);

/// A chord symbol, what follows its root a little smaller and raised.
export function chordFace(text: string): HTMLElement {
  const { root, suffix, bass } = chordParts(text);
  return el("span", { className: "chord-symbol" }, root, root ? el("sup", {}, suffix) : suffix, bass);
}

/// A marking as it's printed.
export function face(m: Marking): Node {
  switch (m.kind) {
    case "dynamic":
      return el("i", { className: "dynamic" }, m.text);
    case "hairpin":
      return hairpin(m.crescendo);
    case "slur":
      return slur();
    case "tempo": {
      const node = el("span", { className: "tempo" });
      node.innerHTML = glyph(false, Math.log2(m.beat_den), m.dotted ? 1 : 0);
      node.append(`= ${m.per_minute}`);
      node.title = `${BEATS.find(([den, dotted]) => den === m.beat_den && dotted === m.dotted)?.[2] ?? "Beat"} = ${m.per_minute}`;
      return node;
    }
    case "rehearsal":
      return el("span", { className: "rehearsal" }, m.text || "…");
    case "words":
      return el("i", { className: "words" }, m.text || "…");
    case "chord":
      return chordFace(m.text || "…");
    case "lyric":
      return el("span", { className: "lyric" }, (m.text || "…") + { space: "", hyphen: "-", extender: "_" }[m.then]);
  }
}

export function hairpin(crescendo: boolean): HTMLElement {
  const node = el("span", { className: "wedge", title: crescendo ? "Crescendo" : "Diminuendo" });
  const path = crescendo ? "M100 1L0 10L100 19" : "M0 1L100 10L0 19";
  node.innerHTML = `<svg viewBox="0 0 100 20" preserveAspectRatio="none" aria-hidden="true"><path d="${path}" vector-effect="non-scaling-stroke"/></svg>`;
  return node;
}

export function slur(): HTMLElement {
  const node = el("span", { className: "wedge slur", title: "Slur" });
  node.innerHTML = `<svg viewBox="0 0 100 20" preserveAspectRatio="none" aria-hidden="true"><path d="M1 18C20 -2 80 -2 99 18" vector-effect="non-scaling-stroke"/></svg>`;
  return node;
}

export function strip(view: StripView, actions: StripActions): HTMLElement {
  const { now, measure, length } = view;
  const value = (f: Fraction) => f.num / f.den;
  const whole = value(length) || 1;
  // A little in from the edges, as in print.
  const percent = (f: Fraction) => 4 + (92 * value(f)) / whole;
  const nearest = (all: Fraction[], to: number) =>
    all.reduce((a, b) => (Math.abs(value(b) - to) < Math.abs(value(a) - to) ? b : a));
  // Chord symbols have a line of their own, over the rest.
  const node = el("div", { className: `strip${now.markings.some((m) => m.kind === "chord") ? " with-chords" : ""}` });
  // Each verse has a line under the beats.
  const verses = Math.max(0, ...now.markings.filter(isLyric).map((m) => m.verse));
  node.style.setProperty("--verses", String(verses));
  /// How far into the bar a distance on the screen is.
  const across = (dx: number) => (dx / node.clientWidth / 0.92) * whole;

  for (const f of now.places) {
    const beat = (f.num * now.beat_den) % f.den === 0;
    const tick = el("span", { className: `tick${beat ? " beat" : ""}` }, beat ? String((f.num * now.beat_den) / f.den + 1) : "");
    tick.style.left = `${percent(f)}%`;
    node.append(tick);
  }
  if (!view.picked) {
    const cursor = el("span", { className: "cursor" });
    cursor.style.left = `${percent(view.at)}%`;
    node.append(cursor);
  }
  node.addEventListener("mousedown", (e) => {
    if (e.button !== 0 || (e.target as HTMLElement).closest(".marker")) return;
    const box = node.getBoundingClientRect();
    actions.place(nearest(now.places, across(e.clientX - box.x - 0.04 * box.width)));
  });

  const here = (m: Marking) => isLine(m) && m.to_measure === measure;
  /// Where it can start: a slur, at the notes of its voice, and a syllable
  /// at any that has none in its verse.
  const placesOf = (m: Marking) => {
    if (m.kind === "slur") return now.notes[m.voice] ?? [];
    if (!isLyric(m)) return now.places;
    const taken = now.markings.filter((o) => o !== m && isLyric(o) && o.verse === m.verse);
    return sungOn(now).filter((f) => !taken.some((o) => compare(o.offset, f) === 0));
  };
  /// Moves `m` by `by` (in whole notes); of a hairpin or slur, one end or both.
  const moved = (m: Marking, by: number, end: "start" | "stop" | null): Marking => {
    const to = { ...m };
    if (!isLine(m) || !isLine(to)) {
      const free = placesOf(m);
      if (free.length) to.offset = nearest(free, value(m.offset) + by);
      return to;
    }
    if (end !== "stop") {
      const free = placesOf(m).filter((f) => end === null || !here(m) || compare(f, m.to) < 0);
      if (free.length) to.offset = nearest(free, value(m.offset) + by);
    }
    if (end !== "start" && here(m)) {
      const free = [...placesOf(m), ...(m.kind === "slur" ? [] : [length])].filter((f) => compare(f, to.offset) > 0);
      if (free.length) to.to = nearest(free, value(m.to) + (end === null ? value(to.offset) - value(m.offset) : by));
    }
    // One that has no other note to go to stays as it was.
    return isLine(to) && here(to) && compare(to.offset, to.to) >= 0 ? m : to;
  };

  const stacked = new Map<string, number>();
  for (const m of now.markings) {
    const mark = el("button", { className: `marker of-${m.kind}` }, face(m));
    if (m === view.picked) mark.classList.add("on");
    const show = (as: Marking) => {
      mark.classList.toggle("below", as.below);
      mark.style.left = `${percent(as.offset)}%`;
      // Not out over the edge.
      if (isLyric(as)) mark.classList.toggle("first", percent(as.offset) < 10);
      if (isLine(as)) mark.style.width = `${(as.to_measure === measure ? percent(as.to) : 100) - percent(as.offset)}%`;
      mark.title = `${placeName(as.offset, now.beat_den)}: drag to move, ⌫ removes`;
    };
    show(m);
    if (isLine(m)) {
      mark.append(el("span", { className: "grip from" }));
      mark.append(here(m) ? el("span", { className: "grip till" }) : el("span", { className: "on-to" }, `→ ${view.number(m.to_measure)}`));
    } else if (isLyric(m)) {
      mark.style.setProperty("--verse", String(m.verse - 1));
    } else {
      // Others at the same place go beside it.
      const spot = `${m.kind === "chord"} ${m.below} ${m.offset.num}/${m.offset.den}`;
      const before = stacked.get(spot) ?? 0;
      stacked.set(spot, before + 1);
      if (before) mark.style.marginLeft = `${before * 26}px`;
    }

    mark.addEventListener("mousedown", (e) => {
      if (e.button !== 0) return;
      e.preventDefault();
      const target = e.target as HTMLElement;
      const end = target.classList.contains("from") ? "start" : target.classList.contains("till") ? "stop" : null;
      const middle = node.getBoundingClientRect().top + (node.classList.contains("with-chords") ? 61 : 39);
      let to: Marking | null = null;
      const drag = (e2: MouseEvent) => {
        if (!to && Math.hypot(e2.clientX - e.clientX, e2.clientY - e.clientY) < 4) return;
        to = moved(m, across(e2.clientX - e.clientX), end);
        if (movable(m) && !end) to.below = e2.clientY > middle;
        show(to);
      };
      const drop = () => {
        document.removeEventListener("mousemove", drag);
        document.removeEventListener("mouseup", drop);
        if (to) actions.move(m, to);
        else actions.pick(m);
      };
      document.addEventListener("mousemove", drag);
      document.addEventListener("mouseup", drop);
    });
    mark.addEventListener("keydown", (e) => {
      if (e.metaKey || e.ctrlKey) return;
      const places = placesOf(m);
      const at = places.findIndex((f) => compare(f, m.offset) === 0);
      const next = places[at + (e.key === "ArrowRight" ? 1 : -1)];
      if (e.key === "Backspace" || e.key === "Delete") actions.remove(m);
      else if (e.key === "Enter" || e.key === " ") actions.pick(m);
      else if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
        if (next) actions.move(m, moved(m, value(next) - value(m.offset), null));
      } else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
        if (movable(m)) actions.move(m, { ...m, below: e.key === "ArrowDown" });
      } else return;
      e.preventDefault();
      e.stopPropagation();
    });
    node.append(mark);
  }
  return node;
}

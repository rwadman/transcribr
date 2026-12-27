// Staves that can be seen on a page but are on no line: outlined there and
// listed in the panel, to add or to say they aren't music. What is on the
// pages is found once; which of it was missed goes by the bars as they are, so
// a place is gone once a line is there, and back if that is taken away.

import { el } from "./dom.js";
import { isBefore, type Structure } from "./structure.js";

/// A staff on a page, as the Rust side sees it.
interface SeenStaff {
  x0: number;
  x1: number;
  y0: number;
  y1: number;
  /// Played together with the one before it.
  joined: boolean;
  /// Recognition read it: on no line, it was taken out on purpose.
  read: boolean;
}

export interface SeenPage {
  key: string;
  staves: SeenStaff[];
}

/// Staves next to each other that are on no line.
export interface Missed {
  page: number;
  x0: number;
  x1: number;
  staves: [number, number][];
  /// The line they belong on, if some of its staves are read.
  onto: number | null;
  /// Each staff's name, which stays the same whatever part its page is in.
  ids: string[];
}

/// What was missed on `page`, but for the staves in `dismissed`.
export function missedOn(s: Structure, page: number, seen: SeenPage, dismissed: Set<string>): Missed[] {
  const lineOf = ({ x0, x1, y0, y1 }: SeenStaff) =>
    s.systems.findIndex(
      (l) =>
        l.page === page &&
        l.staves.some(([a, b]) => a <= y1 && b >= y0) &&
        // Not one beside it, which is further off than a staff is high.
        (!l.bars.length || (l.bars[0].x0 < x1 + y1 - y0 && l.bars[l.bars.length - 1].x1 + y1 - y0 > x0)),
    );
  const found: Missed[] = [];
  /// The staves being gone through, while each is joined to the one before.
  let run: Missed | null = null;
  /// The line of the staff just before.
  let before: number | null = null;
  for (const staff of seen.staves) {
    if (!staff.joined) [run, before] = [null, null];
    const line = lineOf(staff);
    const id = `${seen.key}/${staff.x0},${staff.y0}`;
    if (line >= 0) {
      if (run) run.onto ??= line;
      [run, before] = [null, line];
    } else if (staff.read || dismissed.has(id)) {
      [run, before] = [null, null];
    } else {
      if (!run) {
        run = { page, x0: staff.x0, x1: staff.x1, staves: [], onto: before, ids: [] };
        found.push(run);
      }
      run.x0 = Math.min(run.x0, staff.x0);
      run.x1 = Math.max(run.x1, staff.x1);
      run.staves.push([staff.y0, staff.y1]);
      run.ids.push(id);
      before = null;
    }
  }
  return found;
}

/// "2 lines not read", and staves missing on a line that was read.
export function missedText(missed: Missed[]): string {
  const lines = missed.filter((m) => m.onto === null).length;
  const staves = missed.reduce((n, m) => n + (m.onto === null ? 0 : m.staves.length), 0);
  return [
    lines ? `${lines} line${lines === 1 ? "" : "s"}` : "",
    staves ? `${staves} ${staves === 1 ? "staff" : "staves"}` : "",
  ].filter(Boolean).join(" and ");
}

/// Where it is among the lines: after this many of them.
export const linesBefore = (s: Structure, m: Missed) =>
  s.systems.filter((l) => isBefore(l, m.page, m.x0, m.staves[0])).length;

interface Window {
  invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
  bars: () => Structure;
  /// The bars are being checked.
  shown: () => boolean;
  pageElement: (page: number) => HTMLElement;
  pageSize: (page: number) => { width: number; height: number };
  /// Reads it.
  add: (m: Missed) => void;
  /// Goes to it, on the page and in the panel.
  select: (m: Missed) => void;
  /// There are others now.
  changed: () => void;
}

const $ = (id: string) => document.getElementById(id)!;
const same = (a: Missed | null, b: Missed) => a?.ids[0] === b.ids[0];

export function startMissed(w: Window) {
  let pages: SeenPage[] = [];
  let looking: Promise<void> = Promise.resolve();
  let busy = false;
  /// Counts the sheets looked at, to drop what is found for one that has
  /// been left.
  let sheet = 0;
  /// Said not to be music, while the sheet is open here.
  const dismissed = new Set<string>();
  /// Someone went on without these.
  const without = new Set<string>();
  let current: Missed | null = null;

  const all = () => pages.flatMap((seen, page) => missedOn(w.bars(), page, seen, dismissed));
  const dismiss = (m: Missed) => {
    m.ids.forEach((id) => dismissed.add(id));
    if (same(current, m)) current = null;
    w.changed();
  };
  const buttons = (m: Missed) => {
    const what = m.onto === null ? "this line" : m.staves.length > 1 ? "these staves" : "this staff";
    const add = el("button", { className: "add", title: "Find its bars and read them" }, `Add ${what}`);
    add.addEventListener("click", () => w.add(m));
    const no = el("button", { title: "Don't point this out again" }, "Not music");
    no.addEventListener("click", () => dismiss(m));
    return [add, no];
  };

  /// Outlines them on the pages.
  const render = () => {
    document.querySelectorAll(".missed").forEach((e) => e.remove());
    if (!w.shown()) return;
    for (const m of all()) {
      const { width, height } = w.pageSize(m.page);
      const [top, bottom] = [m.staves[0][0], m.staves[m.staves.length - 1][1]];
      const pad = (m.staves[0][1] - top) * 0.45;
      const box = el("div", { className: `missed${same(current, m) ? " current" : ""}` });
      box.dataset.id = m.ids[0];
      Object.assign(box.style, {
        left: `${(m.x0 / width) * 100}%`,
        width: `${((m.x1 - m.x0 + 1) / width) * 100}%`,
        top: `${((top - pad) / height) * 100}%`,
        height: `${((bottom - top + 1 + 2 * pad) / height) * 100}%`,
      });
      box.append(el("div", { className: "missed-actions" }, ...buttons(m)));
      w.pageElement(m.page).append(box);
    }
  };

  /// Lists them, first in the panel.
  const list = () => {
    const missed = all();
    const row = (m: Missed) => {
      const before = w.bars().systems.slice(0, linesBefore(w.bars(), m)).filter((l) => l.page === m.page).length;
      const on = m.onto === null ? (before ? `after line ${before}` : "at the top") : `on line ${before}`;
      const staves = m.staves.length > 1 ? ` · ${m.staves.length} staves` : "";
      const show = el("button", { className: "line unsure" }, `Page ${m.page + 1}, ${on}${staves}`);
      show.addEventListener("click", () => w.select(m));
      return el("li", { className: same(current, m) ? "current" : "" }, show, ...buttons(m));
    };
    $("missed").replaceChildren(
      ...(missed.length
        ? [
            el("h3", {}, "Not read"),
            el("p", {}, "There seems to be music here that isn't on any line."),
            el("ol", { className: "lines" }, ...missed.map(row)),
          ]
        : []),
    );
  };

  return {
    all,
    render,
    list,
    current: () => current,
    /// Looks through the pages of the sheet just shown, without waiting.
    look(count: number) {
      const own = ++sheet;
      pages = [];
      current = null;
      busy = true;
      looking = (async () => {
        const found: SeenPage[] = [];
        for (let index = 0; index < count && own === sheet; index++) {
          try {
            found.push(await w.invoke<SeenPage>("staves_seen", { index }));
          } catch (e) {
            console.error(e);
            found.push({ key: "", staves: [] });
          }
          if (own !== sheet) return;
          pages = found;
          if (found[index].staves.length) w.changed();
        }
        if (own === sheet) busy = false;
      })();
    },
    /// Another sheet is opened in the window.
    forget() {
      dismissed.clear();
      without.clear();
    },
    choose(m: Missed | null) {
      current = m;
      document.querySelectorAll<HTMLElement>(".missed").forEach((box) => {
        const here = box.dataset.id === m?.ids[0];
        box.classList.toggle("current", here);
        if (here) box.scrollIntoView({ block: "center", behavior: "smooth" });
      });
      list();
    },
    /// Whether to go on to the notes: asks if some are left, once for each.
    async goOn(wait: (looking: Promise<void>) => Promise<void>): Promise<boolean> {
      if (busy) await wait(looking);
      const missed = all();
      const left = missed.filter((m) => m.ids.some((id) => !without.has(id)));
      if (!left.length) return true;
      const one = missed.length === 1 && missed[0].staves.length === 1;
      $("missed-text").textContent =
        `${missedText(missed)} on the page${new Set(missed.map((m) => m.page)).size > 1 ? "s" : ""} ${one ? "isn't" : "aren't"} read, ` +
        `and won't be in the score. ${one ? "It is" : "They are"} outlined in dashed orange.`;
      const dialog = $("missed-choice") as HTMLDialogElement;
      dialog.returnValue = "";
      dialog.showModal();
      await new Promise((closed) => dialog.addEventListener("close", closed, { once: true }));
      if (dialog.returnValue === "without") {
        missed.forEach((m) => m.ids.forEach((id) => without.add(id)));
        return true;
      }
      if (dialog.returnValue === "look") w.select(left[0]);
      return false;
    },
  };
}

// The parts of the score being made (see src/project.rs), and where one
// of them differs from what the others say (transcribr_pipeline::compare).

import {
  Bar,
  barAt,
  BarKey,
  barNumbers,
  inForce,
  keyName,
  keys,
  partCount,
  span,
  Structure,
  timeName,
} from "./structure.js";

export interface PartView {
  /// Its file's name, without what all the parts' names share.
  label: string;
  instrument: string | null;
  /// Instruments to choose from; none for a score of several staves.
  instruments: string[];
  bars: number;
  bars_checked: boolean;
  flagged: number;
  /// Its measures, and how many of them a person has checked.
  measures: number;
  checked: number;
  reviewed: number;
  disagreements: number;
  current: boolean;
}

/// A part of the score and who plays it (see src/project.rs).
export interface PlayerView {
  doc: number;
  part: number;
  name: string;
  /// The name was printed or given, and isn't just the instrument's.
  named: boolean;
  instrument: string | null;
}

export interface Players {
  players: PlayerView[];
  instruments: string[];
}

export interface ProjectView {
  title: string;
  parts: PartView[];
}

type Mark = "repeat_start" | "repeat_end" | "ending" | "ending_end" | "segno" | "coda";

export type About =
  | { about: "bar_count"; own: number; others: number; after: number | null }
  | { about: "time"; others: [number, number] }
  | { about: "key"; others: number }
  | { about: "instrument" }
  | { about: "mark"; mark: Mark; others: boolean };

export type Difference = About & {
  /// The bar, counting those of all lines; `null` for the whole part.
  bar: number | null;
  /// Its number in the part.
  number: number | null;
};

export function progressOf(part: PartView): { text: string; done: boolean } {
  if (!part.bars_checked) return { text: "Bars not checked", done: false };
  const n = part.flagged;
  return n ? { text: `${n} bar${n === 1 ? "" : "s"} to check`, done: false } : { text: "Nothing left to check", done: true };
}

/// The part's own name already says its instrument.
export const inPart = (part: PartView) =>
  !!part.instrument && part.label.toLowerCase().includes(part.instrument.toLowerCase());

export function instrumentSelect(part: PartView): HTMLSelectElement {
  const select = document.createElement("select");
  select.append(
    new Option("Not set (concert pitch)", "", false, part.instrument === null),
    ...part.instruments.map((name) => new Option(name, name, false, name === part.instrument)),
  );
  return select;
}

const MARKS: Record<Mark, string> = {
  repeat_start: "a start repeat",
  repeat_end: "an end repeat",
  ending: "an ending (1., 2.)",
  ending_end: "the end of an ending",
  segno: "a segno (𝄋)",
  coda: "a coda (𝄌)",
};

export function differenceText(d: Difference, instrument: string | null): string {
  switch (d.about) {
    case "bar_count": {
      const by = Math.abs(d.own - d.others);
      const off = `${by} bar${by === 1 ? "" : "s"} ${d.own < d.others ? "missing" : "too many"}`;
      const where =
        d.number === null
          ? d.after ? ` Look after bar ${d.after}.` : ""
          : d.after
            ? ` Look between bar ${d.after} and here.`
            : " Look from the start to here.";
      return `${off}? This part has ${d.own} bars, the others ${d.others}.${where}`;
    }
    case "time":
      return `The other parts are in ${timeName(d.others)} from here.`;
    case "key":
      return `By the other parts, the key from here is ${keyName(d.others)}.`;
    case "instrument":
      return instrument
        ? `It sounds in another key than the other parts from start to end. Is it for ${instrument}?`
        : "It sounds in another key than the other parts from start to end. Set what it's played on.";
    case "mark":
      return d.others ? `The other parts have ${MARKS[d.mark]} here.` : `The other parts don't have ${MARKS[d.mark]} here.`;
  }
}

export const warningNote = (n: number) =>
  `${n === 1 ? "One thing" : `${n} things`} to look at in the score:`;

/// Whether [`applyDifference`] can make bar `key` as the others have it.
/// Something to put in the middle of a multi-bar rest has no place, and
/// what an ending is numbered isn't known.
export function fixable(s: Structure, key: BarKey, d: Difference): boolean {
  if (d.about === "bar_count" || d.about === "instrument") return false;
  if (d.about === "mark") {
    if (!d.others) return true;
    if (d.mark === "ending" || d.mark === "ending_end") return false;
  }
  if (d.about === "key" && partCount(s) > 1) return false;
  const first = barNumbers(s)[key[0]][key[1]];
  const at = d.about === "mark" && d.mark === "repeat_end" ? first + span(barAt(s, key)) - 1 : first;
  return d.number === at;
}

/// Makes bar `key` as the other parts have it.
export function applyDifference(s: Structure, key: BarKey, d: Difference) {
  const bar: Bar = barAt(s, key);
  const all = keys(s);
  const at = all.findIndex(([i, j]) => i === key[0] && j === key[1]);
  const before = at > 0 ? inForce(s, all[at - 1]) : null;
  if (d.about === "time") {
    bar.time = before && timeName(before.time) === timeName(d.others) ? null : d.others;
  } else if (d.about === "key") {
    bar.keys[0] = before && (before.keys[0] ?? 0) === d.others ? null : d.others;
  } else if (d.about === "mark") {
    const form = bar.structure;
    if (d.mark === "ending") {
      // With its end, which is in this bar or a later one.
      delete form.ending_start;
      for (const k of all.slice(at)) {
        const later = barAt(s, k).structure;
        if (k !== all[at] && later.ending_start) break;
        if (later.ending_stop) {
          delete later.ending_stop;
          break;
        }
      }
    } else if (d.mark === "ending_end") delete form.ending_stop;
    else if (d.others) form[d.mark] = true;
    else delete form[d.mark];
  }
}

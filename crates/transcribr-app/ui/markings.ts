// A bar's chord symbols, dynamics, hairpins, slurs, rehearsal and tempo marks, text and lyrics,
// as the window shows and changes them (see transcribr_sanitize::markings).

import { Fraction } from "./rhythm.js";

export type Marking = { offset: Fraction; below: boolean } & (
  | { kind: "dynamic" | "rehearsal" | "words" | "chord"; text: string }
  | { kind: "hairpin"; crescendo: boolean; to_measure: number; to: Fraction }
  | { kind: "slur"; voice: number; to_measure: number; to: Fraction }
  | { kind: "tempo"; beat_den: number; dotted: boolean; per_minute: number }
  | { kind: "lyric"; verse: number; text: string; then: AfterSyllable }
);

/// What follows a syllable: the next word, more of its own, or a line
/// under the notes it is held over.
export type AfterSyllable = "space" | "hyphen" | "extender";

/// Each with the key that types it, what it's called and how it looks.
export const AFTER: [AfterSyllable, string, string, string][] = [
  ["space", " ", "The word ends here", "␣"],
  ["hyphen", "-", "The word goes on: a hyphen", "–"],
  ["extender", "_", "Held over the next notes: a line", "＿"],
];

/// As many as there can be.
export const MOST_VERSES = 20;

/// A bar's lyrics.
export type Lyric = Extract<Marking, { kind: "lyric" }>;
export const isLyric = (m: Marking): m is Lyric => m.kind === "lyric";

/// A bar's lyrics by verse, as they read: "Glo-ri-a".
export function versesOf(markings: Marking[]): string[] {
  const verses = new Map<number, string>();
  for (const m of markings.filter(isLyric).sort((a, b) => a.verse - b.verse || compare(a.offset, b.offset))) {
    verses.set(m.verse, (verses.get(m.verse) ?? "") + m.text + (m.then === "hyphen" ? "-" : " "));
  }
  return [...verses.values()].map((v) => v.trim());
}

/// Where a bar's notes start, in any voice: what can be sung on.
export const sungOn = (now: BarMarkings): Fraction[] =>
  now.notes.flat().sort(compare).filter((f, i, all) => i === 0 || compare(f, all[i - 1]) !== 0);

/// The note of `notes` a syllable put at `at` goes to: the one there or the
/// next, else the last.
export const noteAt = (notes: Fraction[], at: Fraction): Fraction | undefined =>
  notes.find((f) => compare(f, at) >= 0) ?? notes[notes.length - 1];

export type MarkingKind = Marking["kind"];

/// A hairpin or slur: it goes on to a place in this bar or a later one.
export type Line = Extract<Marking, { to_measure: number }>;
export const isLine = (m: Marking): m is Line => m.kind === "hairpin" || m.kind === "slur";

export interface BarMarkings {
  /// A hairpin or slur is listed in the bar it starts in.
  markings: Marking[];
  /// The measures where hairpins start that run into this one.
  hairpins_from: number[];
  /// The same of slurs.
  slurs_from: number[];
  /// Where each voice's notes start: what a slur can go from and to.
  notes: Fraction[][];
  /// The beats, and where notes start.
  places: Fraction[];
  /// The note value of a beat (4: quarters).
  beat_den: number;
}

/// Softest to loudest, then the accented ones.
export const DYNAMICS = ["ppp", "pp", "p", "mp", "mf", "f", "ff", "fff", "fp", "sf", "sfz", "sffz", "sfp", "fz", "rfz"];

/// What a chord symbol says after its root, plain chord first.
export const CHORDS: [string, string][] = [
  ["", "Major"],
  ["m", "Minor"],
  ["7", "Seventh"],
  ["maj7", "Major seventh"],
  ["m7", "Minor seventh"],
  ["m7♭5", "Half-diminished"],
  ["dim7", "Diminished seventh"],
  ["6", "Sixth"],
  ["m6", "Minor sixth"],
  ["9", "Ninth"],
  ["7♭9", "Seventh, flat ninth"],
  ["sus4", "Suspended fourth"],
];

/// A chord symbol's root ("B♭"), what kind it is ("m7♭5") and its bass
/// with the slash ("/D").
export function chordParts(text: string): { root: string; suffix: string; bass: string } {
  const [, root, suffix, bass] = /^([A-G][♭♯]?)?(.*?)(\/[A-G][♭♯]?)?$/.exec(text)!;
  return { root: root ?? "", suffix, bass: bass ?? "" };
}

/// A chord symbol typed plainly ("bbm7b5/ab") as it's printed: "B♭m7♭5/A♭".
export function chordText(typed: string): string {
  const text = typed.replace(/\s+/g, "");
  if (/^n\.?c\.?$/i.test(text)) return "N.C.";
  return text
    .replace(/^[a-g]/, (c) => c.toUpperCase())
    .replace(/\/([a-g])(?=[b#♭♯]?$)/, (_, c: string) => `/${c.toUpperCase()}`)
    .replace(/^([A-G])b/, "$1♭")
    .replace(/\/([A-G])b$/, "/$1♭")
    .replace(/b(?=\d)/g, "♭")
    .replace(/#/g, "♯");
}

/// Beats a tempo can count: value (4: a quarter), dotted, name.
export const BEATS: [number, boolean, string][] = [
  [2, false, "Half"],
  [2, true, "Dotted half"],
  [4, false, "Quarter"],
  [4, true, "Dotted quarter"],
  [8, false, "Eighth"],
  [8, true, "Dotted eighth"],
];

const PARTS: Record<string, string> = {
  "1/2": "½",
  "1/3": "⅓",
  "2/3": "⅔",
  "1/4": "¼",
  "3/4": "¾",
  "1/6": "⅙",
  "5/6": "⅚",
  "1/8": "⅛",
  "3/8": "⅜",
  "5/8": "⅝",
  "7/8": "⅞",
};

export const compare = (a: Fraction, b: Fraction) => a.num * b.den - b.num * a.den;

/// `f` as a field's value, and back.
export const placeValue = (f: Fraction) => `${f.num}/${f.den}`;
export function placeOf(value: string): Fraction {
  const [num, den] = value.split("/").map(Number);
  return { num, den };
}

/// A place in a bar by its beat, counting from 1: "beat 2½".
export function placeName(f: Fraction, beatDen: number): string {
  const num = f.num * beatDen;
  const whole = Math.floor(num / f.den);
  let [rest, den] = [num - whole * f.den, f.den];
  for (let [a, b] = [rest, den]; ; [a, b] = [b, a % b]) {
    if (b === 0) {
      [rest, den] = [rest / a, den / a];
      break;
    }
  }
  const part = rest === 0 ? "" : PARTS[`${rest}/${den}`] ?? ` + ${rest}/${den}`;
  return `beat ${whole + 1}${part}`;
}

/// A new marking of `kind` at `at` in measure `measure`, `length` long. A
/// hairpin runs to the next one or the next dynamic, or the end of the bar.
export function newMarking(kind: Exclude<MarkingKind, "slur" | "lyric">, now: BarMarkings, measure: number, length: Fraction, at: Fraction): Marking {
  switch (kind) {
    case "dynamic":
      return { kind, text: "mf", offset: at, below: true };
    case "words":
    case "rehearsal":
    case "chord":
      return { kind, text: "", offset: at, below: false };
    case "tempo":
      return { kind, beat_den: 4, dotted: false, per_minute: 120, offset: at, below: false };
    case "hairpin": {
      const next = now.markings.filter((m) => (m.kind === "hairpin" || m.kind === "dynamic") && compare(m.offset, at) > 0).map((m) => m.offset);
      return { kind, crescendo: true, offset: at, to_measure: measure, to: next.sort(compare)[0] ?? length, below: true };
    }
  }
}

/// The note of `notes` a slur put at `at` starts at: the one there, else
/// the one before, else the first.
export const slurStart = (notes: Fraction[], at: Fraction): Fraction | undefined =>
  [...notes].reverse().find((f) => compare(f, at) <= 0) ?? notes[0];

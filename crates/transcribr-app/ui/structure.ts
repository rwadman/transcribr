// The bars of the sheet as the Bars step edits them (see
// transcribr_sanitize::Structure): where each bar is on its page, its
// barlines, and where the time, key and multi-bar rests change. The Rust
// side divides the notes among the bars once they're checked.

export type BarStyle = "regular" | "double" | "final" | "repeat_end";

export interface Bar {
  x0: number;
  x1: number;
  /// The time signature, where it changes.
  time: [number, number] | null;
  /// Each staff's key (sharps positive, flats negative), where it changes.
  keys: (number | null)[];
  multi_rest: number | null;
  repeat_start: boolean;
  barline: BarStyle;
  /// Why recognition was unsure of it; cleared once it's been edited.
  flags: string[];
}

export interface SystemBars {
  page: number;
  system: number;
  /// Each staff's top and bottom line, in page pixels.
  staves: [number, number][];
  bars: Bar[];
}

export interface Structure {
  systems: SystemBars[];
}

/// A bar, by system and its place in it.
export type BarKey = [system: number, bar: number];

export const BAR_STYLES: [BarStyle, string][] = [
  ["regular", "Single"],
  ["double", "Double"],
  ["final", "Final"],
  ["repeat_end", "End repeat"],
];

export const TIMES: [number, number][] = [
  [2, 4], [3, 4], [4, 4], [5, 4], [6, 4], [7, 4],
  [2, 2], [3, 2],
  [3, 8], [5, 8], [6, 8], [7, 8], [9, 8], [12, 8],
];

/// How many bars a bar stands for: a multi-bar rest's count, else one.
export const span = (bar: Bar) => (bar.multi_rest !== null && bar.multi_rest >= 2 ? bar.multi_rest : 1);

/// Each bar's number in the piece, counting multi-bar rests in full.
export function barNumbers(s: Structure): number[][] {
  let n = 1;
  return s.systems.map((system) =>
    system.bars.map((bar) => {
      const number = n;
      n += span(bar);
      return number;
    }),
  );
}

export function barCount(s: Structure): number {
  return s.systems.reduce((n, system) => n + system.bars.reduce((m, bar) => m + span(bar), 0), 0);
}

/// Every bar in order.
export function keys(s: Structure): BarKey[] {
  return s.systems.flatMap((system, i) => system.bars.map((_, j): BarKey => [i, j]));
}

export const barAt = (s: Structure, [i, j]: BarKey): Bar => s.systems[i].bars[j];

/// The time and each staff's key in force at a bar, and where they last
/// changed.
export function inForce(s: Structure, [i, j]: BarKey) {
  let time: [number, number] = [4, 4];
  const keys: number[] = [];
  for (const [si, system] of s.systems.entries()) {
    for (const [bi, bar] of system.bars.entries()) {
      if (si > i || (si === i && bi > j)) return { time, keys };
      if (bar.time) time = bar.time;
      bar.keys.forEach((k, staff) => {
        if (k !== null) keys[staff] = k;
      });
    }
  }
  return { time, keys };
}

/// Splits a bar in two at column `x`: the first half keeps what starts
/// the bar, the second half what ends it. Returns the second half.
export function split(s: Structure, [i, j]: BarKey, x: number): BarKey | null {
  const bar = barAt(s, [i, j]);
  if (x <= bar.x0 || x >= bar.x1) return null;
  const second: Bar = {
    x0: x,
    x1: bar.x1,
    time: null,
    keys: bar.keys.map(() => null),
    multi_rest: null,
    repeat_start: false,
    barline: bar.barline,
    flags: [],
  };
  Object.assign(bar, { x1: x - 1, barline: "regular", multi_rest: null, flags: [] });
  s.systems[i].bars.splice(j + 1, 0, second);
  return [i, j + 1];
}

/// Removes the barline between a bar and the next one on its line.
export function join(s: Structure, [i, j]: BarKey): boolean {
  const bars = s.systems[i].bars;
  if (j + 1 >= bars.length) return false;
  const [bar, next] = [bars[j], bars[j + 1]];
  Object.assign(bar, { x1: next.x1, barline: next.barline, multi_rest: null, flags: [] });
  bars.splice(j + 1, 1);
  return true;
}

const MAJOR = ["C♭", "G♭", "D♭", "A♭", "E♭", "B♭", "F", "C", "G", "D", "A", "E", "B", "F♯", "C♯"];

/// "2♭ (B♭ major)".
export function keyName(fifths: number): string {
  const sign = fifths === 0 ? "No sharps or flats" : `${Math.abs(fifths)}${fifths < 0 ? "♭" : "♯"}`;
  return `${sign} (${MAJOR[fifths + 7]} major)`;
}

// The marks a note can carry (transcribr_ir::Mark): articulations,
// ornaments, slides and the like, by the names the Rust side sends, each
// with a small drawing, as system fonts don't have the music symbols.

export type Mark =
  | "staccato" | "staccatissimo" | "tenuto" | "accent" | "marcato" | "fermata"
  | "trill" | "trill_line" | "short_trill" | "mordent" | "turn" | "inverted_turn"
  | "tremolo_1" | "tremolo_2" | "tremolo_3"
  | "fall" | "fall_wavy" | "doit" | "doit_wavy" | "scoop" | "scoop_wavy" | "plop" | "plop_wavy"
  | "glissando" | "glissando_wavy"
  | "stopped" | "open" | "up_bow" | "down_bow" | "breath" | "caesura";

const line = (d: string, width = 1.6) =>
  `<path d="${d}" fill="none" stroke="currentColor" stroke-width="${width}" stroke-linecap="round" stroke-linejoin="round"/>`;
const text = (s: string, x = 9) =>
  `<text x="${x}" y="13.5" text-anchor="middle" font-family="Times, serif" font-size="13" font-style="italic" font-weight="700" fill="currentColor">${s}</text>`;
const WAVE = "q1.25 -4 2.5 0 t2.5 0 t2.5 0 t2.5 0";
/// A row of waves, rising or falling by `angle` degrees.
const waves = (angle: number) => `<g transform="rotate(${angle} 9 9)">${line("M4 9 " + WAVE)}</g>`;
/// A notehead a slide goes from (`x` 3) or to (15).
const head = (x: number, y: number) =>
  `<ellipse cx="${x}" cy="${y}" rx="2.8" ry="2.1" transform="rotate(-20 ${x} ${y})" fill="currentColor"/>`;
const slashes = (n: number) => Array.from({ length: n }, (_, i) => line(`M5 ${12.5 - i * 3.5 + (n - 1) * 0.5} l8 -3`, 2)).join("");

/// What each is called, and its drawing in an 18 × 18 box.
const LOOKS: Record<Mark, [string, string]> = {
  staccato: ["Staccato", `<circle cx="9" cy="9" r="2.2" fill="currentColor"/>`],
  staccatissimo: ["Staccatissimo", `<path d="M7 4 h4 l-2 10 z" fill="currentColor"/>`],
  tenuto: ["Tenuto", line("M4 9 h10", 2)],
  accent: ["Accent", line("M3.5 5 L14.5 9 L3.5 13")],
  marcato: ["Marcato", line("M5 14 L9 4 L13 14", 2)],
  fermata: ["Fermata", line("M2.5 13 a6.5 7 0 0 1 13 0") + `<circle cx="9" cy="12" r="1.5" fill="currentColor"/>`],
  trill: ["Trill", text("tr")],
  trill_line: ["Trill with a wavy line", text("tr", 5) + line("M10.5 10 q1 -3 2 0 t2 0 t2 0", 1.4)],
  short_trill: ["Short trill", line("M3 11 l3 -4 l3 4 l3 -4 l3 4", 1.8)],
  mordent: ["Mordent", line("M3 11 l3 -4 l3 4 l3 -4 l3 4", 1.8) + line("M9 4.5 v9", 1.2)],
  turn: ["Turn", line("M3.5 10.5 a2.6 2.6 0 1 1 4.6 -2.4 q1.6 3 3 3 a2.6 2.6 0 1 0 2.4 -4")],
  inverted_turn: ["Inverted turn", line("M3.5 7.5 a2.6 2.6 0 1 0 4.6 2.4 q1.6 -3 3 -3 a2.6 2.6 0 1 1 2.4 4")],
  tremolo_1: ["Tremolo, eighths", slashes(1)],
  tremolo_2: ["Tremolo, sixteenths", slashes(2)],
  tremolo_3: ["Tremolo, 32nds", slashes(3)],
  fall: ["Fall", head(4, 5) + line("M8 5 q5 0 7 9")],
  fall_wavy: ["Wavy fall", head(4, 4) + `<g transform="translate(1.5 1.5)">${waves(40)}</g>`],
  doit: ["Doit", head(4, 13) + line("M8 13 q5 0 7 -9")],
  doit_wavy: ["Wavy doit", head(4, 14) + `<g transform="translate(1.5 -1.5)">${waves(-40)}</g>`],
  scoop: ["Scoop", head(14, 5) + line("M3 14 q1 -8 7 -9")],
  scoop_wavy: ["Wavy scoop", head(14, 4) + `<g transform="translate(-1.5 1.5)">${waves(-40)}</g>`],
  plop: ["Plop", head(14, 13) + line("M3 4 q1 8 7 9")],
  plop_wavy: ["Wavy plop", head(14, 14) + `<g transform="translate(-1.5 -1.5)">${waves(40)}</g>`],
  glissando: ["Glissando to the next note", head(3.5, 14) + head(14.5, 4) + line("M6.5 11.5 L11.5 6.5")],
  glissando_wavy: ["Wavy glissando to the next note", head(3, 15) + head(15, 3) + waves(-45)],
  stopped: ["Stopped or closed (+)", line("M9 4 v10 M4 9 h10", 1.8)],
  open: ["Open (o)", `<circle cx="9" cy="9" r="4" fill="none" stroke="currentColor" stroke-width="1.6"/>`],
  up_bow: ["Up bow", line("M5 4 L9 14 L13 4")],
  down_bow: ["Down bow", line("M4 14 V5 H14 V14") + line("M4 6 H14", 3)],
  breath: ["Breath after it", `<path d="M9 4 a2.3 2.3 0 1 0 0.6 4.4 q-0.2 2.4 -2.4 4 q4.8 -1.6 4.4 -6 a2.3 2.3 0 0 0 -2.6 -2.4 z" fill="currentColor"/>`],
  caesura: ["Caesura after it", line("M5 14 L9 4 M9.5 14 L13.5 4")],
};

/// In the order they are offered: the usual ones, and the rest.
export const USUAL: Mark[] = ["staccato", "tenuto", "accent", "marcato", "fermata", "trill", "fall", "glissando"];
export const OTHERS: Mark[] = (Object.keys(LOOKS) as Mark[]).filter((m) => !USUAL.includes(m));

/// MuseScore's keys for them.
export const MARK_KEYS: Record<string, Mark> = { S: "staccato", N: "tenuto", V: "accent", O: "marcato" };

/// Marks of which a note has one at most.
const EITHER: Mark[][] = [
  ["staccato", "staccatissimo"],
  ["accent", "marcato"],
  ["trill", "trill_line", "short_trill", "mordent", "turn", "inverted_turn"],
  ["tremolo_1", "tremolo_2", "tremolo_3"],
  ["fall", "fall_wavy", "doit", "doit_wavy", "glissando", "glissando_wavy"],
  ["scoop", "scoop_wavy", "plop", "plop_wavy"],
  ["stopped", "open"],
  ["up_bow", "down_bow"],
  ["breath", "caesura"],
];

/// The ones a rest can have too.
const AT_REST: Mark[] = ["fermata", "breath", "caesura"];
export const fits = (mark: Mark, rest: boolean) => !rest || AT_REST.includes(mark);

/// Said of a note's end: if it's split, the last of its notes has them.
const AT_END: Mark[] = [...EITHER[4], ...EITHER[8]];
export const isAtEnd = (mark: Mark) => AT_END.includes(mark);

/// `marks` with `mark`, in place of one it can't be with, or without it.
export function toggled(marks: Mark[], mark: Mark): Mark[] {
  if (marks.includes(mark)) return marks.filter((m) => m !== mark);
  const instead = EITHER.find((group) => group.includes(mark)) ?? [];
  return [...marks.filter((m) => !instead.includes(m)), mark];
}

export const markName = (mark: Mark) => LOOKS[mark]?.[0] ?? mark;

export function markIcon(mark: Mark, size = 16): string {
  return `<svg class="note-mark" viewBox="0 0 18 18" width="${size}" height="${size}" aria-hidden="true">${LOOKS[mark]?.[1] ?? ""}</svg>`;
}

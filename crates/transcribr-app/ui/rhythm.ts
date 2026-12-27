// The bar editor's model: a reading as notes the person can change
// (value, dots, tuplet, pitch), and back to a reading for the Rust side
// to check, draw and take. Pitches are typed as in MuseScore's note
// input: a letter, in the key, nearest the note before.

import { fits, isAtEnd, toggled, type Mark } from "./marks.js";

// ---- Readings, as transcribr_sanitize::Session sends them ----

export interface Fraction {
  num: number;
  den: number;
}

export interface Pitch {
  step: string;
  alter: number;
  octave: number;
}

export type ReadingEvent =
  | { kind: "rest"; duration: Fraction; marks?: Mark[] }
  | { kind: "notes"; duration: Fraction; pitches: Pitch[]; tied: Pitch[]; slash?: boolean; marks?: Mark[] };

export interface TupletSpan {
  first: number;
  last: number;
  actual: number;
  normal: number;
}

export interface Reading {
  cost: number;
  voices: { events: ReadingEvent[]; tuplets: TupletSpan[] }[];
  flags: string[];
  by_hand?: boolean;
}

/// Why a reading doesn't fit its measure (transcribr_sanitize::ReadingError).
export type ReadingError =
  | { kind: "short" | "long"; voice: number; by: Fraction }
  | { kind: "bad_event"; voice: number; event: number }
  | { kind: "bad_tuplet"; voice: number }
  | { kind: "unwritable" };

export interface Clef {
  sign: "g" | "f" | "c" | "percussion";
  line: number;
  octave_change: number;
}

// ---- Note values ----

/// Whole (0) to 64th (6): the values the MusicXML writer knows.
export const VALUES = ["whole", "half", "quarter", "eighth", "sixteenth", "32nd", "64th"];
const MAX_DOTS = 2;
/// As many voices as a staff has in MuseScore.
export const MAX_VOICES = 4;

const gcd = (a: number, b: number): number => (b ? gcd(b, a % b) : Math.abs(a));

function frac(num: number, den: number): Fraction {
  const g = gcd(num, den) || 1;
  return { num: num / g, den: den / g };
}

const plus = (a: Fraction, b: Fraction) => frac(a.num * b.den + b.num * a.den, a.den * b.den);
const minus = (a: Fraction, b: Fraction) => plus(a, { num: -b.num, den: b.den });
/// Whether plain note values can add up to it: no tuplet left open.
const isPlain = (f: Fraction) => Number.isInteger(Math.log2(frac(f.num, f.den).den));

const scale = (f: Fraction, num: number, den: number) => frac(f.num * num, f.den * den);

/// Value `value` with `dots` dots, as a fraction of a whole note.
function written(value: number, dots: number): Fraction {
  return frac((1 << (dots + 1)) - 1, (1 << value) * (1 << dots));
}

/// The note value a written length is, if it is one.
function valueOf(f: Fraction): { value: number; dots: number } | null {
  const { num, den } = frac(f.num, f.den);
  for (let value = 0; value < VALUES.length; value++) {
    for (let dots = 0; dots <= MAX_DOTS; dots++) {
      const w = written(value, dots);
      if (w.num === num && w.den === den) return { value, dots };
    }
  }
  return null;
}

/// "a dotted quarter", "an eighth", or `null` if it isn't one value.
function valueName(f: Fraction): string | null {
  const v = valueOf(f);
  if (!v) return null;
  const name = `${["", "dotted ", "double-dotted "][v.dots]}${VALUES[v.value]}`;
  return `${/^[aeiou]/.test(name) ? "an" : "a"} ${name}`;
}

/// How much a measure is short or over, in words.
function amount(by: Fraction): string {
  const plain = valueName(by);
  if (plain) return plain;
  // A triplet eighth is a third of a quarter.
  for (const [actual, normal, name] of [[3, 2, "triplet"], [5, 4, "quintuplet"], [7, 4, "septuplet"]] as const) {
    const member = valueName(scale(by, actual, normal));
    if (member) return `${member} ${name}`;
  }
  return `${by.num}/${by.den} of a whole note`;
}

const capital = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

/// What's wrong with a draft, in a sentence.
export function describe(error: ReadingError, voices: number): string {
  const voice = "voice" in error && voices > 1 ? `Voice ${error.voice + 1}: ` : "";
  const say = (s: string) => voice + (voice ? s : capital(s));
  switch (error.kind) {
    case "short":
      return say(`${amount(error.by)} short of the bar`);
    case "long":
      return say(`${amount(error.by)} longer than the bar`);
    case "bad_event":
      return say(`note ${error.event + 1} has no pitch or length`);
    case "bad_tuplet":
      return say("a tuplet is out of place");
    case "unwritable":
      return "A note's length can't be written as one note";
  }
}

// ---- The draft ----

export interface Note {
  rest: boolean;
  /// Index into VALUES.
  value: number;
  dots: number;
  pitches: Pitch[];
  /// Pitches tied on to the next note.
  tied: Pitch[];
  slash: boolean;
  /// Articulations, ornaments, slides and the like.
  marks: Mark[];
  /// The tuplet it's in, by id into `Draft.tuplets`.
  tuplet: number | null;
}

interface Ratio {
  actual: number;
  normal: number;
}

const STEPS = "CDEFGAB";

/// The pitch on a staff's middle line under `clef`: where a note with no
/// neighbour to borrow from goes.
export function middleLine(clef: Clef | null): Pitch {
  const [step, octave] = !clef || clef.sign === "g" || clef.sign === "percussion"
    ? ["G", 4]
    : clef.sign === "f"
      ? ["F", 3]
      : ["C", 4];
  // Lines are two diatonic steps apart; the middle one is line 3.
  const at = octave * 7 + STEPS.indexOf(step) + 2 * (3 - (clef?.line ?? 2)) + 7 * (clef?.octave_change ?? 0);
  return { step: STEPS[((at % 7) + 7) % 7], alter: 0, octave: Math.floor(at / 7) };
}

const SEMITONES = [0, 2, 4, 5, 7, 9, 11];
const SHARPS = ["C", "C", "D", "D", "E", "F", "F", "G", "G", "A", "A", "B"];
const FLATS = ["C", "D", "D", "E", "E", "F", "G", "G", "A", "A", "B", "B"];

/// The same pitch on another line, with one accidental at most.
function enharmonic(p: Pitch): Pitch | undefined {
  return [1, -1]
    .map((by) => {
      const at = diatonic(p) + by;
      const other = { step: STEPS[((at % 7) + 7) % 7], alter: 0, octave: Math.floor(at / 7) };
      return { ...other, alter: midi(p) - midi(other) };
    })
    .find((other) => Math.abs(other.alter) <= 1);
}

/// Steps up from C0, ignoring accidentals.
const diatonic = (p: Pitch) => p.octave * 7 + STEPS.indexOf(p.step);
const midi = (p: Pitch) => p.octave * 12 + SEMITONES[STEPS.indexOf(p.step)] + p.alter;
const samePitch = (a: Pitch, b: Pitch) => midi(a) === midi(b) && a.step === b.step;
/// On the same staff line, whatever the accidental.
const sameLine = (a: Pitch, b: Pitch) => a.step === b.step && a.octave === b.octave;

/// The alteration `key` (sharps positive, flats negative) gives `step`.
function inKey(step: string, key: number): number {
  if (key > 0) return "FCGDAEB".indexOf(step) < key ? 1 : 0;
  if (key < 0) return "BEADGCF".indexOf(step) < -key ? -1 : 0;
  return 0;
}

/// "C♯5", "B♭3".
export function pitchName(p: Pitch): string {
  const accidental = ["𝄫", "♭", "", "♯", "𝄪"][p.alter + 2] ?? "";
  return `${p.step}${accidental}${p.octave}`;
}

/// A reading as notes, one voice selected and one note in it, or the
/// end of the voice: where typing adds notes.
export class Draft {
  voices: Note[][];
  tuplets = new Map<number, Ratio>();
  voice = 0;
  selected = 0;
  /// The value of a note added at the end.
  next = { value: 2, dots: 0 };
  /// What each voice of the measure before ties on into this one.
  tiedFrom: Pitch[][] = [];
  private nextTuplet = 0;

  /// `reading` as notes; a measure rest becomes rests filling `length`.
  /// New notes with no neighbour get `pitch`; typed ones are in `key`.
  constructor(
    reading: Reading,
    private length: Fraction,
    private pitch: Pitch,
    private key = 0,
  ) {
    this.voices = reading.voices.map((voice) => {
      const ids = voice.tuplets.map((t) => this.addTuplet({ actual: t.actual, normal: t.normal }));
      return voice.events.map((event, i) => {
        const span = voice.tuplets.findIndex((t) => t.first <= i && i <= t.last);
        const ratio = span >= 0 ? voice.tuplets[span] : { actual: 1, normal: 1 };
        const v = valueOf(scale(event.duration, ratio.actual, ratio.normal)) ?? { value: 2, dots: 0 };
        return {
          rest: event.kind === "rest",
          ...v,
          pitches: event.kind === "notes" ? event.pitches : [],
          tied: event.kind === "notes" ? event.tied : [],
          slash: event.kind === "notes" && !!event.slash,
          marks: event.marks ?? [],
          tuplet: span >= 0 ? ids[span] : null,
        };
      });
    });
    if (this.voices.length === 0) this.voices = [restsFilling(length)];
  }

  /// All that can be written, to go back to with [`restore`].
  state(): string {
    const { voices, voice, selected, next, nextTuplet } = this;
    return JSON.stringify({ voices, voice, selected, next, nextTuplet, tuplets: [...this.tuplets] });
  }

  restore(state: string) {
    const { tuplets, ...rest } = JSON.parse(state);
    Object.assign(this, rest, { tuplets: new Map(tuplets) });
  }

  get notes(): Note[] {
    return this.voices[this.voice];
  }

  /// The selected note, or `null` at the end of the voice.
  get note(): Note | null {
    return this.notes[this.selected] ?? null;
  }

  get atEnd(): boolean {
    return this.selected === this.notes.length;
  }

  /// Whether the voice's notes take up the whole bar.
  get full(): boolean {
    const total = this.notes.map((n) => this.duration(n)).reduce(plus, { num: 0, den: 1 });
    return minus(this.length, total).num <= 0;
  }

  /// The pitches of the voice's first note tied in from the measure
  /// before: as on the Rust side, a voice ties into the same voice, or
  /// the first if there are fewer here, on the same line and octave.
  tiedIn(voice = this.voice): Pitch[] {
    const first = this.voices[voice][0];
    if (!first || first.rest) return [];
    return this.tiedFrom
      .filter((_, v) => (v < this.voices.length ? v : 0) === voice)
      .flat()
      .filter((p) => first.pitches.some((q) => sameLine(p, q)));
  }

  ratio(note: Note): Ratio {
    return (note.tuplet !== null && this.tuplets.get(note.tuplet)) || { actual: 1, normal: 1 };
  }

  /// How long a note sounds.
  private duration(n: Note): Fraction {
    const { actual, normal } = this.ratio(n);
    return scale(written(n.value, n.dots), normal, actual);
  }

  /// The draft with every voice that is too short filled up with rests:
  /// a tuplet left open first, then the rest of the bar. As it is if none
  /// is short; `null` if rests can't mend it.
  padded(): Reading | null {
    const voices: Note[][] = [];
    for (const notes of this.voices) {
      const total = (ns: Note[]) => ns.map((n) => this.duration(n)).reduce(plus, { num: 0, den: 1 });
      if (minus(this.length, total(notes)).num <= 0) {
        voices.push(notes);
        continue;
      }
      const filled: Note[] = [];
      for (let i = 0; i < notes.length; ) {
        const { tuplet } = notes[i];
        let end = i + 1;
        while (tuplet !== null && notes[end]?.tuplet === tuplet) end++;
        const run = notes.slice(i, end);
        filled.push(...run);
        if (tuplet !== null) filled.push(...this.restsClosing(run, total(run)));
        i = end;
      }
      const at = total(filled);
      const left = minus(this.length, at);
      if (left.num < 0 || !isPlain(left)) return null;
      if (left.num > 0) filled.push(...restsFrom(at, left));
      voices.push(filled);
    }
    return this.reading(voices);
  }

  /// The rests missing from a tuplet's notes, which sound for `total`: as
  /// few of its shortest value as bring it back to plain note values.
  private restsClosing(run: Note[], total: Fraction): Note[] {
    const { actual, normal } = this.ratio(run[0]);
    const unit = Math.max(...run.map((n) => written(n.value, n.dots).den));
    const value = Math.min(Math.log2(unit), VALUES.length - 1);
    const step = scale(written(value, 0), normal, actual);
    const rests: Note[] = [];
    while (!isPlain(total)) {
      if (rests.length >= actual) return [];
      rests.push({ ...rest(value), tuplet: run[0].tuplet });
      total = plus(total, step);
    }
    return rests;
  }

  /// The draft as a reading, for the Rust side.
  reading(voices = this.voices): Reading {
    return {
      cost: 0,
      flags: [],
      by_hand: true,
      voices: voices.map((notes) => {
        const tuplets: TupletSpan[] = [];
        notes.forEach((n, i) => {
          if (n.tuplet === null) return;
          const last = tuplets[tuplets.length - 1];
          if (last && last.last === i - 1 && notes[i - 1].tuplet === n.tuplet) {
            last.last = i;
          } else {
            tuplets.push({ first: i, last: i, ...this.ratio(n) });
          }
        });
        const events = notes.map((n): ReadingEvent => {
          const duration = this.duration(n);
          return n.rest
            ? { kind: "rest", duration, marks: n.marks }
            : { kind: "notes", duration, pitches: n.pitches, tied: n.tied, slash: n.slash, marks: n.marks };
        });
        return { events, tuplets };
      }),
    };
  }

  // ---- Editing the selected note ----

  setVoice(voice: number) {
    this.voice = voice;
    this.selected = 0;
  }

  /// A new voice of rests filling the measure, selected.
  addVoice() {
    if (this.voices.length >= MAX_VOICES) return;
    this.voices.push(restsFilling(this.length));
    this.setVoice(this.voices.length - 1);
  }

  /// Removes the selected voice, unless it's the only one.
  removeVoice() {
    if (this.voices.length < 2) return;
    this.voices.splice(this.voice, 1);
    this.setVoice(Math.min(this.voice, this.voices.length - 1));
  }

  /// A note, or the end; there, notes added take the last one's value.
  select(index: number) {
    this.selected = Math.max(0, Math.min(this.notes.length, index));
    const last = this.notes[this.notes.length - 1];
    if (this.atEnd && last) this.next = { value: last.value, dots: last.dots };
  }

  setValue(value: number) {
    (this.note ?? this.next).value = value;
  }

  /// Twice as long (`by` -1) or half as long (1), dots kept.
  scaleValue(by: 1 | -1) {
    const n = this.note ?? this.next;
    n.value = Math.max(0, Math.min(VALUES.length - 1, n.value + by));
  }

  /// To the next longer (`by` -1) or shorter (1) value, dotted ones
  /// among them: quarter, dotted quarter, half, …
  stepValue(by: 1 | -1) {
    const n = this.note ?? this.next;
    if (by < 0) {
      if (n.dots === 0) n.dots = 1;
      else if (n.value > 0) Object.assign(n, { value: n.value - 1, dots: 0 });
    } else if (n.dots > 0) n.dots--;
    else if (n.value + 1 < VALUES.length) Object.assign(n, { value: n.value + 1, dots: 1 });
  }

  /// Gives the note `dots` dots, or if it has them, none.
  toggleDot(dots: 1 | 2 = 1) {
    const n = this.note ?? this.next;
    n.dots = n.dots === dots ? 0 : dots;
  }

  /// Note ↔ rest. A note borrows the pitch of the nearest note in the
  /// voice, before it first. At the end, adds a rest.
  toggleRest() {
    const n = this.note;
    if (!n) {
      this.notes.push({ rest: true, ...this.next, pitches: [], tied: [], slash: false, marks: [], tuplet: null });
      this.selected = this.notes.length;
      return;
    }
    if (!n.rest) {
      Object.assign(n, { rest: true, tied: [], marks: n.marks.filter((m) => fits(m, true)) });
      return;
    }
    const before = this.notes.slice(0, this.selected).reverse();
    const after = this.notes.slice(this.selected + 1);
    const near = [...before, ...after].find((m) => !m.rest);
    Object.assign(n, { rest: false, pitches: near ? [...near.pitches] : [this.pitch], slash: near?.slash ?? false });
  }

  toggleTie() {
    const n = this.note;
    if (n && !n.rest) n.tied = n.tied.length ? [] : [...n.pitches];
  }

  /// Gives the note `mark`, or takes it away. A mark it can't be with
  /// (an accent, for a marcato) goes. At the end, the last note's.
  toggleMark(mark: Mark) {
    const n = this.note ?? this.notes[this.notes.length - 1];
    if (n && fits(mark, n.rest)) n.marks = toggled(n.marks, mark);
  }

  /// Splits the note into `actual` notes that take its time, in the ratio
  /// MuseScore gives that many: a quarter into 3:2 eighths or 5:4
  /// sixteenths, a dotted quarter into 2:3 or 4:3 eighths. Where that many
  /// plain notes fit (a quarter in 4), they are plain notes. `normal` sets
  /// the ratio instead. The note's own tuplet is undone first; asking for
  /// the one it's in only undoes it. At the end, makes a tuplet of rests
  /// to write in. Returns why it can't, or `null`.
  makeTuplet(actual: number, normal?: number): string | null {
    const atEnd = this.atEnd;
    // Tried on a copy: a note that can't be split is left as it is.
    const notes: Note[] = this.notes.map((m) => ({ ...m }));
    let at = this.selected;
    if (atEnd) notes.push({ ...rest(this.next.value), dots: this.next.dots });
    if (notes[at].tuplet !== null) {
      const { actual: was, normal: of } = this.ratio(notes[at]);
      at = this.joinTuplet(notes, at);
      if (was === actual && (normal === undefined || normal === of)) {
        this.voices[this.voice] = notes;
        this.selected = at;
        return null;
      }
    }
    const n = notes[at];
    const whole = written(n.value, n.dots);
    let ratio = normal;
    if (ratio === undefined) {
      ratio = whole.num;
      while (actual >= 2 * ratio) ratio *= 2;
    }
    const unit = valueOf(scale(whole, 1, ratio));
    if (!unit) return `That note can't be divided into ${actual}:${ratio}`;
    const tuplet = actual === ratio ? null : this.addTuplet({ actual, normal: ratio });
    const members = Array.from({ length: actual }, (_, i): Note => ({
      ...n,
      ...unit,
      tuplet,
      pitches: [...n.pitches],
      tied: i + 1 === actual ? n.tied : [],
      marks: n.marks.filter((m) => i === (isAtEnd(m) ? actual - 1 : 0)),
    }));
    notes.splice(at, 1, ...members);
    this.voices[this.voice] = notes;
    this.selected = at;
    return null;
  }

  /// Joins the tuplet of `notes[index]` back into one note, or if its
  /// length isn't one, makes its notes plain ones. Returns where it starts.
  private joinTuplet(notes: Note[], index: number): number {
    const id = notes[index].tuplet;
    let first = index;
    while (first > 0 && notes[first - 1].tuplet === id) first--;
    let last = index;
    while (last + 1 < notes.length && notes[last + 1].tuplet === id) last++;
    const members = notes.slice(first, last + 1);
    const v = valueOf(members.map((m) => this.duration(m)).reduce(plus));
    if (v) {
      const end = members[members.length - 1];
      const marks = [...members[0].marks.filter((m) => !isAtEnd(m)), ...end.marks.filter(isAtEnd)];
      notes.splice(first, members.length, {
        ...members[0],
        ...v,
        tuplet: null,
        tied: end.tied,
        marks: marks.filter((m) => fits(m, members[0].rest)),
      });
    } else {
      members.forEach((m) => (m.tuplet = null));
    }
    return first;
  }

  /// A copy of the note after it, which takes over its tie, and its fall
  /// or whatever else is at its end; its other marks aren't copied. At the end,
  /// a note of the next value, at the pitch of the note before.
  add() {
    const n = this.note;
    if (!n) {
      const pitches = [...(this.pitchedBefore(this.selected)?.pitches ?? [this.pitch])];
      this.notes.push({ rest: false, ...this.next, pitches, tied: [], slash: false, marks: [], tuplet: null });
      this.selected = this.notes.length;
      return;
    }
    this.notes.splice(this.selected + 1, 0, { ...n, pitches: [...n.pitches], marks: n.marks.filter(isAtEnd) });
    n.tied = [];
    n.marks = n.marks.filter((m) => !isAtEnd(m));
    this.selected++;
  }

  /// Removes the note, unless it's the voice's only one. At the end,
  /// the last note.
  remove() {
    if (this.notes.length === 1) return;
    if (this.atEnd) {
      this.notes.pop();
      this.selected = this.notes.length;
      return;
    }
    this.notes.splice(this.selected, 1);
    this.select(Math.min(this.selected, this.notes.length - 1));
  }

  // ---- Pitches ----

  /// The selected note becomes `step` (A–G), altered as the last such note
  /// before it in the bar, else as in the key, and nearest the note
  /// before, and the next one is selected. At the end, adds a note.
  write(step: string) {
    const n = this.note;
    const from = this.pitchedBefore(this.selected)?.pitches[0] ?? (n && !n.rest ? n.pitches[0] : undefined) ?? this.pitch;
    const pitch = this.typed(step, from, false, this.selected);
    if (!n) {
      this.notes.push({ rest: false, ...this.next, pitches: [pitch], tied: [], slash: false, marks: [], tuplet: null });
      this.selected = this.notes.length;
      return;
    }
    Object.assign(n, { rest: false, slash: false });
    this.repitch(n, [pitch]);
    this.select(this.selected + 1);
  }

  /// Adds `step` above the selected chord's top note (at the end, the
  /// last note's), as Shift+letter in MuseScore.
  addToChord(step: string) {
    const n = this.note ?? this.notes[this.notes.length - 1];
    if (!n || n.rest) {
      this.write(step);
      return;
    }
    const top = n.pitches.reduce((a, b) => (diatonic(b) > diatonic(a) ? b : a));
    const pitch = this.typed(step, top, true, this.notes.indexOf(n));
    if (n.pitches.some((p) => samePitch(p, pitch))) return;
    this.repitch(n, [...n.pitches, pitch].sort((a, b) => midi(a) - midi(b)));
  }

  /// Moves the pitches of the selected note (at the end, the last one) by
  /// `octaves`, spelled as they are.
  moveOctave(octaves: number) {
    const n = this.note ?? this.notes[this.notes.length - 1];
    if (!n || n.rest) return;
    this.repitch(n, n.pitches.map((p) => ({ ...p, octave: p.octave + octaves })));
  }

  /// Moves the pitches of the selected note (at the end, the last one) by
  /// `semitones`: up spelled with sharps, down with flats.
  transpose(semitones: number) {
    const n = this.note ?? this.notes[this.notes.length - 1];
    if (!n || n.rest) return;
    const names = semitones > 0 ? SHARPS : FLATS;
    this.repitch(
      n,
      n.pitches.map((p) => {
        const m = midi(p) + semitones;
        const pc = ((m % 12) + 12) % 12;
        const step = names[pc];
        return { step, alter: pc - SEMITONES[STEPS.indexOf(step)], octave: Math.floor(m / 12) };
      }),
    );
  }

  /// Spells the selected note (at the end, the last one) the other way: G♯
  /// as A♭, and back. A chord's notes each, and the notes tied to it along
  /// with it. A plain D, G or A has no other simple name, and is kept.
  respell() {
    const at = this.note ? this.selected : this.notes.length - 1;
    const n = this.notes[at];
    if (!n || n.rest) return;
    for (const pitch of n.pitches) {
      const other = enharmonic(pitch);
      const is = (p: Pitch) => samePitch(p, pitch);
      if (!other || n.pitches.some((p) => samePitch(p, other))) continue;
      let first = at;
      while (first > 0 && this.notes[first - 1].tied.some(is)) first--;
      let last = at;
      while (last + 1 < this.notes.length && this.notes[last].tied.some(is) && this.notes[last + 1].pitches.some(is)) last++;
      const renamed = (all: Pitch[]) => all.map((p) => (is(p) ? other : p));
      for (const m of this.notes.slice(first, last + 1)) Object.assign(m, { pitches: renamed(m.pitches), tied: renamed(m.tied) });
    }
  }

  /// `step` for the note at `index`, in the octave nearest `from`, or the
  /// nearest above it. Its accidental is that of the last such note
  /// before it in the voice, in any octave; else of one tied in from the
  /// measure before on its line, which a tie carries over the barline;
  /// else the key's.
  private typed(step: string, from: Pitch, above: boolean, index: number): Pitch {
    const s = STEPS.indexOf(step);
    const f = diatonic(from);
    const octave = above ? Math.floor((f - s) / 7) + 1 : Math.round((f - s) / 7);
    const pitch = { step, alter: inKey(step, this.key), octave };
    const earlier = this.notes
      .slice(0, index)
      .reverse()
      .filter((n) => !n.rest && !n.slash)
      .flatMap((n) => n.pitches)
      .find((p) => p.step === step);
    if (earlier) return { ...pitch, alter: earlier.alter };
    if (index !== 0) return pitch;
    const into = this.tiedFrom.filter((_, v) => (v < this.voices.length ? v : 0) === this.voice).flat();
    const tied = into.find((p) => sameLine(p, pitch));
    return tied ? { ...pitch, alter: tied.alter } : pitch;
  }

  /// The nearest note before `index` with pitches.
  private pitchedBefore(index: number): Note | undefined {
    return this.notes.slice(0, index).reverse().find((m) => !m.rest && m.pitches.length > 0);
  }

  /// New pitches for a note; ties into and out of it follow where they
  /// can.
  private repitch(n: Note, pitches: Pitch[]) {
    const prev = this.notes[this.notes.indexOf(n) - 1];
    if (prev?.tied.length) prev.tied = prev.tied.filter((p) => pitches.some((q) => samePitch(p, q)));
    n.pitches = pitches;
    if (n.tied.length) n.tied = [...pitches];
  }

  private addTuplet(ratio: Ratio): number {
    this.tuplets.set(this.nextTuplet, ratio);
    return this.nextTuplet++;
  }
}

const rest = (value: number): Note => ({
  rest: true,
  value,
  dots: 0,
  pitches: [],
  tied: [],
  slash: false,
  marks: [],
  tuplet: null,
});

/// Rests filling `length`: one if it's a note value, else as they are
/// written from the start of a bar.
function restsFilling(length: Fraction): Note[] {
  const whole = valueOf(length);
  if (whole) return [{ ...rest(0), ...whole }];
  const rests = restsFrom({ num: 0, den: 1 }, length);
  return rests.length ? rests : [rest(0)];
}

/// Rests for `left` from `at` in a bar, both in plain note values: each
/// the longest that starts at a multiple of itself, so that they fall on
/// the beats (an eighth, a quarter and a half after an eighth in 4/4).
function restsFrom(at: Fraction, left: Fraction): Note[] {
  const rests: Note[] = [];
  while (left.num > 0) {
    const value = VALUES.findIndex((_, v) => {
      const w = written(v, 0);
      return minus(left, w).num >= 0 && Number.isInteger((at.num * w.den) / (at.den * w.num));
    });
    if (value < 0) break;
    rests.push(rest(value));
    at = plus(at, written(value, 0));
    left = minus(left, written(value, 0));
  }
  return rests;
}

// ---- Glyphs ----

/// A small drawing of a note or rest of `value` with `dots`, as SVG
/// (system fonts don't have the Unicode music symbols).
export function glyph(rest: boolean, value: number, dots: number): string {
  const parts: string[] = [];
  if (!rest) {
    const filled = value >= 2;
    parts.push(
      `<ellipse cx="9" cy="31" rx="5.4" ry="3.9" transform="rotate(-20 9 31)" ` +
        (filled ? `fill="currentColor"/>` : `fill="none" stroke="currentColor" stroke-width="1.8"/>`),
    );
    if (value >= 1) parts.push(`<line x1="13.8" y1="30" x2="13.8" y2="5" stroke="currentColor" stroke-width="1.5"/>`);
    for (let i = 0; i < value - 2; i++) {
      const y = 5 + i * 5.5;
      parts.push(`<path d="M13.8 ${y} c1 5 7 6 5 13" fill="none" stroke="currentColor" stroke-width="1.6"/>`);
    }
  } else if (value === 0) {
    parts.push(`<line x1="3" y1="16" x2="19" y2="16" stroke="currentColor" stroke-width="1"/>`);
    parts.push(`<rect x="5.5" y="16" width="11" height="5" fill="currentColor"/>`);
  } else if (value === 1) {
    parts.push(`<line x1="3" y1="23" x2="19" y2="23" stroke="currentColor" stroke-width="1"/>`);
    parts.push(`<rect x="5.5" y="18" width="11" height="5" fill="currentColor"/>`);
  } else if (value === 2) {
    parts.push(
      `<path d="M8 6 L14 13 L9.5 19 L14.5 26 C9 23.5 7 28 11.5 33" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"/>`,
    );
  } else {
    const blobs = value - 2;
    parts.push(`<line x1="16" y1="10" x2="${16 - blobs * 2 - 4}" y2="33" stroke="currentColor" stroke-width="1.5"/>`);
    for (let i = 0; i < blobs; i++) {
      const y = 12 + i * 6;
      const x = 16 - i * 1.6;
      parts.push(`<circle cx="${x - 7}" cy="${y}" r="2.4" fill="currentColor"/>`);
      parts.push(`<path d="M${x - 7} ${y + 1} Q${x - 3} ${y + 2} ${x} ${y - 1.5}" fill="none" stroke="currentColor" stroke-width="1.4"/>`);
    }
  }
  for (let d = 0; d < dots; d++) parts.push(`<circle cx="${22 + d * 5}" cy="29" r="1.7" fill="currentColor"/>`);
  const width = 22 + dots * 5 + (dots ? 3 : 0);
  return `<svg viewBox="0 0 ${width} 40" width="${width * 0.8}" height="32" aria-hidden="true">${parts.join("")}</svg>`;
}

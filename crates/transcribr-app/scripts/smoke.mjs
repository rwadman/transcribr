// Smoke test of the built window (`npm run build` first): serves dist/
// with the Tauri backend replaced by a stand-in answering from a small
// made-up sheet, drives the Bars step and the notes step in headless
// Chrome, and fails if anything that should render doesn't, or a script
// error or error toast shows up. Usage: `npm run smoke` (Chrome from
// $CHROME, else found where it's usually installed). $SMOKE_PICTURE: a file to
// write two staves drawn over the scan to, as SVG.

import { spawn, spawnSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join } from "node:path";
import { Script } from "node:vm";
import { deflateSync } from "node:zlib";

// ---- The sheet: one part, two lines of four 4/4 bars ----

const pitch = (step, octave = 4) => ({ step, alter: 0, octave });
const quarter = (p) => ({ kind: "notes", duration: { num: 1, den: 4 }, pitches: [p], tied: [] });
const reading = (events, flags = []) => ({ cost: 0, voices: [{ events, tuplets: [] }], flags });
const RIFF = [pitch("E"), pitch("G"), pitch("B"), pitch("G")].map(quarter);
const OTHER = [pitch("C"), pitch("D"), pitch("C"), pitch("D")].map(quarter);
const EMPTY = { cost: 0, voices: [], flags: [] };
const GUESSED = RIFF.map((e, i) => ({ ...e, duration: [{ num: 1, den: 2 }, { num: 1, den: 8 }, { num: 1, den: 8 }, { num: 1, den: 4 }][i] }));

// Bars 1, 3 and 6 are the riff read surely; 4 the riff with its rhythm
// guessed (to check); 5 follows 1, linked automatically; 8 follows 2,
// a link unrelated to the riff.
const kinds = ["riff", "other", "riff", "unsure", "follows", "riff", "other", "echo"];
const measures = kinds.map((kind, i) => {
  const line = Math.floor(i / 4);
  const x0 = 100 + (i % 4) * 200;
  return {
    location: { page: 0, bounds: { x0, y0: 200 + line * 300, x1: x0 + 199, y1: 240 + line * 300 } },
    attributes: i === 0 ? { clef: { sign: "g", line: 2, octave_change: 0 }, key: 0, time: [4, 4] } : { clef: null },
    length: { num: 1, den: 1 },
    new_system: i === 4,
    count: 1,
    multi_rest: false,
    flags: [],
    readings:
      kind === "other" || kind === "echo"
        ? [reading(OTHER), EMPTY]
        : kind === "unsure"
          ? [reading(GUESSED, ["guessed_rhythm"]), EMPTY]
          : [reading(RIFF), EMPTY],
    chosen: 0,
    reviewed: false,
    ...(kind === "follows" ? { same_as: 0, auto_linked: true } : {}),
    ...(kind === "echo" ? { same_as: 1, auto_linked: true } : {}),
  };
});
const structure = {
  systems: [0, 1].map((line) => ({
    page: 0,
    system: line,
    staves: [[200 + line * 300, 240 + line * 300]],
    bars: [0, 1, 2, 3].map((j) => ({
      x0: 100 + j * 200,
      x1: 299 + j * 200,
      time: line === 0 && j === 0 ? [4, 4] : null,
      keys: [line === 0 && j === 0 ? 0 : null],
      multi_rest: null,
      structure: {},
      flags: line === 0 && j === 2 ? ["uncertain_barline"] : [],
    })),
  })),
};
// What is printed over the music.
const HEADING = [
  { text: "Smoke", x0: 400, y0: 40, x1: 600, y1: 90 },
  { text: "Trombone", x0: 100, y0: 60, x1: 200, y1: 85 },
  { text: "Music by A. Bee", x0: 740, y0: 110, x1: 900, y1: 135 },
];
const opened = {
  pages: [{ width: 1000, height: 1400 }],
  session: { parts: [{ name: "Part 1", measures }], instrument: null, heading: { title: "Smoke", composer: "A. Bee", part: "Trombone", lines: HEADING } },
  flagged: [[0, 3]],
  instruments: [],
  structure,
  bars_checked: false,
  instrument_picked: false,
  place: null,
  adjustable: [true],
  adjusted: [null],
};

// The same for every reading: a bar with ties in and out, between the
// bars they lead from and to.
const ATTRIBUTES = `<attributes><divisions>1</divisions><key><fifths>1</fifths></key>
<time><beats>4</beats><beat-type>4</beat-type></time><clef><sign>G</sign><line>2</line></clef></attributes>`;
const half = (step, tie = "", accidental = "", marks = "") => `<note><pitch><step>${step}</step><octave>4</octave></pitch>
<duration>2</duration>${tie && `<tie type="${tie}"/>`}<voice>1</voice><type>half</type>${accidental && `<accidental>${accidental}</accidental>`}
${tie && `<notations><tied type="${tie}"/>${marks && `<articulations>${marks}</articulations>`}</notations>`}</note>`;
const SNIPPET = {
  measure: 2,
  musicxml: `<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="4.0"><part-list><score-part id="P1"><part-name></part-name></score-part></part-list>
<part id="P1"><measure number="1">${ATTRIBUTES}${half("E")}${half("G", "start")}</measure>
<measure number="2">${ATTRIBUTES}${half("G", "stop")}${half("F", "start", "natural", '<falloff/><scoop line-shape="straight" line-type="wavy"/>')}</measure>
<measure number="3">${half("F", "stop")}${half("G")}</measure></part></score-partwise>`,
};

// The same the other way around, for every other bar of the score, so
// that each bar's tie out leads into the next one.
const SNIPPET_BACK = {
  measure: 2,
  musicxml: `<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="4.0"><part-list><score-part id="P1"><part-name></part-name></score-part></part-list>
<part id="P1"><measure number="1">${ATTRIBUTES}${half("G")}${half("F", "start")}</measure>
<measure number="2">${ATTRIBUTES}${half("F", "stop")}${half("G", "start")}</measure>
<measure number="3">${half("G", "stop")}${half("E")}</measure></part></score-partwise>`,
};

// Three bars under one slur and one hairpin, each with its piece of them
// as the Rust side writes it; and a plain one.
const whole = (inside) => `<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="4.0"><part-list><score-part id="P1"><part-name></part-name></score-part></part-list>
<part id="P1">${inside.map((m, i) => `<measure number="${i + 1}">${i ? "" : ATTRIBUTES}${m}</measure>`).join("")}</part></score-partwise>`;
const slurred = (step, octave, type = "") => `<note><pitch><step>${step}</step><octave>${octave}</octave></pitch>
<duration>2</duration><voice>1</voice><type>half</type>${type && `<notations><slur number="1" type="${type}"/></notations>`}</note>`;
const wedge = (type) => `<direction placement="below"><direction-type><wedge type="${type}" number="1"/></direction-type></direction>`;
const growing = (notes) => wedge("crescendo") + notes + wedge("stop");
const ACROSS = [
  whole([growing(slurred("C", 5, "start") + slurred("D", 5)), slurred("D", 5, "stop") + slurred("D", 5)]),
  whole([slurred("C", 5, "start") + slurred("D", 5), growing(slurred("C", 6) + slurred("E", 6)), slurred("E", 6, "stop") + slurred("E", 6)]),
  whole([slurred("C", 5, "start") + slurred("D", 5), growing(slurred("D", 5) + slurred("C", 5, "stop"))]),
];
const PLAIN = whole([slurred("G", 4) + slurred("A", 4)]);

// A bar's rest with a text over it, after an opening repeat.
const REST = `<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="4.0"><part-list><score-part id="P1"><part-name></part-name></score-part></part-list>
<part id="P1"><measure number="1">${ATTRIBUTES}
<barline location="left"><bar-style>heavy-light</bar-style><repeat direction="forward"/></barline>
<direction placement="above"><direction-type><words>Solo</words></direction-type></direction>
<note><rest measure="yes"/><duration>4</duration><voice>1</voice></note></measure></part></score-partwise>`;

/// A grayscale PNG, white but for the rows `dark`.
function png(width, height, dark = []) {
  const crcTable = Array.from({ length: 256 }, (_, n) => {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    return c >>> 0;
  });
  const crc = (buf) => {
    let c = 0xffffffff;
    for (const b of buf) c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8);
    return (c ^ 0xffffffff) >>> 0;
  };
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type), data]);
    const out = Buffer.alloc(body.length + 8);
    out.writeUInt32BE(data.length, 0);
    body.copy(out, 4);
    out.writeUInt32BE(crc(body), body.length + 4);
    return out;
  };
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header[8] = 8;
  const rows = Buffer.alloc((width + 1) * height, 0xff);
  for (let y = 0; y < height; y++) rows[y * (width + 1)] = 0;
  for (const y of dark) rows.fill(0, y * (width + 1) + 1, (y + 1) * (width + 1));
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", header),
    chunk("IDAT", deflateSync(rows)),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

// The staff lines of the two lines there, and of one that's missed.
const PAGE = png(1000, 1400, [200, 500, 800].flatMap((y) => [0, 10, 20, 30, 40].map((d) => y + d)));

// ---- In the page: the stand-in backend, then the steps ----

const stub = `
window.__errors = [];
addEventListener('error', (e) => __errors.push('error: ' + e.message + ' (' + e.filename + ':' + e.lineno + ')'));
addEventListener('unhandledrejection', (e) => __errors.push('rejection: ' + (e.reason && (e.reason.stack || e.reason))));
const opened = ${JSON.stringify(opened)};
const PNG = Uint8Array.from(atob('${PAGE.toString("base64")}'), (c) => c.charCodeAt(0)).buffer;
const SNIPPET = ${JSON.stringify(SNIPPET)};
const SNIPPET_BACK = ${JSON.stringify(SNIPPET_BACK)};
const REST = ${JSON.stringify(REST)};
const ACROSS = ${JSON.stringify(ACROSS)};
const PLAIN = ${JSON.stringify(PLAIN)};
const measures = opened.session.parts[0].measures;
const source = (i) => (measures[i].same_as ?? null) === null ? i : source(measures[i].same_as);
const shape = (i) => JSON.stringify(measures[i].readings[0].voices.map((v) => v.events.map((e) => e.pitches)));
// Every bar's markings; a hairpin of bar 1 runs into bar 2.
const marks = measures.map(() => []);
marks[0].push({ kind: 'hairpin', crescendo: true, offset: { num: 0, den: 1 }, to_measure: 1, to: { num: 1, den: 1 }, below: true });
const markings = (i) => structuredClone({
  markings: marks[i],
  hairpins_from: i === 1 ? [0] : [],
  slurs_from: marks.flatMap((all, from) => all.filter((m) => m.kind === 'slur' && from < i && m.to_measure >= i).map(() => from)),
  notes: [[[0, 1], [1, 4], [1, 2], [3, 4]].map(([num, den]) => ({ num, den }))],
  places: [[0, 1], [1, 4], [1, 2], [3, 4]].map(([num, den]) => ({ num, den })),
  beat_den: 4,
});
const flagged = () => opened.flagged.filter(([, i]) => !measures[i].reviewed);
// A second part, added later: by the first, its key is wrong at bar 2.
const second = structuredClone(opened);
// Its file has a page more, holding another part.
second.pages.push({ width: 1000, height: 1400 });
second.adjustable.push(false);
second.adjusted.push(null);
opened.id = 1;
second.id = 2;
const docs = [{ label: 'Smoke', doc: opened, instrument: null }];
let selected = 0;
const isSecond = () => docs[selected].doc === second;
const flaggedIn = (doc) => (doc === second ? second.flagged : flagged());
const show = () => structuredClone({ ...docs[selected].doc, flagged: flaggedIn(docs[selected].doc) });
/// The bars a person has checked, themselves or by the one they follow.
const checkedIn = (doc) => doc === second ? 0 : measures.filter((m, i) => m.reviewed || measures[source(i)].reviewed).length;
// What can be undone, as the Rust side keeps it.
const past = { undo: [], redo: [] };
const CHANGES = ['keep_part', 'choose', 'link', 'unlink', 'edit_bars', 'set_markings', 'set_structure', 'move_part', 'remove_part', 'join_part', 'split_part', 'adjust_page'];
const state = () => structuredClone({
  selected, measures, marks,
  docs: docs.map((d) => ({ label: d.label, instrument: d.instrument, structure: d.doc.structure, bars_checked: d.doc.bars_checked, adjusted: d.doc.adjusted })),
});
const refs = () => docs.map((d) => d.doc);
const music = ({ now }) => JSON.stringify([now.measures, now.marks, now.docs]);
const goBack = (again) => {
  const [from, to] = again ? [past.redo, past.undo] : [past.undo, past.redo];
  const then = from.pop();
  if (!then) return null;
  const was = { now: state(), refs: refs() };
  to.push(was);
  docs.splice(0, docs.length, ...then.now.docs.map(({ label, instrument, ...rest }, i) => ({ label, instrument, doc: Object.assign(then.refs[i], structuredClone(rest)) })));
  const differs = (a, b) => a.findIndex((x, i) => JSON.stringify(x) !== JSON.stringify(b[i]));
  const measure = differs(then.now.measures, was.now.measures);
  measures.forEach((m, i) => { Object.keys(m).forEach((k) => delete m[k]); Object.assign(m, structuredClone(then.now.measures[i])); });
  marks.splice(0, marks.length, ...structuredClone(then.now.marks));
  selected = then.now.selected;
  const [a, b] = [then.now, was.now].map((s) => s.docs[selected].structure.systems);
  const line = differs(a, b);
  const readAgain = JSON.stringify(then.now.docs[selected].adjusted) !== JSON.stringify(was.now.docs[selected]?.adjusted);
  docs[selected].doc.place = readAgain ? { step: 'bars', selected: null } : line >= 0 || a.length !== b.length
    ? { step: 'bars', selected: line < 0 ? null : [line, Math.max(0, differs(a[line].bars, b[line]?.bars ?? []))] }
    : { step: 'notes', selected: measure >= 0 ? [0, measure] : null };
  return show();
};
const differences = () => isSecond() && second.structure.systems[0].bars[1].keys[0] !== -2
  ? [{ bar: null, number: null, about: 'bar_count', own: 8, others: 9, after: 2 }, { bar: 1, number: 2, about: 'key', others: -2 }]
  : [];
const view = () => ({
  title: 'Smoke',
  parts: docs.map((d, i) => ({
    label: whoIn(i).name ?? d.label, players: [whoIn(i)], bars: 8,
    bars_checked: d.doc.bars_checked, flagged: flaggedIn(d.doc).length, reviewed: 0, measures: 8, checked: checkedIn(d.doc),
    disagreements: i === selected ? differences().length : 0, current: i === selected,
  })),
});
/// How far a reading's first voice is off the bar, as the Rust side says it.
const misfit = ({ voices: [voice] }) => {
  const UNIT = 6720;
  const total = voice.events.reduce((sum, { duration: d }) => sum + (UNIT * d.num) / d.den, 0);
  const by = Math.round(Math.abs(UNIT - total));
  const gcd = (a, b) => (b ? gcd(b, a % b) : a);
  if (by) return { kind: total < UNIT ? 'short' : 'long', voice: 0, by: { num: by / gcd(by, UNIT), den: UNIT / gcd(by, UNIT) } };
};
const settings = {
  appearance: 'system', save_as: 'musescore', template: null, musescore: null, keys: {},
  recent: ['/work/Smoke.transcribr'], found_musescore: '/bin/mscore', template_missing: false,
};
const changeSettings = (change) => {
  Object.assign(settings, change);
  window.__settings(structuredClone(settings));
  return structuredClone(settings);
};
const whoIn = (i) => (docs[i].who ??= { instrument: docs[i].instrument ?? null, name: null });
const players = () => structuredClone(
  docs.map((d, i) => ({ doc: i, part: window.__oneSheet ? i : 0, name: whoIn(i).name ?? whoIn(i).instrument ?? d.label, named: !!whoIn(i).name, instrument: whoIn(i).instrument, transposition: whoIn(i).transposition ?? null, joined: !!whoIn(i).joined })),
);
const choices = {
  instruments: [{ name: 'Trombone', usual: 'concert' }, { name: 'Bass', usual: 'octave-down' }, { name: 'Trumpet', usual: 'b-flat' }],
  transpositions: [['concert', 'Concert pitch'], ['octave-down', 'C, an octave down'], ['b-flat', 'B♭, a step down']].map(([name, label]) => ({ name, label })),
};
let making = { files: 'one', write_out_repeats: true, same_keys: true };
const plan = () => structuredClone({
  making,
  mended: making.write_out_repeats ? ['Smoke: the repeat of bars 1–2 is written out'] : [],
  files: making.files === 'one'
    ? [{ name: 'Smoke', parts: ['Smoke', 'Low brass'], bars: 9, warnings: ['Low brass: 8 bars, not 9'] }]
    : [{ name: 'Smoke', parts: ['Smoke'], bars: 9, warnings: [] }, { name: 'Smoke - Low brass', parts: ['Low brass'], bars: 8, warnings: [] }],
});
// Left by a run that crashed.
window.__recovered = ['Lost', 'Other'].map((title, i) => ({ id: '1/work-' + i, title, file: null, time: 1766000000000 }));
window.__calls = [];
window.__TAURI__ = {
  core: {
    invoke: async (cmd, args = {}) => {
      const before = CHANGES.includes(cmd) && { now: state(), refs: refs() };
      const answer = await window.__TAURI__.core.answer(cmd, args);
      if (before && music(before) !== music({ now: state() })) {
        past.undo.push(before);
        past.redo = [];
      }
      return answer;
    },
    answer: async (cmd, args) => {
      __calls.push(cmd);
      switch (cmd) {
        case 'history': return { undo: past.undo.length > 0, redo: past.redo.length > 0 };
        case 'undo': return goBack(args.again);
        case 'cancel_open': window.__cancelled = true; return true;
        case 'recovered': return structuredClone(window.__recovered);
        case 'discard_recovered': window.__recovered = window.__recovered.filter((r) => r.id !== args.id); return structuredClone(window.__recovered);
        case 'open_recovered': window.__tookOver = args.id; return { ...show(), failed: [] };
        case 'initial_files': return ['/smoke.pdf'];
        case 'open_files':
          if (window.__hold) {
            await window.__hold;
            return null;
          }
          if (!args.add) Object.assign(past, { undo: [], redo: [] });
          if (args.add) {
            docs.push({ label: 'Low brass', doc: second, instrument: 'Bass' });
            selected = 1;
          }
          return { ...show(), failed: args.add ? ['bad.pdf: not a PDF'] : [] };
        case 'pick_files': return window.__pick ?? ['/Smoke-Bass.pdf', '/bad.pdf'];
        case 'new_window': window.__opened = args.paths; return null;
        case 'settings': return structuredClone(settings);
        case 'set_appearance': return changeSettings({ appearance: args.appearance });
        case 'set_save_as': return changeSettings({ save_as: args.saveAs });
        case 'set_keys': return changeSettings({ keys: args.keys });
        case 'pick_template': return args.clear ? changeSettings({ template: null }) : changeSettings({ template: '/t/Big band.mscz' });
        case 'pick_musescore': throw 'that is not a program';
        case 'players': return players();
        case 'set_player': window.__player = args.player; docs[args.doc].who = { ...args.player, name: args.player.name || null }; return players();
        case 'instruments': return structuredClone(choices);
        case 'export_plan': if (args.making) making = args.making; return plan();
        case 'open_in_musescore': return null;
        case 'parts': return view();
        case 'disagreements': return differences();
        case 'keep_part':
          window.__kept = structuredClone(args);
          if (args.structure) docs[selected].doc.structure = structuredClone(args.structure);
          docs[selected].doc.place = args.place;
          return;
        case 'select_part': selected = args.index; return show();
        case 'move_part': {
          const now = docs[selected];
          docs.splice(args.to, 0, ...docs.splice(args.from, 1));
          selected = docs.indexOf(now);
          return view();
        }
        case 'remove_part': docs.splice(args.index, 1); selected = 0; return view();
        case 'split_part': {
          const rest = structuredClone(docs[args.index].doc);
          rest.pages = rest.pages.slice(args.page);
          docs.splice(args.index + 1, 0, { label: 'page 2', doc: rest, instrument: null });
          selected = args.index + 1;
          return show();
        }
        case 'join_part': docs.splice(args.index, 1); selected = args.index - 1; return show();
        case 'export': return { paths: plan().files.map((f) => '/tmp/' + f.name + '.musicxml'), blank: [], warnings: plan().files.flatMap((f) => f.warnings), mended: [], note: null };
        case 'page_image': case 'page_original': return PNG.slice(0);
        case 'adjust_page':
          window.__adjusted = structuredClone(args);
          if (window.__adjustFails) throw 'it is too dark';
          if (window.__found) docs[selected].doc.structure = structuredClone(window.__found);
          docs[selected].doc.adjusted[args.index] = args.adjust;
          docs[selected].doc.place = { step: 'bars', selected: null };
          return show();
        case 'set_structure':
          // The measures are where the bars are now.
          args.structure.systems.flatMap(({ bars, staves: [[y0, y1]] }) => bars.map(({ x0, x1 }) => ({ x0, y0, x1, y1 })))
            .forEach((bounds, i) => Object.assign(measures[i].location.bounds, bounds));
          window.__staves = args.structure.systems.map((l) => l.staves);
          Object.assign(opened, { structure: args.structure, bars_checked: true });
          return structuredClone(opened);
        case 'staves_seen':
          // The two lines there, a staff that goes with the second of them,
          // and a line of its own.
          return { key: 'page', staves: [[200, true], [500, true], [570, false], [800, false]].map(([y0, read]) =>
            ({ x0: 100, x1: 899, y0, y1: y0 + 40, joined: y0 === 570, read })) };
        case 'find_bars': {
          // Two bars in 3/4, when a check asks for them.
          if (!window.__findBars) return null;
          const { structure, line } = structuredClone(args);
          const [bar] = structure.systems[line].bars;
          const middle = Math.round((bar.x0 + bar.x1) / 2);
          structure.systems[line].bars = [{ ...bar, x1: middle, time: [3, 4] }, { ...bar, x0: middle }];
          return structure;
        }
        case 'reading_musicxml': return SNIPPET;
        case 'placed_musicxml': {
          // Bar 7 is a rest of four bars, and bar 8 can't be drawn.
          if (args.measure === 7) throw 'a bar that fails';
          const bar = { ...(args.measure % 2 ? SNIPPET_BACK : SNIPPET), bars: 1, clef: args.measure % 4 === 0, key: args.measure % 4 === 0, time: args.measure === 0, hairpins: [false, false] };
          return args.measure === 6 ? { ...bar, bars: 4, measure: 1, musicxml: REST } : bar;
        }
        case 'draft_bars':
          window.__drafted = structuredClone(args.bars);
          return args.bars.map(({ measure, reading, padded }) => {
            const error = misfit(reading) ?? null;
            const start = measure % 4 === 0;
            const placed = { ...(measure % 2 ? SNIPPET_BACK : SNIPPET), bars: 1, clef: start, key: start, time: measure === 0, hairpins: [false, false] };
            return { snippet: !error || (error.kind === 'short' && padded) ? placed : null, error };
          });
        case 'edit_bars': {
          const error = args.bars.map(({ reading }) => reading && misfit(reading)).find(Boolean);
          if (error) throw error;
          window.__editedBars = structuredClone(args.bars);
          window.__edited = args.bars[0].reading;
          const readings = args.bars.map(({ measure, reading }) => {
            const m = measures[measure];
            if (reading) {
              m.readings.push(reading);
              Object.assign(m, { chosen: m.readings.length - 1, same_as: null });
            }
            m.reviewed = true;
            return m.chosen;
          });
          return { readings, flagged: flagged() };
        }
        case 'lookalikes':
          return measures.map((_, i) => i).filter((i) => i !== args.measure && measures[i].readings[0].voices.length
            && shape(i) === shape(args.measure) && source(i) !== source(args.measure));
        case 'link': Object.assign(measures[args.measure], { same_as: source(args.to), reviewed: true }); return flagged();
        case 'unlink': Object.assign(measures[args.measure], { same_as: null }); return flagged();
        case 'save_work': window.__saved = structuredClone(window.__kept); return '/work/Smoke.transcribr';
        case 'set_unsaved': window.__unsaved = args.unsaved; return null;
        case 'ask_unsaved': return window.__answer;
        case 'close_window': return null;
        case 'markings': return markings(args.measure);
        case 'set_markings':
          if (args.markings.some((m) => m.kind === 'chord' && !/^[A-GN]/.test(m.text))) throw "part 0, measure 2: it isn't a chord symbol";
          marks[args.measure] = structuredClone(args.markings); return markings(args.measure);
        case 'choose': measures[args.measure].reviewed = true; return flagged();
        default: throw 'not in the smoke test: ' + cmd;
      }
    },
  },
  event: { listen: async (name, f) => { if (name === 'settings') window.__settings = (payload) => f({ payload }); } },
  webviewWindow: { getCurrentWebviewWindow: () => ({ listen: async (name, f) => {
    if (name === 'closing') window.__close = () => f({});
    if (name === 'progress') window.__progress = (payload) => f({ payload });
    if (name === 'menu') window.__menu = (payload) => f({ payload });
  } }) },
  webview: { getCurrentWebview: () => ({ onDragDropEvent: async (f) => {
    window.__drop = (path) => f({ payload: { type: 'drop', paths: [path] } });
  } }) },
};

const wait = (ms) => new Promise((r) => setTimeout(r, ms));
/// Waits for \`ready()\`, up to \`ms\`.
const until = async (ready, ms = 5000) => {
  for (let t = 0; t < ms && !ready(); t += 50) await wait(50);
};
const $ = (sel) => document.querySelector(sel);
const $$ = (sel) => [...document.querySelectorAll(sel)];
const text = (sel) => ($(sel)?.textContent || '').replace(/\\s+/g, ' ').trim();
const failures = [];
const check = (ok, what) => { if (!ok) failures.push(what); };
const button = (sel, label) => $$(sel + ' button').find((b) => b.textContent.trim().startsWith(label) || b.ariaLabel?.startsWith(label));
const key = (k, more = {}) => document.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, ...more }));
const mouse = (target, type, x, y) =>
  target.dispatchEvent(new MouseEvent(type, { bubbles: true, clientX: x, clientY: y, button: 0 }));

(async () => {
  try {
    await until(() => $$('.bar-box').length > 0, 30000);
    await wait(100);

    // The Bars step.
    check(text('#status').includes('8 bars on 2 lines'), 'bars: status ' + text('#status'));
    check($$('.bar-box').length === 8, 'bars: 8 bar boxes, not ' + $$('.bar-box').length);
    check($$('.barline-handle').length === 10, 'bars: 10 barline handles, not ' + $$('.barline-handle').length);
    check($$('#lines li').length === 2, 'bars: 2 lines listed');
    check($$('.bar-box.flagged').length === 1, 'bars: one unsure bar');
    check(!$('#add-line').hidden && !$('#bars-done').hidden && $('#to-export').hidden, 'bars: header buttons');
    const stepAt = () => $$('#steps [aria-current]').map((b) => b.id).join();
    check(stepAt() === 'step-bars' && $('#step-export').disabled, 'steps: in the bars, with no export before the notes: ' + stepAt());

    // A staff given to another part, where who plays changes: a soloist on
    // the first two lines, then two others, the upper one read as the
    // soloist.
    {
      const { setPart, inForce, partCount } = await import('/structure.js');
      const bar = (keys, clefs) => ({ x0: 0, x1: 9, time: null, keys, clefs, multi_rest: null, structure: {}, flags: [] });
      const line = (count, keys, clefs) => ({ page: 0, system: 0, staves: Array.from({ length: count }, (_, k) => [50 * k, 50 * k + 40]), bars: [bar(keys, clefs)] });
      const s = { systems: [
        line(1, [1, -2], ['treble', 'bass']),
        line(1, [3, null], [null, null]),
        line(2, [0, null], ['treble8vb', null]),
        line(2, [null, null], [null, null]),
      ] };
      const parts = () => s.systems.map((l) => l.parts.join('')).join(' ');
      const signs = (i) => { const f = inForce(s, [i, 0]); return JSON.stringify(s.systems[i].parts.map((p) => [f.keys[p], f.clefs[p]])); };
      const upper = '[[0,"treble8vb"],[-2,"bass"]]';
      check(setPart(s, 2, 0, 'new') && parts() === '0 0 12 12', 'parts: a part of its own, on the lines after too: ' + parts());
      check(partCount(s) === 3 && signs(1) === '[[3,"treble"]]' && signs(2) === upper && signs(3) === upper,
        'parts: the staves keep their keys and clefs: ' + signs(1) + signs(2) + signs(3));
      check(s.systems[0].bars[0].keys.join() === '1,0,-2' && s.systems[2].bars[0].keys.every((k) => k === null),
        'parts: the first bar says what each part starts in');
      check(setPart(structuredClone(s), 0, 0, 'new') && !setPart(s, 2, 0, 2), 'parts: two staves of a line are never the same part');
      check(setPart(s, 2, 0, 0) && parts() === '0 0 01 01' && signs(2) === upper && signs(1) === '[[3,"treble"]]',
        'parts: and back, leaving no part without a staff: ' + parts());

      // Names follow the parts, though their numbers change.
      const { partNames, renamePart } = await import('/structure.js');
      const n = structuredClone(s);
      n.players = [{ name: null, instrument: 'Violin' }, { name: 'Alto', instrument: 'Flute' }];
      const called = () => partNames(n).join();
      check(called() === 'Violin,Alto', 'names: given or the instrument: ' + called());
      setPart(n, 2, 0, 'new');
      check(called() === 'Violin,Part 2,Alto', 'names: a new part between them has none: ' + called());
      check(renamePart(n, 1, ' Violin ') && called() === 'Violin 1,Violin 2,Alto', 'names: two alike are numbered: ' + called());
      check(renamePart(n, 2, 'Flute') && n.players[2].name === null && called() === 'Violin 1,Violin 2,Flute', 'names: that of its instrument goes on following it');

      // Lines put together, taken apart and taken out.
      const { group, splitLine, dropStaff, dropLine, canGroup } = await import('/structure.js');
      const own = (system, y, keys, bars = 1) => ({ page: 0, system, staves: [[y, y + 40]],
        bars: Array.from({ length: bars }, (_, j) => ({ ...bar(j ? [null] : keys, j ? [null] : ['treble']), x0: j * 100, x1: j * 100 + 99 })) });
      const g = { systems: [own(0, 0, [2], 2), own(1, 100, [-1], 2), own(2, 300, [2], 2), own(3, 400, [-1], 2)] };
      const all = () => JSON.stringify(g.systems.map((l) => [l.staves.map(([y]) => y), l.parts, l.sources]));
      const keysAt = (i) => { const f = inForce(g, [i, 0]); return g.systems[i].parts.map((p) => f.keys[p]).join(); };
      check(canGroup(g, 0, 1) && group(g, 0, 1) === 0 && all() === '[[[0,100],[0,1],[[0,0],[1,0]]],[[300],[0],null],[[400],[0],null]]',
        'group: two lines are one, their staves different parts: ' + all());
      check(keysAt(0) === '2,-1' && keysAt(1) === '2' && keysAt(2) === '-1' && !g.removed, 'group: all keep their keys: ' + [0, 1, 2].map(keysAt));
      check(group(g, 2, 1) === 1 && all().endsWith('[[300,400],[0,1],[[2,0],[3,0]]]]') && keysAt(1) === '2,-1',
        'group: the next ones like them: ' + all() + keysAt(1));
      splitLine(g, 1, 1);
      check(all().endsWith('[[300],[0],[[2,0]]],[[400],[0],[[3,0]]]]') && keysAt(2) === '-1', 'group: and apart again: ' + all());
      // A bar taken out: its time and its repeat stay with the next one,
      // its ending is shorter, and its columns are noted.
      const { dropBar, endings, setEnding } = await import('/structure.js');
      const d = { systems: [own(0, 0, [2], 4)] };
      const [first, second] = d.systems[0].bars;
      first.time = [4, 4];
      Object.assign(second, { time: [3, 4], structure: { repeat_start: true } });
      d.systems[0].bars[2].structure = { repeat_end: true };
      setEnding(d, 1, '1');
      check(dropBar(d, [0, 1], 1000) && d.systems[0].bars.map((b) => b.x0 + (b.time ? ':' + b.time.join('/') : '')).join() === '0:4/4,200:3/4,300',
        'drop: a bar goes, its time stays: ' + JSON.stringify(d.systems[0].bars));
      check(d.systems[0].bars[1].structure.repeat_start && JSON.stringify(endings(d)) === '[{"from":1,"to":1,"numbers":"1","hook":true}]',
        'drop: and its repeat and ending: ' + JSON.stringify(endings(d)));
      dropBar(d, [0, 0], 1000);
      dropBar(d, [0, 1], 1000);
      check(JSON.stringify(d.systems[0].dropped) === '[[100,199],[0,199],[300,999]]' && inForce(d, [0, 0]).keys.join() === '2' && !dropBar(d, [0, 0], 1000),
        'drop: the first, the last, but not the only one: ' + JSON.stringify(d.systems[0]));
      // Barlines of a staff's own.
      const { moveBarline, columnsOn, join, split } = await import('/structure.js');
      const [one, two] = g.systems[0].bars;
      const cols = () => JSON.stringify([one, two].map((b) => [columnsOn(b, 0), columnsOn(b, 1)]));
      moveBarline(g.systems[0], 0, 'end', 110, 1000, 1);
      check(cols() === '[[[0,99],[0,109]],[[100,199],[110,199]]]' && one.x1 === 99, 'own barlines: on one staff: ' + cols());
      moveBarline(g.systems[0], 0, 'end', 90, 1000);
      check(cols() === '[[[0,89],[0,99]],[[90,199],[100,199]]]', 'own barlines: moved with the others: ' + cols());
      const h = structuredClone(g);
      join(h, [0, 0]);
      check(!h.systems[0].bars[0].columns, 'own barlines: joined, none is left');
      split(h, [0, 0], 100);
      check(h.systems[0].bars.length === 2 && !h.systems[0].bars[1].columns, 'own barlines: a new barline is on all staves');
      splitLine(g, 0, 1);
      check(columnsOn(g.systems[1].bars[0], 0)[1] === 99 && group(g, 0, 1) === 0 && cols() === '[[[0,89],[0,99]],[[90,199],[100,199]]]',
        'own barlines: kept when separated and grouped: ' + cols());
      moveBarline(g.systems[0], 0, 'end', 91, 1000, 1);
      check(!one.columns && !two.columns, 'own barlines: near those of the line, it is one of them again: ' + cols());
      dropStaff(g, 0, 0);
      check(all().startsWith('[[[100],[1],[[1,0]]]') && JSON.stringify(g.removed) === '[[0,0]]' && keysAt(0) === '-1',
        'group: a staff taken out stays out: ' + all() + JSON.stringify(g.removed));
      dropLine(g, 0);
      check(g.systems.length === 2 && JSON.stringify(g.removed) === '[[0,0],[0,1]]' && keysAt(0) === '2', 'group: and a line: ' + JSON.stringify(g.removed));
    }

    check(!window.__unsaved, 'bars: nothing to save yet');

    // What wasn't read is pointed out: a staff of the second line, and a line.
    {
      key('Escape');
      const left = () => (text('#status').match(/^([^·]*) not read · /) ?? [])[1] ?? '';
      const outlines = () => $$('.missed[data-id]').length;
      const at = () => $('.missed.current')?.dataset.id ?? text('#bar-title');
      check(left() === '1 line and 1 staff', 'missed: counted: ' + text('#status'));
      check(outlines() === 2 && text('#legend').includes('Not read'), 'missed: outlined, and in the legend: ' + text('#legend'));
      check($$('#missed li .line').map((b) => b.textContent).join() === 'Page 1, on line 2,Page 1, after line 2', 'missed: listed: ' + text('#missed'));
      check($('#missed').compareDocumentPosition($('#lines')) & Node.DOCUMENT_POSITION_FOLLOWING, 'missed: before the lines');
      const box = $('.missed[data-id="page/100,800"]').getBoundingClientRect();
      const page = $('.page').getBoundingClientRect();
      check(Math.abs((box.top - page.top) / page.height - 782 / 1400) < 0.003 && Math.abs(box.width / page.width - 0.8) < 0.01,
        'missed: the outline is over it: ' + [(box.top - page.top) / page.height, box.width / page.width]);

      // The buttons go through them, with the unsure bars.
      const went = [];
      while (!$('#next').disabled && went.length < 9) {
        $('#next').click();
        went.push(at());
      }
      check(went.join() === 'Bar 3,page/100,570,page/100,800', 'missed: Next goes to each: ' + went);
      check($('#missed li.current')?.textContent.includes('after line 2'), 'missed: and shows it in the panel');
      $('#prev').click();
      $('#prev').click();
      check(at() === 'Bar 3' && $('#prev').disabled, 'missed: and Previous back: ' + at());

      // Going on asks first.
      $('#bars-done').click();
      await until(() => $('#missed-choice').open);
      check(text('#missed-text').startsWith("1 line and 1 staff on the page aren't read"), 'missed: it says so: ' + text('#missed-text'));
      button('#missed-choice', 'Show me').click();
      await wait(50);
      check(at() === 'page/100,570' && !$('#panel-bars-empty').hidden && !__calls.includes('set_structure'), 'missed: it shows the first: ' + at());

      // The staff goes on its line, the other one is a line.
      button('.missed.current', 'Add this staff').click();
      await wait(100);
      check(text('#status').includes('8 bars on 2 lines') && $$('#line-parts .staff-row').length === 2 && left() === '1 line',
        'missed: the staff is on its line: ' + text('#status'));
      $$('#line-parts .remove')[1].click();
      await wait(50);
      check(left() === '1 line and 1 staff', 'missed: it is back without it: ' + text('#status'));
      button('.missed[data-id="page/100,570"]', 'Not music').click();
      window.__findBars = true;
      button('.missed[data-id="page/100,800"]', 'Add this line').click();
      await wait(100);
      window.__findBars = false;
      check(text('#status').startsWith('10 bars on 3 lines') && !left() && !outlines(), 'missed: the line is there: ' + text('#status'));
      // Finding its bars belongs to the same step.
      key('z', { metaKey: true });
      await wait(150);
      check(text('#status').includes('8 bars on 2 lines') && left() === '1 line', 'missed: undone at once: ' + text('#status'));
      key('z', { metaKey: true, shiftKey: true });
      await wait(150);
      check(text('#status').startsWith('10 bars on 3 lines') && !left(), 'missed: and there again: ' + text('#status'));
      $('.bar-box[data-key="2/0"]').click();
      $('#remove-line').click();
      await wait(50);
      check(left() === '1 line' && outlines() === 1, 'missed: and back once removed: ' + text('#status'));

      // A line taken out on purpose isn't one.
      $('.bar-box[data-key="1/0"]').click();
      $('#remove-line').click();
      await wait(50);
      check(text('#status').includes('4 bars on 1 line') && left() === '1 line', 'missed: not one taken out: ' + text('#status'));
      $('#toast .undo').click();
      await wait(50);
      button('#missed li', 'Not music').click();
      check(!left() && !outlines() && !text('#missed') && !text('#legend').includes('Not read'), 'missed: none left: ' + text('#status'));
      key('Escape');
    }
    $('.bar-box[data-key="0/1"]').click();
    await wait(100);
    check(text('#bar-title') === 'Bar 2', 'bars: bar 2 selected, title ' + text('#bar-title'));
    // The only staff can be named too, and has nothing else to choose.
    check(text('#line-parts') === 'Instrument not set' && $$('#line-parts .icon-tools > *').length === 1, 'single: who plays can be set: ' + text('#line-parts'));
    $('#line-parts .rename').click();
    const only = (i) => $$('#line-parts .player-form :is(input, select)')[i];
    only(1).value = 'Trumpet';
    only(1).dispatchEvent(new Event('change'));
    await wait(50);
    only(2).value = 'concert';
    only(2).dispatchEvent(new Event('change'));
    await wait(50);
    only(0).value = 'Lead';
    button('.player-form', 'Done').click();
    await wait(50);
    const lead = window.__kept.structure.players[0];
    check(lead.name === 'Lead' && lead.instrument === 'Trumpet' && lead.transposition === 'concert', 'single: kept with the bars: ' + JSON.stringify(lead));
    check(text('#line-parts') === 'Lead', 'single: and listed: ' + text('#line-parts'));
    $('#line-parts .rename').click();
    for (const i of [2, 1]) {
      only(i).value = '';
      only(i).dispatchEvent(new Event('change'));
      await wait(50);
    }
    only(0).value = '';
    button('.player-form', 'Done').click();
    await wait(50);
    check(text('#line-parts') === 'Instrument not set', 'single: nothing known again: ' + text('#line-parts'));
    check($$('#barline-after button').length === 6, 'bars: six barline choices');
    check($('#bar-crop').width > 0, 'bars: the crop is drawn');
    button('#barline-after', 'End + start').click();
    await wait(100);
    check($$('.mark.repeat_both').length === 1, 'bars: an end + start repeat is marked');

    // Endings: a first one goes to the repeat, the next one starts after it.
    const brackets = () => $$('.bar-box .ending').map((e) => e.closest('.box').dataset.key + ' ' + e.textContent + (e.classList.contains('hook') ? ']' : '')).join(', ');
    const ending = async (label) => { button('#ending', label).click(); await wait(50); };
    $('.bar-box[data-key="0/0"]').click();
    await wait(50);
    check(button('#ending', 'None').classList.contains('on'), 'bars: no ending to begin with');
    await ending('4.');
    check(brackets() === '0/0 4., 0/1 ]', 'bars: an ending goes to the repeat: ' + brackets());
    await ending('1.');
    check(brackets() === '0/0 1., 0/1 ]', 'bars: its number is put right: ' + brackets());
    $('.bar-box[data-key="0/2"]').click();
    await wait(50);
    await ending('2.');
    check(brackets() === '0/0 1., 0/1 ], 0/2 2.', 'bars: the second ending: ' + brackets());
    $('#ending select').value = '4';
    $('#ending select').dispatchEvent(new Event('change'));
    await wait(50);
    check(brackets() === '0/0 1., 0/1 ], 0/2 2., 0/3 , 1/0 ', 'bars: made longer, over the line break: ' + brackets());
    $('.bar-box[data-key="0/3"]').click();
    await wait(50);
    await ending('Start 3.');
    check(brackets() === '0/0 1., 0/1 ], 0/2 2.], 0/3 3., 1/0 ', 'bars: another starts inside it: ' + brackets());
    $('#ending input[type=text]').value = '3-4';
    $('#ending input[type=text]').dispatchEvent(new Event('change'));
    await wait(50);
    check(brackets().includes('0/3 3. 4.'), 'bars: several numbers: ' + brackets());
    for (const j of [3, 2, 0]) {
      $('.bar-box[data-key="0/' + j + '"]').click();
      await wait(50);
      await ending('None');
    }
    check(brackets() === '', 'bars: all endings removed: ' + brackets());
    $('.bar-box[data-key="0/1"]').click();
    await wait(50);

    // The time and key: where they're set, by the bar's number.
    const signs = () => $$('.bar-number .signatures').map((s) => s.closest('.box').dataset.key + ' ' + s.textContent).join(', ');
    const set = (sel, value) => { $(sel).value = value; $(sel).dispatchEvent(new Event('change')); };
    check(signs() === '0/0 4/4 ♮', 'bars: only bar 1 states its signatures: ' + signs());
    // A tile opens a menu of pictures.
    const pickSign = (sel, value) => { $(sel).click(); $('.picture-menu [data-value="' + value + '"]').click(); };
    $('#bar-signatures .key').click();
    check($$('.picture-menu .choice svg').length === 15 && $$('.picture-menu .choice').length === 16,
      'bars: the key menu shows 15 keys and no change: ' + $$('.picture-menu .choice').length);
    document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    check(!$('.picture-menu') && text('#bar-title') === 'Bar 2', 'bars: Escape closes only the menu');
    pickSign('#bar-signatures .time', '3/4');
    pickSign('#bar-signatures .key', '-2');
    await wait(50);
    check(signs() === '0/0 4/4 ♮, 0/1 3/4 2♭', 'bars: bar 2 set to 3/4 and 2 flats: ' + signs());
    $('#bar-signatures .time').click();
    set('.picture-menu input', '11/8');
    await wait(50);
    check($('#bar-signatures .time').dataset.value === '11/8', 'bars: 11/8 taken, not ' + $('#bar-signatures .time').dataset.value);
    // Their crosses take them away again.
    const cross = (sel) => $(sel).parentElement.querySelector('.signature-clear');
    check(!cross('#bar-signatures .clef'), 'bars: no cross where nothing is set');
    cross('#bar-signatures .time').click();
    cross('#bar-signatures .key').click();
    check(!$('.picture-menu') && !$('#bar-signatures .signature-clear') && $('#bar-signatures .time').dataset.value === '',
      'bars: the crosses set no change, with no menu');
    await wait(50);
    check(signs() === '0/0 4/4 ♮', 'bars: back to no change: ' + signs());
    // The clef: none was read here, so the first bar says so.
    check($('#bar-signatures .clef').ariaLabel === 'Clef: No change (treble, not read)',
      'bars: the clef in force is shown: ' + $('#bar-signatures .clef').ariaLabel);
    pickSign('#bar-signatures .clef', 'bass');
    await wait(50);
    check(signs() === '0/0 4/4 ♮, 0/1 𝄢', 'bars: bar 2 set to bass clef: ' + signs());
    pickSign('#bar-signatures .clef', '');
    await wait(50);
    check(signs() === '0/0 4/4 ♮', 'bars: and back: ' + signs());

    // Drag the barline after bar 2 to the right.
    const handle = $('.barline-handle[data-key="0/1"][data-edge="end"]');
    const before = $('.bar-box[data-key="0/1"]').style.width;
    const r = handle.getBoundingClientRect();
    mouse(handle, 'mousedown', r.x + 5, r.y + 5);
    mouse(document, 'mousemove', r.x + 40, r.y + 5);
    mouse(document, 'mouseup', r.x + 40, r.y + 5);
    await wait(100);
    check($('.bar-box[data-key="0/1"]').style.width !== before, 'bars: dragging a barline moves it');

    // Drag the first line's bottom down: it gets taller, its top staying.
    const line = () => $('.bar-box[data-key="0/0"]').style;
    const [top, height] = [parseFloat(line().top), parseFloat(line().height)];
    check($$('.line-handle').length === 4, 'bars: a handle over and under each line, not ' + $$('.line-handle').length);
    const drag = (handle, by) => {
      const h = handle.getBoundingClientRect();
      const [x, y] = [h.x + h.width * 0.9, h.y + h.height / 2];
      mouse(handle, 'mousedown', x, y);
      if (by) mouse(document, 'mousemove', x, y + by);
      mouse(document, 'mouseup', x, y + by);
    };
    drag($('.line-handle.bottom[data-line="0"]'), 30);
    await wait(100);
    check(parseFloat(line().height) > height * 1.2 && Math.abs(parseFloat(line().top) - top) < 0.2,
      'bars: dragging the bottom of a line makes it taller: ' + line().top + ' ' + line().height);
    drag($('.line-handle.top[data-line="0"]'), 20);
    await wait(100);
    check(parseFloat(line().top) > top + 0.5, 'bars: dragging its top moves that: ' + line().top);
    drag($('.line-handle.bottom[data-line="0"]'), 0);
    await wait(100);
    check(text('#bar-title') === 'Bar 4', 'bars: a click on the edge is on the bar there: ' + text('#bar-title'));
    $('.bar-box[data-key="0/1"]').click();

    $('#bar-join-next').click();
    await wait(100);
    check($$('.bar-box').length === 7, 'bars: joining leaves 7 bars');

    // Add a barline back, in the middle of bar 2.
    key('b');
    await wait(50);
    check($$('.bar-box.splitting').length === 1, 'bars: B waits for a click in the bar');
    const box = $('.bar-box[data-key="0/1"]').getBoundingClientRect();
    mouse($('.bar-box[data-key="0/1"]'), 'click', box.x + box.width / 2, box.y + 5);
    await wait(100);
    check($$('.bar-box').length === 8, 'bars: adding a barline makes 8 bars again');

    // Draw in a missed line below the others.
    $('#add-line').click();
    await wait(50);
    const page = $('.page').getBoundingClientRect();
    const at = (fx, fy) => [page.x + fx * page.width, page.y + fy * page.height];
    mouse($('.page img'), 'mousedown', ...at(0.1, 0.6));
    mouse(document, 'mousemove', ...at(0.9, 0.63));
    mouse(document, 'mouseup', ...at(0.9, 0.63));
    await wait(100);
    check(text('#status').startsWith('9 bars on 3 lines'), 'bars: after drawing, ' + text('#status'));
    check(!$('#remove-line').hidden, 'bars: a drawn line can be removed');
    $('#remove-line').click();
    await wait(100);
    check(text('#status').startsWith('8 bars on 2 lines'), 'bars: after removing it, ' + text('#status'));

    // The bars found there take its place, with their signatures.
    window.__findBars = true;
    key('l');
    await wait(50);
    mouse($('.page img'), 'mousedown', ...at(0.1, 0.6));
    mouse(document, 'mousemove', ...at(0.9, 0.63));
    mouse(document, 'mouseup', ...at(0.9, 0.63));
    await wait(100);
    window.__findBars = false;
    check(text('#status').startsWith('10 bars on 3 lines'), 'bars: with the bars found, ' + text('#status'));
    check(signs().includes('3/4') && $('#rereading').hidden, 'bars: and their time: ' + signs());
    $('#remove-line').click();
    await wait(100);

    // Or click on it: as wide as the others, on its staff lines.
    const click = async (y) => {
      key('l');
      await wait(50);
      const now = $('.page').getBoundingClientRect();
      const spot = [now.x + 0.3 * now.width, now.y + (y / 1400) * now.height];
      mouse($('.page img'), 'mousedown', ...spot);
      mouse(document, 'mouseup', ...spot);
      await wait(100);
    };
    await click(812);
    check(text('#status').startsWith('9 bars on 3 lines'), 'bars: after a click on the missed line, ' + text('#status'));
    const placed = $('.bar-box[data-key="2/0"]').style;
    const like = $('.bar-box[data-key="1/0"]').style;
    check(placed.left === like.left && placed.height === like.height,
      'bars: it is like the others: ' + [placed.left, placed.height] + ' and ' + [like.left, like.height]);
    check(Math.abs(parseFloat(placed.top) - parseFloat(like.top) - 300 / 14) < 0.05,
      'bars: on its staff lines: ' + placed.top + ', the one above ' + like.top);
    $('#remove-line').click();
    await wait(100);
    await click(520);
    check(text('#status').startsWith('8 bars on 2 lines') && text('#toast').includes('no room'),
      'bars: a click on a line there adds none: ' + text('#toast'));
    // A line above the first takes over its time and key.
    key('Escape');
    await click(100);
    check(text('#bar-title') === 'Bar 1' && signs() === '0/0 4/4 ♮', 'bars: a new first line states the signatures: ' + signs());
    pickSign('#bar-signatures .key', '-3');
    await wait(50);
    $('#remove-line').click();
    await wait(100);
    check(signs() === '0/0 4/4 3♭', 'bars: removed, the next one does: ' + signs());
    $('.bar-box[data-key="0/0"]').click();
    await wait(50);
    pickSign('#bar-signatures .key', '0');
    await wait(50);
    check($('#bar-signatures .key').ariaLabel.startsWith('Key: No sharps or flats') && $$('#bar-signatures .signature svg').length === 3,
      'bars: the first bar shows its three signatures: ' + $('#bar-signatures .key').ariaLabel);
    key('l');
    key('l');
    await wait(50);

    // Saving sends the bars as they are now, checked or not.
    $('.bar-box[data-key="1/2"]').click();
    check(window.__unsaved === true, 'bars: changed bars are unsaved');
    $('#save-work').click();
    await wait(100);
    check(window.__saved?.structure.systems[0].bars[2].flags.length === 0, 'bars: the bars as changed are saved');
    check(JSON.stringify(window.__saved?.place) === '{"step":"bars","selected":[1,2]}',
      'bars: the place is saved: ' + JSON.stringify(window.__saved?.place));
    check(window.__unsaved === false, 'bars: once saved, nothing is unsaved');
    check(text('#toast').startsWith('Saved Smoke.transcribr'), 'bars: saving says so: ' + text('#toast'));

    $('#bars-done').click();
    await until(() => text('#measure-title') && $$('.box.lookalike').length > 0);

    // The notes step, on the bar to check (bar 4).
    check(__calls.includes('set_structure'), 'notes: the bars were sent');
    check(__staves[0][0][1] !== 240 && __staves[1][0][1] === 540, 'notes: with the new height: ' + JSON.stringify(__staves));
    check(text('#measure-title') === 'Bar 4', 'notes: bar 4 to check, title ' + text('#measure-title'));
    check($('#crop').width > 0, 'notes: the crop is drawn');
    check($$('#readings li').length === 2, 'notes: two readings listed');
    await until(() => $$('#readings svg').length > 0 || /Couldn't draw/.test(text('#readings')), 30000);
    check($$('#readings svg').length > 0, 'notes: readings drawn as notation: ' + text('#readings'));
    const first = $('#readings svg');
    check(first?.querySelectorAll('g.measure').length === 1 && first?.querySelectorAll('g.tie').length === 2,
      'notes: a choice shows its bar only, with the ties in and out');
    check(first?.querySelectorAll('g.accid use').length === 1, 'notes: and its accidental');
    check(text('#same-body').includes('Looks similar'), 'notes: lookalikes offered: ' + text('#same-body'));
    // Bars 1, 3 and 6, and 5, which follows 1.
    check($$('.box.lookalike').length === 4, 'notes: 4 lookalikes highlighted, not ' + $$('.box.lookalike').length);

    // The score over the scan.
    {
      const over = () => ['--scan', '--rendered'].map((v) => $('#pages').style.getPropertyValue(v)).join();
      const bars = () => $$('.rendering > :not(.heading, .systems, .endings)');
      check(!$('#blend').hidden && over() === '1,1', 'rendered: compared with the scan from the start: ' + over());
      key('r');
      check(over() === '0,1' && $('#pages').classList.contains('only-rendered'), 'rendered: R shows the score alone: ' + over());
      await until(() => bars().length === 8, 10000);
      check(bars().length === 8, 'rendered: 8 bars drawn, not ' + bars().length);
      check(bars().filter((g) => g.textContent === "Couldn't draw this bar").length === 1, 'rendered: a bar that fails says so');
      // Each on its bar: the staff's lines from edge to edge, top and bottom.
      const drawn = bars().filter((g) => g.querySelector('.staff'));
      const { left, top, width } = $('.page').getBoundingClientRect();
      const px = width / 1000;
      const off = drawn.map((g) => {
        const lines = [...g.lastElementChild.querySelectorAll('.staff > path')].slice(0, 5).map((l) => l.getBoundingClientRect());
        const [first, last] = [lines[0], lines[4]];
        const far = (b) => Math.hypot(left + b.x0 * px - first.left, top + b.y0 * px - first.top);
        const { x0, x1, y0, y1 } = measures.map((m) => m.location.bounds).sort((a, b) => far(a) - far(b))[0];
        const middle = (r) => (r.top + r.bottom) / 2;
        return Math.max(...[
          first.left - left - x0 * px,
          first.right - left - (x1 + 1) * px,
          middle(first) - top - y0 * px,
          middle(last) - top - y1 * px,
        ].map(Math.abs));
      });
      check(drawn.length === 7 && Math.max(...off) < 1.5, 'rendered: bars on the scanned ones, off by ' + off.map((o) => o.toFixed(1)));
      // Verovio leaves out falls and scoops: they are drawn at their note,
      // in every other bar.
      const place = (el) => el.getBoundingClientRect();
      const slid = drawn.map((g) => ['.slide.scoop', '.accid use', '.notehead use', '.slide.falloff']
        .map((sel) => g.querySelector('.note:has(.slide) ' + sel))).filter((els) => els.every(Boolean));
      check(slid.length === 3 && slid.every(([scoop, sharp, head, fall]) => place(scoop).right <= place(sharp).left + 1
        && place(fall).left >= place(head).right - 1), 'rendered: a scoop before the accidental, a fall after the note: ' + slid.length);
      check(drawn.filter((g) => g.querySelector('.clef use')).length === 2, 'rendered: a clef at the start of each line only');
      // The page's staff goes on to the left of bar 5, as before an
      // opening repeat: its clef is there.
      const [head, bar] = drawn.find((g) => g.childElementCount === 2)?.children ?? [];
      check(head?.querySelector('.clef use') && !head.querySelector('.note') && bar.querySelector('.note') && !bar.querySelector('.clef use'),
        'rendered: a clef left of its bar');
      const rest = drawn.find((g) => g.querySelector('.multiRest'));
      check(rest?.textContent.includes('Solo') && !rest.querySelector('.mRest'), 'rendered: a multi-bar rest with its text');
      // Bars 1 to 4 and 5 to 6 are tied together, each tie one curve over
      // the barline. Open: into bars 1 and 5, out of 4, and out of 6, to
      // a rest.
      const ties = [...document.querySelectorAll('.rendering g.tie > path')].filter((t) => t.getAttribute('display') !== 'none')
        .map((t) => t.getBoundingClientRect());
      const crossing = ties.filter((t) => [1, 2, 3, 5].some((i) => {
        const { x0, y0 } = measures[i].location.bounds;
        return Math.abs(t.top - top - (y0 + 20) * px) < 40 * px && t.left < left + x0 * px - 5 * px && t.right > left + x0 * px + 5 * px;
      }));
      check(ties.length === 8 && crossing.length === 4,
        'rendered: a tie over a barline is one curve: ' + crossing.length + ' over barlines, ' + ties.length + ' in all');
      const heading = $$('.rendering > .heading > text');
      check(heading.map((t) => t.textContent).join() === 'Smoke,Trombone,Music by A. Bee', 'rendered: the heading: ' + heading.map((t) => t.textContent));
      const fits = heading.every((t, i) => {
        const [is, box] = [t.getBBox(), opened.session.heading.lines[i]];
        return is.x >= box.x0 - 2 && is.x + is.width <= box.x1 + 2 && is.y < box.y1 && is.y + is.height > box.y0 && is.height > 10;
      });
      check(fits, 'rendered: the heading is where it is printed');
      $('#blend-amount').value = 50;
      $('#blend-amount').dispatchEvent(new Event('input'));
      check(over() === '1,1' && !$('#pages').classList.contains('only-rendered'), 'rendered: both in the middle: ' + over());
      $('#blend-scan').click();
      check(over() === '1,0', 'rendered: back to the scan');
    }

    const chip = button('#same-body .same-row', '3');
    chip.dispatchEvent(new MouseEvent('mouseenter'));
    check($('.box[data-key="0/2"]').classList.contains('hovered'), 'notes: hovering a chip highlights its bar');
    chip.dispatchEvent(new MouseEvent('mouseleave'));
    check(!$('.box[data-key="0/2"]').classList.contains('hovered'), 'notes: and stops');
    // One out of view is scrolled to for as long.
    const pages = $('#pages');
    pages.style.scrollBehavior = 'auto';
    // Selecting the bar may still be scrolling the page. A jump during that
    // ends a little off from where it first says it is.
    const still = async () => {
      let [at, since] = [pages.scrollTop, 0];
      await until(() => {
        since = pages.scrollTop === at ? since + 1 : 0;
        at = pages.scrollTop;
        return since > 5;
      });
    };
    await still();
    pages.scrollTo({ top: pages.scrollHeight, behavior: 'instant' });
    await still();
    const scrolled = pages.scrollTop;
    const inView = () => {
      const [box, view] = [$('.box[data-key="0/2"]'), pages].map((e) => e.getBoundingClientRect());
      return box.top >= view.top && box.bottom <= view.bottom;
    };
    check(scrolled > 0 && !inView(), 'notes: bar 3 is scrolled out of view');
    chip.dispatchEvent(new MouseEvent('mouseenter'));
    await until(inView, 3000);
    check(inView(), 'notes: hovering its chip scrolls to it');
    chip.dispatchEvent(new MouseEvent('mouseleave'));
    await until(() => Math.abs(pages.scrollTop - scrolled) < 2, 3000);
    check(Math.abs(pages.scrollTop - scrolled) < 2, 'notes: and back: ' + pages.scrollTop + ', not ' + scrolled);
    const auto = $('.box[data-key="0/4"]');
    check(auto.title === 'Bar 5: plays the same as bar 1 (linked automatically), looks like bar 4',
      'notes: bar 5 says why it is highlighted: ' + auto.title);
    const unrelated = $('.box[data-key="0/7"]');
    check(!unrelated.classList.contains('linked') && !unrelated.querySelector('.relation'),
      'notes: the link of bar 8, unrelated, is not highlighted');
    const legend = () => $$('#legend .swatch').map((l) => l.className.replace('swatch ', '')).join(' ');
    check(legend() === 'flagged current lookalike', 'notes: the legend explains the highlights there are: ' + legend());
    const numbers = $$('.box .bar-number').map((n) => n.textContent).join(' ');
    check(numbers === '1 3 4 5 6', 'notes: the related bars are numbered, not: ' + numbers);

    button('#same-body', 'Link all').click();
    await wait(200);
    check($$('.box.linked').length === 4, 'notes: after Link all, 4 linked bars, not ' + $$('.box.linked').length);
    check(text('#same-body').includes('Plays the same'), 'notes: the bar lists its followers');
    check($$('.box .relation').every((n) => n.textContent === 'same'), 'notes: they say so on the page');
    check(legend().endsWith('current linked'), 'notes: the legend follows: ' + legend());

    // S and A pick bars on the page; the buttons show the keys.
    const picks = () => $$('#same-body [data-pick]')
      .map((b) => b.querySelector('kbd').textContent + (b.classList.contains('on') ? ' on' : '')).join(', ');
    check(picks() === 'S, A', 'notes: the buttons show their keys: ' + picks());
    key('a');
    check(!$('#pick-hint').hidden && picks() === 'S, A on', 'notes: A adds bars: ' + picks());
    key('S');
    check(!$('#pick-hint').hidden && picks() === 'S on, A', 'notes: S picks what it is the same as: ' + picks());
    key('s');
    check($('#pick-hint').hidden && picks() === 'S, A', 'notes: S again stops: ' + picks());

    $('.box[data-key="0/2"]').click();
    await wait(200);
    check(text('#same-body').startsWith('Plays the same as bar 4'), 'notes: a linked bar says so: ' + text('#same-body'));
    check($('#choose').hidden, 'notes: a linked bar has no readings to pick');
    button('#same-body', 'Unlink').click();
    await wait(200);
    check(!$('#choose').hidden && $$('#readings li').length === 2, 'notes: unlinked, its readings are back');

    // Its key can be set here too: the notes are read again, and it
    // stays on the bar.
    const sent = __calls.filter((c) => c === 'set_structure').length;
    check($('#measure-signatures .key').dataset.value === '', 'notes: bar 3 has no key change');
    $('#save-work').click();
    await wait(100);
    check(window.__unsaved === false, 'notes: saved before the key change');
    pickSign('#measure-signatures .key', '1');
    await wait(300);
    check(window.__unsaved === true, 'notes: a key change is unsaved');
    check(__calls.filter((c) => c === 'set_structure').length === sent + 1, 'notes: a key change is sent');
    check(text('#measure-title') === 'Bar 3', 'notes: it stays on bar 3, not ' + text('#measure-title'));
    check($('#measure-signatures .key').dataset.value === '1', 'notes: bar 3 shows its key');
    pickSign('#measure-signatures .key', '');
    await wait(300);

    // Dynamics and text: added, changed and removed in the bar.
    const saved = () => JSON.stringify(marks[2].map(({ kind, text, offset, below, to_measure, to }) =>
      [kind, text, offset.num + '/' + offset.den, below, to_measure, to && to.num + '/' + to.den].filter((x) => x !== undefined)));
    const markingSaves = (n) => __calls.filter((c) => c === 'set_markings').length === n;
    check($$('.marker').length === 0, 'notes: bar 3 has no dynamics yet');
    $('#save-work').click();
    await wait(100);
    check(window.__unsaved === false, 'notes: saved before the dynamics');
    $('#markings').open = true;
    const tool = (title) => $('.mark-tool[data-tool="' + title + '"]').click();
    /// The strip's place for a beat, on the screen.
    const beat = (n) => {
      const strip = $('.strip').getBoundingClientRect();
      return [strip.x + strip.width * (0.04 + 0.92 * (n - 1) / 4), strip.y + strip.height / 2];
    };
    mouse($('.strip'), 'mousedown', ...beat(2));
    tool('mf');
    await wait(200);
    check(window.__unsaved === true, 'notes: a new dynamic is unsaved');
    check(saved() === '[["dynamic","mf","1/4",true]]', 'notes: mf on beat 2, not ' + saved());
    // It stays picked, and another changes it. Nothing moves or goes blank
    // meanwhile, and the button clicked stays.
    await until(() => $$('#readings .notation > svg').length === $$('#readings .notation').length, 60000);
    const ffTool = $('.mark-tool[data-tool="ff"]');
    const spot = ffTool.getBoundingClientRect().y;
    let steady = true;
    let redrawn = 0;
    const watch = new MutationObserver(() => {
      redrawn++;
      if (!$$('#readings .notation').every((n) => n.querySelector('svg')) || ffTool.getBoundingClientRect().y !== spot) steady = false;
    });
    watch.observe($('#panel-measure') ?? document.body, { childList: true, subtree: true });
    let tools = 0;
    const watchTools = new MutationObserver(() => tools++);
    watchTools.observe($('#marking-tools'), { childList: true, subtree: true });
    tool('ff');
    await wait(600);
    watch.disconnect();
    watchTools.disconnect();
    check(redrawn > 0 && steady, 'notes: the previews and buttons stay put when a dynamic changes');
    check(tools === 0 && ffTool.isConnected, 'notes: the buttons are not made again');
    check(saved() === '[["dynamic","ff","1/4",true]]', 'notes: then ff, not ' + saved());
    check(text('.marking .at') === 'beat 2' && $('.strip .marker.on'), 'notes: it says beat 2: ' + text('.marking'));
    check(text('#markings-summary') === 'ff', 'notes: folded, it says what there is: ' + text('#markings-summary'));
    // Clicked again, it goes; Backspace removes one just added too.
    const isOn = (title) => $('.mark-tool[data-tool="' + title + '"]').classList.contains('on');
    check(isOn('ff'), 'notes: the button of what is there is on');
    tool('ff');
    await wait(200);
    check(saved() === '[]' && !isOn('ff'), 'notes: ff again removes it: ' + saved());
    tool('ff');
    await wait(200);
    check(document.activeElement.matches('.strip .marker.on'), 'notes: keys go to the one added');
    key('Backspace');
    await wait(200);
    check(saved() === '[]', 'notes: Backspace removes one just added: ' + saved());
    // A tempo and a text come back as they were.
    tool('Tempo');
    await wait(200);
    set('.marking.of-tempo input', '96');
    await wait(200);
    tool('Tempo');
    await wait(200);
    check(saved() === '[]', 'notes: Tempo again removes it: ' + saved());
    tool('Tempo');
    await wait(200);
    check(marks[2][0]?.per_minute === 96, 'notes: and once more brings it back: ' + JSON.stringify(marks[2]));
    tool('Tempo');
    await wait(200);
    for (const name of ['Text', 'Rehearsal mark']) {
      tool(name);
      await wait(100);
      set('.marking input', 'B2');
      await wait(200);
      tool(name);
      await wait(200);
      check(saved() === '[]', 'notes: ' + name + ' again removes it: ' + saved());
      tool(name);
      await wait(200);
      check(marks[2][0]?.text === 'B2', 'notes: and once more brings it back: ' + saved());
      set('.marking input', '');
      await wait(200);
      check(saved() === '[]', 'notes: a cleared ' + name + ' goes: ' + saved());
    }
    // Chord symbols: typed, on to the next beat with a space, put together
    // from buttons, and refused if they aren't any.
    const field = () => $('.marking.of-chord input');
    const type = (value, k) => {
      set('.marking.of-chord input', value);
      field().dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true }));
    };
    mouse($('.strip'), 'mousedown', ...beat(1));
    tool('Chord');
    await wait(100);
    check(document.activeElement === field(), 'notes: a new chord can be typed at once');
    type('bbm7b5/ab', ' ');
    await wait(200);
    check(document.activeElement === field() && text('.marking .at') === 'beat 2', 'notes: space goes on to beat 2: ' + text('.marking'));
    type('xyz', ' ');
    await wait(200);
    check(field().value === 'xyz' && text('.marking .at') === 'beat 2' && field().classList.contains('refused'),
      'notes: what is no chord can be put right: ' + field().value);
    check(saved() === '[["chord","B♭m7♭5/A♭","0/1",false]]', 'notes: the chord as printed: ' + saved());
    set('.marking.of-chord input', 'F');
    await wait(200);
    const press = async (title) => { $('.marking .mark-tool[title="' + title + '"]').click(); await wait(200); };
    await press('Sharp');
    await press('Minor seventh');
    await press('Root G');
    check(saved().includes('["chord","G♯m7","1/4",false]'), 'notes: a chord by its buttons: ' + saved());
    tool('Chord');
    await wait(200);
    check(!saved().includes('G♯m7'), 'notes: Chord again removes it: ' + saved());
    tool('Chord');
    await wait(200);
    check(saved().includes('["chord","G♯m7","1/4",false]'), 'notes: and brings it back: ' + saved());
    key('Backspace');
    await wait(200);
    mouse($('.strip'), 'mousedown', ...beat(1));
    tool('Chord');
    await wait(200);
    check(saved() === '[]', 'notes: no chords left: ' + saved());
    // One with nothing written yet just goes.
    $('.box[data-key="0/1"]').click();
    await wait(200);
    $('.box[data-key="0/2"]').click();
    await wait(200);
    mouse($('.strip'), 'mousedown', ...beat(2));
    tool('ff');
    await wait(200);
    // Dragged a beat back and above the staff.
    const mark = $('.strip .marker').getBoundingClientRect();
    const by = beat(1)[0] - beat(2)[0];
    mouse($('.strip .marker'), 'mousedown', mark.x + 4, mark.y + 4);
    mouse(document, 'mousemove', mark.x + 4 + by, $('.strip').getBoundingClientRect().y + 5);
    mouse(document, 'mouseup', mark.x + 4 + by, $('.strip').getBoundingClientRect().y + 5);
    await wait(200);
    check(saved() === '[["dynamic","ff","0/1",false]]', 'notes: dragged to beat 1, above: ' + saved());
    const sends = __calls.filter((c) => c === 'set_markings').length;
    mouse($('.strip'), 'mousedown', ...beat(1));
    tool('Text');
    await wait(200);
    check(markingSaves(sends), 'notes: a text with nothing in it is not sent');
    check(document.activeElement === $('.marking.of-words input'), 'notes: a new text can be typed at once');
    set('.marking.of-words input', 'Solo');
    await wait(200);
    tool('Crescendo');
    await wait(200);
    set('.marking.of-hairpin select[title="Bar it ends in"]', '3');
    await wait(200);
    check(saved().includes('["hairpin","0/1",true,3,"1/1"]') && saved().includes('["words","Solo","0/1",false]'),
      'notes: text and a hairpin to the end of bar 4, not ' + saved());
    check($('.marking.of-hairpin select[title^="Where it ends"]').selectedOptions[0].textContent === 'the end', 'notes: it ends at the end');
    check(text('.strip .on-to') === '→ 4', 'notes: the strip says where it goes on to: ' + text('.strip .on-to'));
    $('.strip .of-dynamic').dispatchEvent(new KeyboardEvent('keydown', { key: 'Backspace', bubbles: true }));
    await wait(200);
    const words = $('.strip .of-words');
    mouse(words, 'mousedown', 5, 5);
    mouse(document, 'mouseup', 5, 5);
    await wait(100);
    set('.marking.of-words input', '');
    await wait(200);
    check(!saved().includes('dynamic') && !saved().includes('words'), 'notes: removed, and a cleared text goes too: ' + saved());
    $('.box[data-key="0/1"]').click();
    await wait(200);
    check(text('#markings').includes('runs into this bar from bar 1'), 'notes: bar 2 names the hairpin into it: ' + text('#markings'));
    $('.box[data-key="0/2"]').click();
    await wait(200);

    // A slur: over the bar's notes, then on to one in another bar.
    mouse($('.strip'), 'mousedown', ...beat(1));
    const slurs = () => JSON.stringify(marks[2].filter((m) => m.kind === 'slur').map((m) => [m.offset, m.to_measure, m.to].map((x) => x.den ? x.num + '/' + x.den : x)));
    tool('Slur');
    await wait(200);
    check(slurs() === '[["0/1",2,"3/4"]]', 'notes: a slur over the bar: ' + slurs());
    set('.marking.of-slur select[title="Bar it ends in"]', '3');
    await wait(200);
    set('.marking.of-slur select[title^="Note it ends"]', '1/4');
    await wait(200);
    check(slurs() === '[["0/1",3,"1/4"]]', 'notes: a slur to a note in the next bar: ' + slurs());
    $('.box[data-key="0/3"]').click();
    await wait(200);
    check(text('#markings').includes('A slur runs into this bar from bar 3'), 'notes: bar 4 names the slur into it: ' + text('#markings'));
    $('.box[data-key="0/2"]').click();
    await wait(200);
    mouse($('.strip'), 'mousedown', ...beat(1));
    tool('Slur');
    await wait(200);
    check(slurs() === '[]', 'notes: Slur again removes it: ' + slurs());
    // From the last note, to the next bar's first.
    mouse($('.strip'), 'mousedown', ...beat(4));
    tool('Slur');
    await wait(200);
    check(slurs() === '[["3/4",3,"0/1"]]', 'notes: a slur over the barline: ' + slurs());
    key('Backspace');
    await wait(200);
    check(slurs() === '[]', 'notes: Backspace removes it: ' + slurs());

    // Lyrics: typed note after note, on into the next bar, and in verses.
    const lyrics = (i) => JSON.stringify(marks[i].filter((m) => m.kind === 'lyric').map((m) =>
      [m.verse, m.offset.num + '/' + m.offset.den, m.text + { space: '', hyphen: '-', extender: '_' }[m.then]]));
    const syllable = () => $('.marking.of-lyric input');
    const sing = async (value, by) => {
      syllable().focus();
      syllable().value = value;
      syllable().dispatchEvent(new Event('change'));
      syllable().dispatchEvent(new KeyboardEvent('keydown', { key: by, bubbles: true, cancelable: true }));
      await wait(250);
    };
    mouse($('.strip'), 'mousedown', ...beat(3));
    tool('Lyrics');
    await wait(100);
    check(document.activeElement === syllable() && text('.marking .at') === 'beat 3', 'notes: a syllable can be typed at once');
    await sing('Glo', '-');
    check(document.activeElement === syllable() && text('.marking .at') === 'beat 4', 'notes: a hyphen goes on to beat 4: ' + text('.marking'));
    await sing('ri', '-');
    await wait(200);
    check($('.box[data-key="0/3"]').classList.contains('current') || text('#measure-title') === 'Bar 4', 'notes: then to the next bar: ' + text('#measure-title'));
    check(document.activeElement === syllable() && text('.marking .at') === 'beat 1', 'notes: to its first note: ' + text('.marking'));
    await sing('a', '_');
    await sing('', ' ');
    await sing('in', ' ');
    check(lyrics(2) === '[[1,"1/2","Glo-"],[1,"3/4","ri-"]]' && lyrics(3) === '[[1,"0/1","a_"],[1,"1/2","in"]]',
      'notes: lyrics over two bars: ' + lyrics(2) + lyrics(3));
    check(text('#markings-summary').includes('a in'), 'notes: folded, it says the lyrics: ' + text('#markings-summary'));
    $('.box[data-key="0/2"]').click();
    await wait(200);
    // Going over them with the space bar leaves them.
    mouse($('.strip'), 'mousedown', ...beat(3));
    const sung = $('.strip .of-lyric');
    mouse(sung, 'mousedown', 5, 5);
    mouse(document, 'mouseup', 5, 5);
    await wait(100);
    const lyricsSent = __calls.filter((c) => c === 'set_markings').length;
    syllable().focus();
    syllable().dispatchEvent(new KeyboardEvent('keydown', { key: ' ', bubbles: true, cancelable: true }));
    await wait(200);
    check(markingSaves(lyricsSent) && lyrics(2).includes('Glo-') && syllable().value === 'ri', 'notes: space over what is there leaves it: ' + lyrics(2));
    // A second verse, on the same note.
    set('.marking.of-lyric select', '2');
    await wait(200);
    check(document.activeElement === syllable() && syllable().value === '' && text('.marking .at') === 'beat 4', 'notes: the second verse is empty there');
    set('.marking.of-lyric input', 'Sing');
    await wait(200);
    check(lyrics(2) === '[[1,"1/2","Glo-"],[1,"3/4","ri-"],[2,"3/4","Sing"]]', 'notes: a second verse: ' + lyrics(2));
    check($$('.strip .of-lyric').length === 3, 'notes: the strip has the lyrics');
    const [one, two] = $$('.strip .of-lyric').slice(1).map((m) => m.getBoundingClientRect());
    check(two.y > one.y && two.bottom <= $('.strip').getBoundingClientRect().bottom, 'notes: the second verse is under the first');
    $$('.after-syllable button')[1].click();
    await wait(200);
    check(lyrics(2).includes('[2,"3/4","Sing-"]'), 'notes: a hyphen by its button: ' + lyrics(2));
    // The arrow keys move it to notes without one.
    $$('.strip .of-lyric')[2].dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true }));
    await wait(200);
    check(lyrics(2).includes('[2,"1/2","Sing-"]'), 'notes: a syllable moves to the note before: ' + lyrics(2));
    key('Backspace');
    await wait(200);
    check(lyrics(2) === '[[1,"1/2","Glo-"],[1,"3/4","ri-"]]', 'notes: Backspace removes a syllable: ' + lyrics(2));
    marks[2] = marks[2].filter((m) => m.kind !== 'lyric');
    marks[3] = marks[3].filter((m) => m.kind !== 'lyric');
    $('.box[data-key="0/3"]').click();
    await wait(100);
    $('.box[data-key="0/2"]').click();
    await wait(200);

    key('e');
    await wait(300);
    check($('#markings').hidden, 'notes: no dynamics while writing a bar');
    check($('#measure-signatures').hidden, 'notes: no signatures while writing a bar');
    check(!$('#editor').hidden, 'notes: E opens the rhythm editor');
    check($$('#chips .chip:not(.end)').length === 4, 'notes: the editor shows 4 notes, not ' + $$('#chips .chip:not(.end)').length);
    check(text('#fit').length > 0, 'notes: the editor says whether the bar adds up');
    // T ties, J spells the other way, and two dots are among the rest.
    const tied = () => $$('#chips .chip')[0].querySelectorAll('.tie:not(.in)').length;
    key('t');
    check(tied() === 1, 'notes: T ties');
    key('t');
    check(tied() === 0, 'notes: and T again unties');
    const spelled = () => $$('#chips .pitch')[0].textContent;
    key('ArrowUp');
    key('ArrowUp');
    check(spelled() === 'F♯4', 'notes: up two is F sharp: ' + spelled());
    key('j');
    check(spelled() === 'G♭4', 'notes: J spells it the other way: ' + spelled());
    key('j');
    check(spelled() === 'F♯4', 'notes: and back: ' + spelled());
    key('ArrowDown');
    key('ArrowDown');
    $('#t-double-dot').click();
    check($('#t-double-dot').classList.contains('on') && !$('#t-dot').classList.contains('on') && !$('#mark-row').hidden, 'notes: a double dot');
    $('#t-double-dot').click();
    check(!$('#t-double-dot').classList.contains('on'), 'notes: and none again');
    $('#t-marks').click();
    key('c');
    key('ArrowUp');
    await wait(100);
    const pitches = $$('#chips .pitch').map((p) => p.textContent).join(' ');
    check(pitches === 'C4 G♯4 B4 G4', 'notes: C, then ↑, change the pitches, not: ' + pitches);
    // An octave keeps the spelling; at the end, arrows move the last note.
    const names = () => $$('#chips .pitch').map((p) => p.textContent).join(' ');
    key('ArrowLeft');
    key('b');
    key('ArrowLeft');
    key('ArrowDown');
    key('ArrowUp', { metaKey: true });
    await wait(100);
    check(names() === 'B♭4 G♯4 B4 G4', 'notes: an octave up keeps the flat: ' + names());
    $('#chips .end').click();
    key('ArrowDown');
    await wait(100);
    check(names() === 'B♭4 G♯4 B4 G♭4', 'notes: at the end, down moves the last note: ' + names());
    // A typed note is altered as the last such note in the bar.
    key('g');
    await wait(100);
    check(names().endsWith('G♭4 G♭4'), 'notes: G after a G flat is flat: ' + names());
    await until(() => text('#fit').includes('longer'));
    check(text('#fit').includes('longer') && $('#edit-use').disabled, 'notes: too long says so: ' + text('#fit'));
    key('Backspace');
    key('Backspace');
    key('Backspace');
    await until(() => text('#fit').includes('rests will fill'));
    check(text('#fit').includes('short of the bar: rests will fill it') && !$('#edit-use').disabled,
      'notes: too short is filled up: ' + text('#fit'));
    // Marks: MuseScore's keys and buttons; one instead of another; none a
    // rest can't have.
    const marksOf = (i) => $$('#chips .chip')[i].title.split(', ').slice(1).join(', ');
    $$('#chips .chip')[1].click();
    key('S', { shiftKey: true });
    key('V', { shiftKey: true });
    key('O', { shiftKey: true });
    await wait(100);
    check(marksOf(1) === 'staccato, marcato' && $$('#chips .chip')[1].querySelectorAll('svg.note-mark').length === 2,
      'notes: a marcato replaces the accent: ' + marksOf(1));
    const over = $$('#usual-marks button').every((b) => {
      const [icon, box] = [b.querySelector('svg').getBoundingClientRect(), b.getBoundingClientRect()];
      return icon.width > 0 && icon.left >= box.left && icon.right <= box.right && icon.top >= box.top && icon.bottom <= box.bottom;
    });
    check(over, 'notes: the marks are drawn on their buttons');
    check($('#mark-row').hidden, 'notes: the unusual marks are out of the way');
    $('#t-marks').click();
    $('#tools [data-mark=scoop_wavy]').click();
    $('#tools [data-mark=fall]').click();
    await wait(100);
    check(marksOf(1) === 'staccato, marcato, wavy scoop, fall', 'notes: buttons give marks too: ' + marksOf(1));
    check($('#tools [data-mark=fall]').classList.contains('on'), 'notes: the marks it has are lit');
    key('0');
    await wait(100);
    check(marksOf(1) === '' && $('#tools [data-mark=fall]').disabled && !$('#tools [data-mark=fermata]').disabled,
      'notes: a rest keeps none but a fermata: ' + marksOf(1));
    key('0');
    $$('#chips .chip')[0].click();
    key('S', { shiftKey: true });
    $('#tools [data-mark=fall]').click();
    // W and Q, and tuplets of any number.
    $$('#chips .chip')[1].click();
    key('W', { shiftKey: true });
    key('q');
    key('ArrowLeft');
    key('5', { metaKey: true });
    await wait(100);
    check($$('#chips .chip:not(.end)').length === 6, 'notes: five of the first: ' + $$('#chips .chip').length);
    key('Enter');
    await wait(200);
    const lengths = (window.__edited?.voices[0].events ?? [])
      .map(({ kind, duration: d }) => (kind === 'rest' ? 'r' : '') + d.num + '/' + d.den).join(' ');
    check(lengths === '1/20 1/20 1/20 1/20 1/20 3/16 r1/16 r1/2' && $('#editor').hidden,
      'notes: used, with rests to the end of the bar: ' + lengths);
    const marked = (window.__edited?.voices[0].events ?? []).slice(0, 5).map((e) => e.marks.join('+')).join(' ');
    check(marked === 'staccato    fall', 'notes: a tuplet has its marks at its first and last notes: ' + marked);
    $('.box[data-key="0/2"]').click();
    await wait(200);
    check($$('#readings li').length === 3 && $('#readings .reading').classList.contains('chosen'),
      'notes: the bar as written is listed first: ' + text('#readings'));

    key('e');
    await wait(100);
    key('Escape');
    await wait(100);
    check($('#editor').hidden, 'notes: Escape closes it');

    document.dispatchEvent(new KeyboardEvent('keydown', { key: 's', metaKey: true, bubbles: true }));
    await wait(100);
    check(JSON.stringify(window.__saved?.place) === '{"step":"notes","selected":[0,2]}',
      'notes: ⌘S saves the place: ' + JSON.stringify(window.__saved?.place));
    check($('#pick-hint').hidden, 'notes: ⌘S is not S');

    // Several bars at once: Shift+click, ⌘+click (Ctrl+click but on a Mac), or a box over them.
    {
      const box = (i) => $('.box[data-key="0/' + i + '"]');
      const click = (i, more = {}) => {
        for (const type of ['mousedown', 'mouseup', 'click']) box(i).dispatchEvent(new MouseEvent(type, { bubbles: true, button: 0, ...more }));
      };
      const mac = /^Mac/.test(navigator.platform);
      const [adding, other] = mac ? [{ metaKey: true }, { ctrlKey: true }] : [{ ctrlKey: true }, { metaKey: true }];
      const run = () => $$('.box.current').map((b) => b.dataset.key.slice(2)).join();
      const rows = () => $$('#chips .draft-bar').length;
      const on = () => text('#chips .draft-bar.on b');
      const notes = (k) => $$('#chips .draft-bar')[k].querySelectorAll('.pitch').length
        ? [...$$('#chips .draft-bar')[k].querySelectorAll('.pitch')].map((p) => p.textContent).join(' ') : '';
      const middle = (i, x = 0.5, y = 0.5) => {
        const b = box(i).getBoundingClientRect();
        return [b.left + x * b.width, b.top + y * b.height];
      };
      const drag = async (from, to) => {
        mouse(document.elementFromPoint(...from), 'mousedown', ...from);
        mouse(document, 'mousemove', (from[0] + to[0]) / 2, (from[1] + to[1]) / 2);
        mouse(document, 'mousemove', ...to);
        const seen = [$$('.draw-box').length, $$('.box.hovered').map((b) => b.dataset.key.slice(2)).join()];
        mouse(document, 'mouseup', ...to);
        // The browser's click after it, on what both ends are in.
        mouse($('.page'), 'click', ...to);
        await wait(200);
        return seen.join(':');
      };
      const was = structuredClone(measures);
      // Bar 5 plays the same as bar 4.
      if (source(4) !== 3) {
        click(4);
        await wait(100);
        key('s');
        click(3);
        await wait(200);
      }

      click(1);
      await wait(100);
      click(3, { shiftKey: true });
      await wait(200);
      check(!$('#editor').hidden && rows() === 3 && run() === '1,2,3', 'several: Shift+click writes bars 2 to 4: ' + run());
      check(text('#measure-title') === 'Bars 2–4' && text('#edit-use').startsWith('Use these bars'), 'several: and says so: ' + text('#measure-title'));
      const drawnBars = () => $$('.draft-line > .rendering > g').length;
      await until(() => drawnBars() === 3);
      check(drawnBars() === 3, 'several: each is drawn: ' + drawnBars());
      // Side by side, as on the page: scan, music and notes over each other.
      const lines = () => $$('.draft-line').map((l) => l.querySelectorAll('.draft-bar').length).join();
      const edges = $$('.draft-bar').map((b) => b.getBoundingClientRect());
      check(lines() === '3' && edges.every((b, k) => !k || (b.top === edges[0].top && Math.abs(b.left - edges[k - 1].right) < 1)), 'several: side by side on one line: ' + lines());
      const staffAt = $$('.draft-line .rendering g.staff > path').map((l) => l.getBoundingClientRect());
      const [paper] = $$('.draft-line .drawn').map((d) => d.getBoundingClientRect());
      check(staffAt.length && staffAt.every((l) => l.top > paper.top && l.bottom < paper.bottom), 'several: the staff is drawn in its place');
      const panel = $('#panel').getBoundingClientRect();
      check(panel.width < 500 && panel.left >= $('.sheet').getBoundingClientRect().right - 1, 'several: the editor is beside the page');
      check($$('.draft-line .scan').every((c) => c.getBoundingClientRect().width > 50), 'several: the scan is over each');
      // Its edge can be dragged, as far as leaves room for the page.
      const wide = () => Math.round($('#panel').getBoundingClientRect().width);
      const usual = wide();
      const pull = (by) => {
        const { x, width, y } = $('#panel-edge').getBoundingClientRect();
        mouse($('#panel-edge'), 'mousedown', x + width / 2, y + 100);
        mouse(document, 'mousemove', x + width / 2 - by, y + 100);
        mouse(document, 'mouseup', x + width / 2 - by, y + 100);
      };
      pull(150);
      check(wide() === usual + 150 && localStorage.getItem('panel-width') === String(wide()), 'panel: dragged wider, and kept: ' + usual + ' ' + wide());
      check($$('.draft-bar').length === 3 && !$('#editor').hidden, 'panel: the bars being written stay');
      pull(5000);
      check(wide() === innerWidth - 460 && localStorage.getItem('panel-width') === String(wide()), 'panel: no wider than leaves the page room: ' + wide());
      pull(-5000);
      check(wide() === 340, 'panel: nor too narrow: ' + wide());
      $('#panel-edge').dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true, cancelable: true }));
      check(wide() === 364 && on() === 'Bar 2', 'panel: by the arrows, which leave the bars alone: ' + wide());
      mouse($('#panel-edge'), 'dblclick', 0, 0);
      check(wide() === usual && localStorage.getItem('panel-width') === null, 'panel: double-clicked, as usual: ' + wide());
      check(text('#fit') === 'All bars add up ✓', 'several: all add up: ' + text('#fit'));
      check($$('.box.active').length === 1 && on() === 'Bar 2', 'several: the first is written in: ' + on());
      check($('#choose').hidden && $('#markings').hidden && $('#same-bars').hidden, 'several: nothing else is in the way');

      // The arrows and the letters go on over the barlines, and so do ties.
      for (const k of ['d', 'd', 'd', 'd', 'a']) key(k);
      await wait(100);
      check(notes(0) === 'D4 D4 D4 D4' && notes(1).startsWith('A') && on() === 'Bar 3', 'several: letters go on in the next bar: ' + notes(0) + ' | ' + notes(1));
      key('ArrowLeft');
      key('ArrowLeft');
      check(on() === 'Bar 2', 'several: ← goes back over the barline: ' + on());
      key('ArrowLeft');
      key('ArrowUp');
      key('t');
      key('ArrowRight');
      key('ArrowRight');
      check(on() === 'Bar 3', 'several: → goes on over it: ' + on());
      key('ArrowUp');
      key('Backspace');
      await wait(200);
      check(/^Bar 3: an? .* short of the bar: rests/.test(text('#fit')) && !$('#edit-use').disabled, 'several: which one is short: ' + text('#fit'));
      check(window.__drafted[0].reading.voices[0].events[3].tied.length === 1, 'several: the tie is in what is drawn');

      // What's written stays while bars are taken in and left out.
      click(4, other);
      await wait(100);
      check(run() === '1,2,3', 'several: the other key, a right click on a Mac, does nothing: ' + run());
      click(4, adding);
      await wait(100);
      check(run() === '1,2,3,4' && notes(0).startsWith('D4 D4 D4'), 'several: ⌘+click takes in the next: ' + run());
      check($$('#chips .draft-bar')[3].querySelector('.hint').textContent === 'same as bar 4', 'several: a bar that follows another says so');
      click(1, adding);
      await wait(100);
      check(run() === '2,3,4', 'several: and leaves out the first: ' + run());
      click(6, adding);
      await wait(100);
      check(run() === '2,3,4' && text('#toast').includes('next to each other'), 'several: but only neighbours: ' + text('#toast'));
      $('#toast').textContent = '';
      key('Escape');
      await wait(200);
      check($('#editor').hidden && run() === '2' && !$('#choose').hidden, 'several: Escape leaves them as they were: ' + run());

      // A box, over the line's end.
      const seen = await drag(middle(2, 0.6), middle(3, 0.5, 0.7));
      check(seen === '1:2,3' && run() === '2,3' && !$('.draw-box') && !$('.box.hovered'), 'several: a box over bars 3 and 4: ' + seen + ' ' + run());
      await drag(middle(3, 0.4), middle(5, 0.8));
      check(rows() > 2 && run().includes('3,4,5') && lines().split(',').length === 2, 'several: over two lines, all between, on two lines: ' + run() + ' ' + lines());
      // Every voice is there, under the first.
      button('#voice-tabs', '+ Voice').click();
      await wait(100);
      check($$('.draft-bar.on .chips').length === 2 && text('#voice-tabs .on') === 'Voice 2', 'several: a second voice is under the first');
      key('Escape');
      await wait(200);
      check(!$('.panel.several'), 'several: and then the panel is as it was');
      await drag(middle(5, 0.3), middle(5, 0.6));
      check($('#editor').hidden && run() === '5' && text('#measure-title') === 'Bar 6', 'several: within one bar, it selects that: ' + run());

      // Bar 4, and bar 5 that plays the same.
      click(3);
      await wait(100);
      click(4, { shiftKey: true });
      await wait(200);
      key('c');
      await wait(100);
      check(notes(1) === notes(0) && notes(0).startsWith('C'), 'several: a bar follows the one it plays the same as: ' + notes(1));
      key('Enter');
      await wait(200);
      const sent = () => window.__editedBars.map((b) => b.measure + (b.reading ? '+' : '')).join();
      check(sent() === '3+,4' && $('#editor').hidden, 'several: used, only what changed is new: ' + sent());
      check([3, 4].every((i) => box(i).classList.contains('reviewed')), 'several: all are checked');
      check(text('#measure-title') === 'Bar 7', 'several: and on to the next unresolved bar: ' + text('#measure-title'));
      click(3);
      await wait(100);
      click(4, { shiftKey: true });
      await wait(100);
      $$('#chips .draft-bar')[1].querySelector('.chip').click();
      key('d');
      key('Enter');
      await wait(200);
      check(sent() === '3,4+' && measures[4].same_as === null, 'several: written in, it follows no more: ' + sent());

      // As it was, for what comes next.
      measures.forEach((m, i) => Object.assign(m, structuredClone(was[i])));
      opened.bars_checked = true;
      opened.place = { step: 'notes', selected: [0, 2] };
      const opening = __calls.filter((c) => c === 'open_files').length;
      window.__answer = 'discard';
      window.__pick = ['/smoke.pdf'];
      $('#open-another').click();
      await until(() => __calls.filter((c) => c === 'open_files').length > opening && !$('#review').hidden && text('#measure-title') === 'Bar 3');
      await wait(300);
      window.__pick = undefined;
      opened.place = null;
      window.__calls = __calls.filter((c) => c !== 'ask_unsaved');
    }

    // Finishing a bar leads to the next unresolved one, flagged or not:
    // from bar 4 past the linked 5 and 6 to 7, then around to 2.
    $('.box[data-key="0/3"]').click();
    await wait(200);
    for (const [bar, status] of [['Bar 7', '5 of 8 bars checked'], ['Bar 2', '6 of 8 bars checked']]) {
      key('1');
      await wait(200);
      check(text('#measure-title') === bar, 'notes: on to ' + bar + ', not ' + text('#measure-title'));
      check(text('#status').startsWith(status), 'notes: at ' + bar + ', status ' + text('#status'));
    }
    // With none left, it stays put rather than going to export.
    key('1');
    await wait(200);
    check($('#export').hidden && !$('#review').hidden, 'notes: the last bar does not lead to export');
    check(text('#measure-title') === 'Bar 2', 'notes: it stays on bar 2, not ' + text('#measure-title'));
    check(text('#reasons') === 'Checked by you', 'notes: bar 2 is checked: ' + text('#reasons'));
    check(text('#status').startsWith('All bars checked'), 'notes: all checked, status ' + text('#status'));
    check($('#parts').hidden, 'parts: one part needs no list');

    // Another part: it opens at its bars, compared with the first.
    const current = () => text('#part-list .part.current');
    $('#add-part').click();
    await until(() => !$('#parts').hidden && !$('#review').hidden);
    await wait(400);
    check(text('#toast').includes('bad.pdf: not a PDF'), 'parts: a file that failed is named: ' + text('#toast'));
    $('#toast').textContent = '';
    check($$('#part-list .part').length === 2, 'parts: two parts listed');
    check(current() === 'Low brassBars not checked2 unlike the others', 'parts: the new one is shown: ' + current());
    check(!$('#panel-bars-empty').hidden, 'parts: it starts at its bars');
    check($$('#differences li').length === 2, 'parts: its differences are listed: ' + text('#differences'));
    check($$('.bar-box.differs').length === 1, 'parts: the differing bar is marked');
    button('#differences', 'Show').click();
    await wait(100);
    check(text('#bar-title') === 'Bar 2', 'parts: Show goes to the bar, not ' + text('#bar-title'));
    button('#bar-differences', 'Change it').click();
    await wait(500);
    check(signs() === '0/0 4/4 ♮, 0/1 2♭', 'parts: the key is taken from the others: ' + signs());
    check($$('.differs').length === 0 && !$('#differences li'), 'parts: then nothing differs');

    // Its file holds another part from page 2: that becomes a part of its own.
    check($$('.page-split').length === 1, 'parts: a part can start on page 2, not ' + $$('.page-split').length);
    $('.page-split').click();
    await until(() => $$('#part-list .part').length === 3);
    await wait(300);
    check(current().startsWith('page 2'), 'parts: the new part is shown: ' + current());
    check($$('.page').length === 1 && !$('.page-split'), 'parts: with its one page');
    check(text('#toast').includes('a part of their own'), 'parts: it says so: ' + text('#toast'));
    button('.part-actions', 'Join with above').click();
    await until(() => $$('#part-list .part').length === 2);
    await wait(300);
    check(current().startsWith('Low brass') && $$('.page').length === 2, 'parts: joining undoes it: ' + current());

    // Who plays it is set in the list, in either step.
    const listField = (i) => $$('#part-list .part-field :is(input, select)')[i];
    check($$('#part-list .part-field').length === 3 && listField(1).value === 'Bass' && listField(0).placeholder === 'Low brass', 'list: who plays the part');
    listField(0).focus();
    listField(0).value = 'Tuba';
    listField(0).dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await wait(100);
    check(current().startsWith('Low brass'), 'list: Escape leaves the name: ' + current());
    listField(0).focus();
    listField(0).value = 'Tuba';
    listField(0).dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    await wait(200);
    check(current().startsWith('Tuba') && window.__player.name === 'Tuba' && window.__player.instrument === 'Bass', 'list: named: ' + current());
    listField(2).value = 'concert';
    listField(2).dispatchEvent(new Event('change'));
    await wait(200);
    check(window.__player.transposition === 'concert' && listField(2).value === 'concert' && listField(0).value === 'Tuba', 'list: how it sounds: ' + JSON.stringify(window.__player));
    listField(1).value = 'Trombone';
    listField(1).dispatchEvent(new Event('change'));
    await wait(200);
    check(window.__player.instrument === 'Trombone' && listField(2).value === '', 'list: its instrument: ' + JSON.stringify(window.__player));
    listField(1).value = 'Bass';
    listField(1).dispatchEvent(new Event('change'));
    await wait(200);
    listField(0).focus();
    listField(0).value = '';
    listField(0).blur();
    await wait(200);
    check(current().startsWith('Low brass') && window.__player.name === null, 'list: without a name, as its file: ' + current());

    // To the first part and back: the bars are as they were left.
    $$('#part-list .part')[0].click();
    await until(() => current().startsWith('Smoke'));
    await wait(200);
    check(!$('#panel-measure').hidden || !$('#panel-empty').hidden, 'parts: the first is at its notes');
    check($('#export').hidden, 'parts: a finished part does not lead to export');
    $$('#part-list .part')[1].click();
    await until(() => current().startsWith('Low brass'));
    await wait(200);
    check(signs() === '0/0 4/4 ♮, 0/1 2♭', 'parts: the bars were kept: ' + signs());
    button('.part-actions', '↑').click();
    await wait(200);
    check($$('#part-list .part')[0].classList.contains('current'), 'parts: moved up');

    // The export lists both and says what doesn't agree.
    $$('#part-list .part')[1].click();
    await until(() => current().startsWith('Smoke'));
    await wait(200);
    $('#to-export').click();
    await until(() => !$('#export').hidden);
    check($$('#export-parts .part').length === 2 && $$('#players li').length === 2, 'parts: both are in the export');
    check(text('#export-parts').includes('Low brass (Bass)'), 'parts: with their instruments: ' + text('#export-parts'));
    check(text('#export-summary').includes('2 parts'), 'parts: summary ' + text('#export-summary'));
    // Who plays can be changed there, and what they are called.
    const player = (i) => $$('#players li')[i].querySelectorAll('input, select');
    check(player(0)[1].value === 'Bass' && player(1)[1].value === '', 'players: as found');
    player(0)[1].value = 'Trombone';
    player(0)[1].dispatchEvent(new Event('change'));
    await wait(100);
    check(window.__player.instrument === 'Trombone' && window.__player.name === null, 'players: the instrument is set: ' + JSON.stringify(window.__player));
    check(player(0)[0].value === 'Trombone', 'players: and names the part');
    player(0)[0].value = 'Solo';
    player(0)[0].dispatchEvent(new Event('change'));
    await wait(100);
    check(window.__player.name === 'Solo' && window.__player.instrument === 'Trombone', 'players: the name is set');
    check(player(0)[2].value === '' && player(0)[2].selectedOptions[0].text === 'Concert pitch (usual)', 'players: it sounds as usual: ' + player(0)[2].selectedOptions[0].text);
    player(0)[2].value = 'b-flat';
    player(0)[2].dispatchEvent(new Event('change'));
    await wait(100);
    check(window.__player.transposition === 'b-flat' && window.__player.name === 'Solo', 'players: the transposition is set');
    check(player(0)[2].value === 'b-flat', 'players: and shown');
    // As staves of one sheet, the second can go with the first.
    check(!$('#players .link'), 'players: parts of two files are not one instrument');
    window.__oneSheet = true;
    player(0)[0].dispatchEvent(new Event('change'));
    await wait(100);
    $('#players .link').click();
    await wait(100);
    check(window.__player.joined && $('#players .joined').textContent.startsWith('Staff 2 of Solo'), 'players: staves of one instrument: ' + text('#players'));
    check($('#making').hidden, 'files: one instrument has none to fit with');
    $('#players .joined .link').click();
    await wait(100);
    window.__oneSheet = false;
    check(!window.__player.joined && !$('#players .joined'), 'players: and apart again');
    // Which files, and what is mended.
    check(!$('#making').hidden && $('#plan-files').hidden, 'files: one score');
    check(text('#plan-notes').includes('bars 1–2 is written out') && text('#plan-notes').includes('8 bars, not 9'), 'files: what is mended and what is not: ' + text('#plan-notes'));
    $('#making input[value="disagreeing"]').click();
    await wait(100);
    check(making.files === 'disagreeing' && $$('#plan-files li').length === 2, 'files: two: ' + text('#plan-files'));
    $('#write-out-repeats').click();
    await wait(100);
    check(!making.write_out_repeats && !$('#plan-notes').children.length, 'files: repeats stay');
    $('#save').click();
    await wait(200);
    check(text('#export-result') === 'Saved 2 files: Smoke.musicxml, Smoke - Low brass.musicxml.', 'files: saved: ' + text('#export-result'));
    $('#making input[value="one"]').click();
    await wait(100);
    check(!text('#export-result') , 'files: not as saved any more');
    $('#save').click();
    await wait(200);
    check(text('#export-result') === 'Saved /tmp/Smoke.musicxml.', 'parts: ' + text('#export-result'));
    check(text('#export-warnings').includes('8 bars, not 9'), 'parts: saved with its warning');

    $$('#export-parts .part')[0].click();
    await until(() => !$('#review').hidden);
    await wait(200);
    button('.part-actions', 'Remove').click();
    check(docs.length === 2, 'parts: removing takes two clicks');
    button('.part-actions', 'Really').click();
    await wait(400);
    check(docs.length === 1 && $('#parts').hidden, 'parts: removed');

    // Leaving unsaved work asks first; saving it is enough to go on.
    const called = (cmd) => __calls.filter((c) => c === cmd).length;
    check(window.__unsaved === true, 'leaving: the changes to the parts are unsaved');
    window.__answer = 'cancel';
    window.__close();
    const opens = called('open_files');
    window.__drop('/other.pdf');
    check($('#drop-choice').open, 'leaving: a sheet dropped on the score asks what it is');
    $('#drop-new').click();
    await wait(200);
    check(called('ask_unsaved') === 1, 'leaving: asks once at a time, not ' + called('ask_unsaved'));
    check(called('close_window') === 0 && called('open_files') === opens, 'leaving: Cancel stays');
    check(window.__opened?.[0] === '/other.pdf', 'windows: another sheet gets a window of its own');
    window.__answer = 'save';
    const saves = called('save_work');
    window.__close();
    await wait(200);
    check(called('save_work') === saves + 1 && called('close_window') === 1, 'leaving: Save saves, then closes');
    check(window.__unsaved === false, 'leaving: nothing is unsaved then');
    window.__close();
    await wait(100);
    check(called('ask_unsaved') === 2, 'leaving: nothing to ask then');

    // A bar half written is unsaved too, until it's given up.
    key('e');
    await wait(100);
    check(!window.__unsaved, 'leaving: opening the editor changes nothing');
    key('a');
    await wait(100);
    check(window.__unsaved === true, 'leaving: a bar being written is unsaved');
    key('Escape');
    await wait(100);
    check(!window.__unsaved, 'leaving: until it is cancelled');
    key('1');
    await wait(200);
    window.__answer = 'discard';

    // Saved work dropped on a score gets a window too.
    window.__drop('/work/Smoke.transcribr');
    await wait(50);
    check(window.__opened[0] === '/work/Smoke.transcribr', 'windows: so does saved work');
    window.__menu('new_window');
    await wait(50);
    check(window.__opened.length === 0, 'windows: the menu opens an empty one');
    window.__pick = ['/work/Smoke.transcribr'];
    const reopen = () => $('#open-another').click();

    // Saved work opens where it was left, in either step.
    opened.bars_checked = true;
    opened.place = { step: 'notes', selected: [0, 5] };
    reopen();
    await until(() => text('#measure-title') === 'Bar 6');
    check(text('#measure-title') === 'Bar 6', 'reopened: at bar 6, not ' + text('#measure-title'));
    opened.place = { step: 'bars', selected: [1, 2] };
    reopen();
    await until(() => !$('#bars-done').hidden && !$('#panel-bar').hidden);
    check(!$('#bars-done').hidden && text('#bar-title') === 'Bar 7', 'reopened: in the bars step at bar 7, not ' + text('#bar-title'));
    // What isn't read is pointed out again in a sheet opened anew.
    const dismissMissed = async () => {
      await until(() => $$('.missed[data-id]').length === 2);
      while ($('.missed[data-id]')) button('.missed[data-id]', 'Not music').click();
    };
    await dismissMissed();

    // Every step is shown, even with nothing to check in it, and the
    // header leads to any of them.
    measures.forEach((m, i) => (m.reviewed = i === 3));
    opened.place = { step: 'bars', selected: null };
    reopen();
    await until(() => !$('#panel-bars-empty').hidden);
    await dismissMissed();
    const reads = called('set_structure');
    const shown = () => ['review', 'export'].filter((s) => !$('#' + s).hidden).join() + ' ' + stepAt();
    $('#bars-done').click();
    await wait(200);
    check(shown() === 'review step-notes', 'steps: sure notes are shown too, not ' + shown());
    check(!$('#panel-empty').hidden && !$('#notes-sure').hidden && $('#notes-unsure').hidden, 'steps: the panel says to look them through');
    check(called('set_structure') === reads, 'steps: unchanged bars are not read again');
    key('ArrowRight');
    key('ArrowRight');
    await wait(200);
    check(text('#measure-title') === 'Bar 2', 'steps: → goes through all bars, not to ' + text('#measure-title'));
    $('#to-export').click();
    await until(() => !$('#export').hidden);
    check(shown() === 'export step-export', 'steps: on to the export, not ' + shown());
    $('#back-to-review').click();
    await wait(100);
    check(shown() === 'review step-notes' && text('#measure-title') === 'Bar 2', 'steps: back to the notes, not ' + shown());
    $('#step-export').click();
    await until(() => !$('#export').hidden);
    $('#step-bars').click();
    await wait(100);
    check(shown() === 'review step-bars' && !$('#bars-done').hidden, 'steps: from the export to the bars, not ' + shown());
    $('#step-notes').click();
    await wait(200);
    check(shown() === 'review step-notes' && text('#measure-title') === 'Bar 2', 'steps: the notes are where they were left: ' + text('#measure-title'));
    $('#step-bars').click();
    await wait(100);
    check(!$('#step-export').disabled, 'steps: unchanged bars can be exported');
    $('#step-export').click();
    await until(() => !$('#export').hidden);
    check(shown() === 'export step-export', 'steps: from the bars to the export, not ' + shown());
    $('#step-bars').click();
    await wait(100);
    $('.bar-box[data-key="0/1"]').click();
    button('#barline-after', 'Double').click();
    await wait(100);
    check($('#step-export').disabled, 'steps: changed bars have to be read first');
    $('#step-notes').click();
    await until(() => stepAt() === 'step-notes');
    check(called('set_structure') === reads + 1 && !$('#step-export').disabled, 'steps: changed bars are read again');

    // Everything can be undone, and redone, where it was.
    {
      const mod = (k, more = {}) => key(k, { metaKey: true, ...more });
      const settle = () => wait(250);
      await settle();
      const at = () => text('#measure-title');
      const checked = () => measures.filter((m) => m.reviewed).length;
      $('.box[data-key="0/6"]').click();
      await settle();
      measures[6].reviewed = false;
      const before = checked();
      key('1');
      await settle();
      check(checked() === before + 1 && at() !== 'Bar 7' && !$('#undo').disabled, 'undo: a reading is picked, and it goes on: ' + at());
      mod('z');
      await settle();
      check(checked() === before && at() === 'Bar 7' && !$('#redo').disabled, 'undo: not picked, and back at it: ' + at());
      mod('z', { shiftKey: true });
      await settle();
      check(checked() === before + 1, 'undo: picked again');
      window.__menu('undo');
      await settle();
      check(checked() === before && at() === 'Bar 7', 'undo: from the menu');
      // To a bar beside it, checked or not, and back to one just picked.
      key('1');
      await settle();
      $('.box[data-key="0/7"]').click();
      await settle();
      key('ArrowLeft');
      await settle();
      check(at() === 'Bar 7', 'arrows: back to a bar already checked: ' + at());

      // While writing, it's what was last written.
      $('.box[data-key="0/2"]').click();
      await settle();
      key('e');
      await wait(100);
      const events = () => JSON.stringify(window.__drafted?.[0].reading.voices[0].events.map((e) => e.pitches?.[0].step));
      check($('#undo').disabled, 'undo: nothing is written yet');
      key('d');
      await settle();
      const one = events();
      key('a');
      await settle();
      const two = events();
      key('ArrowLeft');
      mod('z');
      await settle();
      check(one !== two && events() === one && !$('#editor').hidden, 'undo: the last note written: ' + [one, two, events()]);
      mod('z', { shiftKey: true });
      await settle();
      check(events() === two, 'undo: and written again: ' + events());
      key('Escape');
      await wait(100);

      // Bars: several changes, one at a time, from another step too.
      $('#step-bars').click();
      await wait(100);
      const barline = () => opened.structure.systems[0].bars[2].structure.barline_after ?? JSON.stringify(opened.structure.systems[0].bars[2].structure);
      const usual = barline();
      $('.bar-box[data-key="0/2"]').click();
      button('#barline-after', 'Double').click();
      await wait(100);
      const double = barline();
      button('#barline-after', 'End').click();
      await wait(100);
      const end = barline();
      check(new Set([usual, double, end]).size === 3, 'undo: the barline changes: ' + [usual, double, end]);
      $('.bar-box[data-key="1/0"]').click();
      mod('z');
      await settle();
      check(barline() === double && text('#bar-title') === 'Bar 3', 'undo: one barline back, and there: ' + barline() + text('#bar-title'));
      $('#undo').click();
      await settle();
      check(barline() === usual, 'undo: and the other: ' + barline());
      $('#redo').click();
      await settle();
      check(barline() === double, 'undo: redone by its button');
      mod('z');
      await settle();
      // Typing has its own.
      const calls = called('undo');
      const field = $('#bar-rest-count');
      field.disabled = false;
      field.focus();
      mod('z');
      check(called('undo') === calls, 'undo: in a field, only what was typed');
      field.blur();
    }

    // Bars it isn't sure of have to be looked at, or passed knowingly.
    {
      opened.structure.systems[0].bars[1].flags = ['uncertain_barline'];
      opened.structure.systems[1].bars[2].flags = ['uncertain_barline'];
      opened.bars_checked = false;
      opened.place = { step: 'bars', selected: null };
      reopen();
      await until(() => !$('#panel-bars-empty').hidden && text('#status').includes('unsure'));
      await dismissMissed();
      check(text('#status').includes('2 unsure'), 'unsure: said above: ' + text('#status'));
      const reads = called('set_structure');
      $('#bars-done').click();
      await wait(50);
      check($('#unsure-bars').open && called('set_structure') === reads && text('#unsure-bars-text').includes('2 bars'), 'unsure: asked about first');
      $('#unsure-look').click();
      await wait(50);
      check(!$('#unsure-bars').open && text('#bar-title') === 'Bar 2' && !$('#bar-ok').hidden, 'unsure: shows the first: ' + text('#bar-title'));
      key('n');
      check(text('#bar-title') === 'Bar 7', 'unsure: N goes to the next: ' + text('#bar-title'));
      key('p');
      check(text('#bar-title') === 'Bar 2', 'unsure: and P back: ' + text('#bar-title'));
      key('ArrowRight');
      check(text('#bar-title') === 'Bar 3', 'unsure: → to the one beside it: ' + text('#bar-title'));
      key('p');
      key('Enter');
      await wait(100);
      check(text('#status').includes('1 unsure') && text('#bar-title') === 'Bar 7', 'unsure: Enter says it is right: ' + text('#status') + text('#bar-title'));
      $('#bars-done').click();
      await wait(50);
      $('#unsure-go-on').click();
      await until(() => stepAt() === 'step-notes');
      check(stepAt() === 'step-notes', 'unsure: gone on with anyway');
      await wait(200);
    }

    // Zooming keeps the place.
    {
      const wide = () => Math.round($('.page').getBoundingClientRect().width);
      const usual = wide();
      key('+', { metaKey: true });
      check(Math.abs(wide() - usual * 1.25) < 2 && text('#zoom-usual') === '125%', 'zoom: larger: ' + usual + ' ' + wide());
      $('#zoom-in').click();
      $('#zoom-in').click();
      $('#zoom-in').click();
      const pages = $('#pages');
      pages.scrollLeft = 0;
      check($('.page').getBoundingClientRect().left >= pages.getBoundingClientRect().left, 'zoom: the left edge can be scrolled to');
      const box = $('.box[data-key="0/5"]').getBoundingClientRect();
      pages.dispatchEvent(new WheelEvent('wheel', { deltaY: -20, ctrlKey: true, clientX: box.x, clientY: box.y, bubbles: true, cancelable: true }));
      const now = $('.box[data-key="0/5"]').getBoundingClientRect();
      check(now.width > box.width * 1.1 && Math.abs(now.x - box.x) < 3 && Math.abs(now.y - box.y) < 3, 'zoom: what is under the pointer stays: ' + [box.x, now.x, box.y, now.y]);
      key('0', { metaKey: true });
      check(wide() === usual, 'zoom: back to the usual size');
    }

    // The list of keys.
    key('?', { shiftKey: true });
    check($('#shortcuts').open && text('#shortcut-list').includes('Next bar to check') && text('#shortcut-list').includes('Undo'), 'keys: ? lists them');
    {
      const body = $('#shortcuts .settings-body');
      check(body.scrollWidth <= body.clientWidth && text('#shortcut-list').includes('Tuplets'), 'keys: all are in view, or below: ' + body.scrollWidth + ' ' + body.clientWidth);
    }
    $('#shortcuts-close').click();
    check(!$('#shortcuts').open, 'keys: and closes');

    // Reading files says how far it is, and can be given up.
    {
      let letGo;
      window.__hold = new Promise((r) => (letGo = r));
      const title = text('#measure-title');
      window.__answer = 'discard';
      window.__pick = ['/Other.pdf'];
      $('#open-another').click();
      await until(() => !$('#loading').hidden);
      window.__progress({ message: 'Reading page 2 of 4', done: 0.25 });
      check(text('#loading-detail') === 'Reading page 2 of 4' && $('#loading-done').value === 0.25 && !$('#loading-cancel').hidden, 'loading: says how far it is');
      key('Escape');
      await wait(100);
      check(window.__cancelled && !$('#review').hidden && $('#loading').hidden && text('#measure-title') === title, 'loading: given up, all is as it was');
      window.__hold = undefined;
      letGo();
      await wait(100);
      check(!$('#review').hidden && $('#toast').hidden, 'loading: and nothing comes of it: ' + text('#toast'));
      window.__pick = undefined;
    }

    // Work from before a crash is on the first screen: to discard, which
    // takes two clicks, or to open, and then it isn't saved yet.
    {
      check($$('#recovered-list li').length === 2 && !$('#recovered').hidden, 'recovered: both are listed: ' + text('#recovered'));
      const discard = $$('#recovered-list .discard')[1];
      discard.click();
      await wait(50);
      check($$('#recovered-list li').length === 2, 'recovered: one click discards nothing');
      discard.click();
      await wait(50);
      check($$('#recovered-list li').length === 1 && text('#recovered-list').startsWith('Lost'), 'recovered: the second does: ' + text('#recovered-list'));
      $('#save-work').click();
      await until(() => window.__unsaved === false);
      check(window.__unsaved === false, 'recovered: all saved before');
      opened.place = { step: 'notes', selected: [0, 2] };
      $('#recovered-list li button').click();
      await until(() => window.__tookOver && !$('#review').hidden && $('#loading').hidden);
      await wait(300);
      check(window.__tookOver === '1/work-0' && !$('#review').hidden && window.__unsaved === true, 'recovered: opened, and not saved yet: ' + window.__unsaved);
    }

    // Settings: a changed key works, and shows where it's named.
    key(',', { metaKey: true });
    check($('#settings').open, 'settings: open by their key');
    const setKey = async (id, k, more) => { $('[data-action="' + id + '"]').click(); key(k, more); await wait(50); };
    check($('[data-action="write"]').textContent === 'E', 'settings: the usual key');
    await setKey('write', 'a');
    check(text('#settings-problem').includes('Reuse in other bars'), 'settings: a key in use is refused: ' + text('#settings-problem'));
    key('Escape');
    await setKey('write', 'x');
    check(settings.keys.write === 'X' && $('[data-action="write"]').textContent === 'X', 'settings: the new key ' + JSON.stringify(settings.keys));
    await setKey('new_window', 'n');
    check(!settings.keys.new_window && text('#settings-problem') !== '', 'settings: a letter alone is no key for everywhere');
    key('Escape');
    await setKey('save', 'd', { ctrlKey: true });
    check(settings.keys.save === 'Mod+D' && $('#save-work').title.includes('D)'), 'settings: tooltips say the key: ' + $('#save-work').title);
    button('#set-appearance', 'Dark').click();
    button('#set-template', 'Choose').click();
    await wait(50);
    check(settings.appearance === 'dark' && text('#set-template').startsWith('Big band.mscz'), 'settings: appearance and template: ' + text('#set-template'));
    button('#set-musescore', 'Choose').click();
    await wait(50);
    check(text('#settings-problem') === 'that is not a program', 'settings: what fails is said there');
    $('#settings-close').click();
    await wait(50);
    check(text('#edit-rhythm kbd') === 'X', 'settings: the button says it too');
    $('.box[data-key="0/2"]').click();
    await wait(100);
    key('e');
    await wait(50);
    check($('#editor').hidden, 'settings: the old key does nothing');
    key('x');
    await wait(100);
    check(!$('#editor').hidden, 'settings: the new key works');
    key('Escape');
    const savesBefore = called('save_work');
    key('d', { metaKey: true });
    await wait(100);
    check(called('save_work') === savesBefore + 1, 'settings: so does the one with a modifier');
    $('#app-menu').click();
    check($$('.picture-menu .choice').length === 4, 'menu: has its entries');
    button('.picture-menu', 'New window').click();
    await wait(50);
    check($('.picture-menu') === null && window.__opened.length === 0, 'menu: opens a window');
    check($$('#recent-list button').length === 1 && text('#recent-list').startsWith('Smoke'), 'start: work to go on with');

    // Last, as it leaves the bars otherwise.
    $('#step-bars').click();
    await wait(100);
    await dismissMissed();
    // Any line can be taken out, and back.
    $('.bar-box[data-key="0/1"]').click();
    await wait(50);
    check($$('.line-mark.whole-line').length === 1 && $$('.staff-mark').length === 0, 'lines: the selected one is marked, its only staff is not');
    $('#remove-line').click();
    await wait(50);
    check(text('#status').startsWith('4 bars on 1 line') && signs() === '0/0 4/4 ♮', 'lines: one removed: ' + text('#status') + signs());
    check(!$('.line-mark') && !$('.line-remove'), 'lines: the only one left stays');
    $('#toast .undo').click();
    await wait(50);
    check(text('#status').startsWith('8 bars on 2 lines') && $('#toast').hidden, 'lines: undone: ' + text('#status'));

    // Two lines played together: one with two staves, each marked.
    const staffMarks = () => $$('.staff-mark').map((m) => m.textContent + (m.classList.contains('own-staff') ? '*' : '')).join();
    check($('#group-above').hidden && !$('#group-below').hidden, 'group: the first line has only one below');
    $('#group-below').click();
    await wait(50);
    check(text('#status').startsWith('4 bars on 1 line') && $$('.bracket').length === 1, 'group: one line of two staves: ' + text('#status'));
    check(staffMarks() === 'Part 1♮*,Part 2♮', 'group: both staves are marked: ' + staffMarks());
    const lower = $$('.staff-mark')[1].getBoundingClientRect();
    mouse($('.bar-box[data-key="0/2"]'), 'click', lower.x + lower.width * 0.6, lower.y + lower.height / 2);
    await wait(50);
    check(staffMarks() === 'Part 1♮,Part 2♮*' && text('#bar-where').endsWith('Part 2'), 'group: a click picks the staff: ' + staffMarks() + text('#bar-where'));
    pickSign('#bar-signatures .key', '-2');
    await wait(50);
    check(staffMarks() === 'Part 1♮,Part 22♭*', 'group: each in its own key: ' + staffMarks());
    check($$('#bar-signatures .signature').length === 3 && text('#signs-of').includes('Part 2'), 'group: only its own clef and key are in the panel: ' + text('#signs-of'));
    // The parts are called by their names, once they have some.
    const rename = async (name, end = 'Enter') => {
      $$('#line-parts .rename')[1].click();
      const field = $('#line-parts input');
      field.value = name;
      field.dispatchEvent(new KeyboardEvent('keydown', { key: end, bubbles: true }));
      await wait(50);
    };
    const listed = () => $$('#line-parts .staff-pick').map((b) => b.textContent).join();
    await rename('Flute');
    check(listed() === 'Part 1,Flute' && staffMarks() === 'Part 1♮,Flute2♭*' && text('#bar-where').endsWith('Flute'), 'names: given in the list, and on the page: ' + listed() + staffMarks());
    check($('#bar-signatures .key').ariaLabel.startsWith('Key, Flute:'), 'names: of whose key it is: ' + $('#bar-signatures .key').ariaLabel);
    check(window.__kept.structure.players[1].name === 'Flute', 'names: kept with the bars');
    await rename('Oboe', 'Escape');
    check(listed() === 'Part 1,Flute', 'names: Escape leaves it: ' + listed());
    await rename('');
    check(listed() === 'Part 1,Part 2', 'names: none again: ' + listed());
    // What a staff is played on, how that sounds, and whose staff it is.
    $$('#line-parts .rename')[1].click();
    const menu = (i) => $$('#line-parts .player-form select')[i];
    menu(0).value = 'Trumpet';
    menu(0).dispatchEvent(new Event('change'));
    await wait(50);
    check(menu(1).selectedOptions[0].text === 'B♭, a step down (usual)', 'staff: sounds as its instrument: ' + menu(1)?.selectedOptions[0].text);
    menu(1).value = 'concert';
    menu(1).dispatchEvent(new Event('change'));
    await wait(50);
    const kept = () => window.__kept.structure.players[1];
    check(kept().instrument === 'Trumpet' && kept().transposition === 'concert' && !kept().name, 'staff: or otherwise: ' + JSON.stringify(kept()));
    mouse($('#bar-where'), 'pointerdown', 0, 0);
    await wait(50);
    check(!$('.player-form') && listed() === 'Part 1,Trumpet', 'staff: a click elsewhere closes it: ' + listed());
    $('#line-parts .brace').click();
    await wait(50);
    check(kept().joined && listed() === 'Part 1,Part 1, staff 2', 'staff: of the instrument above: ' + listed());
    $('#line-parts .brace').click();
    await wait(50);
    check(!kept().joined && listed() === 'Part 1,Trumpet', 'staff: and not: ' + listed());
    $$('#line-parts .rename')[1].click();
    menu(0).value = '';
    menu(0).dispatchEvent(new Event('change'));
    menu(1).value = '';
    menu(1).dispatchEvent(new Event('change'));
    button('.player-form', 'Done').click();
    await wait(50);
    check(listed() === 'Part 1,Part 2', 'staff: nothing known again: ' + listed());
    check($$('#panel-bar button').every((b) => b.textContent.trim() || b.ariaLabel || b.title), 'icons: every button says what it does');
    check($$('#panel-bar .group h3').map((h) => h.textContent).join() === 'Line,Bar,Barlines,Ending (volta)', 'panel: from the line to the bar ends');
    // Its barlines move alone, by the handles on it.
    check($$('.staff-barline').length === 5, 'own barlines: a handle on each: ' + $$('.staff-barline').length);
    const grip = $('.staff-barline').getBoundingClientRect();
    const from = [grip.x + grip.width / 2, grip.y + grip.height / 2];
    const boxes = () => $$('.bar-box').map((b) => b.style.left + b.style.width).join();
    const [were, apart] = [boxes(), $$('.own-barline').length];
    mouse($('.staff-barline'), 'mousedown', ...from);
    mouse(document, 'mousemove', from[0] + 20, from[1]);
    mouse(document, 'mouseup', from[0] + 20, from[1]);
    await wait(50);
    check($$('.own-barline').length === apart + 1 && boxes() === were, 'own barlines: dragged on one staff, the line stays');
    key('ArrowUp');
    check(staffMarks().startsWith('Part 1♮*'), 'group: the arrows go between staves: ' + staffMarks());
    button('#line-parts', 'Separate here').click();
    await wait(50);
    check(text('#status').startsWith('8 bars on 2 lines') && !$('.bracket'), 'group: separated: ' + text('#status'));
    $('#toast .undo').click();
    await wait(50);
    $$('#line-parts .remove')[1].click();
    await wait(50);
    check(text('#status').startsWith('4 bars on 1 line') && $$('#line-parts .staff-row').length === 1 && !$('#line-parts .swap, #line-parts .icon-select'), 'group: a staff removed: ' + text('#status'));

    // The staff it lost, drawn in again on that line.
    $('#add-staff').click();
    await wait(50);
    check(!$('#draw-hint').hidden && text('#draw-what').includes('missing staff'), 'staff: it waits for one');
    const sheet = $('.page').getBoundingClientRect();
    const there = [sheet.x + 0.3 * sheet.width, sheet.y + (521 / 1400) * sheet.height];
    mouse($('.page img'), 'mousemove', ...there);
    check($$('.ghost').length === 1, 'staff: it shows where a click would put it');
    mouse($('.page img'), 'mousedown', ...there);
    window.__findBars = true;
    mouse(document, 'mouseup', ...there);
    await wait(100);
    window.__findBars = false;
    check(text('#status').startsWith('4 bars on 1 line') && staffMarks().includes('Part 2') && staffMarks().endsWith('*') && !$('.ghost'),
      'staff: it is on that line: ' + text('#status') + staffMarks());
    // Backspace takes out what is selected: a bar, a staff or the line.
    const what = () => $('#pages').dataset.selected;
    const undo = async () => { $('#toast .undo').click(); await wait(100); };
    $('.bar-box[data-key="0/1"]').click();
    await wait(50);
    check(what() === 'bar' && $('#bar-remove kbd') && !$('#remove-line kbd'), 'backspace: a bar is selected: ' + what());
    key('Backspace');
    await wait(50);
    check(text('#status').startsWith('3 bars on 1 line') && $$('.bar-box').length === 3, 'backspace: it goes: ' + text('#status'));
    key('Backspace', { repeat: true });
    check($$('.bar-box').length === 3, 'backspace: held, it takes one only');
    await undo();
    check(text('#status').startsWith('4 bars on 1 line') && what() === 'bar', 'backspace: and is back: ' + text('#status'));
    $$('.staff-name')[1].click();
    await wait(50);
    check(what() === 'staff' && staffMarks().endsWith('*'), 'backspace: a staff is selected by its name: ' + what() + staffMarks());
    key('Delete');
    await wait(50);
    check(text('#status').startsWith('4 bars on 1 line') && !$('.bracket') && what() === 'line', 'backspace: the staff goes: ' + text('#status') + what());
    await undo();
    check($$('.bracket').length === 1 && what() === 'staff', 'backspace: the staff is back');
    // All as it was: two lines again.
    button('#line-parts', 'Separate here').click();
    await wait(50);
    check(text('#status').startsWith('8 bars on 2 lines'), 'staff: two lines again: ' + text('#status'));
    check($$('.line-tab').length === 2, 'backspace: a place to click beside each line: ' + $$('.line-tab').length);
    $$('.line-tab')[1].click();
    await wait(50);
    check(what() === 'line' && $('#remove-line kbd'), 'backspace: a line is selected beside it: ' + what());
    key('Backspace');
    await wait(50);
    check(text('#status').startsWith('4 bars on 1 line') && !$('.line-mark'), 'backspace: the line goes: ' + text('#status'));
    await undo();
    check(text('#status').startsWith('8 bars on 2 lines'), 'backspace: the line is back: ' + text('#status'));

    // A page put straight by hand: turned, and its corners shown.
    {
      const dialog = $('#adjust');
      const adjust = $$('.page-adjust');
      check(adjust.length === 1 && !$('.page-empty'), 'adjust: a button on the page: ' + adjust.length);
      const open = async () => { $('.page-adjust').click(); await until(() => dialog.open); };
      const corner = (i) => $$('#adjust .corner')[i];
      const shape = () => { const { width, height } = $('#adjust-frame').getBoundingClientRect(); return width / height; };
      const drag = (i, dx, dy) => {
        const { left, top } = corner(i).getBoundingClientRect();
        const send = (type, x, y) => corner(i).dispatchEvent(new PointerEvent(type, { clientX: x, clientY: y, pointerId: 1, bubbles: true, cancelable: true }));
        corner(i).setPointerCapture = () => {};
        const { width, height } = $('#adjust-frame').getBoundingClientRect();
        send('pointerdown', left + 5, top + 5);
        send('pointermove', left + 5 + dx * width, top + 5 + dy * height);
        send('pointerup', 0, 0);
      };
      await open();
      check(Math.abs(shape() - 1000 / 1400) < 0.01 && $$('#adjust .corner').length === 4, 'adjust: the page with its corners: ' + shape());
      check($('#adjust-reset').disabled && $('#adjust-flatten').checked, 'adjust: starts with the whole page');
      drag(0, 0.1, 0.2);
      $('#adjust-right').click();
      check(Math.abs(shape() - 1400 / 1000) < 0.01, 'adjust: turned, it is wide: ' + shape());
      // Its top left corner is at the top right now.
      check(Math.abs(parseFloat(corner(1).style.left) - 80) < 0.2 && Math.abs(parseFloat(corner(1).style.top) - 10) < 0.2,
        'adjust: the corners turn with it: ' + corner(1).style.cssText);
      drag(0, 1, 0.9);
      check($('#adjust-done').disabled, 'adjust: corners that cross are no page');
      drag(0, -1, -1);
      check(!$('#adjust-done').disabled, 'adjust: back, they are');

      // Each of these is undone by itself, and the score left alone.
      const as = () => [shape().toFixed(2), $('#adjust-flatten').checked, ...[0, 1, 2, 3].map((i) => corner(i).style.cssText)].join('|');
      const calls = (cmd) => __calls.filter((c) => c === cmd).length;
      const undone = calls('undo');
      const cmd = (k, more = {}) => key(k, { ctrlKey: true, metaKey: true, ...more });
      const states = [as()];
      const press = (k, more = {}) => corner(2).dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...more }));
      $('#adjust-flatten').click();
      states.push(as());
      press('ArrowLeft');
      press('ArrowLeft', { repeat: true });
      states.push(as());
      drag(3, 0.1, -0.1);
      states.push(as());
      drag(3, 0, 0);
      $('#adjust-reset').click();
      states.push(as());
      $('#adjust-left').click();
      states.push(as());
      check(new Set(states).size === 6 && $('#adjust-redo').disabled, 'adjust undo: six states: ' + states.join(' / '));
      cmd('z');
      check(as() === states[4], 'adjust undo: turned back');
      $('#adjust-undo').click();
      check(as() === states[3], 'adjust undo: the corners are back');
      window.__menu('undo');
      check(as() === states[2], 'adjust undo: not dragged, from the menu');
      corner(2).focus();
      cmd('z');
      check(as() === states[1] && document.activeElement === corner(2), 'adjust undo: held arrow keys are one change, and the corner stays selected');
      cmd('z');
      check(as() === states[0], 'adjust undo: flattened again');
      states.slice(1).forEach((then, i) => {
        if (i % 2) window.__menu('redo'); else cmd('z', { shiftKey: true });
        check(as() === then, 'adjust redo: ' + (i + 1));
      });
      check($('#adjust-redo').disabled, 'adjust redo: nothing more');
      cmd('z');
      $('#adjust-right').click();
      check($('#adjust-redo').disabled, 'adjust undo: nothing to redo after a change');
      while (!$('#adjust-undo').disabled) $('#adjust-undo').click();
      cmd('z');
      check(dialog.open && $('#adjust-reset').disabled, 'adjust undo: back to the start, and no further');
      await wait(50);
      check(calls('undo') === undone, 'adjust undo: the score behind it stays');

      $('#adjust-cancel').click();
      await wait(50);
      check(!dialog.open && !window.__adjusted, 'adjust: cancelled, nothing is read');

      await open();
      check($('#adjust-reset').disabled && $('#adjust-undo').disabled, 'adjust: and nothing kept');
      $('#adjust-left').click();
      drag(2, -0.1, -0.1);
      $('#adjust-done').click();
      await until(() => window.__adjusted && $('#rereading').hidden);
      const { index, adjust: { turns, corners, flatten } } = window.__adjusted;
      check(index === 0 && turns === 3 && flatten && corners.length === 4 && Math.abs(corners[2][0] - 0.9) < 0.001 && corners[0].join() === '0,0',
        'adjust: sent as set: ' + JSON.stringify(window.__adjusted));
      check($('#step-bars').getAttribute('aria-current') === 'step', 'adjust: its bars are checked next');
      // Read again, it's one change to the score.
      await until(() => $('.page-adjust') && !$('#undo').disabled);
      const adjusted = () => docs[selected].doc.adjusted[0];
      key('z', { ctrlKey: true, metaKey: true });
      await until(() => !adjusted() && !$('#redo').disabled);
      check(!adjusted(), 'adjust: undone once read');
      await open();
      check($('#adjust-reset').disabled, 'adjust: undone, it opens as before');
      $('#adjust-cancel').click();
      await wait(50);
      key('z', { ctrlKey: true, metaKey: true, shiftKey: true });
      await until(() => adjusted() && $('#redo').disabled);
      check(adjusted()?.turns === 3, 'adjust: and done again');
      // It opens as it was left, and what fails says so.
      await until(() => $('.page-adjust'));
      await open();
      check(!$('#adjust-reset').disabled && Math.abs(shape() - 1400 / 1000) < 0.01, 'adjust: opens as it was set');
      window.__adjustFails = true;
      $('#adjust-done').click();
      await until(() => text('#toast').includes('too dark'));
      check($('#rereading').hidden && $$('.bar-box').length === 8, 'adjust: the page stays when it fails');
      window.__adjustFails = false;
      $('#toast').textContent = '';

      // With no music found on it, the page says what may be wrong.
      const had = structuredClone(docs[selected].doc.structure);
      window.__found = { systems: [] };
      await open();
      $('#adjust-done').click();
      await until(() => $('.page-empty button'));
      check(text('#toast').includes('no music'), 'adjust: says there is still none: ' + text('#toast'));
      window.__found = had;
      await until(() => $('#rereading').hidden);
      await wait(50);
      $('.page-empty button').click();
      await until(() => dialog.open);
      $('#adjust-done').click();
      await until(() => $$('.bar-box').length === 8);
      check(!$('.page-empty'), 'adjust: not once there is some');
    }

    // Two staves drawn over the scan: connected, with a slur and a hairpin
    // over all three bars on the upper one.
    {
      const { drawPages, alignStaves } = await import('/rendering.js');
      // Staves whose barlines are beside each other's are made to line up.
      const box = (x0, x1, head = null) => ({ x0, x1, y0: 0, y1: 40, head });
      const uneven = [[box(200, 299, 90), box(205, 304, 95), box(260, 399, 0)], [box(300, 499), null, box(400, 500)]];
      check(alignStaves(uneven) === 90 && JSON.stringify(uneven.map((b) => b.map((s) => s && [s.x0, s.x1, s.head])))
        === '[[[205,304,90],[205,304,90],[205,304,90]],[[400,500,null],null,[400,500,null]]]', 'system: staves line up: ' + JSON.stringify(uneven));
      const page = document.createElement('div');
      page.className = 'page';
      page.append(document.createElement('img'));
      page.style.cssText = 'position: relative; width: 1000px; height: 400px';
      $('#pages').prepend(page);
      $('#pages').scrollTop = 0;
      const boxes = [0, 1, 2].map((i) => ({ x0: 100 + 250 * i, x1: 349 + 250 * i }));
      const staves = [100, 240].map((y0) => ({ x0: 100, y0, y1: y0 + 40 }));
      const bars = staves.flatMap(({ y0, y1 }, k) => boxes.map((b, i) => ({
        id: k + '/' + i,
        box: { ...b, y0, y1, head: null },
        next: i < 2 ? k + '/' + (i + 1) : null,
        music: async () => ({ musicxml: k ? PLAIN : ACROSS[i], measure: k || i === 0 ? 1 : 2, bars: 1, clef: i === 0, key: i === 0, time: i === 0,
          hairpins: k ? [false, false] : [i > 0, i < 2] }),
      })));
      drawPages([{ element: page, width: 1000, height: 400, heading: [], bars, systems: [{ staves, bars: boxes.map((_, i) => ['0/' + i, '1/' + i]) }],
        endings: [{ line: 0, bars: ['0/0', '0/1'], text: '1.', hook: true }, { line: 0, bars: ['0/2'], text: '2.', hook: false }] }]);
      const seen = (sel) => [...page.querySelectorAll(sel)].filter((e) => e.getAttribute('display') !== 'none').map((e) => e.getBoundingClientRect());
      await until(() => seen('.through').length === 3 && seen('.slur > path').length === 1, 10000);
      const { left, top } = page.getBoundingClientRect();
      const px = page.querySelector('.rendering').getBoundingClientRect().width / 1000;
      const through = seen('.through');
      check(through.length === 3 && through.every((r, i) => Math.abs(r.left - left - boxes[i].x1 * px) < 3 && Math.abs(r.top - top - 140 * px) < 2 && Math.abs(r.bottom - top - 240 * px) < 2),
        'system: each barline goes through to the next staff: ' + px + ' ' + through.map((r) => [r.left - left, r.top - top, r.bottom - top].map(Math.round)));
      check(seen('.bracket-line').length === 1 && seen('.bracket-line')[0].left < left + 100 * px, 'system: a bracket beside it');
      for (const [name, sel] of [['slur', '.slur > path'], ['hairpin', '.hairpin > polyline']]) {
        const lines = seen(sel);
        check(lines.length === 1 && lines[0].left < left + 350 * px && lines[0].right > left + 600 * px, 'system: one ' + name + ' over the barlines: '
          + lines.map((r) => [r.left - left, r.right - left].map(Math.round)));
      }
      // It is clear of the high note in the middle bar.
      const high = Math.min(...seen('.stem path, .notehead').map((r) => r.top));
      const slur = seen('.slur > path')[0];
      check(slur && slur.top < high, 'system: the slur is over the notes: ' + slur?.top + ' ' + high);
      const volta = seen('.endings > path');
      check(volta.length === 2 && volta[0].left < left + 105 * px && Math.abs(volta[0].right - left - 599 * px) < 10 * px
        && volta[1].left >= volta[0].right && Math.abs(volta[0].top - volta[1].top) < 1 && volta[0].bottom <= slur.top,
        'system: an ending is one bracket over its bars, clear of the slur: ' + volta.map((r) => [r.left - left, r.right - left, r.top - top].map(Math.round)));
      check([...page.querySelectorAll('.endings > text')].map((t) => t.textContent).join() === '1.,2.' && !page.querySelector('.voltaBracket'), 'system: with its number, once');
      window.__picture = page.querySelector('.rendering').outerHTML;
      drawPages([]);
      page.remove();
    }

    // Opened again, what isn't read is pointed out anew, and one can go on
    // without it: that is asked once.
    {
      window.__answer = 'discard';
      Object.assign(opened, { bars_checked: false, place: null });
      $('#recent-list button').click();
      await until(() => $$('.missed[data-id]').length === 2);
      check($$('.missed[data-id]').length === 2, 'missed: there again: ' + text('#status'));
      $('#step-bars').click();
      $('#bars-done').click();
      await until(() => $('#missed-choice').open);
      button('#missed-choice', 'Go on without').click();
      await until(() => stepAt() === 'step-notes');
      check(stepAt() === 'step-notes' && !$('.missed[data-id]'), 'missed: on to the notes without them: ' + stepAt());
      $('#step-bars').click();
      $('.bar-box').click();
      $('#bar-rest').click();
      check($$('.missed[data-id]').length === 2, 'missed: still outlined among the bars');
      $('#bars-done').click();
      await until(() => stepAt() === 'step-notes');
      check(stepAt() === 'step-notes' && !$('#missed-choice').open, 'missed: not asked twice: ' + stepAt() + text('#toast'));
    }

  } catch (e) {
    failures.push('the steps stopped: ' + (e.stack || e));
  }
  check(!/Couldn't|Can't/.test(text('#toast')), 'an error toast: ' + text('#toast'));
  await fetch('/result', { method: 'POST', body: JSON.stringify({ failures, errors: __errors, picture: window.__picture }) });
})();
`;

// ---- Serve, run Chrome, report ----

// Else the page would do nothing until the deadline.
new Script(stub, { filename: "stub.js" });

const dir = mkdtempSync(join(tmpdir(), "transcribr-smoke-"));
/// Copies directory `from` into `to`.
function copyDir(from, to) {
  mkdirSync(to, { recursive: true });
  for (const name of readdirSync(from)) {
    const [src, dst] = [join(from, name), join(to, name)];
    if (statSync(src).isDirectory()) copyDir(src, dst);
    else copyFileSync(src, dst);
  }
}
copyDir("dist", dir);
writeFileSync(join(dir, "stub.js"), stub);
// The page stays loading (an image the server holds back) until the
// steps post their result, so Chrome doesn't call it done before them.
const index = readFileSync(join(dir, "index.html"), "utf8")
  .replace('<script type="module"', '<script src="stub.js"></script>\n<script type="module"')
  .replace("</body>", '<img src="hold.png" alt="" hidden>\n</body>');
writeFileSync(join(dir, "index.html"), index);

let release;
const held = [];
const result = new Promise((resolve) => (release = resolve));
const types = { ".html": "text/html", ".js": "text/javascript", ".mjs": "text/javascript", ".css": "text/css" };
const server = createServer((req, res) => {
  const path = decodeURIComponent(new URL(req.url, "http://x").pathname);
  if (path === "/result") {
    let body = "";
    req.on("data", (d) => (body += d));
    req.on("end", () => {
      res.end();
      release(JSON.parse(body));
      held.forEach((r) => r.end(png(1, 1)));
    });
    return;
  }
  if (path === "/hold.png") return held.push(res.writeHead(200, { "content-type": "image/png" }));
  const file = join(dir, path);
  if (!existsSync(file)) return res.writeHead(404).end();
  res.writeHead(200, { "content-type": types[extname(file)] ?? "application/octet-stream" });
  res.end(readFileSync(file));
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const url = `http://127.0.0.1:${server.address().port}/index.html`;

const which = process.platform === "win32" ? "where" : "which";
const chrome = [
  process.env.CHROME,
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/Applications/Chromium.app/Contents/MacOS/Chromium",
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe",
  "google-chrome",
  "google-chrome-stable",
  "chromium",
  "chromium-browser",
].find((c) => c && (/[\\/]/.test(c) ? existsSync(c) : spawnSync(which, [c]).status === 0));
if (!chrome) {
  console.error("smoke: no Chrome found; set CHROME to its path");
  process.exit(2);
}
// In real time: a virtual clock would run ahead of work done off the
// main thread, such as compiling Verovio's WebAssembly.
const child = spawn(chrome, ["--headless=new", "--disable-gpu", "--no-sandbox", "--window-size=1400,1000", "--dump-dom", url], {
  stdio: "ignore",
});
// Ample: on a busy machine, starting Verovio alone can take half a minute.
const DEADLINE = 180_000;
let deadline;
const outcome = await Promise.race([result, new Promise((r) => (deadline = setTimeout(() => r(null), DEADLINE)))]);
clearTimeout(deadline);
child.kill();
server.close();
rmSync(dir, { recursive: true, force: true });

if (!outcome) {
  console.error(`smoke: the steps didn't finish in ${DEADLINE / 1000} s`);
  process.exit(1);
}
const { failures, errors, picture } = outcome;
// The two staves drawn, to look at.
if (process.env.SMOKE_PICTURE && picture) writeFileSync(process.env.SMOKE_PICTURE, picture);
for (const f of failures) console.error("✗ " + f);
for (const e of errors) console.error("✗ " + e);
if (failures.length || errors.length) process.exit(1);
console.log("smoke: the Bars step, the notes step, the parts and the way between the steps render and respond");

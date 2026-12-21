// Smoke test of the built window (`npm run build` first): serves dist/
// with the Tauri backend replaced by a stand-in answering from a small
// made-up sheet, drives the Bars step and the notes step in headless
// Chrome, and fails if anything that should render doesn't, or a script
// error or error toast shows up. Usage: `npm run smoke` (Chrome from
// $CHROME, else found where it's usually installed).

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
const opened = {
  pages: [{ width: 1000, height: 1400 }],
  session: { parts: [{ name: "Part 1", measures }], instrument: null },
  flagged: [[0, 3]],
  instruments: [],
  structure,
  bars_checked: false,
};

// A one-bar score for every reading, so Verovio draws something.
const MUSICXML = `<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="4.0"><part-list><score-part id="P1"><part-name></part-name></score-part></part-list>
<part id="P1"><measure number="1"><attributes><divisions>1</divisions><key><fifths>0</fifths></key>
<time><beats>4</beats><beat-type>4</beat-type></time><clef><sign>G</sign><line>2</line></clef></attributes>
<note><rest measure="yes"/><duration>4</duration><voice>1</voice></note></measure></part></score-partwise>`;

/// A blank grayscale PNG.
function png(width, height) {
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
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", header),
    chunk("IDAT", deflateSync(rows)),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

// ---- In the page: the stand-in backend, then the steps ----

const stub = `
window.__errors = [];
addEventListener('error', (e) => __errors.push('error: ' + e.message + ' (' + e.filename + ':' + e.lineno + ')'));
addEventListener('unhandledrejection', (e) => __errors.push('rejection: ' + (e.reason && (e.reason.stack || e.reason))));
const opened = ${JSON.stringify(opened)};
const PNG = Uint8Array.from(atob('${png(100, 140).toString("base64")}'), (c) => c.charCodeAt(0)).buffer;
const MUSICXML = ${JSON.stringify(MUSICXML)};
const measures = opened.session.parts[0].measures;
const source = (i) => (measures[i].same_as ?? null) === null ? i : source(measures[i].same_as);
const shape = (i) => JSON.stringify(measures[i].readings[0].voices.map((v) => v.events.map((e) => e.pitches)));
const flagged = () => opened.flagged.filter(([, i]) => !measures[i].reviewed);
// A second part, added later: by the first, its key is wrong at bar 2.
const second = structuredClone(opened);
const docs = [{ label: 'Smoke', doc: opened, instrument: null }];
let selected = 0;
const isSecond = () => docs[selected].doc === second;
const flaggedIn = (doc) => (doc === second ? second.flagged : flagged());
const show = () => structuredClone({ ...docs[selected].doc, flagged: flaggedIn(docs[selected].doc) });
const differences = () => isSecond() && second.structure.systems[0].bars[1].keys[0] !== -2
  ? [{ bar: null, number: null, about: 'bar_count', own: 8, others: 9, after: 2 }, { bar: 1, number: 2, about: 'key', others: -2 }]
  : [];
const view = () => ({
  title: 'Smoke',
  parts: docs.map((d, i) => ({
    label: d.label, instrument: d.instrument, instruments: ['Trombone', 'Bass'], bars: 8,
    bars_checked: d.doc.bars_checked, flagged: flaggedIn(d.doc).length, reviewed: 0,
    disagreements: i === selected ? differences().length : 0, current: i === selected,
  })),
});
window.__calls = [];
window.__TAURI__ = {
  core: {
    invoke: async (cmd, args = {}) => {
      __calls.push(cmd);
      switch (cmd) {
        case 'initial_files': return ['/smoke.pdf'];
        case 'open_files':
          if (args.add) {
            docs.push({ label: 'Low brass', doc: second, instrument: 'Bass' });
            selected = 1;
          }
          return { ...show(), failed: args.add ? ['bad.pdf: not a PDF'] : [] };
        case 'pick_files': return ['/Smoke-Bass.pdf', '/bad.pdf'];
        case 'parts': return view();
        case 'disagreements': return differences();
        case 'keep_bars': docs[selected].doc.structure = structuredClone(args.structure); return;
        case 'select_part': selected = args.index; return show();
        case 'move_part': {
          const now = docs[selected];
          docs.splice(args.to, 0, ...docs.splice(args.from, 1));
          selected = docs.indexOf(now);
          return view();
        }
        case 'remove_part': docs.splice(args.index, 1); selected = 0; return view();
        case 'export': return { path: '/tmp/Smoke.musicxml', blank: [], warnings: ['Low brass: 8 bars, not 9'] };
        case 'page_image': return PNG.slice(0);
        case 'set_structure':
          // The measures are where the bars are now.
          args.structure.systems.flatMap((l) => l.bars).forEach((b, i) =>
            Object.assign(measures[i].location.bounds, { x0: b.x0, x1: b.x1 }));
          Object.assign(opened, { structure: args.structure, bars_checked: true });
          return structuredClone(opened);
        case 'reading_musicxml': return MUSICXML;
        case 'draft_musicxml': throw { kind: 'short', voice: 0, by: { num: 1, den: 4 } };
        case 'lookalikes':
          return measures.map((_, i) => i).filter((i) => i !== args.measure && measures[i].readings[0].voices.length
            && shape(i) === shape(args.measure) && source(i) !== source(args.measure));
        case 'link': Object.assign(measures[args.measure], { same_as: source(args.to), reviewed: true }); return flagged();
        case 'unlink': Object.assign(measures[args.measure], { same_as: null }); return flagged();
        case 'choose': measures[args.measure].reviewed = true; return flagged();
        default: throw 'not in the smoke test: ' + cmd;
      }
    },
  },
  event: { listen: async () => {} },
  webview: { getCurrentWebview: () => ({ onDragDropEvent: async () => {} }) },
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
const button = (sel, label) => $$(sel + ' button').find((b) => b.textContent.trim().startsWith(label));
const key = (k) => document.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true }));
const mouse = (target, type, x, y) =>
  target.dispatchEvent(new MouseEvent(type, { bubbles: true, clientX: x, clientY: y, button: 0 }));

(async () => {
  try {
    await until(() => $$('.bar-box').length > 0, 15000);
    await wait(100);

    // The Bars step.
    check(text('#status').startsWith('8 bars on 2 lines'), 'bars: status ' + text('#status'));
    check($$('.bar-box').length === 8, 'bars: 8 bar boxes, not ' + $$('.bar-box').length);
    check($$('.barline-handle').length === 10, 'bars: 10 barline handles, not ' + $$('.barline-handle').length);
    check($$('#lines li').length === 2, 'bars: 2 lines listed');
    check($$('.bar-box.flagged').length === 1, 'bars: one unsure bar');
    check(!$('#add-line').hidden && !$('#bars-done').hidden && $('#to-export').hidden, 'bars: header buttons');

    $('.bar-box[data-key="0/1"]').click();
    await wait(100);
    check(text('#bar-title') === 'Bar 2', 'bars: bar 2 selected, title ' + text('#bar-title'));
    check($$('#barline-after button').length === 6, 'bars: six barline choices');
    check($('#bar-crop').width > 0, 'bars: the crop is drawn');
    button('#barline-after', 'End + start').click();
    await wait(100);
    check($$('.mark.repeat_both').length === 1, 'bars: an end + start repeat is marked');

    // The time and key: where they're set, by the bar's number.
    const signs = () => $$('.bar-number .signatures').map((s) => s.closest('.box').dataset.key + ' ' + s.textContent).join(', ');
    const set = (sel, value) => { $(sel).value = value; $(sel).dispatchEvent(new Event('change')); };
    check(signs() === '0/0 4/4 ♮', 'bars: only bar 1 states its signatures: ' + signs());
    set('#bar-signatures .time', '3/4');
    set('#bar-signatures .key', '-2');
    await wait(50);
    check(signs() === '0/0 4/4 ♮, 0/1 3/4 2♭', 'bars: bar 2 set to 3/4 and 2 flats: ' + signs());
    set('#bar-signatures .time', 'other');
    check($('#bar-signatures .time').hidden && !$('.time-other').hidden, 'bars: another time can be typed');
    set('.time-other', '11/8');
    await wait(50);
    check($('#bar-signatures .time').value === '11/8', 'bars: 11/8 taken, not ' + $('#bar-signatures .time').value);
    set('#bar-signatures .time', '');
    set('#bar-signatures .key', '');
    await wait(50);
    check(signs() === '0/0 4/4 ♮', 'bars: back to no change: ' + signs());

    // Drag the barline after bar 2 to the right.
    const handle = $('.barline-handle[data-key="0/1"][data-edge="end"]');
    const before = $('.bar-box[data-key="0/1"]').style.width;
    const r = handle.getBoundingClientRect();
    mouse(handle, 'mousedown', r.x + 5, r.y + 5);
    mouse(document, 'mousemove', r.x + 40, r.y + 5);
    mouse(document, 'mouseup', r.x + 40, r.y + 5);
    await wait(100);
    check($('.bar-box[data-key="0/1"]').style.width !== before, 'bars: dragging a barline moves it');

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

    $('#bars-done').click();
    await wait(1500);

    // The notes step, on the bar to check (bar 4).
    check(__calls.includes('set_structure'), 'notes: the bars were sent');
    check(text('#measure-title') === 'Bar 4', 'notes: bar 4 to check, title ' + text('#measure-title'));
    check($('#crop').width > 0, 'notes: the crop is drawn');
    check($$('#readings li').length === 2, 'notes: two readings listed');
    await until(() => $$('#readings svg').length > 0 || /Couldn't draw/.test(text('#readings')), 30000);
    check($$('#readings svg').length > 0, 'notes: readings drawn as notation: ' + text('#readings'));
    check(text('#same-body').includes('Looks like'), 'notes: lookalikes offered: ' + text('#same-body'));
    // Bars 1, 3 and 6, and 5, which follows 1.
    check($$('.box.lookalike').length === 4, 'notes: 4 lookalikes highlighted, not ' + $$('.box.lookalike').length);
    const chip = button('#same-body .same-row', '3');
    chip.dispatchEvent(new MouseEvent('mouseenter'));
    check($('.box[data-key="0/2"]').classList.contains('hovered'), 'notes: hovering a chip highlights its bar');
    chip.dispatchEvent(new MouseEvent('mouseleave'));
    check(!$('.box[data-key="0/2"]').classList.contains('hovered'), 'notes: and stops');
    const auto = $('.box[data-key="0/4"]');
    check(auto.classList.contains('linked') && auto.classList.contains('auto') && auto.dataset.same === '= 1',
      'notes: bar 5 shows its automatic link to bar 1');
    const unrelated = $('.box[data-key="0/7"]');
    check(!unrelated.classList.contains('linked') && !unrelated.dataset.same, 'notes: the link of bar 8, unrelated, is hidden');
    const numbers = $$('.box .bar-number').map((n) => n.textContent).join(' ');
    check(numbers === '1 3 4 5 6', 'notes: the related bars are numbered, not: ' + numbers);

    button('#same-body', 'Link all').click();
    await wait(200);
    check($$('.box.linked').length === 4, 'notes: after Link all, 4 linked bars, not ' + $$('.box.linked').length);
    check(text('#same-body').includes('Followed by'), 'notes: the bar lists its followers');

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
    check($('#measure-signatures .key').value === '', 'notes: bar 3 has no key change');
    set('#measure-signatures .key', '1');
    await wait(300);
    check(__calls.filter((c) => c === 'set_structure').length === sent + 1, 'notes: a key change is sent');
    check(text('#measure-title') === 'Bar 3', 'notes: it stays on bar 3, not ' + text('#measure-title'));
    check($('#measure-signatures .key').value === '1', 'notes: bar 3 shows its key');
    set('#measure-signatures .key', '');
    await wait(300);

    key('e');
    await wait(300);
    check($('#measure-signatures').hidden, 'notes: no signatures while writing a bar');
    check(!$('#editor').hidden, 'notes: E opens the rhythm editor');
    check($$('#chips .chip:not(.end)').length === 4, 'notes: the editor shows 4 notes, not ' + $$('#chips .chip:not(.end)').length);
    check(text('#fit').length > 0, 'notes: the editor says whether the bar adds up');
    key('c');
    key('ArrowUp');
    await wait(100);
    const pitches = $$('#chips .pitch').map((p) => p.textContent).join(' ');
    check(pitches === 'C4 G♯4 B4 G4', 'notes: C, then ↑, change the pitches, not: ' + pitches);
    key('Escape');
    await wait(100);
    check($('#editor').hidden, 'notes: Escape closes it');

    // Finishing a bar leads to the next unresolved one, flagged or not:
    // from bar 4 past the linked 5 and 6 to 7, then around to 2.
    $('.box[data-key="0/3"]').click();
    await wait(200);
    for (const [bar, status] of [['Bar 7', '2 unflagged bars left'], ['Bar 2', '1 unflagged bar left']]) {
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
    check($$('#export-parts .part').length === 2 && $('#instrument-field').hidden, 'parts: both are in the export');
    check(text('#export-parts').includes('Low brass (Bass)'), 'parts: with their instruments: ' + text('#export-parts'));
    check(text('#export-summary').includes('2 parts'), 'parts: summary ' + text('#export-summary'));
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
  } catch (e) {
    failures.push('the steps stopped: ' + (e.stack || e));
  }
  check(!/Couldn't|Can't/.test(text('#toast')), 'an error toast: ' + text('#toast'));
  await fetch('/result', { method: 'POST', body: JSON.stringify({ failures, errors: __errors }) });
})();
`;

// ---- Serve, run Chrome, report ----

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

const chrome = [
  process.env.CHROME,
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/Applications/Chromium.app/Contents/MacOS/Chromium",
  "google-chrome",
  "google-chrome-stable",
  "chromium",
  "chromium-browser",
].find((c) => c && (c.includes("/") ? existsSync(c) : spawnSync("which", [c]).status === 0));
if (!chrome) {
  console.error("smoke: no Chrome found; set CHROME to its path");
  process.exit(2);
}
// In real time: a virtual clock would run ahead of work done off the
// main thread, such as compiling Verovio's WebAssembly.
const child = spawn(chrome, ["--headless=new", "--disable-gpu", "--no-sandbox", "--window-size=1400,1000", "--dump-dom", url], {
  stdio: "ignore",
});
const DEADLINE = 90_000;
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
const { failures, errors } = outcome;
for (const f of failures) console.error("✗ " + f);
for (const e of errors) console.error("✗ " + e);
if (failures.length || errors.length) process.exit(1);
console.log("smoke: the Bars step, the notes step and the parts render and respond");

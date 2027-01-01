//! Writing a score as MuseScore does, so that it needn't be installed: the
//! `.mscx` file inside a `.mscz` ([`crate::mscz`] packs it).
//!
//! It is made from the finished score document, which has all our score model
//! holds and is also what scores are merged as. Those merged can come from
//! other programs and have things in them that we never write; what there is
//! no place for here is told in [`Mscx::left_out`] rather than lost silently.
//!
//! The format has no description but MuseScore itself. This is written as
//! MuseScore 4.7 writes the same music; `cargo xtask round-trip` has it read
//! back.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use quick_xml::escape::partial_escape;
use transcribr_ir::Rational;
use transcribr_musicxml::{credits, sign_kind, signs, type_and_dots, Element};

use crate::instrument;
use crate::mscz::played;

/// The version of the format.
pub const VERSION: &str = "4.70";

pub struct Mscx {
    pub score: String,
    /// It has bars of rest printed as one, which the style has to allow.
    pub multi_rests: bool,
    /// What of the document isn't in it, for a person to read.
    pub left_out: Vec<String>,
}

/// Where something is: in which bar, how far into it, and in which voice.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    bar: usize,
    offset: Rational,
    voice: usize,
}

#[derive(Default)]
struct Bar {
    /// Nothing until it is known.
    length: Option<Rational>,
    /// Only what changes here.
    key: Option<i64>,
    time: Option<(i64, i64, Option<i64>)>,
    /// By where they are.
    clefs: Vec<(Rational, String)>,
    pickup: bool,
    new_line: bool,
    multi_rest: Option<usize>,
    repeat_start: bool,
    repeat_end: bool,
    /// How its right barline looks, if not as usual.
    barline: Option<&'static str>,
    voices: BTreeMap<usize, Vec<Event>>,
    /// What is written over or under the notes.
    marks: Vec<Mark>,
}

/// Something in a voice between its notes.
#[derive(Clone, Debug)]
struct Mark {
    voice: usize,
    offset: Rational,
    /// Of those at the same place: ends of lines, then the rest, then starts.
    order: u8,
    xml: String,
}

struct Event {
    onset: Rational,
    duration: Rational,
    kind: String,
    dots: usize,
    /// Rests for the whole bar.
    whole_bar: bool,
    hidden: bool,
    /// How many in the time of how many.
    tuplet: Option<(i64, i64)>,
    tuplet_start: bool,
    tuplet_stop: bool,
    /// Empty for a rest.
    notes: Vec<Note>,
    /// Over it, or under.
    fermata: Option<&'static str>,
    breath: Option<&'static str>,
    /// What goes in the chord before and after its notes.
    before: String,
    after: String,
    trill_line: bool,
    /// Slurs that end and start here, in order: number and whether it starts.
    slurs: Vec<(String, bool)>,
    lyrics: Vec<Lyric>,
}

/// A syllable sung on a note.
struct Lyric {
    /// Counting from 0.
    verse: i64,
    text: String,
    /// "begin", "middle" or "end"; `None` for a whole word.
    syllabic: Option<&'static str>,
    /// Followed by a line for as long as it's held.
    extended: bool,
    /// From its note to the last one it's held over.
    held: Rational,
}

impl Event {
    fn end(&self) -> Rational {
        self.onset + self.duration
    }
}

struct Note {
    /// As it sounds, and its spelling there and as written.
    pitch: i64,
    spelling: i64,
    written: i64,
    accidental: Option<&'static str>,
    /// The accidental says what the key or an earlier one already does.
    courtesy: bool,
    hidden: bool,
    /// Steps from C0, as written.
    height: i64,
    head: Option<&'static str>,
    tie_start: bool,
    tie_stop: bool,
    /// Glissandos as slurs are, and whether wavy.
    glissandos: Vec<(String, bool, bool)>,
    /// Ends of ties and glissandos.
    lines: String,
}

/// A staff, and the instrument it is of.
struct Part {
    /// How many staves the instrument has, said of its first; 0 for the
    /// others.
    staves: usize,
    name: String,
    short_name: String,
    /// What it is played on, whatever it is called.
    instrument: String,
    sound: Option<String>,
    /// Diatonic steps and semitones, from written to sounding.
    transpose: (i64, i64),
    /// By their ids: number and name.
    drums: BTreeMap<String, (i64, String)>,
    /// The key where it has been read to.
    key: Option<i64>,
    /// Which note is on the top line, counting steps from C0.
    top_line: i64,
    /// By number: line, head and name.
    kit: BTreeMap<i64, (i64, &'static str, String)>,
    bars: Vec<Bar>,
}

impl Part {
    /// The event at this place in a voice of a bar.
    fn event_mut(&mut self, (bar, voice, e): (usize, usize, usize)) -> Option<&mut Event> {
        self.bars[bar].voices.get_mut(&voice)?.get_mut(e)
    }
}

/// The whole score's, over the top staff.
#[derive(Default)]
struct System {
    /// Tempos and rehearsal marks.
    marks: BTreeSet<(usize, (i64, i64), String)>,
    /// By the bar they start in: the bar they end in, hooked or open, and
    /// what is printed.
    endings: BTreeMap<usize, (Option<usize>, bool, String)>,
}

/// Writes `musicxml`, a score document.
pub fn write(musicxml: &str) -> Result<Mscx, String> {
    let root = Element::parse(musicxml)?;
    let mut left_out = BTreeSet::new();
    let mut system = System::default();
    let mut parts = Vec::new();
    for entry in root.find("part-list").iter().flat_map(|l| &l.children) {
        if entry.is("part-group") {
            left_out.insert("groups of staves".to_string());
        }
        let id = entry.get("id").filter(|_| entry.is("score-part"));
        let Some(part) = id.and_then(|id| root.all("part").find(|p| p.get("id") == Some(id)))
        else {
            continue;
        };
        let attributes = part.all("measure").flat_map(|m| m.all("attributes"));
        let staves = attributes.filter_map(|a| a.number_of("staves")).max();
        let staves = staves.unwrap_or(1).max(1);
        if changes_staves(part) {
            left_out.insert("voices that change staves".to_string());
        }
        for staff in 1..=staves {
            let mut own = read_part(entry, part, staff, &mut system, &mut left_out);
            own.staves = if staff == 1 { staves as usize } else { 0 };
            parts.push(own);
        }
    }
    let bars = parts.iter().map(|p| p.bars.len()).max().unwrap_or(0);
    if bars == 0 {
        return Err("there is no music in it".to_string());
    }
    for part in &mut parts {
        part.bars.resize_with(bars, Bar::default);
    }
    let lengths = lengths(&parts);
    for part in &mut parts {
        mark_courtesies(part);
        connect(part, &lengths, &mut left_out);
        hold_lyrics(part, &lengths);
    }
    add_system(&mut parts[0], &system, &lengths);

    let multi_rests = parts
        .iter()
        .flat_map(|p| &p.bars)
        .any(|b| b.multi_rest.is_some());
    let by = credits(musicxml)?;
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<museScore version=\"{VERSION}\">\n<Score>\n\
         <Division>480</Division>\n<showInvisible>1</showInvisible>\n\
         <showUnprintable>1</showUnprintable>\n<showFrames>1</showFrames>\n\
         <showMargins>0</showMargins>\n"
    );
    for (name, value) in [
        ("arranger", &by.arranger),
        ("composer", &by.composer),
        ("lyricist", &by.lyricist),
        ("workTitle", &by.title),
    ] {
        let value = partial_escape(value.as_deref().unwrap_or_default());
        let _ = writeln!(out, "<metaTag name=\"{name}\">{value}</metaTag>");
    }
    let instruments = parts.iter().enumerate().filter(|(_, p)| p.staves > 0);
    for (id, (index, part)) in instruments.enumerate() {
        let staves = &parts[index..index + part.staves];
        write_instrument(&mut out, part, staves, id + 1);
    }
    let signs: Vec<_> = signs(musicxml)?;
    let repeats: Vec<(bool, bool)> = (0..bars)
        .map(|bar| {
            let any = |f: fn(&Bar) -> bool| parts.iter().any(|p| f(&p.bars[bar]));
            (any(|b| b.repeat_start), any(|b| b.repeat_end))
        })
        .collect();
    for (index, part) in parts.iter().enumerate() {
        let _ = writeln!(out, "<Staff id=\"{}\">", index + 1);
        if index == 0 {
            out.push_str("<VBox><height>10</height></VBox>\n");
        }
        let rests = rest_breaks(part, multi_rests);
        let mut time = Rational::WHOLE;
        for (number, bar) in part.bars.iter().enumerate() {
            if let Some((beats, unit, _)) = bar.time {
                time = Rational::new(beats, unit);
            }
            let length = lengths[number];
            let mut start = "<Measure>\n".to_string();
            if length != time {
                start = format!("<Measure len=\"{}\">\n", fraction(length));
            }
            out.push_str(&start);
            if bar.pickup {
                out.push_str("<irregular>1</irregular>\n");
            }
            if index == 0 && repeats[number].0 {
                out.push_str("<startRepeat/>\n");
            }
            if index == 0 && repeats[number].1 {
                let _ = writeln!(out, "<endRepeat>{}</endRepeat>", times(&system, number));
            }
            if rests.contains(&number) {
                out.push_str("<breakMultiMeasureRest>1</breakMultiMeasureRest>\n");
            }
            if index == 0 {
                let next = parts.iter().filter_map(|p| p.bars.get(number + 1));
                if next.into_iter().any(|b| b.new_line) {
                    out.push_str("<LayoutBreak><subtype>line</subtype></LayoutBreak>\n");
                }
                for sign in signs.iter().filter(|s| s.measure == number) {
                    out.push_str(&played(sign));
                }
            }
            write_bar(&mut out, part, number, length);
            out.push_str("</Measure>\n");
        }
        out.push_str("</Staff>\n");
    }
    out.push_str("</Score>\n</museScore>\n");
    Ok(Mscx {
        score: out,
        multi_rests,
        left_out: left_out.into_iter().collect(),
    })
}

/// How many times the music before the repeat sign in `bar` is played: once
/// more than the endings over it say, else twice.
fn times(system: &System, bar: usize) -> i64 {
    let over = |(start, ending): (&usize, &(Option<usize>, bool, String))| {
        (*start..=ending.0.unwrap_or(*start))
            .contains(&bar)
            .then(|| ending_numbers(&ending.2))
    };
    let last = system.endings.iter().filter_map(over).flatten().max();
    last.map_or(2, |n| n.clamp(1, 98) + 1)
}

fn ending_numbers(printed: &str) -> Vec<i64> {
    printed
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|n| n.parse().ok())
        .collect()
}

/// Where MuseScore mustn't go on with a multi-bar rest: at the second of two
/// bars of rest that aren't in the same one.
fn rest_breaks(part: &Part, any: bool) -> BTreeSet<usize> {
    let rests = |bar: &Bar| bar.voices.values().flatten().all(|e| e.notes.is_empty());
    let mut within = 0;
    let mut breaks = BTreeSet::new();
    for (index, bar) in part.bars.iter().enumerate().filter(|_| any) {
        let after_rest = index > 0 && rests(&part.bars[index - 1]);
        if after_rest && rests(bar) && (bar.multi_rest.is_some() || index >= within) {
            breaks.insert(index);
        }
        if let Some(count) = bar.multi_rest {
            within = index + count;
        }
    }
    breaks
}

/// How long each bar is: as its longest voice, or by the time signature if
/// there is nothing in it.
fn lengths(parts: &[Part]) -> Vec<Rational> {
    let mut time = Rational::WHOLE;
    (0..parts[0].bars.len())
        .map(|bar| {
            let here = || parts.iter().map(|p| &p.bars[bar]);
            if let Some((beats, unit, _)) = here().find_map(|b| b.time) {
                time = Rational::new(beats, unit);
            }
            here().filter_map(|b| b.length).max().unwrap_or(time)
        })
        .collect()
}

/// `n` as MuseScore writes fractions.
fn fraction(n: Rational) -> String {
    format!("{}/{}", n.num(), n.den())
}

/// Which staff of its part a note or mark is on, counting from 1.
fn staff_of(e: &Element) -> i64 {
    e.number_of("staff").unwrap_or(1)
}

/// Whether a voice goes from one staff to another within a bar, as a piano's
/// can.
fn changes_staves(part: &Element) -> bool {
    part.all("measure").any(|m| {
        let mut staves: BTreeMap<i64, i64> = BTreeMap::new();
        m.all("note").any(|n| {
            let voice = n.number_of("voice").unwrap_or(1);
            *staves.entry(voice).or_insert(staff_of(n)) != staff_of(n)
        })
    })
}

/// Reads a staff of a part of the document, counting from 1.
fn read_part(
    entry: &Element,
    part: &Element,
    staff: i64,
    system: &mut System,
    left_out: &mut BTreeSet<String>,
) -> Part {
    let own = |name: &str| entry.text_of(name).unwrap_or_default().to_string();
    let mut drums = BTreeMap::new();
    for midi in entry.all("midi-instrument") {
        let id = midi.get("id").unwrap_or_default();
        let name = entry
            .all("score-instrument")
            .find(|i| i.get("id") == Some(id))
            .and_then(|i| i.text_of("instrument-name"));
        if let Some(number) = midi.number_of("midi-unpitched") {
            let drum = (number - 1, name.unwrap_or_default().to_string());
            drums.insert(id.to_string(), drum);
        }
    }
    let mut read = Part {
        staves: 1,
        name: own("part-name"),
        short_name: own("part-abbreviation"),
        instrument: entry
            .find("score-instrument")
            .and_then(|i| i.text_of("instrument-name"))
            .unwrap_or_default()
            .to_string(),
        sound: entry
            .all("score-instrument")
            .find_map(|i| i.text_of("instrument-sound"))
            .map(str::to_string),
        transpose: (0, 0),
        drums,
        key: None,
        top_line: TREBLE_TOP,
        kit: BTreeMap::new(),
        bars: Vec::new(),
    };
    let mut voices: BTreeSet<i64> = BTreeSet::new();
    let notes = part.all("measure").flat_map(|m| m.all("note"));
    for note in notes.filter(|n| staff_of(n) == staff) {
        voices.insert(note.number_of("voice").unwrap_or(1));
    }
    // As they are numbered, if that is as MuseScore does.
    let as_numbered = voices.iter().all(|v| (1..=4).contains(v));
    let voice_of = |note: &Element| {
        let number = note.number_of("voice").unwrap_or(1);
        if as_numbered {
            number as usize - 1
        } else {
            voices.iter().position(|&v| v == number).unwrap_or(0)
        }
    };
    let mut whole = 4;
    let mut wedge: Option<(Place, bool, bool)> = None;
    let mut ending: Option<usize> = None;
    // Lines, whose other end can be in a later bar.
    let mut lines: Vec<(usize, Mark)> = Vec::new();
    for (index, measure) in part.all("measure").enumerate() {
        let mut bar = Bar {
            pickup: measure.get("implicit") == Some("yes"),
            ..Bar::default()
        };
        let mut at = Rational::ZERO;
        let mut furthest = Rational::ZERO;
        for e in &measure.children {
            let length = |whole| Rational::new(e.number_of("duration").unwrap_or(0), whole);
            let moved = Rational::new(e.number_of("offset").unwrap_or(0), whole);
            match e.name.as_str() {
                "attributes" => {
                    if let Some(divisions) = e.number_of("divisions") {
                        whole = divisions.max(1) * 4;
                    }
                    read_attributes(e, at, (index, staff), &mut read, &mut bar, left_out);
                }
                "print" => {
                    let new = |what| e.get(what) == Some("yes");
                    bar.new_line |= index > 0 && (new("new-system") || new("new-page"));
                }
                "barline" => {
                    let left = e.get("location") == Some("left");
                    let repeat = e.find("repeat").and_then(|r| r.get("direction"));
                    bar.repeat_start |= repeat == Some("forward");
                    bar.repeat_end |= repeat == Some("backward");
                    if !left && repeat.is_none() {
                        bar.barline = match e.text_of("bar-style").unwrap_or_default() {
                            "light-light" => Some("double"),
                            "light-heavy" => Some("end"),
                            "dashed" => Some("dashed"),
                            "dotted" => Some("dotted"),
                            _ => bar.barline,
                        };
                    }
                    for sign in e.all("ending") {
                        let numbers = sign.get("number").unwrap_or("1");
                        let text = Some(sign.text.trim()).filter(|t| !t.is_empty());
                        match (sign.get("type"), ending) {
                            (Some("start"), _) => {
                                let printed = text.unwrap_or(numbers).to_string();
                                let new = (None, false, printed);
                                system.endings.entry(index).or_insert(new);
                                ending = Some(index);
                            }
                            (kind, Some(start)) => {
                                if let Some(known) = system.endings.get_mut(&start) {
                                    if known.0.is_none() {
                                        known.0 = Some(index);
                                        known.1 = kind == Some("stop");
                                    }
                                }
                                ending = None;
                            }
                            _ => {}
                        }
                    }
                    if e.find("fermata").is_some() {
                        left_out.insert("fermatas over barlines".to_string());
                    }
                }
                "direction" | "harmony" if staff_of(e) != staff => {}
                "direction" => {
                    let offset = (at + moved).max(Rational::ZERO);
                    let place = Place {
                        bar: index,
                        offset,
                        voice: 0,
                    };
                    let below = e.get("placement") == Some("below");
                    for printed in e.all("direction-type").flat_map(|t| &t.children) {
                        if sign_kind(e, printed).is_some() {
                            continue;
                        }
                        match printed.name.as_str() {
                            "wedge" => match (printed.get("type"), wedge) {
                                (Some("stop"), Some((from, crescendo, below))) => {
                                    let (kind, side) = (
                                        if crescendo { 0 } else { 1 },
                                        if below { "down" } else { "up" },
                                    );
                                    let hairpin = format!(
                                        "<HairPin><subtype>{kind}</subtype>\
                                         <direction>{side}</direction></HairPin>"
                                    );
                                    line(&mut lines, "HairPin", &hairpin, from, place);
                                    wedge = None;
                                }
                                (Some(kind @ ("crescendo" | "diminuendo")), _) => {
                                    wedge = Some((place, kind == "crescendo", below));
                                }
                                _ => {}
                            },
                            "metronome" | "rehearsal" => match system_mark(printed) {
                                Some(xml) => {
                                    let at = (offset.num(), offset.den());
                                    system.marks.insert((index, at, xml));
                                }
                                None => {
                                    left_out.insert("tempo changes by note value".to_string());
                                }
                            },
                            _ => match text_mark(printed, below) {
                                Some(xml) => bar.marks.push(Mark {
                                    voice: 0,
                                    offset,
                                    order: 1,
                                    xml,
                                }),
                                None => {
                                    left_out.insert(plain(&printed.name));
                                }
                            },
                        }
                    }
                }
                "harmony" => bar.marks.push(Mark {
                    voice: 0,
                    offset: (at + moved).max(Rational::ZERO),
                    order: 1,
                    xml: chord_symbol(e),
                }),
                "backup" => at = (at - length(whole)).max(Rational::ZERO),
                "forward" => at = at + length(whole),
                "note" if staff_of(e) != staff => {
                    if e.find("grace").is_none() && e.find("chord").is_none() {
                        at = at + length(whole);
                    }
                }
                "note" => {
                    let voice = voice_of(e);
                    if e.find("grace").is_some() || e.find("cue").is_some() || voice > 3 {
                        let what = if voice > 3 {
                            "voices after the fourth"
                        } else {
                            "grace notes"
                        };
                        left_out.insert(what.to_string());
                        if e.find("grace").is_none() && e.find("chord").is_none() {
                            at = at + length(whole);
                        }
                        continue;
                    }
                    let events = bar.voices.entry(voice).or_default();
                    if e.find("chord").is_none() {
                        events.push(read_event(e, at, length(whole)));
                        at = at + length(whole);
                    }
                    if let Some(event) = events.last_mut() {
                        read_notations(e, event, left_out);
                        read_lyrics(e, event, left_out);
                        if e.find("rest").is_none() {
                            let note = read_note(e, &mut read, left_out);
                            event.notes.push(note);
                        }
                    }
                }
                "sound" => {}
                other => {
                    left_out.insert(plain(other));
                }
            }
            furthest = furthest.max(at);
        }
        bar.length = furthest.is_positive().then_some(furthest);
        for events in bar.voices.values_mut() {
            events.retain(|e| e.duration.is_positive());
            // A rest for the whole bar is one, however it is written.
            if let [only] = events.as_mut_slice() {
                only.whole_bar |= only.notes.is_empty() && only.duration == furthest;
            }
        }
        for (&voice, events) in &bar.voices {
            for event in events.iter().filter(|e| e.trill_line) {
                let place = |offset| Place {
                    bar: index,
                    offset,
                    voice,
                };
                let trill = "<Trill><subtype>trill</subtype>\
                             <Ornament><subtype>noSym</subtype></Ornament></Trill>";
                let (from, to) = (place(event.onset), place(event.end()));
                line(&mut lines, "Trill", trill, from, to);
            }
        }
        read.bars.push(bar);
    }
    for (bar, mark) in lines {
        read.bars[bar].marks.push(mark);
    }
    read
}

/// A name MusicXML has, for a person to read.
fn plain(name: &str) -> String {
    name.replace('-', " ")
}

fn read_attributes(
    e: &Element,
    at: Rational,
    (index, staff): (usize, i64),
    part: &mut Part,
    bar: &mut Bar,
    left_out: &mut BTreeSet<String>,
) {
    let number_of = |e: &Element| e.get("number").and_then(|n| n.parse::<i64>().ok());
    // One that doesn't say is for all staves.
    let key = e
        .all("key")
        .find(|k| number_of(k).is_none_or(|n| n == staff));
    if let Some(key) = key {
        match key.number_of("fifths") {
            Some(fifths) if !at.is_positive() => {
                bar.key = (part.key != Some(fifths)).then_some(fifths);
                part.key = Some(fifths);
            }
            _ => {
                left_out.insert("unusual key signatures".to_string());
            }
        }
    }
    if let Some(time) = e.find("time") {
        let number = |name| time.number_of(name).filter(|&n| n > 0);
        let plain = time.all("beats").count() == 1;
        match (number("beats"), number("beat-type")) {
            (Some(beats), Some(unit)) if plain && !at.is_positive() => {
                let symbol = match time.get("symbol") {
                    Some("common") => Some(1),
                    Some("cut") => Some(2),
                    _ => None,
                };
                bar.time = Some((beats, unit, symbol));
            }
            _ => {
                left_out.insert("unusual time signatures".to_string());
            }
        }
    }
    let own = |c: &&Element| number_of(c).unwrap_or(1) == staff;
    for clef in e.all("clef").filter(own) {
        match clef_name(clef) {
            Some(name) => {
                part.top_line = top_line(clef);
                bar.clefs.push((at, name));
            }
            None => {
                left_out.insert("unusual clefs".to_string());
            }
        }
    }
    if let Some(t) = e.find("transpose") {
        let number = |name| t.number_of(name).unwrap_or(0);
        let octaves = number("octave-change");
        let transpose = (
            number("diatonic") + 7 * octaves,
            number("chromatic") + 12 * octaves,
        );
        if index == 0 {
            part.transpose = transpose;
        } else if transpose != part.transpose {
            left_out.insert("changes of instrument".to_string());
        }
    }
    if let Some(count) = e
        .all("measure-style")
        .find_map(|s| s.number_of("multiple-rest"))
    {
        bar.multi_rest = usize::try_from(count).ok().filter(|&n| n > 1);
    }
}

/// The F over the middle of the treble clef.
const TREBLE_TOP: i64 = 38;

/// Which note a clef puts on the top line, counting steps from C0.
fn top_line(clef: &Element) -> i64 {
    let (sign, usual) = match clef.text_of("sign") {
        Some("G") => (32, 2),
        Some("F") => (24, 4),
        Some("C") => (28, 3),
        _ => return TREBLE_TOP,
    };
    let line = clef.number_of("line").unwrap_or(usual);
    let octaves = clef.number_of("clef-octave-change").unwrap_or(0);
    sign + (5 - line) * 2 + 7 * octaves
}

fn clef_name(clef: &Element) -> Option<String> {
    let line = clef.number_of("line");
    let octaves = match clef.number_of("clef-octave-change").unwrap_or(0) {
        0 => "",
        -1 => "8vb",
        1 => "8va",
        -2 => "15mb",
        2 => "15ma",
        _ => return None,
    };
    let name = match (clef.text_of("sign")?, line) {
        ("G", None | Some(2)) => format!("G{octaves}"),
        ("F", None | Some(4)) => format!("F{octaves}"),
        ("C", Some(4)) if octaves == "8vb" => "C4_8vb".to_string(),
        ("G", Some(1)) if octaves.is_empty() => "G1".to_string(),
        ("F", Some(line @ (3 | 5))) if octaves.is_empty() => format!("F{line}"),
        ("C", line) if octaves.is_empty() => format!("C{}", line.unwrap_or(3).clamp(1, 5)),
        ("percussion", _) => "PERC".to_string(),
        _ => return None,
    };
    Some(name)
}

/// Adds a line from one place to another, both ends of it.
fn line(lines: &mut Vec<(usize, Mark)>, kind: &str, inside: &str, from: Place, to: Place) {
    let (start, end) = ends(kind, inside, from, to, 0);
    let mark = |place: Place, order, xml| {
        let mark = Mark {
            voice: place.voice,
            offset: place.offset,
            order,
            xml,
        };
        (place.bar, mark)
    };
    lines.push(mark(from, 2, start));
    lines.push(mark(to, 0, end));
}

/// The start and the end of a line, each saying where the other is; `notes`
/// is how much further up in its chord the note it goes to is.
fn ends(kind: &str, inside: &str, from: Place, to: Place, notes: i64) -> (String, String) {
    let far = |a: Place, b: Place, notes: i64| {
        let mut out = String::new();
        let voices = b.voice as i64 - a.voice as i64;
        if voices != 0 {
            let _ = write!(out, "<voices>{voices}</voices>");
        }
        let bars = b.bar as i64 - a.bar as i64;
        if bars != 0 {
            let _ = write!(out, "<measures>{bars}</measures>");
        }
        let offset = b.offset - a.offset;
        if !offset.is_zero() {
            let _ = write!(out, "<fractions>{}</fractions>", fraction(offset));
        }
        if notes != 0 {
            let _ = write!(out, "<notes>{notes}</notes>");
        }
        out
    };
    let start = format!(
        "<Spanner type=\"{kind}\">{inside}<next><location>{}</location></next></Spanner>\n",
        far(from, to, notes)
    );
    let end = format!(
        "<Spanner type=\"{kind}\"><prev><location>{}</location></prev></Spanner>\n",
        far(to, from, -notes)
    );
    (start, end)
}

/// A tempo or rehearsal mark.
fn system_mark(printed: &Element) -> Option<String> {
    if printed.is("rehearsal") {
        let text = partial_escape(printed.text.trim());
        return Some(format!(
            "<RehearsalMark><text>{text}</text></RehearsalMark>\n"
        ));
    }
    let (note, quarters) = match printed.text_of("beat-unit")? {
        "whole" => ("metNoteWhole", 4.0),
        "half" => ("metNoteHalfUp", 2.0),
        "quarter" => ("metNoteQuarterUp", 1.0),
        "eighth" => ("metNote8thUp", 0.5),
        "16th" => ("metNote16thUp", 0.25),
        _ => return None,
    };
    let per_minute = printed.text_of("per-minute")?;
    let rate: f64 = per_minute.parse().ok().filter(|r| *r > 0.0)?;
    let dotted = printed.find("beat-unit-dot").is_some();
    let (dot, longer) = if dotted {
        ("<sym>space</sym><sym>metAugmentationDot</sym>", 1.5)
    } else {
        ("", 1.0)
    };
    // Quarter notes a second.
    let tempo = rate * quarters * longer / 60.0;
    Some(format!(
        "<Tempo><tempo>{}</tempo><followText>1</followText>\
         <text><sym>{note}</sym>{dot} = {per_minute}</text></Tempo>\n",
        (tempo * 1e6).round() / 1e6
    ))
}

/// The dynamics MuseScore has a sign for.
const DYNAMICS: &[&str] = &[
    "pppppp", "ppppp", "pppp", "ppp", "pp", "p", "mp", "mf", "f", "ff", "fff", "ffff", "fffff",
    "ffffff", "fp", "pf", "sf", "sfz", "sff", "sffz", "sfff", "sfffz", "sfp", "sfpp", "rfz", "rf",
    "fz", "m", "r", "s", "z", "n",
];

/// A dynamic or text; `None` if it is something else.
fn text_mark(printed: &Element, below: bool) -> Option<String> {
    if printed.is("words") {
        let color = printed.get("color").and_then(color).unwrap_or_default();
        // Said even if it's above: a template can have it below.
        let place = if below { "below" } else { "above" };
        let text = partial_escape(printed.text.trim());
        return Some(format!(
            "<StaffText><placement>{place}</placement>{color}<text>{text}</text></StaffText>\n"
        ));
    }
    let sign = printed
        .children
        .first()
        .filter(|_| printed.is("dynamics"))?;
    let name = if sign.is("other-dynamics") {
        sign.text.trim()
    } else {
        sign.name.as_str()
    };
    let side = if below { "down" } else { "up" };
    let (kind, text) = if DYNAMICS.contains(&name) {
        (name, String::new())
    } else {
        let text = format!("<text>{}</text>", partial_escape(name));
        ("other-dynamics", text)
    };
    Some(format!(
        "<Dynamic><subtype>{kind}</subtype><direction>{side}</direction>{text}</Dynamic>\n"
    ))
}

/// "#RRGGBB" as MuseScore has it.
fn color(hex: &str) -> Option<String> {
    let digits = hex.strip_prefix('#').filter(|d| d.len() == 6)?;
    let n = u32::from_str_radix(digits, 16).ok()?;
    let [_, r, g, b] = n.to_be_bytes();
    Some(format!("<color r=\"{r}\" g=\"{g}\" b=\"{b}\" a=\"255\"/>"))
}

/// Where a note is on the line of fifths, which is how MuseScore spells it:
/// F is 13, C 14, B♭ 12.
fn fifths(step: &str, alter: i64) -> i64 {
    let natural = "FCGDAEB".find(step.trim()).unwrap_or(1) as i64;
    13 + natural + 7 * alter
}

fn chord_symbol(e: &Element) -> String {
    let note = |of: &str| {
        let note = e.find(of)?;
        let step = note.find(&format!("{of}-step"))?;
        // One printed as nothing is there only because there has to be one.
        let alter = note.number_of(&format!("{of}-alter")).unwrap_or(0);
        (step.get("text") != Some("")).then(|| fifths(&step.text, alter))
    };
    let kind = e.find("kind");
    // As printed, unless a sign that isn't in the text is part of it.
    let mut name = kind
        .filter(|k| k.get("use-symbols") != Some("yes"))
        .and_then(|k| k.get("text"))
        .map(str::to_string)
        .unwrap_or_else(|| {
            let kind = kind.map_or("", |k| k.text.trim());
            let known = KINDS.iter().find(|(k, _)| *k == kind);
            known.map_or("", |(_, name)| name).to_string()
        });
    for degree in e.all("degree") {
        if degree.get("print-object") == Some("no") {
            continue;
        }
        let value = degree.text_of("degree-value").unwrap_or_default();
        let sign = match degree.number_of("degree-alter").unwrap_or(0) {
            0 => "",
            n if n < 0 => "b",
            _ => "#",
        };
        let how = match (degree.text_of("degree-type"), sign) {
            (Some("add"), "") => "add",
            (Some("subtract"), _) => "no",
            _ => "",
        };
        let _ = write!(name, "{how}{sign}{value}");
    }
    let mut out = "<Harmony><harmonyInfo>".to_string();
    if !name.is_empty() {
        let _ = write!(out, "<name>{}</name>", partial_escape(name.as_str()));
    }
    for of in ["root", "bass"] {
        if let Some(note) = note(of) {
            let _ = write!(out, "<{of}>{note}</{of}>");
        }
    }
    out.push_str("</harmonyInfo></Harmony>\n");
    out
}

/// How chords are printed, where the document doesn't say.
const KINDS: &[(&str, &str)] = &[
    ("minor", "m"),
    ("augmented", "aug"),
    ("diminished", "dim"),
    ("dominant", "7"),
    ("major-seventh", "maj7"),
    ("minor-seventh", "m7"),
    ("diminished-seventh", "dim7"),
    ("augmented-seventh", "aug7"),
    ("half-diminished", "m7b5"),
    ("major-minor", "m(maj7)"),
    ("major-sixth", "6"),
    ("minor-sixth", "m6"),
    ("dominant-ninth", "9"),
    ("major-ninth", "maj9"),
    ("minor-ninth", "m9"),
    ("dominant-11th", "11"),
    ("major-11th", "maj11"),
    ("minor-11th", "m11"),
    ("dominant-13th", "13"),
    ("major-13th", "maj13"),
    ("minor-13th", "m13"),
    ("suspended-second", "sus2"),
    ("suspended-fourth", "sus4"),
    ("power", "5"),
    ("none", "N.C."),
];

/// Note values as MuseScore calls them, where it isn't as MusicXML does.
fn value(kind: &str) -> &str {
    match kind {
        "long" => "longa",
        other => other,
    }
}

fn read_event(e: &Element, onset: Rational, duration: Rational) -> Event {
    let rest = e.find("rest");
    let ratio = e.find("time-modification");
    let ratio = ratio.and_then(|t| {
        let number = |name| t.number_of(name).filter(|&n| n > 0);
        Some((number("actual-notes")?, number("normal-notes")?))
    });
    let written = ratio.map_or(duration, |(a, n)| duration.scaled(a, n));
    let (kind, dots) = match (e.text_of("type"), type_and_dots(written)) {
        (Some(kind), _) => (kind.to_string(), e.all("dot").count()),
        (None, Some((kind, dots))) => (kind.to_string(), usize::from(dots)),
        (None, None) => ("quarter".to_string(), 0),
    };
    let whole_bar = rest.is_some_and(|r| r.get("measure") == Some("yes"))
        || (rest.is_some() && e.find("type").is_none());
    Event {
        onset,
        duration,
        kind,
        dots,
        whole_bar,
        hidden: e.get("print-object") == Some("no"),
        tuplet: ratio,
        tuplet_start: false,
        tuplet_stop: false,
        notes: Vec::new(),
        fermata: None,
        breath: None,
        before: String::new(),
        after: String::new(),
        trill_line: false,
        slurs: Vec::new(),
        lyrics: Vec::new(),
    }
}

fn read_note(e: &Element, part: &mut Part, left_out: &mut BTreeSet<String>) -> Note {
    for c in &e.children {
        let known = [
            "chord",
            "pitch",
            "unpitched",
            "duration",
            "tie",
            "instrument",
            "voice",
            "type",
            "dot",
            "accidental",
            "time-modification",
            "stem",
            "notehead",
            "staff",
            "beam",
            "notations",
            "lyric",
        ];
        if !known.contains(&c.name.as_str()) {
            left_out.insert(plain(&c.name));
        }
    }
    let head = match e.text_of("notehead") {
        Some("slash") => Some("slash"),
        Some("x") => Some("cross"),
        Some("normal") | None => None,
        Some(_) => {
            left_out.insert("unusual noteheads".to_string());
            None
        }
    };
    let accidental = match e.text_of("accidental") {
        Some("sharp") => Some("accidentalSharp"),
        Some("flat") => Some("accidentalFlat"),
        Some("natural") => Some("accidentalNatural"),
        Some("double-sharp" | "sharp-sharp") => Some("accidentalDoubleSharp"),
        Some("flat-flat") => Some("accidentalDoubleFlat"),
        Some(_) => {
            left_out.insert("unusual accidentals".to_string());
            None
        }
        None => None,
    };
    let mut height = 0;
    let (pitch, spelling, written) = if let Some(p) = e.find("pitch") {
        let step = p.text_of("step").unwrap_or("C");
        let alter = p.number_of("alter").unwrap_or(0);
        let octave = p.number_of("octave").unwrap_or(4);
        height = 7 * octave + steps(step);
        let (diatonic, chromatic) = part.transpose;
        let pitch = 12 * (octave + 1) + semitones(step) + alter + chromatic;
        let written = fifths(step, alter);
        // An interval's place on the line of fifths; what is beyond double
        // sharps and flats is spelled the other way.
        let mut spelling = written + 7 * chromatic - 12 * diatonic;
        while spelling < -1 {
            spelling += 12;
        }
        while spelling > 33 {
            spelling -= 12;
        }
        (pitch, spelling, written)
    } else {
        let place = e.find("unpitched");
        let step = place.and_then(|p| p.text_of("display-step")).unwrap_or("B");
        let octave = place.and_then(|p| p.number_of("display-octave"));
        // The top line is 0.
        let line = part.top_line - (7 * octave.unwrap_or(4) + steps(step));
        let id = e.find("instrument").and_then(|i| i.get("id"));
        let drum = id.and_then(|id| part.drums.get(id)).cloned();
        let (number, name) = drum.unwrap_or((38, "Acoustic Snare".to_string()));
        let drum = (line, head.unwrap_or("normal"), name);
        part.kit.entry(number).or_insert(drum);
        const SPELLED: [i64; 12] = [14, 21, 16, 11, 18, 13, 20, 15, 10, 17, 12, 19];
        let spelling = SPELLED[number.rem_euclid(12) as usize];
        (number, spelling, spelling)
    };
    let tie = |kind| e.all("tie").any(|t| t.get("type") == Some(kind));
    let glissandos = e
        .all("notations")
        .flat_map(|n| &n.children)
        .filter(|l| l.is("glissando") || l.is("slide"))
        .map(|l| {
            let number = l.get("number").unwrap_or("1").to_string();
            let wavy = l.get("line-type") == Some("wavy");
            (number, l.get("type") == Some("start"), wavy)
        })
        .collect();
    Note {
        pitch: pitch.clamp(0, 127),
        spelling,
        written,
        accidental: accidental.filter(|_| part.drums.is_empty()),
        courtesy: false,
        hidden: e.get("print-object") == Some("no"),
        height,
        head,
        tie_start: tie("start"),
        tie_stop: tie("stop"),
        glissandos,
        lines: String::new(),
    }
}

/// Steps over C.
fn steps(step: &str) -> i64 {
    "CDEFGAB".find(step.trim()).unwrap_or(0) as i64
}

/// Semitones over C.
fn semitones(step: &str) -> i64 {
    [0, 2, 4, 5, 7, 9, 11][steps(step) as usize]
}

/// What is sung on a note.
fn read_lyrics(e: &Element, event: &mut Event, left_out: &mut BTreeSet<String>) {
    for lyric in e.all("lyric") {
        // Several syllables on one note have what joins them in between.
        let text: String = lyric
            .children
            .iter()
            .filter(|c| c.is("text") || c.is("elision"))
            .map(|c| {
                if c.is("elision") && c.text.is_empty() {
                    " "
                } else {
                    &c.text
                }
            })
            .collect();
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        if e.find("rest").is_some() {
            left_out.insert("lyrics at rests".to_string());
            continue;
        }
        let number = lyric.get("number").and_then(|n| n.parse::<i64>().ok());
        let verse = number.unwrap_or(1).clamp(1, 100) - 1;
        // Several syllables: the word goes on after the last one or not.
        let first = lyric.text_of("syllabic").unwrap_or("single");
        let last = lyric.all("syllabic").last();
        let last = last.map_or("single", |s| s.text.trim());
        let inside = matches!(first, "middle" | "end");
        let goes_on = matches!(last, "begin" | "middle");
        if event.lyrics.iter().any(|l| l.verse == verse) {
            continue;
        }
        event.lyrics.push(Lyric {
            verse,
            text: text.to_string(),
            syllabic: match (inside, goes_on) {
                (false, false) => None,
                (false, true) => Some("begin"),
                (true, true) => Some("middle"),
                (true, false) => Some("end"),
            },
            extended: lyric.find("extend").is_some(),
            held: Rational::ZERO,
        });
    }
    event.lyrics.sort_by_key(|l| l.verse);
}

/// Finds how long the syllables with a line after them are held: to the last
/// note before the next syllable of the verse, or before a rest.
fn hold_lyrics(part: &mut Part, lengths: &[Rational]) {
    for voice in 0..4 {
        // Where each verse's held syllable is, and where in the part.
        let mut held: BTreeMap<i64, (usize, usize, usize, Rational)> = BTreeMap::new();
        let mut start = Rational::ZERO;
        for bar in 0..part.bars.len() {
            let count = part.bars[bar].voices.get(&voice).map_or(0, Vec::len);
            if count == 0 {
                held.clear();
            }
            for e in 0..count {
                let event = &part.bars[bar].voices[&voice][e];
                let at = start + event.onset;
                if event.notes.is_empty() {
                    held.clear();
                    continue;
                }
                let sung: Vec<(i64, bool)> =
                    event.lyrics.iter().map(|l| (l.verse, l.extended)).collect();
                for (index, &(verse, extended)) in sung.iter().enumerate() {
                    held.remove(&verse);
                    if extended {
                        held.insert(verse, (bar, e, index, at));
                    }
                }
                for &(bar, e, index, from) in held.values() {
                    if let Some(event) = part.event_mut((bar, voice, e)) {
                        event.lyrics[index].held = at - from;
                    }
                }
            }
            start = start + lengths[bar];
        }
    }
}

/// How a note or rest is played.
fn read_notations(e: &Element, event: &mut Event, left_out: &mut BTreeSet<String>) {
    for n in e.all("notations").flat_map(|n| &n.children) {
        match n.name.as_str() {
            "tuplet" => match n.get("type") {
                Some("start") => event.tuplet_start = true,
                _ => event.tuplet_stop = true,
            },
            "slur" => {
                let start = match n.get("type") {
                    Some("start") => true,
                    Some("stop") => false,
                    _ => continue,
                };
                let number = n.get("number").unwrap_or("1").to_string();
                event.slurs.push((number, start));
            }
            "fermata" => {
                let under = n.get("type") == Some("inverted");
                event.fermata = Some(if under { "Below" } else { "Above" });
            }
            // With the notes.
            "tied" | "glissando" | "slide" => {}
            "ornaments" | "technical" | "articulations" => {
                for mark in &n.children {
                    if !read_mark(mark, n, event) {
                        left_out.insert(plain(&mark.name));
                    }
                }
            }
            other => {
                left_out.insert(plain(other));
            }
        }
    }
}

/// Adds a mark to a note; `false` if it isn't one there is a place for.
fn read_mark(mark: &Element, among: &Element, event: &mut Event) -> bool {
    let wavy = mark.get("line-type") == Some("wavy");
    let line = |kind: u8| {
        let shape = if wavy {
            "<straight>1</straight><wavy>1</wavy>"
        } else {
            ""
        };
        format!("<ChordLine><subtype>{kind}</subtype>{shape}</ChordLine>\n")
    };
    let sign = |kind, name| format!("<{kind}><subtype>{name}</subtype></{kind}>\n");
    let articulation = |name| sign("Articulation", name);
    let ornament = |name| sign("Ornament", name);
    match mark.name.as_str() {
        "staccato" => event.before += &articulation("articStaccatoAbove"),
        "staccatissimo" => event.before += &articulation("articStaccatissimoAbove"),
        "tenuto" => event.before += &articulation("articTenutoAbove"),
        "accent" => event.before += &articulation("articAccentAbove"),
        "strong-accent" => event.before += &articulation("articMarcatoAbove"),
        "stopped" => event.before += &articulation("brassMuteClosed"),
        "open" => event.before += &articulation("brassMuteOpen"),
        "up-bow" => event.before += &articulation("stringsUpBow"),
        "down-bow" => event.before += &articulation("stringsDownBow"),
        "trill-mark" => {
            if among.find("wavy-line").is_some() {
                event.trill_line = true;
            } else {
                event.before += &ornament("ornamentTrill");
            }
        }
        // It comes with the trill it belongs to.
        "wavy-line" => return among.find("trill-mark").is_some(),
        "inverted-mordent" => event.before += &ornament("ornamentShortTrill"),
        "mordent" => event.before += &ornament("ornamentMordent"),
        "turn" => event.before += &ornament("ornamentTurn"),
        "inverted-turn" => event.before += &ornament("ornamentTurnInverted"),
        "tremolo" if mark.get("type").unwrap_or("single") == "single" => {
            let strokes = match mark.text.trim() {
                "1" => "r8",
                "2" => "r16",
                "3" => "r32",
                "4" => "r64",
                _ => return false,
            };
            event.after += &sign("TremoloSingleChord", strokes);
        }
        "falloff" => event.after += &line(1),
        "doit" => event.after += &line(2),
        "plop" => event.after += &line(3),
        "scoop" => event.after += &line(4),
        "breath-mark" => event.breath = Some("breathMarkComma"),
        "caesura" => event.breath = Some("caesura"),
        _ => return false,
    }
    true
}

/// Finds the accidentals that aren't needed.
fn mark_courtesies(part: &mut Part) {
    let mut key = 0;
    for bar in &mut part.bars {
        key = bar.key.unwrap_or(key);
        let mut events: Vec<&mut Event> = bar.voices.values_mut().flatten().collect();
        events.sort_by_key(|e| e.onset);
        // By line or space, what an accidental there has made of it.
        let mut shown: BTreeMap<i64, i64> = BTreeMap::new();
        for note in events.into_iter().flat_map(|e| &mut e.notes) {
            // Sharps go up from F, flats down from B.
            let place = (note.written - 13).rem_euclid(7);
            let alter = (note.written - 13).div_euclid(7);
            let in_key = i64::from(place < key) - i64::from(6 - place < -key);
            let before = shown.get(&note.height).copied().unwrap_or(in_key);
            note.courtesy = note.accidental.is_some() && before == alter;
            if note.accidental.is_some() {
                shown.insert(note.height, alter);
            }
        }
    }
}

/// Puts the notes of each chord in order, and in both ends of each tie,
/// slur and glissando where the other is.
fn connect(part: &mut Part, lengths: &[Rational], left_out: &mut BTreeSet<String>) {
    for event in part
        .bars
        .iter_mut()
        .flat_map(|b| b.voices.values_mut())
        .flatten()
    {
        event.notes.sort_by_key(|n| (n.pitch, n.spelling));
    }
    type At = (usize, usize, usize);
    let place = |part: &Part, (bar, voice, e): At| Place {
        bar,
        offset: part.bars[bar].voices[&voice][e].onset,
        voice,
    };
    let all: Vec<At> = part
        .bars
        .iter()
        .enumerate()
        .flat_map(|(bar, b)| {
            let voices = b.voices.iter();
            voices.flat_map(move |(&voice, events)| (0..events.len()).map(move |e| (bar, voice, e)))
        })
        .collect();
    let mut slurs: BTreeMap<String, At> = BTreeMap::new();
    let mut glissandos: BTreeMap<String, (At, usize, bool)> = BTreeMap::new();
    // Written when they are all known, as what is looked at must stay.
    let mut chord_lines: Vec<(At, String)> = Vec::new();
    let mut note_lines: Vec<(At, usize, String)> = Vec::new();
    let mut tied: BTreeSet<(At, usize)> = BTreeSet::new();
    for &at in &all {
        let (bar, voice, e) = at;
        let event = &part.bars[bar].voices[&voice][e];
        for (number, starts) in &event.slurs {
            if *starts {
                slurs.insert(number.clone(), at);
            } else if let Some(from) = slurs.remove(number) {
                let (a, b) = (place(part, from), place(part, at));
                let (start, end) = ends("Slur", "<Slur></Slur>", a, b, 0);
                chord_lines.push((from, start));
                chord_lines.push((at, end));
            } else {
                left_out.insert("slurs without a start".to_string());
            }
        }
        for (n, note) in event.notes.iter().enumerate() {
            for (number, starts, wavy) in &note.glissandos {
                if *starts {
                    glissandos.insert(number.clone(), (at, n, *wavy));
                } else if let Some((from, m, wavy)) = glissandos.remove(number) {
                    let inside = format!(
                        "<Glissando><subtype>{}</subtype><text></text>\
                         <diagonal>1</diagonal></Glissando>",
                        u8::from(wavy)
                    );
                    let (a, b) = (place(part, from), place(part, at));
                    let up = n as i64 - m as i64;
                    let (start, end) = ends("Glissando", &inside, a, b, up);
                    note_lines.push((from, m, start));
                    note_lines.push((at, n, end));
                }
            }
            if !note.tie_start {
                continue;
            }
            // Merged scores can have a rest that fills up the bar in between.
            let after = (bar, event.end());
            let to = [after, (bar + 1, Rational::ZERO)]
                .into_iter()
                .find_map(|(next, onset)| {
                    // In its own voice, if it is there.
                    let others = (0..4).filter(|&v| v != voice);
                    std::iter::once(voice).chain(others).find_map(|v| {
                        let events = part.bars.get(next)?.voices.get(&v)?;
                        let e = events.iter().position(|e| e.onset == onset)?;
                        let same = |(m, other): (usize, &Note)| {
                            let free = !tied.contains(&((next, v, e), m));
                            (other.tie_stop && other.pitch == note.pitch && free).then_some(m)
                        };
                        let m = events[e].notes.iter().enumerate().find_map(same)?;
                        Some(((next, v, e), m))
                    })
                });
            let Some((to, m)) = to else {
                left_out.insert("ties to no note".to_string());
                continue;
            };
            tied.insert((to, m));
            let (a, b) = (place(part, at), place(part, to));
            let up = m as i64 - n as i64;
            let (start, end) = ends("Tie", "<Tie></Tie>", a, b, up);
            note_lines.push((at, n, start));
            note_lines.push((to, m, end));
        }
    }
    if !slurs.is_empty() {
        left_out.insert("slurs without an end".to_string());
    }
    for (at, xml) in chord_lines {
        if let Some(event) = part.event_mut(at) {
            event.before += &xml;
        }
    }
    for (at, n, xml) in note_lines {
        if let Some(event) = part.event_mut(at) {
            event.notes[n].lines += &xml;
        }
    }
    // What ends with a bar ends where the next one starts, if there is one.
    let last = part.bars.len() - 1;
    let mut moved = Vec::new();
    for (index, bar) in part.bars.iter_mut().enumerate().take(last) {
        let ends = |m: &Mark| m.voice == 0 && m.order == 0 && m.offset >= lengths[index];
        let (out, stay) = std::mem::take(&mut bar.marks).into_iter().partition(ends);
        bar.marks = stay;
        moved.push(out);
    }
    for (index, marks) in moved.into_iter().enumerate() {
        let marks: Vec<Mark> = marks;
        part.bars[index + 1]
            .marks
            .extend(marks.into_iter().map(|m| Mark {
                offset: Rational::ZERO,
                ..m
            }));
    }
}

/// Puts what is the whole score's over its top part.
fn add_system(part: &mut Part, system: &System, lengths: &[Rational]) {
    let mut lines = Vec::new();
    let starts: Vec<usize> = system.endings.keys().copied().collect();
    for (&start, (end, hook, printed)) in &system.endings {
        let next = starts.iter().find(|&&s| s > start);
        let last = next.map_or(part.bars.len(), |&n| n) - 1;
        let end = end.unwrap_or(start).clamp(start, last.max(start));
        let numbers: Vec<String> = ending_numbers(printed).iter().map(i64::to_string).collect();
        let numbers = if numbers.is_empty() {
            "1".to_string()
        } else {
            numbers.join(",")
        };
        let hook = if *hook {
            "<endHookType>1</endHookType>"
        } else {
            ""
        };
        let volta = format!(
            "<Volta>{hook}<beginText>{}</beginText><endings>{numbers}</endings></Volta>",
            partial_escape(printed.as_str())
        );
        let at = |bar, offset| Place {
            bar,
            offset,
            voice: 0,
        };
        let to = if end + 1 < part.bars.len() {
            at(end + 1, Rational::ZERO)
        } else {
            at(end, lengths[end])
        };
        line(&mut lines, "Volta", &volta, at(start, Rational::ZERO), to);
    }
    for (bar, (num, den), xml) in &system.marks {
        let mark = Mark {
            voice: 0,
            offset: Rational::new(*num, *den),
            order: 1,
            xml: xml.clone(),
        };
        lines.push((*bar, mark));
    }
    for (bar, mark) in lines {
        if let Some(bar) = part.bars.get_mut(bar) {
            bar.marks.push(mark);
        }
    }
}

fn clef_element(name: &str, first: bool) -> String {
    let header = if first { "<isHeader>1</isHeader>" } else { "" };
    format!(
        "<Clef><concertClefType>{name}</concertClefType>\
         <transposingClefType>{name}</transposingClefType>{header}</Clef>\n"
    )
}

/// The voices of a bar.
fn write_bar(out: &mut String, part: &Part, number: usize, length: Rational) {
    let bar = &part.bars[number];
    let last = bar.voices.keys().next_back().copied().unwrap_or(0);
    let last = bar
        .marks
        .iter()
        .map(|m| m.voice)
        .max()
        .unwrap_or(0)
        .max(last);
    for voice in 0..=last {
        out.push_str("<voice>\n");
        if voice == 0 {
            write_signatures(out, part, number);
        }
        let mut marks: Vec<Mark> = bar
            .marks
            .iter()
            .filter(|m| m.voice == voice)
            .cloned()
            .collect();
        if voice == 0 {
            // A clef at a barline is before it.
            let within = bar.clefs.iter().filter(|c| c.0.is_positive());
            let next = part.bars.get(number + 1);
            let next = next.into_iter().flat_map(|b| &b.clefs);
            let next = next.filter(|c| !c.0.is_positive()).map(|c| (length, &c.1));
            for (offset, name) in within.map(|c| (c.0, &c.1)).chain(next) {
                marks.push(Mark {
                    voice,
                    offset,
                    order: 3,
                    xml: clef_element(name, false),
                });
            }
        }
        marks.sort_by_key(|m| (m.offset, m.order));
        let whole = [Event {
            whole_bar: true,
            ..read_event(&Element::new("note"), Rational::ZERO, length)
        }];
        let events = match bar.voices.get(&voice) {
            Some(events) if !events.is_empty() => events.as_slice(),
            _ if voice == 0 => &whole,
            _ => &[],
        };
        write_voice(out, events, &marks, length);
        // Without one of its own, the last bar would get a final barline.
        let last = number + 1 == part.bars.len();
        let style = bar.barline.or(last.then_some("normal"));
        if let (0, Some(style)) = (voice, style) {
            let _ = writeln!(out, "<BarLine><subtype>{style}</subtype></BarLine>");
        }
        out.push_str("</voice>\n");
    }
}

fn write_signatures(out: &mut String, part: &Part, number: usize) {
    let bar = &part.bars[number];
    if number == 0 {
        let clef = bar.clefs.iter().find(|c| !c.0.is_positive());
        let default = if part.kit.is_empty() { "G" } else { "PERC" };
        out.push_str(&clef_element(clef.map_or(default, |c| &c.1), true));
    }
    if let Some(written) = bar.key {
        let (diatonic, chromatic) = part.transpose;
        let mut concert = written + 7 * chromatic - 12 * diatonic;
        while concert < -7 {
            concert += 12;
        }
        while concert > 7 {
            concert -= 12;
        }
        if number > 0 || written != 0 || concert != 0 {
            let _ = write!(out, "<KeySig><concertKey>{concert}</concertKey>");
            if concert != written {
                let _ = write!(out, "<actualKey>{written}</actualKey>");
            }
            out.push_str("</KeySig>\n");
        }
    }
    if let Some((beats, unit, symbol)) = bar.time {
        out.push_str("<TimeSig>");
        if let Some(symbol) = symbol {
            let _ = write!(out, "<subtype>{symbol}</subtype>");
        }
        let _ = writeln!(out, "<sigN>{beats}</sigN><sigD>{unit}</sigD></TimeSig>");
    }
}

/// Goes from one place in the bar to another.
fn go(out: &mut String, from: Rational, to: Rational) {
    if from != to {
        let by = fraction(to - from);
        let _ = writeln!(out, "<location><fractions>{by}</fractions></location>");
    }
}

fn write_voice(out: &mut String, events: &[Event], marks: &[Mark], length: Rational) {
    let tuplets = tuplets(events);
    let mut marks = marks.iter().peekable();
    let mut at = Rational::ZERO;
    for (index, event) in events.iter().enumerate() {
        while let Some(mark) = marks.next_if(|m| m.offset <= event.onset) {
            go(out, at, mark.offset);
            at = mark.offset;
            out.push_str(&mark.xml);
        }
        go(out, at, event.onset);
        if let Some(t) = tuplets.iter().find(|t| t.first == index) {
            let dots = if t.dots > 0 {
                format!("<baseDots>{}</baseDots>", t.dots)
            } else {
                String::new()
            };
            let _ = writeln!(
                out,
                "<Tuplet><normalNotes>{}</normalNotes><actualNotes>{}</actualNotes>\
                 <baseNote>{}</baseNote>{dots}<Number><style>tuplet</style>\
                 <text>{}</text></Number></Tuplet>",
                t.normal, t.actual, t.base, t.actual
            );
        }
        write_event(out, event);
        if tuplets.iter().any(|t| t.last == index) {
            out.push_str("<endTuplet/>\n");
        }
        at = event.end();
        // What is at no note of its own.
        while let Some(mark) = marks.next_if(|m| m.offset < event.end()) {
            go(out, at, mark.offset);
            at = mark.offset;
            out.push_str(&mark.xml);
        }
        go(out, at, event.end());
        at = event.end();
    }
    for mark in marks {
        go(out, at, mark.offset);
        at = mark.offset;
        out.push_str(&mark.xml);
    }
    if !events.is_empty() {
        go(out, at, length);
    }
}

fn write_event(out: &mut String, event: &Event) {
    if let Some(side) = event.fermata {
        // Said even if it's the usual: the lower voice has it under.
        let placement = side.to_lowercase();
        let _ = writeln!(
            out,
            "<Fermata><subtype>fermata{side}</subtype><placement>{placement}</placement></Fermata>"
        );
    }
    let hidden = if event.hidden {
        "<visible>0</visible>"
    } else {
        ""
    };
    let dots = if event.dots > 0 {
        format!("<dots>{}</dots>", event.dots)
    } else {
        String::new()
    };
    let kind = value(&event.kind);
    if event.notes.is_empty() {
        if event.whole_bar {
            let _ = writeln!(
                out,
                "<Rest>{hidden}<durationType>measure</durationType>\
                 <duration>{}</duration></Rest>",
                fraction(event.duration)
            );
        } else {
            let _ = writeln!(
                out,
                "<Rest>{hidden}{dots}<durationType>{kind}</durationType></Rest>"
            );
        }
    } else {
        let _ = writeln!(out, "<Chord>{dots}<durationType>{kind}</durationType>");
        out.push_str(&event.before);
        for lyric in &event.lyrics {
            out.push_str("<Lyrics>");
            if lyric.verse > 0 {
                let _ = write!(out, "<no>{}</no>", lyric.verse);
            }
            if let Some(syllabic) = lyric.syllabic {
                let _ = write!(out, "<syllabic>{syllabic}</syllabic>");
            }
            if lyric.held.is_positive() {
                let _ = write!(out, "<ticks_f>{}</ticks_f>", fraction(lyric.held));
            }
            let text = partial_escape(lyric.text.as_str());
            let _ = writeln!(out, "<text>{text}</text></Lyrics>");
        }
        for note in &event.notes {
            out.push_str("<Note>");
            if note.hidden {
                out.push_str("<visible>0</visible>");
            }
            if let Some(accidental) = note.accidental {
                // MuseScore takes away those that aren't needed, unless they
                // are someone's own.
                let own = if note.courtesy { "<role>1</role>" } else { "" };
                let _ = write!(
                    out,
                    "<Accidental>{own}<subtype>{accidental}</subtype></Accidental>"
                );
            }
            out.push_str(&note.lines);
            let _ = write!(
                out,
                "<pitch>{}</pitch><tpc>{}</tpc>",
                note.pitch, note.spelling
            );
            if note.written != note.spelling {
                let _ = write!(out, "<tpc2>{}</tpc2>", note.written);
            }
            if let Some(head) = note.head {
                let _ = write!(out, "<head>{head}</head>");
            }
            out.push_str("</Note>\n");
        }
        out.push_str(&event.after);
        out.push_str("</Chord>\n");
    }
    if let Some(breath) = event.breath {
        let _ = writeln!(out, "<Breath><symbol>{breath}</symbol></Breath>");
    }
}

#[derive(Debug, PartialEq)]
struct Tuplet {
    first: usize,
    last: usize,
    actual: i64,
    normal: i64,
    base: &'static str,
    dots: u8,
}

/// The tuplets of a voice. MuseScore's are always full: `normal` of a note
/// value that can be written. One that isn't, by itself, goes on with the
/// next.
fn tuplets(events: &[Event]) -> Vec<Tuplet> {
    let mut found = Vec::new();
    let mut first = 0;
    while first < events.len() {
        let Some((actual, normal)) = events[first].tuplet else {
            first += 1;
            continue;
        };
        let mut full: Option<Tuplet> = None;
        let mut length = Rational::ZERO;
        for (last, event) in events.iter().enumerate().skip(first) {
            if event.tuplet != Some((actual, normal)) {
                break;
            }
            length = length + event.duration;
            let next = events.get(last + 1);
            let ends = event.tuplet_stop || next.is_none_or(|e| e.tuplet_start);
            let base = type_and_dots(length.scaled(1, normal));
            let marked = events[first].tuplet_start;
            if let Some((base, dots)) = base.filter(|_| ends || !marked) {
                full = Some(Tuplet {
                    first,
                    last,
                    actual,
                    normal,
                    base,
                    dots,
                });
                break;
            }
        }
        first = full.as_ref().map_or(first, |t| t.last) + 1;
        found.extend(full);
    }
    found
}

/// What MuseScore has to know about an instrument.
struct Played {
    /// MusicXML's name for it.
    sound: &'static str,
    /// MuseScore's own.
    id: &'static str,
    /// The notes it has, as they sound: all of them, and those an amateur
    /// plays.
    range: Option<[u8; 4]>,
    /// As it sounds and as written, if other than the treble clef.
    clefs: (&'static str, &'static str),
    /// General MIDI's sounds, by how it is played.
    sounds: &'static [(&'static str, u8)],
    /// How its strings are tuned, and its frets.
    strings: (u8, &'static [u8]),
}

const G: (&str, &str) = ("G", "G");
const F: (&str, &str) = ("F", "F");
const NO_STRINGS: (u8, &[u8]) = (0, &[]);
const GUITAR: &[u8] = &[40, 45, 50, 55, 59, 64];

const fn played_as(
    sound: &'static str,
    id: &'static str,
    range: [u8; 4],
    clefs: (&'static str, &'static str),
    sounds: &'static [(&'static str, u8)],
) -> Played {
    Played {
        sound,
        id,
        range: Some(range),
        clefs,
        sounds,
        strings: NO_STRINGS,
    }
}

/// A part whose instrument isn't known.
const UNKNOWN: Played = Played {
    sound: "keyboard.piano.grand",
    id: "grand-piano",
    range: None,
    clefs: G,
    sounds: &[("", 0)],
    strings: NO_STRINGS,
};

const INSTRUMENTS: &[Played] = &[
    Played {
        sound: "drum.group.set",
        id: "drumset",
        range: None,
        clefs: ("PERC", "PERC"),
        sounds: &[("", 0)],
        strings: NO_STRINGS,
    },
    played_as(
        "wind.reed.clarinet.bass",
        "bb-bass-clarinet",
        [34, 82, 37, 75],
        ("G8vb", "G"),
        &[("", 71)],
    ),
    played_as(
        "brass.trombone.bass",
        "bass-trombone",
        [21, 77, 32, 65],
        F,
        &[("open", 57), ("mute", 59)],
    ),
    played_as(
        "brass.trombone",
        "trombone",
        [36, 74, 40, 71],
        F,
        &[("open", 57), ("mute", 59)],
    ),
    played_as(
        "wind.reed.saxophone.soprano",
        "soprano-saxophone",
        [56, 91, 56, 87],
        G,
        &[("", 64)],
    ),
    played_as(
        "wind.reed.saxophone.alto",
        "alto-saxophone",
        [49, 92, 49, 80],
        G,
        &[("", 65)],
    ),
    played_as(
        "wind.reed.saxophone.tenor",
        "tenor-saxophone",
        [44, 87, 44, 75],
        ("G8vb", "G"),
        &[("", 66)],
    ),
    played_as(
        "wind.reed.saxophone.baritone",
        "baritone-saxophone",
        [36, 80, 36, 68],
        ("F", "G"),
        &[("", 67)],
    ),
    played_as(
        "brass.flugelhorn",
        "flugelhorn",
        [52, 82, 52, 79],
        G,
        &[("open", 56), ("mute", 59)],
    ),
    played_as(
        "brass.trumpet.bflat",
        "bb-trumpet",
        [52, 85, 52, 80],
        G,
        &[("open", 56), ("mute", 59)],
    ),
    played_as(
        "wind.reed.clarinet.bflat",
        "bb-clarinet",
        [50, 94, 50, 89],
        G,
        &[("", 71)],
    ),
    played_as(
        "brass.french-horn",
        "horn",
        [31, 77, 41, 69],
        G,
        &[("open", 60), ("mute", 59)],
    ),
    Played {
        sound: "pluck.bass.electric",
        id: "electric-bass",
        range: Some([28, 67, 28, 65]),
        clefs: ("F8vb", "F"),
        sounds: &[("", 33), ("slap", 36), ("pop", 37)],
        strings: (24, &[40, 45, 50, 55]),
    },
    played_as(
        "pluck.bass.acoustic",
        "double-bass-plucked",
        [28, 67, 28, 62],
        ("F8vb", "F"),
        &[
            ("pizzicato", 32),
            ("slap", 36),
            ("pop", 37),
            ("arco", 43),
            ("tremolo", 44),
        ],
    ),
    Played {
        sound: "pluck.guitar.electric",
        id: "electric-guitar",
        range: Some([40, 88, 40, 86]),
        clefs: ("G8vb", "G8vb"),
        sounds: &[
            ("open", 27),
            ("mute", 28),
            ("jazz", 26),
            ("harmonics", 31),
            ("distortion", 30),
            ("overdriven", 29),
        ],
        strings: (24, GUITAR),
    },
    Played {
        sound: "pluck.guitar.acoustic",
        id: "guitar-steel",
        range: Some([40, 84, 40, 83]),
        clefs: ("G8vb", "G8vb"),
        sounds: &[("open", 25), ("mute", 28), ("jazz", 26)],
        strings: (20, GUITAR),
    },
    Played {
        sound: "pluck.banjo",
        id: "banjo",
        range: Some([48, 87, 48, 87]),
        clefs: ("G8vb", "G8vb"),
        sounds: &[("", 105)],
        strings: (24, &[67, 50, 55, 59, 62]),
    },
    Played {
        sound: "keyboard.organ",
        id: "organ",
        range: None,
        clefs: G,
        sounds: &[("", 19)],
        strings: NO_STRINGS,
    },
    played_as(
        "keyboard.accordion",
        "accordion",
        [28, 97, 36, 93],
        G,
        &[("", 21)],
    ),
    played_as(
        "pitched-percussion.vibraphone",
        "vibraphone",
        [48, 96, 53, 89],
        G,
        &[("", 11)],
    ),
    played_as(
        "pluck.harp",
        "harp",
        [23, 104, 23, 104],
        G,
        &[("", 46), ("staccato", 45), ("flageoletti", 11)],
    ),
    played_as("keyboard.piano", "piano", [21, 108, 21, 108], G, &[("", 0)]),
    played_as("voice.vocals", "voice", [38, 84, 41, 79], G, &[("", 52)]),
    played_as(
        "wind.flutes.flute.piccolo",
        "piccolo",
        [74, 108, 74, 105],
        ("G8va", "G"),
        &[("", 72)],
    ),
    played_as(
        "wind.flutes.flute",
        "flute",
        [59, 98, 60, 93],
        G,
        &[("", 73)],
    ),
    played_as("wind.reed.oboe", "oboe", [58, 96, 58, 87], G, &[("", 68)]),
    played_as(
        "wind.reed.bassoon",
        "bassoon",
        [34, 76, 34, 69],
        F,
        &[("", 70)],
    ),
    played_as(
        "brass.euphonium",
        "euphonium",
        [34, 74, 40, 70],
        F,
        &[("", 58)],
    ),
    played_as("brass.tuba", "tuba", [22, 72, 28, 58], F, &[("", 58)]),
    played_as(
        "strings.violin",
        "violin",
        [55, 103, 55, 88],
        G,
        &[("arco", 40), ("pizzicato", 45), ("tremolo", 44)],
    ),
    played_as(
        "strings.viola",
        "viola",
        [48, 93, 48, 79],
        ("C3", "C3"),
        &[("arco", 41), ("pizzicato", 45), ("tremolo", 44)],
    ),
    played_as(
        "strings.cello",
        "violoncello",
        [36, 90, 36, 67],
        F,
        &[("arco", 42), ("pizzicato", 45), ("tremolo", 44)],
    ),
];

/// How loud notes are, in percent, and how much of their length sounds.
const PLAYED_HOW: &[(&str, u8, u8)] = &[
    ("", 100, 100),
    ("staccatissimo", 100, 33),
    ("staccato", 100, 50),
    ("portato", 100, 67),
    ("tenuto", 100, 100),
    ("marcato", 120, 67),
    ("sforzato", 150, 100),
    ("sforzatoStaccato", 150, 50),
    ("marcatoStaccato", 120, 50),
    ("marcatoTenuto", 120, 100),
];

/// Writes the instrument of `part`, which has `staves`.
fn write_instrument(out: &mut String, part: &Part, staves: &[Part], id: usize) {
    let by_sound = |sound: &str| INSTRUMENTS.iter().find(|i| i.sound == sound);
    let by_name = |name: &str| by_sound(instrument::parse(name)?.sound);
    let played = part
        .sound
        .as_deref()
        .and_then(by_sound)
        .or_else(|| by_name(&part.name))
        .or_else(|| by_name(&part.instrument))
        // Drums can only be played as such.
        .filter(|i| (i.id == "drumset") == !part.kit.is_empty() || part.kit.is_empty())
        .unwrap_or(if part.kit.is_empty() {
            &UNKNOWN
        } else {
            &INSTRUMENTS[0]
        });
    let name = partial_escape(part.name.as_str());
    let short = partial_escape(part.short_name.as_str());
    let _ = writeln!(out, "<Part id=\"{id}\">");
    for index in 0..staves.len() {
        let brace = if index == 0 && staves.len() > 1 {
            format!(
                "<bracket type=\"1\" span=\"{}\" col=\"1\" visible=\"1\"/>",
                staves.len()
            )
        } else {
            String::new()
        };
        // Barlines go on to the next staff.
        let joined = if index + 1 < staves.len() {
            "<barLineSpan>1</barLineSpan>"
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "<Staff><StaffType group=\"pitched\"><name>stdNormal</name></StaffType>\
             {brace}{joined}</Staff>"
        );
    }
    let _ = write!(
        out,
        "<trackName>{name}</trackName>\n<Instrument id=\"{}\">\n<longName>{name}</longName>\n",
        played.id
    );
    if !short.is_empty() {
        let _ = writeln!(out, "<shortName>{short}</shortName>");
    }
    let _ = writeln!(out, "<trackName>{name}</trackName>");
    if let Some(range) = played.range {
        let names = ["minPitchP", "maxPitchP", "minPitchA", "maxPitchA"];
        for (name, pitch) in names.iter().zip(range) {
            let _ = writeln!(out, "<{name}>{pitch}</{name}>");
        }
    }
    if part.transpose != (0, 0) {
        let (diatonic, chromatic) = part.transpose;
        let _ = writeln!(
            out,
            "<transposeDiatonic>{diatonic}</transposeDiatonic>\n\
             <transposeChromatic>{chromatic}</transposeChromatic>"
        );
    }
    let _ = writeln!(out, "<instrumentId>{}</instrumentId>", played.sound);
    if played.id == "drumset" {
        out.push_str("<useDrumset>1</useDrumset>\n");
        for (number, (line, head, name)) in &part.kit {
            // Stems up, but for those under the middle of the staff.
            let stem = if *line > 4 { 2 } else { 1 };
            let _ = writeln!(
                out,
                "<Drum pitch=\"{number}\"><head>{head}</head><line>{line}</line>\
                 <voice>0</voice><name>{}</name><stem>{stem}</stem></Drum>",
                partial_escape(name.as_str())
            );
        }
    }
    let (sounding, written) = played.clefs;
    if sounding != written && part.transpose != (0, 0) {
        let _ = writeln!(
            out,
            "<concertClef>{sounding}</concertClef>\n<transposingClef>{written}</transposingClef>"
        );
    } else if written != "G" {
        let _ = writeln!(out, "<clef>{written}</clef>");
    }
    for (index, staff) in staves.iter().enumerate().skip(1) {
        let first = staff.bars.first().and_then(|b| b.clefs.first());
        if let Some((_, clef)) = first.filter(|c| c.1 != "G") {
            let _ = writeln!(out, "<clef staff=\"{}\">{clef}</clef>", index + 1);
        }
    }
    let (frets, strings) = played.strings;
    if !strings.is_empty() {
        let _ = write!(out, "<StringData><frets>{frets}</frets>");
        for string in strings {
            let _ = write!(out, "<string>{string}</string>");
        }
        out.push_str("</StringData>\n");
    }
    for (name, velocity, gate) in PLAYED_HOW {
        let name = if name.is_empty() {
            String::new()
        } else {
            format!(" name=\"{name}\"")
        };
        let _ = writeln!(
            out,
            "<Articulation{name}><velocity>{velocity}</velocity>\
             <gateTime>{gate}</gateTime></Articulation>"
        );
    }
    // Chord symbols sound as a piano.
    for (name, program) in played.sounds.iter().chain(&[("harmony", 0)]) {
        let name = if name.is_empty() {
            String::new()
        } else {
            format!(" name=\"{name}\"")
        };
        let _ = writeln!(
            out,
            "<Channel{name}><program value=\"{program}\"/><synti>Fluid</synti></Channel>"
        );
    }
    out.push_str("</Instrument>\n</Part>\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use transcribr_ir::*;
    use transcribr_ir::{Event, Lyric, Mark, Part};

    fn note(step: Step, octave: i8, num: i64, den: i64) -> Event {
        Event::note(
            Pitch::new(step, 0, octave).unwrap(),
            Rational::new(num, den),
        )
    }

    fn bar(events: Vec<Event>) -> Measure {
        let voice = Voice::new(events, Rational::WHOLE).unwrap();
        Measure::new(MeasureAttributes::default(), vec![voice]).unwrap()
    }

    fn part(builder: PartBuilder, bars: Vec<Measure>) -> Part {
        builder.finish("Part 1", bars).unwrap()
    }

    fn written(score: &Score) -> Mscx {
        let musicxml = transcribr_musicxml::write_musicxml(score).unwrap();
        let written = write(&musicxml).unwrap();
        // It is whole.
        Element::parse(&written.score).unwrap();
        written
    }

    /// The score without line breaks.
    fn text(parts: Vec<Part>) -> String {
        let written = written(&Score::new(parts).unwrap());
        assert_eq!(written.left_out, [""; 0]);
        written.score.replace('\n', "")
    }

    #[test]
    fn there_is_a_place_for_all_we_write() {
        let mut bars: Vec<Measure> = Mark::NAMES
            .iter()
            .map(|(mark, _)| {
                let first = note(Step::C, 5, 1, 2).with_marks(vec![*mark]);
                bar(vec![first, note(Step::D, 5, 1, 2)])
            })
            .collect();
        let kinds = [
            DirectionKind::Dynamic("mf".into()),
            DirectionKind::Dynamic("mfz".into()),
            DirectionKind::WedgeStart { crescendo: true },
            DirectionKind::WedgeStop,
            DirectionKind::Rehearsal("A".into()),
            DirectionKind::Tempo {
                beat: Rational::EIGHTH,
                dotted: true,
                per_minute: 96,
            },
            DirectionKind::Words("Solo".into()),
        ];
        let directions = kinds.into_iter().map(|kind| Direction {
            offset: Rational::QUARTER,
            below: false,
            kind,
        });
        bars.push(
            Measure::rest(Rational::WHOLE, MeasureAttributes::default())
                .with_directions(directions.collect())
                .with_flag()
                .with_new_system(),
        );
        for sign in [ClefSign::G, ClefSign::F, ClefSign::C, ClefSign::Percussion] {
            let line = match sign {
                ClefSign::G => 2,
                ClefSign::F => 4,
                _ => 3,
            };
            bars.push(
                bar(vec![note(Step::C, 4, 1, 1)]).with_attributes(MeasureAttributes {
                    clef: Some(Clef::new(sign, line, 0).unwrap()),
                    key: Some(Key::new(-3).unwrap()),
                    time: Some(Time::cut()),
                }),
            );
        }
        text(vec![part(PartBuilder::new(), bars)]);
    }

    #[test]
    fn an_instrument_of_two_staves_is_one() {
        let hand = |sign, line, step, octave| {
            let bars = (0..2)
                .map(|i| {
                    let clef = Some(Clef::new(sign, line, 0).unwrap());
                    bar(vec![note(step, octave, 1, 2), note(step, octave, 1, 2)]).with_attributes(
                        MeasureAttributes {
                            clef: clef.filter(|_| i == 0),
                            ..MeasureAttributes::default()
                        },
                    )
                })
                .collect();
            part(PartBuilder::new(), bars)
        };
        let score = Score::new(vec![
            hand(ClefSign::G, 2, Step::C, 5),
            hand(ClefSign::G, 2, Step::E, 5),
            hand(ClefSign::F, 4, Step::C, 3),
        ])
        .unwrap();
        let apart = transcribr_musicxml::write_musicxml(&score).unwrap();
        let joined = transcribr_musicxml::join_staves(&apart, &[false, false, true]);
        let written = write(&joined).unwrap();
        assert_eq!(written.left_out, [""; 0]);
        let root = Element::parse(&written.score).unwrap();
        let score = root.find("Score").unwrap();
        let staves = |p: &Element| p.all("Staff").count();
        assert_eq!(score.all("Part").map(staves).collect::<Vec<_>>(), [1, 2]);
        let pitches: Vec<Vec<&str>> = score
            .all("Staff")
            .map(|s| {
                s.all("Measure")
                    .flat_map(|m| m.all("voice"))
                    .flat_map(|v| v.all("Chord"))
                    .filter_map(|c| c.find("Note")?.text_of("pitch"))
                    .collect()
            })
            .collect();
        assert_eq!(pitches, [["72"; 4], ["76"; 4], ["48"; 4]]);
        assert!(written.score.contains("<clef staff=\"2\">F</clef>"));
    }

    #[test]
    fn a_transposing_part_is_written_as_played_and_as_read() {
        let first = bar(vec![note(Step::C, 5, 1, 1)]).with_attributes(MeasureAttributes {
            key: Some(Key::new(-7).unwrap()),
            ..MeasureAttributes::default()
        });
        let score = Score::new(vec![part(PartBuilder::new(), vec![first])]).unwrap();
        let alto = instrument::parse("alto sax").unwrap();
        let score = score
            .with_instrument(0, "Alto Saxophone 1", alto.transpose)
            .with_sound(0, Some(alto.sound_as("Alto Saxophone 1")));
        let text = written(&score).score;
        for part in [
            "<Instrument id=\"alto-saxophone\">",
            "<longName>Alto Saxophone 1</longName>",
            "<shortName>A. Sax. 1</shortName>",
            "<transposeChromatic>-9</transposeChromatic>",
            // Ten flats, as they'd be, are two sharps.
            "<concertKey>2</concertKey><actualKey>-7</actualKey>",
            "<pitch>63</pitch><tpc>11</tpc><tpc2>14</tpc2>",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
    }

    #[test]
    fn a_tie_says_where_its_other_end_is() {
        let mut builder = PartBuilder::new();
        let tie = builder.ties.open();
        builder.ties.close(tie).unwrap();
        let mut from = note(Step::E, 5, 1, 4);
        let mut to = note(Step::E, 5, 1, 1);
        if let (Event::Chord { notes: a, .. }, Event::Chord { notes: b, .. }) = (&mut from, &mut to)
        {
            a[0].tie_start = Some(tie);
            b[0].tie_stop = Some(tie);
            // Under it, so it is the second note there.
            b.push(NoteHead::new(Pitch::new(Step::C, 0, 5).unwrap()));
        }
        let bars = vec![bar(vec![note(Step::C, 5, 3, 4), from]), bar(vec![to])];
        let text = text(vec![part(builder, bars)]);
        let next = "<next><location><measures>1</measures><fractions>-3/4</fractions>\
                    <notes>1</notes></location></next></Spanner><pitch>76</pitch>";
        let prev = "<prev><location><measures>-1</measures><fractions>3/4</fractions>\
                    <notes>-1</notes></location></prev></Spanner><pitch>76</pitch>";
        assert!(text.contains(next), "{text}");
        assert!(text.contains(prev), "{text}");
    }

    #[test]
    fn tuplets_that_are_not_full_go_on_with_the_next() {
        let eighth = |den| Event::rest(Rational::new(1, den));
        let ratio = Some((3, 2));
        let event = |e: Event, start, stop| super::Event {
            duration: e.duration(),
            tuplet: ratio,
            tuplet_start: start,
            tuplet_stop: stop,
            ..read_event(&Element::new("note"), Rational::ZERO, e.duration())
        };
        let full = [
            event(eighth(12), true, false),
            event(eighth(12), false, false),
            event(eighth(12), false, true),
        ];
        let found = super::tuplets(&full);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].last, found[0].base), (2, "eighth"));
        let halved = [event(eighth(12), true, true), event(eighth(6), true, true)];
        let found = super::tuplets(&halved);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].last, found[0].base), (1, "eighth"));
    }

    #[test]
    fn what_is_the_whole_scores_is_over_the_top_part() {
        let bars = || {
            vec![
                bar(vec![note(Step::C, 5, 1, 1)]).with_structure(Structure {
                    repeat_start: true,
                    segno: true,
                    ..Structure::default()
                }),
                bar(vec![note(Step::C, 5, 1, 1)]).with_structure(Structure {
                    ending_start: Some("1, 2.".into()),
                    ending_stop: Some(("1, 2.".into(), true)),
                    repeat_end: true,
                    ..Structure::default()
                }),
                bar(vec![note(Step::C, 5, 1, 1)]).with_structure(Structure {
                    jumps: vec!["D.S. al Fine".into()],
                    ..Structure::default()
                }),
            ]
        };
        let text = text(vec![
            part(PartBuilder::new(), bars()),
            part(PartBuilder::new(), bars()),
        ]);
        for once in [
            "<startRepeat/>",
            "<endRepeat>3</endRepeat>",
            "<beginText>1, 2.</beginText><endings>1,2</endings>",
            "<markerType>segno</markerType>",
            "<jumpTo>segno</jumpTo><playUntil>fine</playUntil>",
        ] {
            assert_eq!(text.matches(once).count(), 1, "{once}: {text}");
        }
    }

    #[test]
    fn bars_of_rest_stay_in_their_own_multi_bar_rest() {
        let rest = || Measure::rest(Rational::WHOLE, MeasureAttributes::default());
        let bars = vec![
            bar(vec![note(Step::C, 5, 1, 1)]),
            rest().with_multi_rest(2),
            rest(),
            rest().with_multi_rest(2),
            rest(),
            rest(),
            bar(vec![note(Step::C, 5, 1, 1)]),
        ];
        let score = Score::new(vec![part(PartBuilder::new(), bars)]).unwrap();
        let written = written(&score);
        assert!(written.multi_rests);
        let bars: Vec<bool> = written
            .score
            .split("<Measure>")
            .skip(1)
            .map(|b| b.contains("<breakMultiMeasureRest>"))
            .collect();
        assert_eq!(bars, [false, false, false, true, false, true, false]);
    }

    #[test]
    fn a_chord_is_printed_as_it_was() {
        let mut chord = transcribr_sanitize::parse_chord("Ab7sus4/Bb").unwrap();
        chord.offset = Rational::HALF;
        let bars = vec![bar(vec![note(Step::C, 5, 1, 1)]).with_harmonies(vec![chord])];
        let text = text(vec![part(PartBuilder::new(), bars)]);
        // In the middle of the note.
        let there = "<location><fractions>-1/2</fractions></location>\
                     <Harmony><harmonyInfo><name>7sus4</name><root>10</root><bass>12</bass>";
        assert!(text.contains(there), "{text}");
    }

    #[test]
    fn what_has_no_place_is_told() {
        let score = Score::new(vec![part(
            PartBuilder::new(),
            vec![bar(vec![note(Step::C, 5, 1, 1)])],
        )])
        .unwrap();
        let musicxml = transcribr_musicxml::write_musicxml(&score).unwrap();
        let sung = musicxml.replace("</note>", "<lyric><text>la</text></lyric></note>");
        assert_eq!(write(&sung).unwrap().left_out, [""; 0]);
        let rest = "<note><rest/><duration>4</duration><voice>1</voice>\
                    <lyric><text>la</text></lyric></note></measure>";
        let sung = musicxml.replace("</measure>", rest);
        assert_eq!(write(&sung).unwrap().left_out, ["lyrics at rests"]);
    }

    #[test]
    fn lyrics_are_sung_on_their_notes() {
        let lyric = |num, verse, text: &str, then| Lyric {
            offset: Rational::new(num, 4),
            verse,
            text: text.into(),
            then,
        };
        let four = || (0..4).map(|_| note(Step::C, 5, 1, 4)).collect();
        use AfterSyllable::{Extender, Hyphen, Space};
        let bars = vec![
            bar(four()).with_lyrics(vec![
                lyric(0, 1, "Glo", Hyphen),
                lyric(0, 2, "R & B", Space),
                lyric(1, 1, "ri", Hyphen),
                lyric(2, 1, "a", Extender),
            ]),
            bar(vec![note(Step::C, 5, 1, 2), Event::rest(Rational::HALF)]),
        ];
        let text = text(vec![part(PartBuilder::new(), bars)]);
        for there in [
            "<Lyrics><syllabic>begin</syllabic><text>Glo</text></Lyrics>\
             <Lyrics><no>1</no><text>R &amp; B</text></Lyrics><Note>",
            "<Lyrics><syllabic>middle</syllabic><text>ri</text></Lyrics>",
            // Held over the last quarter, to the half note.
            "<Lyrics><syllabic>end</syllabic><ticks_f>1/2</ticks_f><text>a</text></Lyrics>",
        ] {
            assert!(text.contains(there), "{there} in {text}");
        }
    }
}

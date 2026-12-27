use quick_xml::events::{BytesStart, BytesText, Event};
use quick_xml::writer::Writer as XmlWriter;
use std::collections::BTreeMap;
use std::io::Cursor;
use thiserror::Error;

use transcribr_ir::{
    Clef, ClefSign, Heading, Key, Mark, Measure, MeasureAttributes, Part, Score, Sound, SpanId,
    Time, TimeSymbol, Transpose, Tuplet,
};

use crate::beams::{beams, Beams};
use crate::divisions::{divisions_for, duration_ticks, event_ticks};
use crate::drums::Kit;
use crate::glissandos::{glissandos, Ends};
use crate::lyrics::{syllables, Syllable};
use crate::note_type::type_and_dots;
use crate::slurs::slur_numbers;

#[derive(Error, Debug)]
pub enum WriteError {
    #[error(
        "measure {measure_index} voice {voice_index} event {event_index} has duration {duration:?}, \
         which is not a single plain note/rest type; it needs to be split and tied before writing"
    )]
    UnwritableDuration {
        measure_index: usize,
        voice_index: usize,
        event_index: usize,
        duration: transcribr_ir::Rational,
    },
    #[error("xml writer error: {0}")]
    Xml(#[from] quick_xml::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

/// Writes `score` as MusicXML 4.0 partwise XML. Elements are written in
/// the order the XSD requires; this is the only place that order is
/// decided.
pub fn write_musicxml(score: &Score) -> Result<String, WriteError> {
    write(score, false)
}

/// The same with its notes beamed, for drawing it as it is: score
/// editors beam by the time signature themselves.
pub(crate) fn write_beamed_musicxml(score: &Score) -> Result<String, WriteError> {
    write(score, true)
}

fn write(score: &Score, beamed: bool) -> Result<String, WriteError> {
    let divisions = divisions_for(score);
    let mut w = XmlWriter::new_with_indent(Cursor::new(Vec::new()), b' ', 2);

    w.write_event(Event::Decl(quick_xml::events::BytesDecl::new(
        "1.0",
        Some("UTF-8"),
        None,
    )))?;

    let mut root_open = BytesStart::new("score-partwise");
    root_open.push_attribute(("version", "4.0"));
    w.write_event(Event::Start(root_open))?;

    write_heading(&mut w, score.heading())?;
    write_part_list(&mut w, score)?;

    for (part_index, part) in score.parts().iter().enumerate() {
        let part_id = format!("P{}", part_index + 1);
        let mut part_start = BytesStart::new("part");
        part_start.push_attribute(("id", part_id.as_str()));
        w.write_event(Event::Start(part_start))?;

        let drums = part.sound().is_some_and(Sound::is_drums);
        let kit = drums.then(|| Kit::of(part, &part_id));
        let mut key = Key::c_major();
        let mut time = Time::common();
        let lines = Lines {
            glissandos: glissandos(part.measures()),
            slurs: slur_numbers(part.measures()),
            lyrics: syllables(part.measures()),
        };
        for (measure_index, measure) in part.measures().iter().enumerate() {
            key = measure.attributes().key.unwrap_or(key);
            time = measure.attributes().time.unwrap_or(time);
            write_measure(
                &mut w,
                (part, kit.as_ref()),
                measure_index,
                divisions,
                key,
                beamed.then_some(time),
                &lines,
            )?;
        }

        w.write_event(Event::End(quick_xml::events::BytesEnd::new("part")))?;
    }

    w.write_event(Event::End(quick_xml::events::BytesEnd::new(
        "score-partwise",
    )))?;

    let bytes = w.into_inner().into_inner();
    Ok(String::from_utf8(bytes).expect("writer only emits UTF-8 text and escaped entities"))
}

/// The titles and who made it, which score editors set over the music.
fn write_heading(w: &mut XmlWriter<Cursor<Vec<u8>>>, heading: &Heading) -> Result<(), WriteError> {
    if let Some(title) = &heading.title {
        w.write_event(Event::Start(BytesStart::new("work")))?;
        write_text_element(w, "work-title", title)?;
        w.write_event(Event::End(quick_xml::events::BytesEnd::new("work")))?;
    }
    let creators = [
        ("composer", &heading.composer),
        ("lyricist", &heading.lyricist),
        ("arranger", &heading.arranger),
    ];
    if creators.iter().all(|(_, name)| name.is_none()) {
        return Ok(());
    }
    w.write_event(Event::Start(BytesStart::new("identification")))?;
    for (kind, name) in creators {
        if let Some(name) = name {
            let mut creator = BytesStart::new("creator");
            creator.push_attribute(("type", kind));
            w.write_event(Event::Start(creator))?;
            w.write_event(Event::Text(BytesText::new(name)))?;
            w.write_event(Event::End(quick_xml::events::BytesEnd::new("creator")))?;
        }
    }
    w.write_event(Event::End(quick_xml::events::BytesEnd::new(
        "identification",
    )))?;
    Ok(())
}

fn write_part_list(w: &mut XmlWriter<Cursor<Vec<u8>>>, score: &Score) -> Result<(), WriteError> {
    w.write_event(Event::Start(BytesStart::new("part-list")))?;
    for (index, part) in score.parts().iter().enumerate() {
        let part_id = format!("P{}", index + 1);
        let mut score_part = BytesStart::new("score-part");
        score_part.push_attribute(("id", part_id.as_str()));
        w.write_event(Event::Start(score_part))?;
        w.write_event(Event::Start(BytesStart::new("part-name")))?;
        w.write_event(Event::Text(BytesText::new(part.name())))?;
        w.write_event(Event::End(quick_xml::events::BytesEnd::new("part-name")))?;
        if let Some(sound) = part.sound() {
            write_instruments(w, part, sound, &part_id)?;
        }
        w.write_event(Event::End(quick_xml::events::BytesEnd::new("score-part")))?;
    }
    w.write_event(Event::End(quick_xml::events::BytesEnd::new("part-list")))?;
    Ok(())
}

/// What goes from note to note in a part.
struct Lines {
    /// By measure, voice and event.
    glissandos: Vec<Vec<Vec<Ends>>>,
    /// Their numbers.
    slurs: BTreeMap<SpanId, usize>,
    /// By measure.
    lyrics: Vec<Vec<Syllable>>,
}

/// What the part is played on. A drum kit is an instrument for each drum
/// and cymbal that is played.
fn write_instruments(
    w: &mut XmlWriter<Cursor<Vec<u8>>>,
    part: &Part,
    sound: &Sound,
    part_id: &str,
) -> Result<(), WriteError> {
    if !sound.short_name.is_empty() {
        write_text_element(w, "part-abbreviation", &sound.short_name)?;
    }
    let kit = sound.is_drums().then(|| Kit::of(part, part_id));
    let drums = kit.iter().flat_map(Kit::drums).collect::<Vec<_>>();
    let mut ids: Vec<(String, &str)> = drums.iter().map(|d| (d.0.clone(), d.1)).collect();
    if ids.is_empty() {
        ids.push((format!("{part_id}-I1"), &sound.instrument));
    }
    for (id, name) in &ids {
        let mut instrument = BytesStart::new("score-instrument");
        instrument.push_attribute(("id", id.as_str()));
        w.write_event(Event::Start(instrument))?;
        write_text_element(w, "instrument-name", name)?;
        write_text_element(w, "instrument-sound", &sound.id)?;
        w.write_event(Event::End(quick_xml::events::BytesEnd::new(
            "score-instrument",
        )))?;
    }
    for (id, _, number) in &drums {
        let mut midi = BytesStart::new("midi-instrument");
        midi.push_attribute(("id", id.as_str()));
        w.write_event(Event::Start(midi))?;
        write_text_element(w, "midi-channel", "10")?;
        // Counted from 1.
        write_text_element(w, "midi-unpitched", &(number + 1).to_string())?;
        w.write_event(Event::End(quick_xml::events::BytesEnd::new(
            "midi-instrument",
        )))?;
    }
    Ok(())
}

fn write_measure(
    w: &mut XmlWriter<Cursor<Vec<u8>>>,
    (part, kit): (&Part, Option<&Kit>),
    measure_index: usize,
    divisions: i64,
    key: Key,
    beamed_by: Option<Time>,
    lines: &Lines,
) -> Result<(), WriteError> {
    let measure = &part.measures()[measure_index];
    let mut measure_start = BytesStart::new("measure");
    measure_start.push_attribute(("number", (measure_index + 1).to_string().as_str()));
    w.write_event(Event::Start(measure_start))?;

    if measure.new_system() && measure_index > 0 {
        let mut print = BytesStart::new("print");
        print.push_attribute(("new-system", "yes"));
        w.write_event(Event::Empty(print))?;
    }

    write_attributes(
        w,
        measure.attributes(),
        measure.multi_rest(),
        measure_index,
        divisions,
        part.transpose(),
    )?;

    let structure = measure.structure();
    if structure.repeat_start || structure.ending_start.is_some() {
        let mut barline = BytesStart::new("barline");
        barline.push_attribute(("location", "left"));
        w.write_event(Event::Start(barline))?;
        if structure.repeat_start {
            write_text_element(w, "bar-style", "heavy-light")?;
        }
        if let Some(numbers) = &structure.ending_start {
            let mut ending = BytesStart::new("ending");
            ending.push_attribute(("number", ending_numbers(numbers).as_str()));
            ending.push_attribute(("type", "start"));
            w.write_event(Event::Start(ending))?;
            w.write_event(Event::Text(BytesText::new(numbers)))?;
            w.write_event(Event::End(quick_xml::events::BytesEnd::new("ending")))?;
        }
        if structure.repeat_start {
            let mut repeat = BytesStart::new("repeat");
            repeat.push_attribute(("direction", "forward"));
            w.write_event(Event::Empty(repeat))?;
        }
        w.write_event(Event::End(quick_xml::events::BytesEnd::new("barline")))?;
    }
    for (sign, on) in [("segno", structure.segno), ("coda", structure.coda)] {
        if on {
            let mut direction = BytesStart::new("direction");
            direction.push_attribute(("placement", "above"));
            w.write_event(Event::Start(direction))?;
            w.write_event(Event::Start(BytesStart::new("direction-type")))?;
            w.write_event(Event::Empty(BytesStart::new(sign)))?;
            w.write_event(Event::End(quick_xml::events::BytesEnd::new(
                "direction-type",
            )))?;
            // For playback: where a D.S. or To Coda goes.
            let mut sound = BytesStart::new("sound");
            sound.push_attribute((sign, sign));
            w.write_event(Event::Empty(sound))?;
            w.write_event(Event::End(quick_xml::events::BytesEnd::new("direction")))?;
        }
    }

    if measure.flagged() {
        write_flag(w)?;
    }

    let accidentals = accidentals(measure, key);
    for (voice_index, voice) in measure.voices().iter().enumerate() {
        let voice_number = (voice_index + 1).to_string();
        let voice_length = measure_voice_length(measure);
        let is_full_measure = voice.events().len() == 1
            && matches!(voice.events()[0], transcribr_ir::Event::Rest { .. })
            && voice.events()[0].duration() == voice_length;

        // Chord symbols go with the first voice, each before the event it
        // starts at (or the last one before it, offset).
        let harmonies = if voice_index == 0 {
            measure.harmonies()
        } else {
            &[]
        };
        let directions = if voice_index == 0 {
            measure.directions()
        } else {
            &[]
        };
        if is_full_measure {
            for d in directions {
                write_direction(w, d, duration_ticks(d.offset, divisions))?;
            }
            for h in harmonies {
                write_harmony(w, h, duration_ticks(h.offset, divisions))?;
            }
            write_full_measure_rest(
                w,
                &voice_number,
                divisions,
                voice_length,
                voice.events()[0].marks(),
            )?;
        } else {
            let beams = beamed_by.map(|time| beams(voice, time));
            let mut onset = transcribr_ir::Rational::ZERO;
            for (event_index, event) in voice.events().iter().enumerate() {
                let end = onset + event.duration();
                let last = event_index + 1 == voice.events().len();
                for d in directions
                    .iter()
                    .filter(|d| d.offset >= onset && (d.offset < end || last))
                {
                    write_direction(w, d, duration_ticks(d.offset - onset, divisions))?;
                }
                for h in harmonies
                    .iter()
                    .filter(|h| h.offset >= onset && (h.offset < end || last))
                {
                    write_harmony(w, h, duration_ticks(h.offset - onset, divisions))?;
                }
                let sung: Vec<&Syllable> = lines.lyrics[measure_index]
                    .iter()
                    .filter(|s| (s.voice, s.offset) == (voice_index, onset))
                    .collect();
                onset = end;
                write_event(
                    w,
                    event,
                    voice.tuplet_of(event_index),
                    &voice_number,
                    divisions,
                    Engraving {
                        accidentals: &accidentals[voice_index][event_index],
                        beams: beams.as_ref().map(|b| &b[event_index]),
                        glissandos: &lines.glissandos[measure_index][voice_index][event_index],
                        slurs: &lines.slurs,
                        lyrics: &sung,
                        kit,
                    },
                    EventIndex {
                        measure: measure_index,
                        voice: voice_index,
                        event: event_index,
                    },
                )?;
            }
        }

        if voice_index + 1 < measure.voices().len() {
            write_backup(w, divisions, voice_length)?;
        }
    }

    // At the end of the measure: its jumps, then its right barline.
    for jump in &structure.jumps {
        let mut direction = BytesStart::new("direction");
        direction.push_attribute(("placement", "above"));
        w.write_event(Event::Start(direction))?;
        w.write_event(Event::Start(BytesStart::new("direction-type")))?;
        write_text_element(w, "words", jump)?;
        w.write_event(Event::End(quick_xml::events::BytesEnd::new(
            "direction-type",
        )))?;
        // For playback: what the words say to do.
        let lower = jump.to_lowercase();
        let mut sound = BytesStart::new("sound");
        let mut any = false;
        for (word, attribute, value) in [
            ("d.s.", "dalsegno", "segno"),
            ("d.c.", "dacapo", "yes"),
            ("to coda", "tocoda", "coda"),
        ] {
            if lower.contains(word) {
                sound.push_attribute((attribute, value));
                any = true;
            }
        }
        // "D.S. al Fine" says where to go, not that the end is here.
        let goes_back = lower.contains("d.s.") || lower.contains("d.c.");
        if !goes_back
            && lower
                .split(|c: char| !c.is_alphabetic())
                .any(|w| w == "fine")
        {
            sound.push_attribute(("fine", "yes"));
            any = true;
        }
        if any {
            w.write_event(Event::Empty(sound))?;
        }
        w.write_event(Event::End(quick_xml::events::BytesEnd::new("direction")))?;
    }
    let style = match (structure.repeat_end, structure.right_bar) {
        (true, _) | (_, transcribr_ir::BarStyle::Final) => Some("light-heavy"),
        (_, transcribr_ir::BarStyle::Double) => Some("light-light"),
        _ => None,
    };
    if style.is_some() || structure.ending_stop.is_some() {
        let mut barline = BytesStart::new("barline");
        barline.push_attribute(("location", "right"));
        w.write_event(Event::Start(barline))?;
        if let Some(style) = style {
            write_text_element(w, "bar-style", style)?;
        }
        if let Some((numbers, hook)) = &structure.ending_stop {
            let mut ending = BytesStart::new("ending");
            ending.push_attribute(("number", ending_numbers(numbers).as_str()));
            ending.push_attribute(("type", if *hook { "stop" } else { "discontinue" }));
            w.write_event(Event::Empty(ending))?;
        }
        if structure.repeat_end {
            let mut repeat = BytesStart::new("repeat");
            repeat.push_attribute(("direction", "backward"));
            w.write_event(Event::Empty(repeat))?;
        }
        w.write_event(Event::End(quick_xml::events::BytesEnd::new("barline")))?;
    }

    w.write_event(Event::End(quick_xml::events::BytesEnd::new("measure")))?;
    Ok(())
}

/// The accidental each notehead shows, by voice, event and head: one
/// where its alteration differs from what the key signature, or an
/// earlier accidental on the same line and octave in the measure (in
/// any voice), gives it. A note tied in from before shows none, and
/// leaves the line as it was.
fn accidentals(measure: &Measure, key: Key) -> Vec<Vec<Vec<Option<&'static str>>>> {
    use transcribr_ir::{Event as IrEvent, Rational, Step};
    let in_key = |step: Step| -> i8 {
        let order = |s: &[Step]| s.iter().position(|&x| x == step).unwrap_or(7) as i8;
        let fifths = key.fifths();
        if fifths > 0
            && order(&[
                Step::F,
                Step::C,
                Step::G,
                Step::D,
                Step::A,
                Step::E,
                Step::B,
            ]) < fifths
        {
            1
        } else if fifths < 0
            && order(&[
                Step::B,
                Step::E,
                Step::A,
                Step::D,
                Step::G,
                Step::C,
                Step::F,
            ]) < -fifths
        {
            -1
        } else {
            0
        }
    };
    let mut shown: Vec<Vec<Vec<Option<&'static str>>>> = Vec::new();
    // Every head, at its onset, to go through in time order.
    let mut heads: Vec<(Rational, usize, usize, usize)> = Vec::new();
    for (v, voice) in measure.voices().iter().enumerate() {
        let mut onset = Rational::ZERO;
        let mut events = Vec::new();
        for (e, event) in voice.events().iter().enumerate() {
            let count = match event {
                IrEvent::Chord { notes, .. } => notes.len(),
                IrEvent::Rest { .. } => 0,
            };
            heads.extend((0..count).map(|h| (onset, v, e, h)));
            events.push(vec![None; count]);
            onset = onset + event.duration();
        }
        shown.push(events);
    }
    heads.sort_by_key(|&(onset, ..)| onset);
    let mut lines: std::collections::BTreeMap<(Step, i8), i8> = Default::default();
    for (_, v, e, h) in heads {
        let IrEvent::Chord { notes, .. } = &measure.voices()[v].events()[e] else {
            continue;
        };
        let head = &notes[h];
        if head.tie_stop.is_some() || head.slash || head.cross {
            continue;
        }
        let p = head.pitch;
        let line = (p.step(), p.octave());
        let current = lines
            .get(&line)
            .copied()
            .unwrap_or_else(|| in_key(p.step()));
        if p.alter() != current {
            shown[v][e][h] = Some(match p.alter() {
                -2 => "flat-flat",
                -1 => "flat",
                1 => "sharp",
                2 => "double-sharp",
                _ => "natural",
            });
            lines.insert(line, p.alter());
        }
    }
    shown
}

/// All voices in a measure are required (by `Voice::new`) to sum to the
/// same length, so the first voice's total is the measure length.
fn measure_voice_length(measure: &Measure) -> transcribr_ir::Rational {
    measure
        .voices()
        .first()
        .map(|v| {
            v.events()
                .iter()
                .fold(transcribr_ir::Rational::ZERO, |acc, e| acc + e.duration())
        })
        .unwrap_or(transcribr_ir::Rational::ZERO)
}

fn write_attributes(
    w: &mut XmlWriter<Cursor<Vec<u8>>>,
    attrs: &MeasureAttributes,
    multi_rest: Option<u32>,
    measure_index: usize,
    divisions: i64,
    transpose: Option<Transpose>,
) -> Result<(), WriteError> {
    let is_first = measure_index == 0;
    if !is_first
        && attrs.clef.is_none()
        && attrs.key.is_none()
        && attrs.time.is_none()
        && multi_rest.is_none()
    {
        return Ok(());
    }

    w.write_event(Event::Start(BytesStart::new("attributes")))?;

    if is_first {
        write_text_element(w, "divisions", &divisions.to_string())?;
    }

    if is_first || attrs.key.is_some() {
        write_key(w, attrs.key.unwrap_or_else(Key::c_major))?;
    }
    if is_first || attrs.time.is_some() {
        write_time(w, attrs.time.unwrap_or_else(Time::common))?;
    }
    if is_first || attrs.clef.is_some() {
        write_clef(w, attrs.clef.unwrap_or_else(Clef::treble))?;
    }
    if let (true, Some(t)) = (is_first, transpose) {
        w.write_event(Event::Start(BytesStart::new("transpose")))?;
        write_text_element(w, "diatonic", &t.diatonic.to_string())?;
        write_text_element(w, "chromatic", &t.chromatic.to_string())?;
        if t.octave_change != 0 {
            write_text_element(w, "octave-change", &t.octave_change.to_string())?;
        }
        w.write_event(Event::End(quick_xml::events::BytesEnd::new("transpose")))?;
    }
    if let Some(count) = multi_rest {
        w.write_event(Event::Start(BytesStart::new("measure-style")))?;
        write_text_element(w, "multiple-rest", &count.to_string())?;
        w.write_event(Event::End(quick_xml::events::BytesEnd::new(
            "measure-style",
        )))?;
    }

    w.write_event(Event::End(quick_xml::events::BytesEnd::new("attributes")))?;
    Ok(())
}

/// The dynamics MusicXML has an element for.
const DYNAMICS: &[&str] = &[
    "p", "pp", "ppp", "pppp", "ppppp", "pppppp", "f", "ff", "fff", "ffff", "fffff", "ffffff", "mp",
    "mf", "sf", "sfp", "sfpp", "fp", "rf", "rfz", "sfz", "sffz", "fz", "n", "pf", "sfzp",
];

/// A dynamic, hairpin, rehearsal mark, tempo mark or text, `offset`
/// ticks after the current position.
fn write_direction(
    w: &mut XmlWriter<Cursor<Vec<u8>>>,
    direction: &transcribr_ir::Direction,
    offset: i64,
) -> Result<(), WriteError> {
    use transcribr_ir::DirectionKind;
    let mut start = BytesStart::new("direction");
    start.push_attribute(("placement", if direction.below { "below" } else { "above" }));
    w.write_event(Event::Start(start))?;
    w.write_event(Event::Start(BytesStart::new("direction-type")))?;
    let mut tempo: Option<f64> = None;
    match &direction.kind {
        DirectionKind::Dynamic(marking) => {
            w.write_event(Event::Start(BytesStart::new("dynamics")))?;
            if DYNAMICS.contains(&marking.as_str()) {
                w.write_event(Event::Empty(BytesStart::new(marking.as_str())))?;
            } else {
                write_text_element(w, "other-dynamics", marking)?;
            }
            w.write_event(Event::End(quick_xml::events::BytesEnd::new("dynamics")))?;
        }
        DirectionKind::WedgeStart { crescendo } => {
            let mut wedge = BytesStart::new("wedge");
            wedge.push_attribute((
                "type",
                if *crescendo {
                    "crescendo"
                } else {
                    "diminuendo"
                },
            ));
            wedge.push_attribute(("number", "1"));
            w.write_event(Event::Empty(wedge))?;
        }
        DirectionKind::WedgeStop => {
            let mut wedge = BytesStart::new("wedge");
            wedge.push_attribute(("type", "stop"));
            wedge.push_attribute(("number", "1"));
            w.write_event(Event::Empty(wedge))?;
        }
        DirectionKind::Rehearsal(text) => write_text_element(w, "rehearsal", text)?,
        DirectionKind::Tempo {
            beat,
            dotted,
            per_minute,
        } => {
            let unit = crate::note_type::type_and_dots(*beat).map_or("quarter", |(name, _)| name);
            w.write_event(Event::Start(BytesStart::new("metronome")))?;
            write_text_element(w, "beat-unit", unit)?;
            if *dotted {
                w.write_event(Event::Empty(BytesStart::new("beat-unit-dot")))?;
            }
            write_text_element(w, "per-minute", &per_minute.to_string())?;
            w.write_event(Event::End(quick_xml::events::BytesEnd::new("metronome")))?;
            // Quarter notes a minute, for playback.
            let beat_quarters = beat.num() as f64 * 4.0 / beat.den() as f64;
            tempo = Some(*per_minute as f64 * beat_quarters * if *dotted { 1.5 } else { 1.0 });
        }
        DirectionKind::Words(text) => write_text_element(w, "words", text)?,
    }
    w.write_event(Event::End(quick_xml::events::BytesEnd::new(
        "direction-type",
    )))?;
    if offset != 0 {
        write_text_element(w, "offset", &offset.to_string())?;
    }
    if let Some(tempo) = tempo.filter(|t| *t > 0.0) {
        let mut sound = BytesStart::new("sound");
        let value = format!("{}", (tempo * 100.0).round() / 100.0);
        sound.push_attribute(("tempo", value.as_str()));
        w.write_event(Event::Empty(sound))?;
    }
    w.write_event(Event::End(quick_xml::events::BytesEnd::new("direction")))?;
    Ok(())
}

/// An ending's `number` attribute: its numbers, comma-separated ("1, 2."
/// is "1, 2"); "1" if none can be read.
fn ending_numbers(printed: &str) -> String {
    let numbers: Vec<&str> = printed
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .collect();
    if numbers.is_empty() {
        "1".to_string()
    } else {
        numbers.join(", ")
    }
}

/// A chord symbol, `offset` ticks after the current position.
fn write_harmony(
    w: &mut XmlWriter<Cursor<Vec<u8>>>,
    harmony: &transcribr_ir::Harmony,
    offset: i64,
) -> Result<(), WriteError> {
    let note_step = |s: transcribr_ir::Step| format!("{s:?}");
    let mut start = BytesStart::new("harmony");
    start.push_attribute(("print-frame", "no"));
    w.write_event(Event::Start(start))?;
    w.write_event(Event::Start(BytesStart::new("root")))?;
    match harmony.root {
        Some(root) => {
            write_text_element(w, "root-step", &note_step(root.step))?;
            if root.alter != 0 {
                write_text_element(w, "root-alter", &root.alter.to_string())?;
            }
        }
        // "No chord" still needs a root; it is printed as nothing.
        None => {
            let mut step = BytesStart::new("root-step");
            step.push_attribute(("text", ""));
            w.write_event(Event::Start(step))?;
            w.write_event(Event::Text(BytesText::new("C")))?;
            w.write_event(Event::End(quick_xml::events::BytesEnd::new("root-step")))?;
        }
    }
    w.write_event(Event::End(quick_xml::events::BytesEnd::new("root")))?;
    let mut kind = BytesStart::new("kind");
    kind.push_attribute(("text", harmony.text.as_str()));
    w.write_event(Event::Start(kind))?;
    w.write_event(Event::Text(BytesText::new(harmony.kind.musicxml())))?;
    w.write_event(Event::End(quick_xml::events::BytesEnd::new("kind")))?;
    if let Some(bass) = harmony.bass {
        w.write_event(Event::Start(BytesStart::new("bass")))?;
        write_text_element(w, "bass-step", &note_step(bass.step))?;
        if bass.alter != 0 {
            write_text_element(w, "bass-alter", &bass.alter.to_string())?;
        }
        w.write_event(Event::End(quick_xml::events::BytesEnd::new("bass")))?;
    }
    for degree in &harmony.degrees {
        // Printed in the kind's text already.
        let mut start = BytesStart::new("degree");
        start.push_attribute(("print-object", "no"));
        w.write_event(Event::Start(start))?;
        write_text_element(w, "degree-value", &degree.value.to_string())?;
        write_text_element(w, "degree-alter", &degree.alter.to_string())?;
        let kind = match degree.kind {
            transcribr_ir::DegreeKind::Add => "add",
            transcribr_ir::DegreeKind::Alter => "alter",
            transcribr_ir::DegreeKind::Subtract => "subtract",
        };
        write_text_element(w, "degree-type", kind)?;
        w.write_event(Event::End(quick_xml::events::BytesEnd::new("degree")))?;
    }
    if offset != 0 {
        write_text_element(w, "offset", &offset.to_string())?;
    }
    w.write_event(Event::End(quick_xml::events::BytesEnd::new("harmony")))?;
    Ok(())
}

/// The "look here" marker for an uncertain measure: a small red "?"
/// above the staff, which the user deletes once they've checked it.
fn write_flag(w: &mut XmlWriter<Cursor<Vec<u8>>>) -> Result<(), WriteError> {
    let mut direction = BytesStart::new("direction");
    direction.push_attribute(("placement", "above"));
    w.write_event(Event::Start(direction))?;
    w.write_event(Event::Start(BytesStart::new("direction-type")))?;
    let mut words = BytesStart::new("words");
    words.push_attribute(("color", "#E0301E"));
    w.write_event(Event::Start(words))?;
    w.write_event(Event::Text(BytesText::new("?")))?;
    w.write_event(Event::End(quick_xml::events::BytesEnd::new("words")))?;
    w.write_event(Event::End(quick_xml::events::BytesEnd::new(
        "direction-type",
    )))?;
    w.write_event(Event::End(quick_xml::events::BytesEnd::new("direction")))?;
    Ok(())
}

fn write_key(w: &mut XmlWriter<Cursor<Vec<u8>>>, key: Key) -> Result<(), WriteError> {
    w.write_event(Event::Start(BytesStart::new("key")))?;
    write_text_element(w, "fifths", &key.fifths().to_string())?;
    w.write_event(Event::End(quick_xml::events::BytesEnd::new("key")))?;
    Ok(())
}

fn write_time(w: &mut XmlWriter<Cursor<Vec<u8>>>, time: Time) -> Result<(), WriteError> {
    let mut start = BytesStart::new("time");
    match time.symbol() {
        TimeSymbol::Common => {
            start.push_attribute(("symbol", "common"));
        }
        TimeSymbol::Cut => {
            start.push_attribute(("symbol", "cut"));
        }
        TimeSymbol::Normal => {}
    }
    w.write_event(Event::Start(start))?;
    write_text_element(w, "beats", &time.beats().to_string())?;
    write_text_element(w, "beat-type", &time.beat_type().to_string())?;
    w.write_event(Event::End(quick_xml::events::BytesEnd::new("time")))?;
    Ok(())
}

fn write_clef(w: &mut XmlWriter<Cursor<Vec<u8>>>, clef: Clef) -> Result<(), WriteError> {
    w.write_event(Event::Start(BytesStart::new("clef")))?;
    let sign = match clef.sign() {
        ClefSign::G => "G",
        ClefSign::F => "F",
        ClefSign::C => "C",
        ClefSign::Percussion => "percussion",
    };
    write_text_element(w, "sign", sign)?;
    write_text_element(w, "line", &clef.line().to_string())?;
    if clef.octave_change() != 0 {
        write_text_element(w, "clef-octave-change", &clef.octave_change().to_string())?;
    }
    w.write_event(Event::End(quick_xml::events::BytesEnd::new("clef")))?;
    Ok(())
}

fn write_text_element(
    w: &mut XmlWriter<Cursor<Vec<u8>>>,
    name: &str,
    text: &str,
) -> Result<(), WriteError> {
    w.write_event(Event::Start(BytesStart::new(name)))?;
    w.write_event(Event::Text(BytesText::new(text)))?;
    w.write_event(Event::End(quick_xml::events::BytesEnd::new(name)))?;
    Ok(())
}

fn write_full_measure_rest(
    w: &mut XmlWriter<Cursor<Vec<u8>>>,
    voice_number: &str,
    divisions: i64,
    length: transcribr_ir::Rational,
    marks: &[Mark],
) -> Result<(), WriteError> {
    w.write_event(Event::Start(BytesStart::new("note")))?;
    let mut rest_start = BytesStart::new("rest");
    rest_start.push_attribute(("measure", "yes"));
    w.write_event(Event::Empty(rest_start))?;
    write_text_element(
        w,
        "duration",
        &crate::divisions::duration_ticks(length, divisions).to_string(),
    )?;
    write_text_element(w, "voice", voice_number)?;
    if !marks.is_empty() {
        w.write_event(Event::Start(BytesStart::new("notations")))?;
        write_marks(w, marks)?;
        w.write_event(Event::End(quick_xml::events::BytesEnd::new("notations")))?;
    }
    w.write_event(Event::End(quick_xml::events::BytesEnd::new("note")))?;
    Ok(())
}

/// Where an event is, for error messages.
struct EventIndex {
    measure: usize,
    voice: usize,
    event: usize,
}

/// How an event looks beyond its value and pitches.
struct Engraving<'a> {
    /// By head.
    accidentals: &'a [Option<&'static str>],
    beams: Option<&'a Beams>,
    glissandos: &'a Ends,
    /// Their numbers.
    slurs: &'a BTreeMap<SpanId, usize>,
    lyrics: &'a [&'a Syllable],
    /// In a drum part, whose notes are drums rather than pitches.
    kit: Option<&'a Kit>,
}

fn write_event(
    w: &mut XmlWriter<Cursor<Vec<u8>>>,
    event: &transcribr_ir::Event,
    tuplet: Option<Tuplet>,
    voice_number: &str,
    divisions: i64,
    engraving: Engraving,
    at: EventIndex,
) -> Result<(), WriteError> {
    let duration = event.duration();
    let ticks = event_ticks(event, divisions);
    // In a tuplet, the note value written is the sounding duration scaled
    // back up (a triplet eighth sounds 1/12 and is written as 1/8).
    let written = match tuplet {
        Some(t) => duration.scaled(t.actual as i64, t.normal as i64),
        None => duration,
    };
    let (type_name, dots) = type_and_dots(written).ok_or(WriteError::UnwritableDuration {
        measure_index: at.measure,
        voice_index: at.voice,
        event_index: at.event,
        duration,
    })?;
    let bracket = tuplet.map(|t| (at.event == t.first, at.event == t.last));

    match event {
        transcribr_ir::Event::Rest { .. } => {
            w.write_event(Event::Start(BytesStart::new("note")))?;
            w.write_event(Event::Empty(BytesStart::new("rest")))?;
            write_text_element(w, "duration", &ticks.to_string())?;
            write_text_element(w, "voice", voice_number)?;
            write_text_element(w, "type", type_name)?;
            for _ in 0..dots {
                w.write_event(Event::Empty(BytesStart::new("dot")))?;
            }
            write_time_modification(w, tuplet)?;
            let (start, stop) = bracket.unwrap_or_default();
            if start || stop || !event.marks().is_empty() {
                w.write_event(Event::Start(BytesStart::new("notations")))?;
                write_tuplet_marks(w, start, stop)?;
                write_marks(w, event.marks())?;
                w.write_event(Event::End(quick_xml::events::BytesEnd::new("notations")))?;
            }
            w.write_event(Event::End(quick_xml::events::BytesEnd::new("note")))?;
        }
        transcribr_ir::Event::Chord {
            notes,
            slur_starts,
            slur_stops,
            ..
        } => {
            // One that ends here before one that starts.
            let slurs: Vec<(usize, &str)> = [(slur_stops, "stop"), (slur_starts, "start")]
                .into_iter()
                .flat_map(|(ids, kind)| ids.iter().map(move |id| (id, kind)))
                .filter_map(|(id, kind)| Some((*engraving.slurs.get(id)?, kind)))
                .collect();
            for (note_index, note_head) in notes.iter().enumerate() {
                w.write_event(Event::Start(BytesStart::new("note")))?;
                if note_index > 0 {
                    w.write_event(Event::Empty(BytesStart::new("chord")))?;
                }
                match engraving.kit {
                    Some(_) => write_unpitched(w, note_head.pitch)?,
                    None => write_pitch(w, note_head.pitch)?,
                }
                write_text_element(w, "duration", &ticks.to_string())?;
                if note_head.tie_start.is_some() {
                    let mut tie = BytesStart::new("tie");
                    tie.push_attribute(("type", "start"));
                    w.write_event(Event::Empty(tie))?;
                }
                if note_head.tie_stop.is_some() {
                    let mut tie = BytesStart::new("tie");
                    tie.push_attribute(("type", "stop"));
                    w.write_event(Event::Empty(tie))?;
                }
                if let Some(kit) = engraving.kit {
                    let mut instrument = BytesStart::new("instrument");
                    instrument.push_attribute(("id", kit.id_of(note_head).as_str()));
                    w.write_event(Event::Empty(instrument))?;
                }
                write_text_element(w, "voice", voice_number)?;
                write_text_element(w, "type", type_name)?;
                for _ in 0..dots {
                    w.write_event(Event::Empty(BytesStart::new("dot")))?;
                }
                let accidental = engraving.accidentals[note_index];
                if let Some(accidental) = accidental.filter(|_| engraving.kit.is_none()) {
                    write_text_element(w, "accidental", accidental)?;
                }
                write_time_modification(w, tuplet)?;
                if note_head.slash {
                    write_text_element(w, "notehead", "slash")?;
                } else if note_head.cross {
                    write_text_element(w, "notehead", "x")?;
                }
                // A chord's beams are its first note's.
                for (level, kind) in engraving
                    .beams
                    .filter(|_| note_index == 0)
                    .into_iter()
                    .flatten()
                {
                    let mut beam = BytesStart::new("beam");
                    beam.push_attribute(("number", level.to_string().as_str()));
                    w.write_event(Event::Start(beam))?;
                    w.write_event(Event::Text(BytesText::new(kind)))?;
                    w.write_event(Event::End(quick_xml::events::BytesEnd::new("beam")))?;
                }
                // The bracket is marked once per chord, on its first note,
                // as is how the chord is played.
                let marks = bracket.filter(|(a, b)| note_index == 0 && (*a || *b));
                let ends = Some(engraving.glissandos)
                    .filter(|e| note_index == 0 && (e.stop.is_some() || e.start.is_some()));
                // A glissando with no note to go to isn't one.
                let played: Vec<Mark> = event
                    .marks()
                    .iter()
                    .copied()
                    .filter(|m| note_index == 0 && !m.is_glissando())
                    .collect();
                if note_head.tie_start.is_some()
                    || note_head.tie_stop.is_some()
                    || marks.is_some()
                    || ends.is_some()
                    || (note_index == 0 && !slurs.is_empty())
                    || !played.is_empty()
                {
                    w.write_event(Event::Start(BytesStart::new("notations")))?;
                    if let Some((start, stop)) = marks {
                        write_tuplet_marks(w, start, stop)?;
                    }
                    if note_head.tie_stop.is_some() {
                        let mut tied = BytesStart::new("tied");
                        tied.push_attribute(("type", "stop"));
                        w.write_event(Event::Empty(tied))?;
                    }
                    if note_head.tie_start.is_some() {
                        let mut tied = BytesStart::new("tied");
                        tied.push_attribute(("type", "start"));
                        w.write_event(Event::Empty(tied))?;
                    }
                    // Like the bracket, on the chord's first note.
                    for &(number, kind) in slurs.iter().filter(|_| note_index == 0) {
                        let mut slur = BytesStart::new("slur");
                        slur.push_attribute(("number", number.to_string().as_str()));
                        slur.push_attribute(("type", kind));
                        w.write_event(Event::Empty(slur))?;
                    }
                    if let Some(ends) = ends {
                        for (end, kind) in [(ends.stop, "stop"), (ends.start, "start")] {
                            if let Some(line) = end {
                                write_glissando(w, line.wavy, line.number, kind)?;
                            }
                        }
                    }
                    write_marks(w, &played)?;
                    w.write_event(Event::End(quick_xml::events::BytesEnd::new("notations")))?;
                }
                for syllable in engraving.lyrics.iter().filter(|_| note_index == 0) {
                    write_lyric(w, syllable)?;
                }
                w.write_event(Event::End(quick_xml::events::BytesEnd::new("note")))?;
            }
        }
    }
    Ok(())
}

fn write_lyric(w: &mut XmlWriter<Cursor<Vec<u8>>>, syllable: &Syllable) -> Result<(), WriteError> {
    let mut lyric = BytesStart::new("lyric");
    lyric.push_attribute(("number", syllable.verse.to_string().as_str()));
    w.write_event(Event::Start(lyric))?;
    write_text_element(w, "syllabic", syllable.syllabic)?;
    write_text_element(w, "text", &syllable.text)?;
    if syllable.extended {
        w.write_event(Event::Empty(BytesStart::new("extend")))?;
    }
    w.write_event(Event::End(quick_xml::events::BytesEnd::new("lyric")))?;
    Ok(())
}

/// One end of a glissando: a straight one is MusicXML's slide.
fn write_glissando(
    w: &mut XmlWriter<Cursor<Vec<u8>>>,
    wavy: bool,
    number: usize,
    kind: &str,
) -> Result<(), WriteError> {
    let mut line = BytesStart::new(if wavy { "glissando" } else { "slide" });
    line.push_attribute(("line-type", if wavy { "wavy" } else { "solid" }));
    line.push_attribute(("number", number.to_string().as_str()));
    line.push_attribute(("type", kind));
    w.write_event(Event::Empty(line))?;
    Ok(())
}

/// Which element of `<notations>` a mark goes in.
#[derive(Clone, Copy, PartialEq)]
enum Group {
    Ornaments,
    Technical,
    Articulations,
    /// By itself.
    None,
}

/// The marks at a note or rest but glissandos, inside its `<notations>`.
fn write_marks(w: &mut XmlWriter<Cursor<Vec<u8>>>, marks: &[Mark]) -> Result<(), WriteError> {
    let group = |mark: Mark| match mark {
        Mark::Trill
        | Mark::TrillLine
        | Mark::ShortTrill
        | Mark::Mordent
        | Mark::Turn
        | Mark::InvertedTurn
        | Mark::Tremolo1
        | Mark::Tremolo2
        | Mark::Tremolo3 => Group::Ornaments,
        Mark::Stopped | Mark::Open | Mark::UpBow | Mark::DownBow => Group::Technical,
        Mark::Fermata | Mark::Glissando | Mark::GlissandoWavy => Group::None,
        _ => Group::Articulations,
    };
    for (kind, name) in [
        (Group::Ornaments, "ornaments"),
        (Group::Technical, "technical"),
        (Group::Articulations, "articulations"),
    ] {
        let of_kind: Vec<Mark> = marks
            .iter()
            .copied()
            .filter(|&m| group(m) == kind)
            .collect();
        if of_kind.is_empty() {
            continue;
        }
        w.write_event(Event::Start(BytesStart::new(name)))?;
        for mark in of_kind {
            write_mark(w, mark)?;
        }
        w.write_event(Event::End(quick_xml::events::BytesEnd::new(name)))?;
    }
    if marks.contains(&Mark::Fermata) {
        let mut fermata = BytesStart::new("fermata");
        fermata.push_attribute(("type", "upright"));
        w.write_event(Event::Empty(fermata))?;
    }
    Ok(())
}

fn write_mark(w: &mut XmlWriter<Cursor<Vec<u8>>>, mark: Mark) -> Result<(), WriteError> {
    let name = match mark {
        Mark::Staccato => "staccato",
        Mark::Staccatissimo => "staccatissimo",
        Mark::Tenuto => "tenuto",
        Mark::Accent => "accent",
        Mark::Marcato => "strong-accent",
        Mark::Trill | Mark::TrillLine => "trill-mark",
        // MusicXML's names are the other way round from most books'.
        Mark::ShortTrill => "inverted-mordent",
        Mark::Mordent => "mordent",
        Mark::Turn => "turn",
        Mark::InvertedTurn => "inverted-turn",
        Mark::Tremolo1 | Mark::Tremolo2 | Mark::Tremolo3 => "tremolo",
        Mark::Fall | Mark::FallWavy => "falloff",
        Mark::Doit | Mark::DoitWavy => "doit",
        Mark::Scoop | Mark::ScoopWavy => "scoop",
        Mark::Plop | Mark::PlopWavy => "plop",
        Mark::Stopped => "stopped",
        Mark::Open => "open",
        Mark::UpBow => "up-bow",
        Mark::DownBow => "down-bow",
        Mark::Breath => "breath-mark",
        Mark::Caesura => "caesura",
        Mark::Fermata | Mark::Glissando | Mark::GlissandoWavy => return Ok(()),
    };
    let mut start = BytesStart::new(name);
    let text = match mark {
        Mark::Marcato => {
            start.push_attribute(("type", "up"));
            None
        }
        Mark::FallWavy | Mark::DoitWavy | Mark::ScoopWavy | Mark::PlopWavy => {
            start.push_attribute(("line-shape", "straight"));
            start.push_attribute(("line-type", "wavy"));
            None
        }
        Mark::Tremolo1 | Mark::Tremolo2 | Mark::Tremolo3 => {
            start.push_attribute(("type", "single"));
            Some(match mark {
                Mark::Tremolo1 => "1",
                Mark::Tremolo2 => "2",
                _ => "3",
            })
        }
        Mark::Breath => Some("comma"),
        Mark::Caesura => Some("normal"),
        _ => None,
    };
    match text {
        Some(text) => {
            w.write_event(Event::Start(start))?;
            w.write_event(Event::Text(BytesText::new(text)))?;
            w.write_event(Event::End(quick_xml::events::BytesEnd::new(name)))?;
        }
        None => w.write_event(Event::Empty(start))?,
    }
    if mark == Mark::TrillLine {
        for kind in ["start", "stop"] {
            let mut line = BytesStart::new("wavy-line");
            line.push_attribute(("type", kind));
            line.push_attribute(("number", "1"));
            w.write_event(Event::Empty(line))?;
        }
    }
    Ok(())
}

fn write_time_modification(
    w: &mut XmlWriter<Cursor<Vec<u8>>>,
    tuplet: Option<Tuplet>,
) -> Result<(), WriteError> {
    if let Some(t) = tuplet {
        w.write_event(Event::Start(BytesStart::new("time-modification")))?;
        write_text_element(w, "actual-notes", &t.actual.to_string())?;
        write_text_element(w, "normal-notes", &t.normal.to_string())?;
        w.write_event(Event::End(quick_xml::events::BytesEnd::new(
            "time-modification",
        )))?;
    }
    Ok(())
}

fn write_tuplet_marks(
    w: &mut XmlWriter<Cursor<Vec<u8>>>,
    start: bool,
    stop: bool,
) -> Result<(), WriteError> {
    for (on, kind) in [(start, "start"), (stop, "stop")] {
        if on {
            let mut mark = BytesStart::new("tuplet");
            mark.push_attribute(("type", kind));
            mark.push_attribute(("number", "1"));
            w.write_event(Event::Empty(mark))?;
        }
    }
    Ok(())
}

fn write_pitch(
    w: &mut XmlWriter<Cursor<Vec<u8>>>,
    pitch: transcribr_ir::Pitch,
) -> Result<(), WriteError> {
    w.write_event(Event::Start(BytesStart::new("pitch")))?;
    let step = match pitch.step() {
        transcribr_ir::Step::C => "C",
        transcribr_ir::Step::D => "D",
        transcribr_ir::Step::E => "E",
        transcribr_ir::Step::F => "F",
        transcribr_ir::Step::G => "G",
        transcribr_ir::Step::A => "A",
        transcribr_ir::Step::B => "B",
    };
    write_text_element(w, "step", step)?;
    if pitch.alter() != 0 {
        write_text_element(w, "alter", &pitch.alter().to_string())?;
    }
    write_text_element(w, "octave", &pitch.octave().to_string())?;
    w.write_event(Event::End(quick_xml::events::BytesEnd::new("pitch")))?;
    Ok(())
}

/// Where a drum or cymbal is drawn, as if in the treble clef.
fn write_unpitched(
    w: &mut XmlWriter<Cursor<Vec<u8>>>,
    pitch: transcribr_ir::Pitch,
) -> Result<(), WriteError> {
    w.write_event(Event::Start(BytesStart::new("unpitched")))?;
    write_text_element(w, "display-step", &format!("{:?}", pitch.step()))?;
    write_text_element(w, "display-octave", &pitch.octave().to_string())?;
    w.write_event(Event::End(quick_xml::events::BytesEnd::new("unpitched")))?;
    Ok(())
}

fn write_backup(
    w: &mut XmlWriter<Cursor<Vec<u8>>>,
    divisions: i64,
    length: transcribr_ir::Rational,
) -> Result<(), WriteError> {
    w.write_event(Event::Start(BytesStart::new("backup")))?;
    write_text_element(
        w,
        "duration",
        &crate::divisions::duration_ticks(length, divisions).to_string(),
    )?;
    w.write_event(Event::End(quick_xml::events::BytesEnd::new("backup")))?;
    Ok(())
}

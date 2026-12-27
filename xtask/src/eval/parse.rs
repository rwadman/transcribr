//! Reads a MusicXML file into the flat shape the comparison works on: one sequence of
//! measures per staff (a two-staff piano part becomes two staves), each measure a list
//! of visible notes and rests with onset and duration in quarter notes.

use anyhow::{bail, Context, Result};
use roxmltree::Node;
use transcribr_ir::Rational;

#[derive(Debug, Default)]
pub struct Doc {
    pub staves: Vec<Staff>,
}

#[derive(Debug, Default)]
pub struct Staff {
    pub measures: Vec<Measure>,
    /// Semitones from written to sounding pitch (the part's first
    /// `<transpose>`, octaves included); 0 for a concert-pitch part.
    pub transpose: i32,
}

#[derive(Debug, Default, Clone)]
pub struct Measure {
    /// Sorted by onset, then kind.
    pub events: Vec<Ev>,
    /// Set on the first measure of a multi-measure rest: how many measures it spans.
    pub multi_rest: Option<u32>,
    /// Clef, key and time in force at the start of this measure.
    pub signature: Signature,
    /// Chord symbols, in order.
    pub chords: Vec<Chord>,
    /// Its part in the form: "repeat-start", "repeat-end",
    /// "ending-start:1", "ending-stop:2", "ending-open:2", "double",
    /// "final", "segno", "coda", "ds", "dc", "tocoda", "fine".
    pub structure: Vec<String>,
    /// Other markings: "dyn:mf", "wedge:crescendo", "wedge:stop",
    /// "reh:A", "tempo:92", "text:swing".
    pub markings: Vec<String>,
    /// How its notes are played: articulations, ornaments, slides and the
    /// like, each with its place and [`transcribr_ir::Mark::name`].
    pub marks: Vec<(Rational, &'static str)>,
    /// What is sung.
    pub lyrics: Vec<Lyric>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lyric {
    pub onset: Rational,
    pub verse: String,
    pub text: String,
    /// The word goes on in the next syllable.
    pub goes_on: bool,
}

/// A chord symbol: where in the measure, and what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
    pub onset: Rational,
    /// Step (0 = C) and alteration; `None` for "no chord".
    pub root: Option<(u8, i8)>,
    pub bass: Option<(u8, i8)>,
    /// The MusicXML kind ("dominant", "minor-seventh", …).
    pub kind: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Signature {
    /// Sign, line and octave change, e.g. ("G", 2, 0).
    pub clef: Option<(String, i8, i8)>,
    /// Sharps (positive) or flats (negative).
    pub key: Option<i8>,
    /// Beats and beat type; a common/cut time symbol counts as 4/4 or 2/2.
    pub time: Option<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ev {
    pub onset: Rational,
    pub duration: Rational,
    pub kind: Kind,
    /// The tuplet ratio (actual, normal) it is in, if any.
    pub tuplet: Option<(u32, u32)>,
    pub accidental: bool,
    /// Tied to the next note.
    pub tie: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Rest,
    Note {
        step: u8,
        alter: i8,
        octave: i8,
    },
    /// A slash notehead: rhythm only. Its pitch is just where it was
    /// drawn, so it isn't compared.
    Slash,
}

pub fn parse_file(path: &std::path::Path) -> Result<Doc> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    parse(&text).with_context(|| format!("parsing {}", path.display()))
}

pub fn parse(text: &str) -> Result<Doc> {
    let opt = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(text, opt)?;
    let root = doc.root_element();
    if !root.has_tag_name("score-partwise") {
        bail!(
            "root is <{}>, expected <score-partwise>",
            root.tag_name().name()
        );
    }
    let mut out = Doc::default();
    for part in root.children().filter(|n| n.has_tag_name("part")) {
        out.staves.extend(parse_part(part)?);
    }
    Ok(out)
}

fn child<'a>(n: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    n.children().find(|c| c.has_tag_name(name))
}

fn child_text<'a>(n: Node<'a, 'a>, name: &str) -> Option<&'a str> {
    child(n, name).and_then(|c| c.text()).map(str::trim)
}

fn child_num<T: std::str::FromStr>(n: Node, name: &str) -> Option<T> {
    child_text(n, name)?.parse().ok()
}

fn parse_part(part: Node) -> Result<Vec<Staff>> {
    let measures: Vec<Node> = part
        .children()
        .filter(|n| n.has_tag_name("measure"))
        .collect();
    let staff_count = part
        .descendants()
        .filter(|n| n.has_tag_name("staves"))
        .filter_map(|n| n.text()?.trim().parse::<usize>().ok())
        .max()
        .unwrap_or(1)
        .max(1);
    let transpose = part
        .descendants()
        .find(|n| n.has_tag_name("transpose"))
        .map_or(0, |t| {
            child_num::<i32>(t, "chromatic").unwrap_or(0)
                + 12 * child_num::<i32>(t, "octave-change").unwrap_or(0)
        });
    let mut staves: Vec<Staff> = (0..staff_count)
        .map(|_| Staff {
            transpose,
            ..Default::default()
        })
        .collect();
    let mut divisions: i64 = 1;
    let mut signatures: Vec<Signature> = vec![Signature::default(); staff_count];

    for measure in measures {
        let mut current: Vec<Measure> = vec![Measure::default(); staff_count];
        let mut cursor: i64 = 0;
        let mut last_onset: i64 = 0;
        // The signature a measure is read with is the one in force when
        // its music starts; a change later in the measure belongs to what
        // follows.
        let mut started = false;

        for el in measure.children().filter(|n| n.is_element()) {
            let name = el.tag_name().name();
            if !started && matches!(name, "note" | "backup" | "forward") {
                started = true;
                for (m, sig) in current.iter_mut().zip(&signatures) {
                    m.signature = sig.clone();
                }
            }
            match name {
                "barline" => {
                    let left = el.attribute("location") == Some("left");
                    let style = child_text(el, "bar-style").unwrap_or("");
                    let repeat = child(el, "repeat").and_then(|r| r.attribute("direction"));
                    let mut items: Vec<String> = Vec::new();
                    match (left, repeat) {
                        (true, Some("forward")) => items.push("repeat-start".into()),
                        (false, Some("backward")) => items.push("repeat-end".into()),
                        (false, None) if style == "light-light" => items.push("double".into()),
                        (false, None) if style == "light-heavy" => items.push("final".into()),
                        _ => {}
                    }
                    if let Some(ending) = child(el, "ending") {
                        let number = ending.attribute("number").unwrap_or("").replace(' ', "");
                        let kind = match ending.attribute("type") {
                            Some("start") => "start",
                            Some("stop") => "stop",
                            _ => "open",
                        };
                        items.push(format!("ending-{kind}:{number}"));
                    }
                    for m in &mut current {
                        m.structure.extend(items.iter().cloned());
                    }
                }
                "direction" => {
                    // From the signs and words printed, and from <sound>,
                    // which says what they mean ("To ⊕" is words "To" and
                    // tocoda): each item once per direction.
                    let mut items: Vec<String> = Vec::new();
                    for t in el.descendants().filter(|n| n.is_element()) {
                        let in_type = t.parent().is_some_and(|p| p.has_tag_name("direction-type"));
                        match t.tag_name().name() {
                            "segno" if in_type => items.push("segno".into()),
                            "coda" if in_type => items.push("coda".into()),
                            "words" => items.extend(jump_words(t.text().unwrap_or(""))),
                            "sound" => {
                                for (attribute, item) in [
                                    ("dalsegno", "ds"),
                                    ("dacapo", "dc"),
                                    ("tocoda", "tocoda"),
                                    ("fine", "fine"),
                                ] {
                                    if t.attribute(attribute).is_some() {
                                        items.push(item.into());
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    let mut markings: Vec<String> = Vec::new();
                    for t in el.descendants().filter(|n| n.is_element()) {
                        match t.tag_name().name() {
                            "dynamics" => {
                                markings.extend(t.children().filter(|c| c.is_element()).map(|c| {
                                    match c.tag_name().name() {
                                        "other-dynamics" => {
                                            format!("dyn:{}", c.text().unwrap_or("").trim())
                                        }
                                        name => format!("dyn:{name}"),
                                    }
                                }))
                            }
                            "wedge" => {
                                if let Some(kind @ ("crescendo" | "diminuendo" | "stop")) =
                                    t.attribute("type")
                                {
                                    markings.push(format!("wedge:{kind}"))
                                }
                            }
                            "rehearsal" => {
                                markings.push(format!("reh:{}", t.text().unwrap_or("").trim()))
                            }
                            "per-minute" => {
                                markings.push(format!("tempo:{}", t.text().unwrap_or("").trim()))
                            }
                            "words" => {
                                let text = t.text().unwrap_or("");
                                let plain = text.split_whitespace().collect::<Vec<_>>().join(" ");
                                // Dynamics set as text in the music font.
                                let dynamic: Option<String> = (!plain.is_empty())
                                    .then(|| plain.chars().map(dynamic_letter).collect())
                                    .flatten();
                                if let Some(letters) = dynamic {
                                    markings.push(format!("dyn:{letters}"));
                                } else if jump_words(text).is_empty()
                                    && !plain.is_empty()
                                    // transcribr's own "look here" mark.
                                    && plain != "?"
                                {
                                    markings.push(format!("text:{}", plain.to_lowercase()));
                                }
                            }
                            _ => {}
                        }
                    }
                    for m in &mut current {
                        m.markings.extend(markings.iter().cloned());
                    }
                    items.sort();
                    items.dedup();
                    // A coda sign beside "To" is the To Coda's.
                    if items.iter().any(|i| i == "tocoda") {
                        items.retain(|i| i != "coda");
                    }
                    for m in &mut current {
                        m.structure.extend(items.iter().cloned());
                    }
                }
                "attributes" => {
                    update_signatures(el, &mut signatures);
                    if let Some(d) = child_num::<i64>(el, "divisions") {
                        if d > 0 {
                            divisions = d;
                        }
                    }
                    let multi = el
                        .descendants()
                        .find(|n| n.has_tag_name("multiple-rest"))
                        .and_then(|n| n.text()?.trim().parse::<u32>().ok());
                    if let Some(count) = multi {
                        for m in &mut current {
                            m.multi_rest = Some(count);
                        }
                    }
                }
                "harmony" => {
                    let staff = child_num::<usize>(el, "staff")
                        .unwrap_or(1)
                        .clamp(1, staff_count);
                    let offset = child_num::<i64>(el, "offset").unwrap_or(0);
                    let note = |parent: &str, step: &str, alter: &str| {
                        let n = child(el, parent)?;
                        let s = child_text(n, step)?;
                        // "No chord" has a root that is printed as nothing.
                        if child(n, step)?.attribute("text") == Some("") {
                            return None;
                        }
                        let step = "CDEFGAB".find(s)? as u8;
                        let alter = child_text(n, alter)
                            .and_then(|a| a.parse::<f64>().ok())
                            .unwrap_or(0.0)
                            .round() as i8;
                        Some((step, alter))
                    };
                    current[staff - 1].chords.push(Chord {
                        onset: Rational::new(cursor + offset, divisions),
                        root: note("root", "root-step", "root-alter"),
                        bass: note("bass", "bass-step", "bass-alter"),
                        kind: child_text(el, "kind").unwrap_or("").to_string(),
                    });
                }
                "backup" => cursor -= child_num::<i64>(el, "duration").unwrap_or(0),
                "forward" => cursor += child_num::<i64>(el, "duration").unwrap_or(0),
                "note" => {
                    if child(el, "grace").is_some() {
                        continue;
                    }
                    let ticks = child_num::<i64>(el, "duration").unwrap_or(0);
                    let onset = if child(el, "chord").is_some() {
                        last_onset
                    } else {
                        let onset = cursor;
                        cursor += ticks;
                        last_onset = onset;
                        onset
                    };
                    // Invisible notes and rests take up time but aren't printed, so no
                    // recognizer could be expected to find them. (Cue notes are printed,
                    // small, and count.)
                    if el.attribute("print-object") == Some("no") {
                        continue;
                    }
                    let staff = child_num::<usize>(el, "staff")
                        .unwrap_or(1)
                        .clamp(1, staff_count);
                    let place = Rational::new(onset, divisions);
                    for mark in marks(el) {
                        // Once for a chord, however many of its notes have it.
                        let mark = (place, mark);
                        if !current[staff - 1].marks.contains(&mark) {
                            current[staff - 1].marks.push(mark);
                        }
                    }
                    for lyric in el.children().filter(|n| n.has_tag_name("lyric")) {
                        let texts = lyric.children().filter(|n| n.has_tag_name("text"));
                        let text: Vec<&str> = texts.filter_map(|n| n.text()).collect();
                        let text = text.join(" ").replace('’', "'");
                        // As it can be told on the page: without spaces at
                        // its ends.
                        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                        if text.is_empty() {
                            continue;
                        }
                        let syllabic = child_text(lyric, "syllabic").unwrap_or("single");
                        current[staff - 1].lyrics.push(Lyric {
                            onset: place,
                            verse: lyric.attribute("number").unwrap_or("1").to_string(),
                            text,
                            goes_on: matches!(syllabic, "begin" | "middle"),
                        });
                    }
                    current[staff - 1].events.push(Ev {
                        onset: Rational::new(onset, divisions),
                        duration: Rational::new(ticks, divisions),
                        kind: note_kind(el)?,
                        tuplet: child(el, "time-modification").map(|t| {
                            (
                                child_num(t, "actual-notes").unwrap_or(0),
                                child_num(t, "normal-notes").unwrap_or(0),
                            )
                        }),
                        accidental: child(el, "accidental").is_some(),
                        tie: el
                            .children()
                            .any(|c| c.has_tag_name("tie") && c.attribute("type") == Some("start")),
                    });
                }
                _ => {}
            }
        }

        if !started {
            for (m, sig) in current.iter_mut().zip(&signatures) {
                m.signature = sig.clone();
            }
        }
        for (staff, mut m) in staves.iter_mut().zip(current) {
            m.events.sort_by_key(|e| (e.onset, e.kind));
            staff.measures.push(m);
        }
    }
    Ok(staves)
}

/// The marks in a note's `<notations>`, by [`transcribr_ir::Mark::name`].
fn marks(note: Node) -> Vec<&'static str> {
    let mut out = Vec::new();
    for n in note
        .children()
        .filter(|n| n.has_tag_name("notations"))
        .flat_map(|n| n.descendants())
    {
        let start = n.attribute("type") == Some("start");
        let wavy = n.attribute("line-type") == Some("wavy");
        let either = |plain, waves| vec![if wavy { waves } else { plain }];
        out.extend(match n.tag_name().name() {
            "staccato" => vec!["staccato"],
            "staccatissimo" => vec!["staccatissimo"],
            "tenuto" => vec!["tenuto"],
            "detached-legato" => vec!["staccato", "tenuto"],
            "accent" => vec!["accent"],
            "strong-accent" => vec!["marcato"],
            "fermata" => vec!["fermata"],
            "trill-mark" => vec!["trill"],
            "inverted-mordent" => vec!["short_trill"],
            "mordent" => vec!["mordent"],
            "turn" => vec!["turn"],
            "inverted-turn" => vec!["inverted_turn"],
            "tremolo" => vec!["tremolo"],
            "falloff" => either("fall", "fall_wavy"),
            "doit" => either("doit", "doit_wavy"),
            "scoop" => either("scoop", "scoop_wavy"),
            "plop" => either("plop", "plop_wavy"),
            "glissando" | "slide" if start => either("glissando", "glissando_wavy"),
            "stopped" => vec!["stopped"],
            "open" | "open-string" => vec!["open"],
            "up-bow" => vec!["up_bow"],
            "down-bow" => vec!["down_bow"],
            "breath-mark" => vec!["breath"],
            "caesura" => vec!["caesura"],
            _ => Vec::new(),
        });
    }
    out
}

/// Applies an `<attributes>` element's clef, key and time to the staves
/// they're for (`number` picks a staff; without it, all of them).
fn update_signatures(attributes: Node, signatures: &mut [Signature]) {
    let count = signatures.len();
    let staves = |el: Node| -> Vec<usize> {
        match el.attribute("number").and_then(|n| n.parse::<usize>().ok()) {
            Some(n) if n >= 1 && n <= count => vec![n - 1],
            _ => (0..count).collect(),
        }
    };
    for el in attributes.children().filter(|n| n.is_element()) {
        match el.tag_name().name() {
            "clef" => {
                let sign = child_text(el, "sign").unwrap_or("G").to_string();
                // A percussion clef's line is optional and means nothing.
                let line = match sign.as_str() {
                    "percussion" => 0,
                    _ => child_num::<i8>(el, "line").unwrap_or(0),
                };
                let octave = child_num::<i8>(el, "clef-octave-change").unwrap_or(0);
                for i in staves(el) {
                    signatures[i].clef = Some((sign.clone(), line, octave));
                }
            }
            "key" => {
                if let Some(fifths) = child_num::<i8>(el, "fifths") {
                    for i in staves(el) {
                        signatures[i].key = Some(fifths);
                    }
                }
            }
            "time" => {
                let beats = child_text(el, "beats").and_then(|b| {
                    b.split('+')
                        .map(|x| x.trim().parse::<u32>().ok())
                        .sum::<Option<u32>>()
                });
                if let (Some(beats), Some(beat_type)) = (beats, child_num::<u32>(el, "beat-type")) {
                    for i in staves(el) {
                        signatures[i].time = Some((beats, beat_type));
                    }
                }
            }
            _ => {}
        }
    }
}

/// A SMuFL dynamics letter (p, m, f, r, s, z, n) as itself.
fn dynamic_letter(c: char) -> Option<char> {
    Some(match c as u32 {
        0xE520 => 'p',
        0xE521 => 'm',
        0xE522 => 'f',
        0xE523 => 'r',
        0xE524 => 's',
        0xE525 => 'z',
        0xE526 => 'n',
        _ => return None,
    })
}

/// The jumps a direction's words name.
pub fn jump_words(text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let mut jumps = Vec::new();
    if lower.contains("d.s.") || lower.contains("dal segno") {
        jumps.push("ds".to_string());
    }
    if lower.contains("d.c.") || lower.contains("da capo") {
        jumps.push("dc".to_string());
    }
    if lower.contains("to coda") {
        jumps.push("tocoda".to_string());
    }
    if lower
        .split(|c: char| !c.is_alphabetic())
        .any(|w| w == "fine")
    {
        jumps.push("fine".to_string());
    }
    jumps
}

fn note_kind(note: Node) -> Result<Kind> {
    if child(note, "rest").is_some() {
        return Ok(Kind::Rest);
    }
    if child_text(note, "notehead") == Some("slash") {
        return Ok(Kind::Slash);
    }
    let (pitch, step_tag, octave_tag) = if let Some(p) = child(note, "pitch") {
        (p, "step", "octave")
    } else if let Some(p) = child(note, "unpitched") {
        (p, "display-step", "display-octave")
    } else {
        bail!("<note> with neither <rest>, <pitch> nor <unpitched>");
    };
    let step = match child_text(pitch, step_tag) {
        Some("C") => 0,
        Some("D") => 1,
        Some("E") => 2,
        Some("F") => 3,
        Some("G") => 4,
        Some("A") => 5,
        Some("B") => 6,
        other => bail!("bad step {other:?}"),
    };
    let alter = child_text(pitch, "alter")
        .and_then(|a| a.parse::<f64>().ok())
        .unwrap_or(0.0)
        .round() as i8;
    let octave = child_num::<i8>(pitch, octave_tag).context("missing octave")?;
    Ok(Kind::Note {
        step,
        alter,
        octave,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_carry_over_and_follow_staff_numbers() {
        let xml = r#"<score-partwise version="4.0"><part id="P1">
<measure number="1"><attributes><divisions>1</divisions><key><fifths>-2</fifths></key>
<time><beats>3</beats><beat-type>4</beat-type></time><staves>2</staves>
<clef number="1"><sign>G</sign><line>2</line></clef><clef number="2"><sign>F</sign><line>4</line></clef></attributes>
<note><rest/><duration>3</duration><staff>1</staff></note></measure>
<measure number="2"><attributes><clef number="2"><sign>G</sign><line>2</line><clef-octave-change>-1</clef-octave-change></clef></attributes>
<note><rest/><duration>3</duration><staff>1</staff></note></measure>
</part></score-partwise>"#;
        let doc = parse(xml).unwrap();
        let lower = &doc.staves[1].measures;
        assert_eq!(lower[0].signature.clef, Some(("F".into(), 4, 0)));
        assert_eq!(lower[1].signature.clef, Some(("G".into(), 2, -1)));
        assert_eq!(lower[1].signature.key, Some(-2));
        assert_eq!(lower[1].signature.time, Some((3, 4)));
    }

    const PIANO: &str = r#"<?xml version="1.0"?>
<!DOCTYPE score-partwise PUBLIC "-//Recordare//DTD MusicXML 4.0 Partwise//EN" "http://www.musicxml.org/dtds/partwise.dtd">
<score-partwise version="4.0">
  <part id="P1">
    <measure number="1">
      <attributes><divisions>2</divisions><staves>2</staves>
        <measure-style><multiple-rest>3</multiple-rest></measure-style></attributes>
      <note><pitch><step>C</step><octave>4</octave></pitch><duration>2</duration><staff>1</staff></note>
      <note><chord/><pitch><step>E</step><alter>-1</alter><octave>4</octave></pitch><duration>2</duration><accidental>flat</accidental><staff>1</staff></note>
      <note><grace/><pitch><step>D</step><octave>4</octave></pitch><staff>1</staff></note>
      <note><rest/><duration>6</duration><staff>1</staff></note>
      <backup><duration>8</duration></backup>
      <note print-object="no"><rest/><duration>4</duration><staff>2</staff></note>
      <note><pitch><step>G</step><octave>2</octave></pitch><duration>4</duration><staff>2</staff></note>
    </measure>
  </part>
</score-partwise>"#;

    #[test]
    fn splits_staves_and_tracks_onsets() {
        let doc = parse(PIANO).unwrap();
        assert_eq!(doc.staves.len(), 2);

        let upper = &doc.staves[0].measures[0];
        assert_eq!(upper.multi_rest, Some(3));
        let onsets: Vec<_> = upper.events.iter().map(|e| e.onset).collect();
        assert_eq!(
            onsets,
            vec![Rational::ZERO, Rational::ZERO, Rational::whole(1)]
        );
        assert_eq!(
            upper.events[1].kind,
            Kind::Note {
                step: 2,
                alter: -1,
                octave: 4
            }
        );
        assert!(upper.events[1].accidental);
        assert_eq!(upper.events[2].kind, Kind::Rest);
        assert_eq!(upper.events[2].duration, Rational::whole(3));

        // The invisible rest is skipped but still moves the cursor.
        let lower = &doc.staves[1].measures[0];
        assert_eq!(lower.events.len(), 1);
        assert_eq!(lower.events[0].onset, Rational::whole(2));
    }

    #[test]
    fn rejects_non_partwise() {
        assert!(parse("<score-timewise/>").is_err());
    }
}

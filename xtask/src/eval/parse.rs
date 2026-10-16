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
}

#[derive(Debug, Default, Clone)]
pub struct Measure {
    /// Sorted by onset, then kind.
    pub events: Vec<Ev>,
    /// Set on the first measure of a multi-measure rest: how many measures it spans.
    pub multi_rest: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ev {
    pub onset: Rational,
    pub duration: Rational,
    pub kind: Kind,
    pub tuplet: bool,
    pub accidental: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Rest,
    Note { step: u8, alter: i8, octave: i8 },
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
    let mut staves: Vec<Staff> = (0..staff_count).map(|_| Staff::default()).collect();
    let mut divisions: i64 = 1;

    for measure in measures {
        let mut current: Vec<Measure> = vec![Measure::default(); staff_count];
        let mut cursor: i64 = 0;
        let mut last_onset: i64 = 0;

        for el in measure.children().filter(|n| n.is_element()) {
            match el.tag_name().name() {
                "attributes" => {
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
                    // Cue notes and invisible notes/rests take up time but aren't printed,
                    // so no recognizer could be expected to find them.
                    if child(el, "cue").is_some() || el.attribute("print-object") == Some("no") {
                        continue;
                    }
                    let staff = child_num::<usize>(el, "staff")
                        .unwrap_or(1)
                        .clamp(1, staff_count);
                    current[staff - 1].events.push(Ev {
                        onset: Rational::new(onset, divisions),
                        duration: Rational::new(ticks, divisions),
                        kind: note_kind(el)?,
                        tuplet: child(el, "time-modification").is_some(),
                        accidental: child(el, "accidental").is_some(),
                    });
                }
                _ => {}
            }
        }

        for (staff, mut m) in staves.iter_mut().zip(current) {
            m.events.sort_by_key(|e| (e.onset, e.kind));
            staff.measures.push(m);
        }
    }
    Ok(staves)
}

fn note_kind(note: Node) -> Result<Kind> {
    if child(note, "rest").is_some() {
        return Ok(Kind::Rest);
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

use std::collections::HashMap;

use quick_xml::events::Event;
use quick_xml::reader::Reader;
use thiserror::Error;

/// Independent re-check of serialized MusicXML bytes: re-parses the XML
/// from scratch (not the IR we wrote it from) and verifies the properties
/// that matter for "never corrupt" — every voice in every measure sums to
/// exactly the measure length, and every tie start has a matching stop.
/// This must not share code with the writer, so a bug in the writer's own
/// idea of "correct" can't also fool the checker.
#[derive(Error, Debug, PartialEq, Eq)]
pub enum CheckError {
    #[error("could not parse XML: {0}")]
    Malformed(String),
    #[error("part {part_id} measure {measure_number} voice {voice} totals {actual} ticks, expected {expected}")]
    VoiceLengthMismatch {
        part_id: String,
        measure_number: String,
        voice: String,
        expected: i64,
        actual: i64,
    },
    #[error("{0} tie(s) started but never stopped")]
    UnclosedTies(usize),
    #[error("part {part_id} measure {measure_number}: a hairpin starts inside another, stops without starting, or never stops")]
    BadWedge {
        part_id: String,
        measure_number: String,
    },
    #[error("part {part_id} measure {measure_number}: a slur starts with the number of an open one, stops without starting, or never stops")]
    BadSlur {
        part_id: String,
        measure_number: String,
    },
    #[error("tie stopped without a matching start, in part {0} measure {1}")]
    TieStopWithoutStart(String, String),
    #[error("no <divisions> declared before the first note")]
    MissingDivisions,
    #[error("no <time> signature declared before measure {0}")]
    MissingTime(String),
    #[error("part {part_id} measure {measure_number}: bad multiple-rest count {count:?} (must be an integer >= 2)")]
    BadMultiRestCount {
        part_id: String,
        measure_number: String,
        count: String,
    },
    #[error("part {part_id} measure {measure_number} starts a multiple-rest inside another one")]
    NestedMultiRest {
        part_id: String,
        measure_number: String,
    },
    #[error(
        "part {part_id} measure {measure_number} is inside a multiple-rest but contains notes"
    )]
    NotesInsideMultiRest {
        part_id: String,
        measure_number: String,
    },
    #[error("part {part_id} measure {measure_number}: tuplet stopped without a start, or started inside another")]
    BadTuplet {
        part_id: String,
        measure_number: String,
    },
    #[error("part {part_id}: a tuplet started but never stopped")]
    UnclosedTuplet { part_id: String },
    #[error("part {part_id}: multiple-rest runs {remaining} measure(s) past the end of the part")]
    MultiRestOverrun { part_id: String, remaining: u32 },
}

#[derive(Default)]
struct NoteState {
    duration: Option<i64>,
    voice: Option<String>,
    is_chord: bool,
    is_rest: bool,
}

pub fn check_musicxml(xml: &str) -> Result<(), CheckError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut divisions: Option<i64> = None;
    let mut time: Option<(i64, i64)> = None;

    let mut current_part = String::new();
    let mut current_measure = String::new();
    let mut voice_totals: HashMap<String, i64> = HashMap::new();

    let mut in_note: Option<NoteState> = None;
    let mut open_ties: i64 = 0;
    let mut text_buf = String::new();

    // Measures still to be covered by the current multiple-rest,
    // counting the current measure while it is open.
    let mut multi_rest_remaining: u32 = 0;
    let mut tuplet_open = false;
    // The numbers of the hairpins open.
    let mut open_wedges: Vec<String> = Vec::new();
    // The numbers of the slurs open in the current part.
    let mut open_slurs: Vec<String> = Vec::new();
    let mut measure_has_notes = false;

    loop {
        match reader
            .read_event()
            .map_err(|e| CheckError::Malformed(e.to_string()))?
        {
            Event::Eof => break,

            Event::Start(e) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                match name.as_str() {
                    "part" => {
                        if !open_wedges.is_empty() {
                            return Err(CheckError::BadWedge {
                                part_id: current_part.clone(),
                                measure_number: current_measure.clone(),
                            });
                        }
                        for attr in e.attributes().flatten() {
                            if attr.key.as_ref() == b"id" {
                                current_part = String::from_utf8_lossy(&attr.value).to_string();
                            }
                        }
                        multi_rest_remaining = 0;
                    }
                    "measure" => {
                        for attr in e.attributes().flatten() {
                            if attr.key.as_ref() == b"number" {
                                current_measure = String::from_utf8_lossy(&attr.value).to_string();
                            }
                        }
                        voice_totals.clear();
                        measure_has_notes = false;
                    }
                    "note" => in_note = Some(NoteState::default()),
                    "rest" => {
                        if let Some(note) = in_note.as_mut() {
                            note.is_rest = true;
                        }
                    }
                    _ => {}
                }
                text_buf.clear();
            }

            Event::Empty(e) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                match name.as_str() {
                    "chord" => {
                        if let Some(note) = in_note.as_mut() {
                            note.is_chord = true;
                        }
                    }
                    "rest" => {
                        if let Some(note) = in_note.as_mut() {
                            note.is_rest = true;
                        }
                    }
                    "tuplet" => {
                        let kind = e
                            .attributes()
                            .flatten()
                            .find(|a| a.key.as_ref() == b"type")
                            .map(|a| a.value.to_vec());
                        let bad = match kind.as_deref() {
                            Some(b"start") => std::mem::replace(&mut tuplet_open, true),
                            Some(b"stop") => !std::mem::replace(&mut tuplet_open, false),
                            _ => false,
                        };
                        if bad {
                            return Err(CheckError::BadTuplet {
                                part_id: current_part.clone(),
                                measure_number: current_measure.clone(),
                            });
                        }
                    }
                    "wedge" => {
                        let attribute = |name: &[u8]| {
                            e.attributes()
                                .flatten()
                                .find(|a| a.key.as_ref() == name)
                                .map(|a| String::from_utf8_lossy(&a.value).to_string())
                        };
                        let number = attribute(b"number").unwrap_or_else(|| "1".to_string());
                        let open = open_wedges.iter().position(|n| *n == number);
                        match (attribute(b"type").as_deref(), open) {
                            (Some("crescendo" | "diminuendo"), None) => open_wedges.push(number),
                            (Some("stop"), Some(at)) => {
                                open_wedges.remove(at);
                            }
                            (Some("crescendo" | "diminuendo" | "stop"), _) => {
                                return Err(CheckError::BadWedge {
                                    part_id: current_part.clone(),
                                    measure_number: current_measure.clone(),
                                });
                            }
                            _ => {}
                        }
                    }
                    "slur" => {
                        let attribute = |name: &[u8]| {
                            e.attributes()
                                .flatten()
                                .find(|a| a.key.as_ref() == name)
                                .map(|a| String::from_utf8_lossy(&a.value).to_string())
                        };
                        let number = attribute(b"number").unwrap_or_else(|| "1".to_string());
                        let open = open_slurs.iter().position(|n| *n == number);
                        match (attribute(b"type").as_deref(), open) {
                            (Some("start"), None) => open_slurs.push(number),
                            (Some("stop"), Some(at)) => {
                                open_slurs.remove(at);
                            }
                            (Some("continue"), _) => {}
                            _ => {
                                return Err(CheckError::BadSlur {
                                    part_id: current_part.clone(),
                                    measure_number: current_measure.clone(),
                                })
                            }
                        }
                    }
                    "tie" => {
                        for attr in e.attributes().flatten() {
                            if attr.key.as_ref() == b"type" {
                                match &*attr.value {
                                    b"start" => open_ties += 1,
                                    b"stop" => {
                                        if open_ties == 0 {
                                            return Err(CheckError::TieStopWithoutStart(
                                                current_part.clone(),
                                                current_measure.clone(),
                                            ));
                                        }
                                        open_ties -= 1;
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }

            Event::Text(t) => {
                text_buf.push_str(
                    &t.unescape()
                        .map_err(|e| CheckError::Malformed(e.to_string()))?,
                );
            }

            Event::End(e) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                match name.as_str() {
                    "divisions" => {
                        divisions = text_buf.trim().parse().ok();
                    }
                    "beats" => {
                        let beats: i64 = text_buf
                            .trim()
                            .parse()
                            .map_err(|_| CheckError::Malformed("bad beats".into()))?;
                        time = Some((beats, time.map(|(_, bt)| bt).unwrap_or(4)));
                    }
                    "beat-type" => {
                        let beat_type: i64 = text_buf
                            .trim()
                            .parse()
                            .map_err(|_| CheckError::Malformed("bad beat-type".into()))?;
                        time = Some((time.map(|(b, _)| b).unwrap_or(4), beat_type));
                    }
                    "duration" if in_note.is_some() => {
                        let value: i64 = text_buf.trim().parse().map_err(|_| {
                            CheckError::Malformed(format!("bad duration {text_buf:?}"))
                        })?;
                        if let Some(note) = in_note.as_mut() {
                            note.duration = Some(value);
                        }
                    }
                    "voice" if in_note.is_some() => {
                        if let Some(note) = in_note.as_mut() {
                            note.voice = Some(text_buf.trim().to_string());
                        }
                    }
                    "multiple-rest" => {
                        let count: u32 = text_buf
                            .trim()
                            .parse()
                            .ok()
                            .filter(|&n| n >= 2)
                            .ok_or_else(|| CheckError::BadMultiRestCount {
                                part_id: current_part.clone(),
                                measure_number: current_measure.clone(),
                                count: text_buf.trim().to_string(),
                            })?;
                        if multi_rest_remaining > 0 {
                            return Err(CheckError::NestedMultiRest {
                                part_id: current_part.clone(),
                                measure_number: current_measure.clone(),
                            });
                        }
                        multi_rest_remaining = count;
                    }
                    "note" => {
                        if let Some(note) = in_note.take() {
                            if !note.is_rest {
                                measure_has_notes = true;
                            }
                            if !note.is_chord {
                                let duration = note.duration.unwrap_or(0);
                                let voice = note.voice.unwrap_or_else(|| "1".to_string());
                                *voice_totals.entry(voice).or_insert(0) += duration;
                            }
                        }
                    }
                    "measure" => {
                        let divisions = divisions.ok_or(CheckError::MissingDivisions)?;
                        let (beats, beat_type) =
                            time.ok_or_else(|| CheckError::MissingTime(current_measure.clone()))?;
                        let expected = beats * 4 * divisions / beat_type;
                        for (voice, &actual) in voice_totals.iter() {
                            if actual != expected {
                                return Err(CheckError::VoiceLengthMismatch {
                                    part_id: current_part.clone(),
                                    measure_number: current_measure.clone(),
                                    voice: voice.clone(),
                                    expected,
                                    actual,
                                });
                            }
                        }
                        if multi_rest_remaining > 0 {
                            if measure_has_notes {
                                return Err(CheckError::NotesInsideMultiRest {
                                    part_id: current_part.clone(),
                                    measure_number: current_measure.clone(),
                                });
                            }
                            multi_rest_remaining -= 1;
                        }
                    }
                    "part" if !open_slurs.is_empty() => {
                        return Err(CheckError::BadSlur {
                            part_id: current_part.clone(),
                            measure_number: current_measure.clone(),
                        });
                    }
                    "part" if tuplet_open => {
                        return Err(CheckError::UnclosedTuplet {
                            part_id: current_part.clone(),
                        });
                    }
                    "part" if multi_rest_remaining > 0 => {
                        return Err(CheckError::MultiRestOverrun {
                            part_id: current_part.clone(),
                            remaining: multi_rest_remaining,
                        });
                    }
                    _ => {}
                }
                text_buf.clear();
            }

            _ => {}
        }
    }

    if !open_wedges.is_empty() {
        return Err(CheckError::BadWedge {
            part_id: current_part,
            measure_number: current_measure,
        });
    }
    if open_ties != 0 {
        return Err(CheckError::UnclosedTies(open_ties as usize));
    }

    Ok(())
}

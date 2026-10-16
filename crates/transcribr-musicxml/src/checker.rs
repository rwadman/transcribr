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
    #[error("tie stopped without a matching start, in part {0} measure {1}")]
    TieStopWithoutStart(String, String),
    #[error("no <divisions> declared before the first note")]
    MissingDivisions,
    #[error("no <time> signature declared before measure {0}")]
    MissingTime(String),
}

#[derive(Default)]
struct NoteState {
    duration: Option<i64>,
    voice: Option<String>,
    is_chord: bool,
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
                        for attr in e.attributes().flatten() {
                            if attr.key.as_ref() == b"id" {
                                current_part = String::from_utf8_lossy(&attr.value).to_string();
                            }
                        }
                    }
                    "measure" => {
                        for attr in e.attributes().flatten() {
                            if attr.key.as_ref() == b"number" {
                                current_measure = String::from_utf8_lossy(&attr.value).to_string();
                            }
                        }
                        voice_totals.clear();
                    }
                    "note" => in_note = Some(NoteState::default()),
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
                    "note" => {
                        if let Some(note) = in_note.take() {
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
                    }
                    _ => {}
                }
                text_buf.clear();
            }

            _ => {}
        }
    }

    if open_ties != 0 {
        return Err(CheckError::UnclosedTies(open_ties as usize));
    }

    Ok(())
}

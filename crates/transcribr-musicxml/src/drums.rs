//! Which drum or cymbal of a kit each note in a drum part is: by the line or
//! space it is on and its notehead, as most drum parts have them.
//!
//! A program that opens the score takes the place of a drum on the staff from
//! its notes, so no two places can share one: a place that isn't any drum's
//! gets a percussion sound of its own.

use std::collections::BTreeMap;

use transcribr_ir::{Event, NoteHead, Part, Pitch, Step};

/// With normal noteheads, where they are as if in the treble clef, and
/// General MIDI's number for them.
const DRUMS: &[(Step, i8, &str, u8)] = &[
    (Step::E, 4, "Bass Drum 2", 35),
    (Step::F, 4, "Bass Drum 1", 36),
    (Step::G, 4, "Low Floor Tom", 41),
    (Step::A, 4, "High Floor Tom", 43),
    (Step::B, 4, "Low Tom", 45),
    (Step::C, 5, "Acoustic Snare", 38),
    (Step::D, 5, "Low-Mid Tom", 47),
    (Step::E, 5, "Hi-Mid Tom", 48),
    (Step::F, 5, "High Tom", 50),
];

/// With x noteheads.
const CYMBALS: &[(Step, i8, &str, u8)] = &[
    (Step::D, 4, "Pedal Hi-Hat", 44),
    (Step::C, 5, "Side Stick", 37),
    (Step::D, 5, "Ride Cymbal 2", 59),
    (Step::F, 5, "Ride Cymbal 1", 51),
    (Step::G, 5, "Closed Hi-Hat", 42),
    (Step::A, 5, "Crash Cymbal 1", 49),
    (Step::B, 5, "Crash Cymbal 2", 57),
    (Step::C, 6, "Splash Cymbal", 55),
];

/// Slashes, on the middle line: whatever the drummer plays.
const SLASHES: &[(Step, i8, &str, u8)] = &[(Step::B, 4, "Slash", 40)];

/// For other places.
const SPARE: &[u8] = &[
    54, 56, 39, 46, 53, 52, 58, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76,
    77, 78, 79, 80, 81,
];

/// How a note is drawn: slash or x, and where.
type Look = (bool, bool, i32);

fn height(pitch: Pitch) -> i32 {
    pitch.octave() as i32 * 7 + pitch.step() as i32
}

fn look(head: &NoteHead) -> Look {
    (head.slash, head.cross, height(head.pitch))
}

/// The drums of a part.
#[derive(Debug, Default)]
pub(crate) struct Kit {
    part_id: String,
    drums: BTreeMap<Look, (String, u8)>,
}

impl Kit {
    pub fn of(part: &Part, part_id: &str) -> Kit {
        let mut drums: BTreeMap<Look, (String, u8)> = BTreeMap::new();
        let mut spare = SPARE.iter();
        let events = part
            .measures()
            .iter()
            .flat_map(|m| m.voices())
            .flat_map(|v| v.events());
        let heads = events.flat_map(|e| match e {
            Event::Chord { notes, .. } => notes.as_slice(),
            Event::Rest { .. } => &[],
        });
        for head in heads {
            let look = look(head);
            if drums.contains_key(&look) {
                continue;
            }
            let kit = match look {
                (true, _, _) => SLASHES,
                (_, true, _) => CYMBALS,
                _ => DRUMS,
            };
            let here = (head.pitch.step(), head.pitch.octave());
            let known = kit.iter().find(|d| (d.0, d.1) == here);
            let drum = match known {
                Some(&(_, _, name, midi)) => (name.to_string(), midi),
                None => {
                    // More places than there are sounds: they share the last.
                    let midi = spare.next().copied().unwrap_or(81);
                    (format!("Percussion {midi}"), midi)
                }
            };
            drums.insert(look, drum);
        }
        Kit {
            part_id: part_id.to_string(),
            drums,
        }
    }

    /// Each drum's id, name and number, once.
    pub fn drums(&self) -> Vec<(String, &str, u8)> {
        let by_number: BTreeMap<u8, &str> = self
            .drums
            .values()
            .map(|(name, midi)| (*midi, name.as_str()))
            .collect();
        by_number
            .into_iter()
            .map(|(midi, name)| (self.id(midi), name, midi))
            .collect()
    }

    /// The id of the drum `head` is, one of the part's.
    pub fn id_of(&self, head: &NoteHead) -> String {
        self.id(self.drums.get(&look(head)).map_or(38, |d| d.1))
    }

    fn id(&self, midi: u8) -> String {
        format!("{}-I{midi}", self.part_id)
    }
}

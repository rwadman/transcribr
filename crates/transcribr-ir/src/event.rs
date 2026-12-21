use crate::{Pitch, Rational, SpanId};

/// One notehead within a chord. Ties are spans: `tie_start`/`tie_stop`
/// hold the id this notehead shares with the matching notehead in the
/// next/previous chord, allocated from the part's tie `SpanRegistry`.
#[derive(Clone, Debug)]
pub struct NoteHead {
    pub pitch: Pitch,
    /// Drawn as a slash (rhythm only, as in a solo section): the pitch
    /// is just where it sits on the staff.
    pub slash: bool,
    /// Drawn as an x (a cymbal or hi-hat in a drum part, a ghost note).
    pub cross: bool,
    pub tie_start: Option<SpanId>,
    pub tie_stop: Option<SpanId>,
}

impl NoteHead {
    pub fn new(pitch: Pitch) -> Self {
        NoteHead {
            pitch,
            slash: false,
            cross: false,
            tie_start: None,
            tie_stop: None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Event {
    Rest {
        duration: Rational,
    },
    Chord {
        notes: Vec<NoteHead>,
        duration: Rational,
        slur_starts: Vec<SpanId>,
        slur_stops: Vec<SpanId>,
        tuplet_start: Option<SpanId>,
        tuplet_stop: Option<SpanId>,
        /// All chords sharing a beam id must form one contiguous run of
        /// at least two chords within the same voice and measure; this
        /// is checked when the voice is built. Begin/continue/end are
        /// derived from position in that run, not stored here, so there
        /// is no "begin without end" to misplace.
        beam_id: Option<SpanId>,
    },
}

impl Event {
    pub fn rest(duration: Rational) -> Self {
        Event::Rest { duration }
    }

    pub fn chord(notes: Vec<NoteHead>, duration: Rational) -> Self {
        Event::Chord {
            notes,
            duration,
            slur_starts: Vec::new(),
            slur_stops: Vec::new(),
            tuplet_start: None,
            tuplet_stop: None,
            beam_id: None,
        }
    }

    pub fn note(pitch: Pitch, duration: Rational) -> Self {
        Event::chord(vec![NoteHead::new(pitch)], duration)
    }

    pub fn duration(&self) -> Rational {
        match self {
            Event::Rest { duration } => *duration,
            Event::Chord { duration, .. } => *duration,
        }
    }

    pub fn beam_id(&self) -> Option<SpanId> {
        match self {
            Event::Rest { .. } => None,
            Event::Chord { beam_id, .. } => *beam_id,
        }
    }
}

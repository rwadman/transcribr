//! Glissandos, from the note each starts at to the next one in its voice.

use transcribr_ir::{Event, Mark, Measure};

/// A glissando's line, as MusicXML pairs its ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub wavy: bool,
    /// Two voices' can run at the same time.
    pub number: usize,
}

/// The glissandos that end and start at an event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Ends {
    pub stop: Option<Line>,
    pub start: Option<Line>,
}

/// By measure, voice and event. A glissando goes to the event right after
/// it, in the same voice of this measure or the next; if that isn't a note,
/// or there is none, it is left out, so every start has its stop.
pub(crate) fn glissandos(measures: &[Measure]) -> Vec<Vec<Vec<Ends>>> {
    let mut out: Vec<Vec<Vec<Ends>>> = measures
        .iter()
        .map(|m| {
            let ends = |v: &transcribr_ir::Voice| vec![Ends::default(); v.events().len()];
            m.voices().iter().map(ends).collect()
        })
        .collect();
    for (m, measure) in measures.iter().enumerate() {
        for (v, voice) in measure.voices().iter().enumerate() {
            for (e, event) in voice.events().iter().enumerate() {
                let Some(mark) = event.marks().iter().find(|m| m.is_glissando()) else {
                    continue;
                };
                let next = if e + 1 < voice.events().len() {
                    (m, e + 1)
                } else {
                    (m + 1, 0)
                };
                let to = measures
                    .get(next.0)
                    .and_then(|m| m.voices().get(v)?.events().get(next.1));
                if !matches!(to, Some(Event::Chord { .. })) {
                    continue;
                }
                let line = Line {
                    wavy: *mark == Mark::GlissandoWavy,
                    number: v + 1,
                };
                out[m][v][e].start = Some(line);
                out[next.0][v][next.1].stop = Some(line);
            }
        }
    }
    out
}

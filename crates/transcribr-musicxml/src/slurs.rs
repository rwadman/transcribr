//! The numbers MusicXML pairs a slur's two ends by.

use std::collections::BTreeMap;

use transcribr_ir::{Event, Measure, SpanId};

/// Each slur's number: slurs open at the same time, in the order they are
/// written, have different ones. One that starts at the note where another
/// stops has another number too, so that neither can be taken for the other.
pub(crate) fn slur_numbers(measures: &[Measure]) -> BTreeMap<SpanId, usize> {
    let mut numbers = BTreeMap::new();
    let mut open: Vec<(SpanId, usize)> = Vec::new();
    let events = measures
        .iter()
        .flat_map(|m| m.voices())
        .flat_map(|v| v.events());
    for event in events {
        let Event::Chord {
            slur_starts,
            slur_stops,
            ..
        } = event
        else {
            continue;
        };
        for &id in slur_starts {
            let number = (1..)
                .find(|n| open.iter().all(|(_, taken)| taken != n))
                .unwrap_or(1);
            open.push((id, number));
            numbers.insert(id, number);
        }
        open.retain(|(id, _)| !slur_stops.contains(id));
    }
    numbers
}

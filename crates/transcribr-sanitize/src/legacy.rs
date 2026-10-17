//! The sanitizer as it was before review sessions, kept to check that a
//! session with its default choices gives exactly the same score.

use transcribr_ir::{skeleton, Clef, Key, Measure, MeasureAttributes, PartBuilder, Score, Time};

use crate::music::{self, MeasureVoices, Ties};
use crate::{consensus_time, four_four, link_ties, RawClef, RawMeasure, RawPage, RawSystem};

/// Builds a score from recognized pages. Repairs, each flagged:
/// - a system with fewer staves than the score has parts gets measure
///   rests for the missing parts;
/// - a staff with fewer measures than the longest staff in its system is
///   padded with measure rests;
/// - a multi-bar rest whose count is 0 or 1, or that other staves of its
///   system don't share, becomes plain measure rests;
/// - staves of a system that disagree on a time signature get the most
///   common reading; one that can't be represented is ignored;
/// - a system start where no clef was read keeps the previous clef and
///   key, and a score with no readable time signature is in 4/4.
pub fn sanitize(pages: &[RawPage]) -> Score {
    let systems: Vec<&RawSystem> = pages.iter().flat_map(|p| &p.systems).collect();
    let part_count = systems
        .iter()
        .map(|s| s.staves.len())
        .max()
        .unwrap_or(0)
        .max(1);

    let mut parts: Vec<Vec<Measure>> = vec![Vec::new(); part_count];
    // Per part and measure, per voice, the pitches each event ties on.
    let mut ties: Vec<Vec<Vec<Ties>>> = vec![Vec::new(); part_count];
    // Each part starts in the first clef and key read for it anywhere: if
    // the first system start was unreadable, its notes are still pitched
    // in the clef that part is in, not in a default.
    let first_read = |part: usize| {
        let raws = systems
            .iter()
            .filter_map(|s| s.staves.get(part))
            .flat_map(|s| &s.measures);
        let clef = raws.clone().find_map(|r| r.clef).map(RawClef::to_clef);
        let key = raws.filter_map(|r| r.key).find_map(|k| Key::new(k).ok());
        (clef, key)
    };
    let initial: Vec<(Option<Clef>, Option<Key>)> = (0..part_count).map(first_read).collect();
    let mut clefs: Vec<Option<Clef>> = initial.iter().map(|i| i.0).collect();
    let mut keys: Vec<Option<Key>> = initial.iter().map(|i| i.1).collect();
    let mut time: Option<Time> = None;

    for (system_index, system) in systems.iter().enumerate() {
        let positions = system
            .staves
            .iter()
            .map(|s| s.measures.len())
            .max()
            .unwrap_or(0)
            .max(1);
        for position in 0..positions {
            let raws: Vec<Option<&RawMeasure>> = (0..part_count)
                .map(|p| system.staves.get(p).and_then(|s| s.measures.get(position)))
                .collect();

            let (read_time, time_disputed) = consensus_time(&raws);
            let time_changed = read_time.is_some_and(|t| Some(t) != time);
            if read_time.is_some() {
                time = read_time;
            }
            let current_time = time.unwrap_or_else(four_four);
            let length = current_time.measure_length();

            let count = raws
                .iter()
                .flatten()
                .filter_map(|r| r.multi_rest)
                .filter(|&c| c >= 2)
                .max()
                .unwrap_or(1);
            let shared_rest = count >= 2
                && raws
                    .iter()
                    .all(|r| r.is_some_and(|r| r.multi_rest == Some(count)));

            for (part, raw) in raws.iter().enumerate() {
                let mut flag =
                    raw.is_none_or(|r| r.uncertain || r.count_uncertain) || time_disputed;
                let mut attributes = MeasureAttributes::default();

                if let Some(raw) = raw {
                    if let Some(clef) = raw.clef.map(RawClef::to_clef) {
                        if clefs[part] != Some(clef) {
                            attributes.clef = Some(clef);
                            clefs[part] = Some(clef);
                        }
                    } else if position == 0 {
                        flag = true;
                    }
                    if let Some(key) = raw.key.and_then(|k| Key::new(k).ok()) {
                        if keys[part] != Some(key) {
                            attributes.key = Some(key);
                            keys[part] = Some(key);
                        }
                    }
                    flag |= raw.multi_rest.is_some_and(|c| !shared_rest || c < 2);
                    flag |= raw.time.is_some_and(|(b, t)| {
                        read_time.is_none_or(|r| (r.beats() as u32, r.beat_type() as u32) != (b, t))
                    });
                }
                if time_changed {
                    attributes.time = Some(current_time);
                }

                // The notes and rests read, if they can be made to fill
                // the measure; otherwise a measure rest, flagged.
                let events = raw
                    .filter(|r| !r.events.is_empty() && !shared_rest)
                    .map(|r| {
                        let clef = clefs[part].unwrap_or_else(Clef::treble);
                        let key = keys[part].unwrap_or_else(Key::c_major);
                        music::measure_voices(&r.events, length, clef, key)
                    });
                let mut measure_ties = Vec::new();
                let mut first = match events {
                    Some(Some(MeasureVoices {
                        voices,
                        ties,
                        uncertain,
                        ..
                    })) => {
                        measure_ties = ties;
                        // Triplets are inferred from the rhythm alone, so
                        // a measure that needed them is worth a look.
                        flag |= uncertain || voices.iter().any(|v| !v.tuplets().is_empty());
                        Measure::new(attributes.clone(), voices)
                            .unwrap_or_else(|_| Measure::rest(length, attributes))
                    }
                    Some(None) => {
                        flag = true;
                        Measure::rest(length, attributes)
                    }
                    None => Measure::rest(length, attributes),
                };
                if shared_rest {
                    first = first.with_multi_rest(count);
                }
                if position == 0 && system_index > 0 {
                    first = first.with_new_system();
                }
                if flag {
                    first = first.with_flag();
                }
                parts[part].push(first);
                ties[part].push(measure_ties);
                ties[part].extend((1..count).map(|_| Vec::new()));
                parts[part].extend((1..count).map(|_| {
                    let rest = Measure::rest(length, MeasureAttributes::default());
                    if shared_rest {
                        rest
                    } else {
                        rest.with_flag()
                    }
                }));
            }
        }
    }

    if parts[0].is_empty() {
        for part in &mut parts {
            part.push(
                Measure::rest(four_four().measure_length(), MeasureAttributes::default())
                    .with_flag(),
            );
        }
    }

    let built: Result<Vec<_>, _> = parts
        .into_iter()
        .enumerate()
        .map(|(index, mut measures)| {
            let given = measures[0].attributes().clone();
            let attributes = MeasureAttributes {
                clef: Some(given.clef.or(initial[index].0).unwrap_or_else(Clef::treble)),
                key: Some(given.key.or(initial[index].1).unwrap_or_else(Key::c_major)),
                time: Some(given.time.unwrap_or_else(four_four)),
            };
            measures[0] = with_attributes(&measures[0], attributes);
            let mut builder = PartBuilder::new();
            link_ties(&mut measures, &ties[index], &mut builder.ties);
            builder.finish(format!("Part {}", index + 1), measures)
        })
        .collect();

    // Every repair above produces only measure rests, so building can't
    // fail; if a bug ever makes it fail, degrade to the bare skeleton of
    // the same shape rather than panic.
    built
        .ok()
        .and_then(|parts| Score::new(parts).ok())
        .unwrap_or_else(|| {
            let names: Vec<String> = (1..=part_count).map(|i| format!("Part {i}")).collect();
            skeleton(&names, 1, Key::c_major(), four_four())
                .expect("a one-measure skeleton is always valid")
        })
}

fn with_attributes(measure: &Measure, attributes: MeasureAttributes) -> Measure {
    measure.clone().with_attributes(attributes)
}

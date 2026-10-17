//! Raw recognition output → IR (PLAN.md §2, layer 2). Recognition is
//! uncertain, so everything here is a total function: it may produce
//! wrong music, but never an invalid score. Anything it had to repair is
//! flagged, so the user can see where to look.

mod music;

pub use music::{
    measure_voices, pitch_at, solve, MeasureVoices, RawEvent, RawEventKind, RawHead, Ties,
};

use transcribr_ir::{
    skeleton, Clef, ClefSign, Key, Measure, MeasureAttributes, PartBuilder, Pitch, Score,
    SpanRegistry, Time,
};

/// Everything recognized on one page, top to bottom.
#[derive(Clone, Debug, Default)]
pub struct RawPage {
    pub systems: Vec<RawSystem>,
}

/// One line of music: the staves that are played together, top to
/// bottom. Staff `i` of every system belongs to part `i`.
#[derive(Clone, Debug, Default)]
pub struct RawSystem {
    pub staves: Vec<RawStaff>,
}

#[derive(Clone, Debug, Default)]
pub struct RawStaff {
    pub measures: Vec<RawMeasure>,
}

/// One measure as seen on the page. A multi-bar rest is one measure on
/// the page but `count` measures in the score. Clef, key and time are
/// what was read at the start of the measure (`None`: nothing shown, or
/// nothing readable).
#[derive(Clone, Debug, Default)]
pub struct RawMeasure {
    pub multi_rest: Option<u32>,
    /// The recognizer wasn't sure about this measure.
    pub uncertain: bool,
    pub clef: Option<RawClef>,
    /// Sharps (positive) or flats (negative).
    pub key: Option<i8>,
    /// Beats and beat type, unvalidated.
    pub time: Option<(u32, u32)>,
    /// The measure's notes and rests in order; none means a measure rest.
    pub events: Vec<RawEvent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RawClef {
    Treble,
    Treble8vb,
    Bass,
    Bass8vb,
    Percussion,
}

impl RawClef {
    pub fn to_clef(self) -> Clef {
        match self {
            RawClef::Treble => Clef::treble(),
            RawClef::Treble8vb => Clef::new(ClefSign::G, 2, -1).expect("treble 8vb is valid"),
            RawClef::Bass => Clef::bass(),
            RawClef::Bass8vb => Clef::new(ClefSign::F, 4, -1).expect("bass 8vb is valid"),
            RawClef::Percussion => Clef::percussion(),
        }
    }
}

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
                let mut flag = raw.is_none_or(|r| r.uncertain) || time_disputed;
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

/// The time signature most staves read here, and whether any staff read
/// something else (a different or unrepresentable signature).
fn consensus_time(raws: &[Option<&RawMeasure>]) -> (Option<Time>, bool) {
    let readings: Vec<Option<Time>> = raws
        .iter()
        .flatten()
        .filter_map(|r| r.time)
        .map(|(beats, beat_type)| {
            let beats = u8::try_from(beats).ok()?;
            let beat_type = u8::try_from(beat_type).ok()?;
            Time::new(beats, beat_type).ok()
        })
        .collect();
    let valid: Vec<Time> = readings.iter().flatten().copied().collect();
    let best = valid
        .iter()
        .max_by_key(|t| valid.iter().filter(|o| o == t).count())
        .copied();
    let disputed = readings.iter().any(|t| *t != best);
    (best, disputed)
}

fn four_four() -> Time {
    Time::new(4, 4).expect("4/4 is a valid time signature")
}

fn with_attributes(measure: &Measure, attributes: MeasureAttributes) -> Measure {
    measure.clone().with_attributes(attributes)
}

/// Ties each note read as tied to the next note of its voice, where that
/// note has the same step and octave: within a measure, or into the
/// first event of the next measure (the same voice, else the first). A
/// tie into the next measure carries the note's accidental with it. A
/// tie with no such note to land on is dropped.
fn link_ties(measures: &mut [Measure], ties: &[Vec<Ties>], registry: &mut SpanRegistry) {
    for m in 0..measures.len() {
        for (v, voice_ties) in ties.get(m).into_iter().flatten().enumerate() {
            for (e, pitches) in voice_ties.iter().enumerate() {
                let within = e + 1 < measures[m].voices()[v].events().len();
                let (tm, tv, te) = if within {
                    (m, v, e + 1)
                } else if m + 1 < measures.len() {
                    let next = measures[m + 1].voices().len();
                    (m + 1, if v < next { v } else { 0 }, 0)
                } else {
                    continue;
                };
                let same_note =
                    |a: Pitch, b: Pitch| a.step() == b.step() && a.octave() == b.octave();
                for &read in pitches {
                    // The head as it is now: a tie into it may have
                    // carried an accidental in.
                    let Some((s, pitch)) = measures[m]
                        .voice_mut(v)
                        .and_then(|voice| voice.heads_mut(e))
                        .and_then(|heads| {
                            heads
                                .iter()
                                .position(|h| same_note(h.pitch, read) && h.tie_start.is_none())
                                .map(|s| (s, heads[s].pitch))
                        })
                    else {
                        continue;
                    };
                    let Some(target) = measures[tm].voice_mut(tv).and_then(|t| t.heads_mut(te))
                    else {
                        break;
                    };
                    let Some(k) = target
                        .iter()
                        .position(|h| same_note(h.pitch, pitch) && h.tie_stop.is_none())
                    else {
                        continue;
                    };
                    // Carrying the accidental mustn't make it a copy of
                    // another head in the chord.
                    if target
                        .iter()
                        .enumerate()
                        .any(|(j, h)| j != k && h.pitch == pitch)
                    {
                        continue;
                    }
                    let id = registry.open();
                    target[k].pitch = pitch;
                    target[k].tie_stop = Some(id);
                    if let Some(source) = measures[m].voice_mut(v).and_then(|x| x.heads_mut(e)) {
                        source[s].tie_start = Some(id);
                    }
                    let _ = registry.close(id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use transcribr_ir::Rational;

    fn plain(multi_rest: Option<u32>) -> RawMeasure {
        RawMeasure {
            multi_rest,
            ..Default::default()
        }
    }

    fn staff(measures: &[Option<u32>]) -> RawStaff {
        RawStaff {
            measures: measures.iter().map(|&m| plain(m)).collect(),
        }
    }

    fn headed(clef: RawClef, key: i8, time: Option<(u32, u32)>) -> RawMeasure {
        RawMeasure {
            clef: Some(clef),
            key: Some(key),
            time,
            ..Default::default()
        }
    }

    #[test]
    fn single_staff_systems_concatenate_into_one_part() {
        let page = RawPage {
            systems: vec![
                RawSystem {
                    staves: vec![staff(&[None, None, None])],
                },
                RawSystem {
                    staves: vec![staff(&[None, Some(8), None])],
                },
            ],
        };
        let score = sanitize(&[page]);
        assert_eq!(score.parts().len(), 1);
        assert_eq!(score.measure_count(), 3 + 1 + 8 + 1);
        let measures = score.parts()[0].measures();
        assert!(measures[3].new_system());
        assert_eq!(measures[4].multi_rest(), Some(8));
    }

    #[test]
    fn short_staff_is_padded_and_flagged() {
        let page = RawPage {
            systems: vec![RawSystem {
                staves: vec![staff(&[None, None, None]), staff(&[None])],
            }],
        };
        let score = sanitize(&[page]);
        assert_eq!(score.parts().len(), 2);
        let second = score.parts()[1].measures();
        assert_eq!(second.len(), 3);
        assert!(second[1].flagged() && second[2].flagged());
    }

    #[test]
    fn nothing_recognized_still_gives_a_score() {
        let score = sanitize(&[]);
        assert_eq!(score.parts().len(), 1);
        assert_eq!(score.measure_count(), 1);
        assert!(score.parts()[0].measures()[0].flagged());
    }

    #[test]
    fn signatures_set_measure_lengths_and_carry_over() {
        let system = |first: RawMeasure| RawSystem {
            staves: vec![RawStaff {
                measures: vec![
                    first,
                    plain(None),
                    RawMeasure {
                        time: Some((3, 4)),
                        ..plain(None)
                    },
                ],
            }],
        };
        let page = RawPage {
            systems: vec![
                system(headed(RawClef::Bass, -3, Some((6, 8)))),
                system(headed(RawClef::Bass, -3, None)),
            ],
        };
        let score = sanitize(&[page]);
        let measures = score.parts()[0].measures();
        let first = measures[0].attributes();
        assert_eq!(first.clef, Some(Clef::bass()));
        assert_eq!(first.key.map(|k| k.fifths()), Some(-3));
        assert_eq!(first.time, Some(Time::new(6, 8).unwrap()));
        assert_eq!(measures[1].length(), Rational::new(3, 4));
        assert_eq!(
            measures[2].attributes().time,
            Some(Time::new(3, 4).unwrap())
        );
        assert_eq!(measures[2].length(), Rational::new(3, 4));
        // The second system repeats clef and key: no new attributes.
        assert!(measures[3].attributes().clef.is_none());
        assert!(measures[3].attributes().key.is_none());
        assert_eq!(measures[3].length(), Rational::new(3, 4));
    }

    #[test]
    fn notes_before_the_first_readable_clef_use_that_clef() {
        let note = RawMeasure {
            events: vec![RawEvent {
                kind: RawEventKind::Notes(vec![RawHead::plain(0)]),
                durations: vec![(transcribr_ir::Rational::WHOLE, 0.0)],
                voice: None,
                tuplet: None,
            }],
            ..Default::default()
        };
        let page = RawPage {
            systems: vec![
                RawSystem {
                    staves: vec![RawStaff {
                        measures: vec![note.clone()],
                    }],
                },
                RawSystem {
                    staves: vec![RawStaff {
                        measures: vec![RawMeasure {
                            clef: Some(RawClef::Bass),
                            ..note
                        }],
                    }],
                },
            ],
        };
        let score = sanitize(&[page]);
        let first = &score.parts()[0].measures()[0];
        assert_eq!(first.attributes().clef, Some(Clef::bass()));
        match &first.voices()[0].events()[0] {
            transcribr_ir::Event::Chord { notes, .. } => {
                // The bottom line of the bass staff is G2.
                assert_eq!(notes[0].pitch.octave(), 2);
            }
            other => panic!("expected a note, got {other:?}"),
        }
    }

    #[test]
    fn disputed_time_takes_the_majority_and_flags() {
        let staff = |time| RawStaff {
            measures: vec![headed(RawClef::Treble, 0, Some(time))],
        };
        let page = RawPage {
            systems: vec![RawSystem {
                staves: vec![staff((3, 4)), staff((3, 4)), staff((2, 4))],
            }],
        };
        let score = sanitize(&[page]);
        for part in score.parts() {
            assert_eq!(
                part.measures()[0].attributes().time,
                Some(Time::new(3, 4).unwrap())
            );
            assert!(part.measures()[0].flagged());
        }
    }

    #[test]
    fn unrepresentable_time_is_ignored_and_flagged() {
        let page = RawPage {
            systems: vec![RawSystem {
                staves: vec![RawStaff {
                    measures: vec![headed(RawClef::Treble, 0, Some((12, 20)))],
                }],
            }],
        };
        let score = sanitize(&[page]);
        let first = &score.parts()[0].measures()[0];
        assert_eq!(first.attributes().time, Some(Time::new(4, 4).unwrap()));
        assert!(first.flagged());
    }

    #[test]
    fn a_tie_across_the_barline_carries_its_accidental() {
        let note = |accidental, tied| RawEvent {
            kind: RawEventKind::Notes(vec![RawHead {
                position: 1,
                accidental,
                tied,
            }]),
            durations: vec![(transcribr_ir::Rational::WHOLE, 0.0)],
            voice: None,
            tuplet: None,
        };
        // F#4 tied over two barlines to F4 heads drawn without a sharp.
        let measures = vec![
            RawMeasure {
                events: vec![note(Some(1), true)],
                ..Default::default()
            },
            RawMeasure {
                events: vec![note(None, true)],
                ..Default::default()
            },
            RawMeasure {
                events: vec![note(None, false)],
                ..Default::default()
            },
        ];
        let page = RawPage {
            systems: vec![RawSystem {
                staves: vec![RawStaff { measures }],
            }],
        };
        let score = sanitize(&[page]);
        let head = |m: usize| match &score.parts()[0].measures()[m].voices()[0].events()[0] {
            transcribr_ir::Event::Chord { notes, .. } => notes[0].clone(),
            other => panic!("expected a note, got {other:?}"),
        };
        assert!(head(0).tie_start.is_some());
        assert_eq!(head(1).pitch.alter(), 1);
        assert!(head(1).tie_stop.is_some() && head(1).tie_start.is_some());
        // Each tie lands on F4 by step and octave and carries the sharp.
        assert_eq!(head(2).pitch.alter(), 1);
        assert!(head(2).tie_stop.is_some() && head(2).tie_start.is_none());
        let xml = transcribr_musicxml::write_verified(&score);
        assert!(!xml.fell_back_to_skeleton);
        assert_eq!(xml.musicxml.matches(r#"<tie type="start"/>"#).count(), 2);
    }
}

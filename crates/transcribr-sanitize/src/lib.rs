//! Raw recognition output → IR (PLAN.md §2, layer 2). Recognition is
//! uncertain, so everything here is a total function: it may produce
//! wrong music, but never an invalid score. Anything it had to repair is
//! flagged, so the user can see where to look.

use transcribr_ir::{skeleton, Key, Measure, MeasureAttributes, PartBuilder, Score, Time};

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
/// the page but `count` measures in the score.
#[derive(Clone, Debug, Default)]
pub struct RawMeasure {
    pub multi_rest: Option<u32>,
    /// The recognizer wasn't sure about this measure.
    pub uncertain: bool,
}

/// One staff's measures after expanding multi-bar rests, before being
/// padded to the system's length.
struct Expanded {
    measures: Vec<Measure>,
}

/// Builds a score from recognized pages. Repairs, each flagged:
/// - a system with fewer staves than the score has parts gets measure
///   rests for the missing parts;
/// - a staff with fewer measures than the longest staff in its system is
///   padded with measure rests;
/// - a multi-bar rest whose count is 0 or 1 becomes a single measure.
///
/// Key and time are C major and 4/4 until signature recognition (M3).
pub fn sanitize(pages: &[RawPage]) -> Score {
    let time = four_four();
    let length = time.measure_length();
    let systems: Vec<&RawSystem> = pages.iter().flat_map(|p| &p.systems).collect();
    let part_count = systems
        .iter()
        .map(|s| s.staves.len())
        .max()
        .unwrap_or(0)
        .max(1);

    let mut parts: Vec<Vec<Measure>> = vec![Vec::new(); part_count];
    for (system_index, system) in systems.iter().enumerate() {
        let mut expanded: Vec<Expanded> = (0..part_count)
            .map(|part| match system.staves.get(part) {
                Some(staff) => expand_staff(staff, length),
                None => Expanded {
                    measures: Vec::new(),
                },
            })
            .collect();

        let system_length = expanded
            .iter()
            .map(|e| e.measures.len())
            .max()
            .unwrap_or(0)
            .max(1);
        for staff in &mut expanded {
            while staff.measures.len() < system_length {
                staff
                    .measures
                    .push(Measure::rest(length, MeasureAttributes::default()).with_flag());
            }
        }

        for (part, staff) in expanded.into_iter().enumerate() {
            let mut measures = staff.measures;
            if system_index > 0 {
                measures[0] = measures[0].clone().with_new_system();
            }
            parts[part].extend(measures);
        }
    }

    if parts[0].is_empty() {
        for part in &mut parts {
            part.push(Measure::rest(length, MeasureAttributes::default()).with_flag());
        }
    }

    let first_attributes = MeasureAttributes {
        clef: None,
        key: Some(Key::c_major()),
        time: Some(time),
    };
    let built: Result<Vec<_>, _> = parts
        .into_iter()
        .enumerate()
        .map(|(index, mut measures)| {
            measures[0] = with_attributes(&measures[0], first_attributes.clone());
            PartBuilder::new().finish(format!("Part {}", index + 1), measures)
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
            skeleton(&names, 1, Key::c_major(), time)
                .expect("a one-measure skeleton is always valid")
        })
}

/// Plain 4/4 (not the "C" symbol) until time signatures are recognized.
fn four_four() -> Time {
    Time::new(4, 4).expect("4/4 is a valid time signature")
}

fn expand_staff(staff: &RawStaff, length: transcribr_ir::Rational) -> Expanded {
    let mut measures = Vec::new();
    for raw in &staff.measures {
        let rest = || Measure::rest(length, MeasureAttributes::default());
        match raw.multi_rest {
            Some(count) if count >= 2 => {
                let mut first = rest().with_multi_rest(count);
                if raw.uncertain {
                    first = first.with_flag();
                }
                measures.push(first);
                measures.extend((1..count).map(|_| rest()));
            }
            Some(_) => measures.push(rest().with_flag()),
            None if raw.uncertain => measures.push(rest().with_flag()),
            None => measures.push(rest()),
        }
    }
    Expanded { measures }
}

/// Rebuilds a measure rest with new attributes, keeping its layout marks.
fn with_attributes(measure: &Measure, attributes: MeasureAttributes) -> Measure {
    let length = four_four().measure_length();
    let mut rebuilt = Measure::rest(length, attributes);
    if measure.new_system() {
        rebuilt = rebuilt.with_new_system();
    }
    if let Some(count) = measure.multi_rest() {
        rebuilt = rebuilt.with_multi_rest(count);
    }
    if measure.flagged() {
        rebuilt = rebuilt.with_flag();
    }
    rebuilt
}

#[cfg(test)]
mod tests {
    use super::*;

    fn staff(measures: &[Option<u32>]) -> RawStaff {
        RawStaff {
            measures: measures
                .iter()
                .map(|&m| RawMeasure {
                    multi_rest: m,
                    uncertain: false,
                })
                .collect(),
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
        assert!(measures.iter().all(|m| !m.flagged()));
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
        assert!(!second[0].flagged());
        assert!(second[1].flagged() && second[2].flagged());
    }

    #[test]
    fn nothing_recognized_still_gives_a_score() {
        let score = sanitize(&[]);
        assert_eq!(score.parts().len(), 1);
        assert_eq!(score.measure_count(), 1);
        assert!(score.parts()[0].measures()[0].flagged());
    }
}

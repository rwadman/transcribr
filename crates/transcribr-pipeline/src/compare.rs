//! Comparing the parts of one piece, to find what was misread in one of
//! them. The parts of a piece have the same number of bars, the same time
//! signatures and repeats in the same places, and, as they sound, the
//! same key. Where a part differs from what at least as many others say,
//! a person should look.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use transcribr_sanitize::{RawClef, RawMarkingKind, RawPage, Reread, Structure};

use transcribr_ir::Transpose;

/// What a part has that the others must have too, bar by bar, with every
/// multi-bar rest counted out.
#[derive(Clone, Debug, Default)]
pub struct Outline {
    bars: Vec<OutlineBar>,
    /// Fifths to add to a written key to get the one that sounds.
    shift: i32,
}

#[derive(Clone, Debug, Default)]
struct OutlineBar {
    /// Its bar in the structure, counting those of all systems.
    index: usize,
    time: (u8, u8),
    /// As it sounds, in steps around the circle of fifths (0 to 11).
    /// `None` for percussion and scores of several instruments.
    key: Option<i32>,
    /// As written, in sharps or flats.
    written: i8,
    marks: BTreeSet<Mark>,
    rehearsals: BTreeSet<String>,
}

/// What a bar has besides its music.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    RepeatStart,
    RepeatEnd,
    /// The start of an ending (1., 2.), and its end.
    Ending,
    EndingEnd,
    Segno,
    Coda,
}

/// Something about a part that at least as many other parts contradict.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Disagreement {
    /// The bar to look at: its place in the structure, counting the bars
    /// of all systems. `None` if it's about the whole part.
    pub bar: Option<usize>,
    /// That bar's number in the part.
    pub number: Option<usize>,
    #[serde(flatten)]
    pub about: About,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "about", rename_all = "snake_case")]
pub enum About {
    /// The part has `own` bars and the others `others`. The first
    /// difference comes after bar `after`, the last with something to
    /// recognize it by that's in the same place in the others.
    BarCount {
        own: usize,
        others: usize,
        after: Option<usize>,
    },
    /// The others have another time signature from this bar.
    Time { others: (u8, u8) },
    /// The others sound in another key from this bar: written for this
    /// part, it would be `others` sharps (or, negative, flats).
    Key { others: i8 },
    /// It sounds in another key than the others from start to end: its
    /// instrument isn't right.
    Instrument,
    /// The others have (`others`), or don't have, this mark in the bar.
    Mark { mark: Mark, others: bool },
}

impl Outline {
    /// The outline of a part whose recognized `pages` have the bars of
    /// `structure`, some read again as in `reread`. `transposes` says how
    /// each staff's part sounds, and `drums` that it's for a drum kit.
    pub fn of(
        pages: &[RawPage],
        structure: &Structure,
        reread: &[Reread],
        transposes: &[Option<Transpose>],
        drums: bool,
    ) -> Outline {
        let shift_of = |part: usize| {
            let own = transposes.get(part).copied().flatten();
            own.map_or(0, |t| t.chromatic as i32 * 7)
        };
        let shift = shift_of(0);
        let applied = structure.apply_with(pages, reread);
        let measures = || {
            applied
                .iter()
                .flat_map(|p| &p.systems)
                .flat_map(|s| &s.staves)
                .flat_map(|s| &s.measures)
        };
        let percussion = drums || measures().find_map(|m| m.clef) == Some(RawClef::Percussion);

        // Rehearsal marks aren't in the structure: they're found by where
        // their bar is on the page.
        let mut rehearsals: BTreeMap<(usize, u32, u32), BTreeSet<String>> = BTreeMap::new();
        for (page, p) in applied.iter().enumerate() {
            for staff in p.systems.iter().flat_map(|s| &s.staves) {
                for m in &staff.measures {
                    let Some(bounds) = m.bounds else { continue };
                    for marking in &m.markings {
                        if let RawMarkingKind::Rehearsal(mark) = &marking.kind {
                            rehearsals
                                .entry((page, bounds.x0, bounds.y0))
                                .or_default()
                                .insert(mark.trim().to_uppercase());
                        }
                    }
                }
            }
        }

        let mut time = (4, 4);
        let mut keys: Vec<i8> = Vec::new();
        let mut bars = Vec::new();
        let mut index = 0;
        for system in &structure.systems {
            for bar in &system.bars {
                time = bar.time.unwrap_or(time);
                keys.resize(keys.len().max(bar.keys.len()), 0);
                for (key, change) in keys.iter_mut().zip(&bar.keys) {
                    *key = change.unwrap_or(*key);
                }
                let written = keys.first().copied().unwrap_or(0);
                let sounds = |part: usize, key: i8| (key as i32 + shift_of(part)).rem_euclid(12);
                let one_key = !percussion
                    && keys
                        .iter()
                        .enumerate()
                        .all(|(part, &k)| sounds(part, k) == sounds(0, written));
                let form = &bar.structure;
                let first = OutlineBar {
                    index,
                    time,
                    key: one_key.then(|| sounds(0, written)),
                    written,
                    marks: [
                        (Mark::RepeatStart, form.repeat_start),
                        (Mark::Ending, form.ending_start.is_some()),
                        (Mark::Segno, form.segno),
                        (Mark::Coda, form.coda),
                    ]
                    .into_iter()
                    .filter_map(|(mark, on)| on.then_some(mark))
                    .collect(),
                    rehearsals: system
                        .staves
                        .iter()
                        .enumerate()
                        .filter_map(|(k, &(y0, _))| rehearsals.get(&(system.page, bar.on(k).0, y0)))
                        .flatten()
                        .cloned()
                        .collect(),
                };
                let more = OutlineBar {
                    marks: BTreeSet::new(),
                    rehearsals: BTreeSet::new(),
                    ..first.clone()
                };
                let count = bar.multi_rest.filter(|&c| c >= 2).unwrap_or(1) as usize;
                bars.push(first);
                bars.extend(std::iter::repeat_n(more, count - 1));
                let last = bars.last_mut().expect("the bar just added");
                if form.repeat_end {
                    last.marks.insert(Mark::RepeatEnd);
                }
                if form.ending_stop.is_some() {
                    last.marks.insert(Mark::EndingEnd);
                }
                index += 1;
            }
        }
        Outline { bars, shift }
    }

    /// How many bars it has, counting multi-bar rests in full.
    pub fn bar_count(&self) -> usize {
        self.bars.len()
    }

    /// What can be recognized in more than one part: each kind of thing
    /// and the bars it is in.
    fn landmarks(&self) -> BTreeMap<String, BTreeSet<usize>> {
        let mut found: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
        let mut add = |what: String, at: usize| {
            found.entry(what).or_default().insert(at);
        };
        for (at, bar) in self.bars.iter().enumerate() {
            for mark in &bar.marks {
                add(format!("{mark:?}"), at);
            }
            for mark in &bar.rehearsals {
                add(format!("rehearsal {mark}"), at);
            }
            if at > 0 {
                let before = &self.bars[at - 1];
                if before.time != bar.time {
                    add(format!("time {:?}", bar.time), at);
                }
                if before.key != bar.key {
                    add(format!("key {:?}", bar.key), at);
                }
            }
        }
        found
    }

    /// `key`, as it sounds, written for this part: the spelling with the
    /// fewest sharps or flats.
    fn written(&self, key: i32) -> i8 {
        let fifths = (key - self.shift).rem_euclid(12);
        (if fifths > 6 { fifths - 12 } else { fifths }) as i8
    }
}

/// What most of `values` are, if that isn't `own`; also if as many are
/// one thing as the other, since then nothing says which is right.
fn outvoted<T: Ord + Copy>(own: T, values: impl Iterator<Item = T>) -> Option<T> {
    let mut counts: BTreeMap<T, usize> = BTreeMap::new();
    for value in values {
        *counts.entry(value).or_default() += 1;
    }
    let with_own = counts.get(&own).copied().unwrap_or(0);
    counts
        .into_iter()
        .filter(|&(value, _)| value != own)
        .max_by_key(|&(_, count)| count)
        .filter(|&(_, count)| count >= with_own)
        .map(|(value, _)| value)
}

/// Where part `own` differs from what at least as many of the others
/// say, in the order of its bars.
pub fn disagreements(parts: &[Outline], own: usize) -> Vec<Disagreement> {
    let part = &parts[own];
    // An empty part (nothing was recognized) has nothing to compare.
    let others: Vec<&Outline> = parts.iter().filter(|p| !p.bars.is_empty()).collect();
    if part.bars.is_empty() || others.len() < 2 {
        return Vec::new();
    }
    let count = part.bar_count();
    let place = |at: usize, about: About| Disagreement {
        bar: Some(part.bars[at].index),
        number: Some(at + 1),
        about,
    };

    // With bars missing or too many, everything after is off: say just
    // that, and where to look.
    if let Some(theirs) = outvoted(count, others.iter().map(|p| p.bar_count())) {
        let reference: Vec<_> = others
            .iter()
            .filter(|p| p.bar_count() == theirs)
            .map(|p| p.landmarks())
            .collect();
        let mut same = None;
        let mut moved = None;
        let mut marks: Vec<(usize, String)> = part
            .landmarks()
            .into_iter()
            .flat_map(|(what, bars)| bars.into_iter().map(move |b| (b, what.clone())))
            .collect();
        marks.sort();
        for (at, what) in marks {
            let known: Vec<_> = reference.iter().filter_map(|r| r.get(&what)).collect();
            if known.is_empty() {
                continue;
            }
            let here = known.iter().filter(|bars| bars.contains(&at)).count();
            if here * 2 >= known.len() {
                same = Some(at);
            } else {
                moved = Some(at);
                break;
            }
        }
        let about = About::BarCount {
            own: count,
            others: theirs,
            after: same.map(|at| at + 1),
        };
        return vec![match moved {
            Some(at) => place(at, about),
            None => Disagreement {
                bar: None,
                number: None,
                about,
            },
        }];
    }

    // From here on bar N is bar N in every part compared with.
    let others: Vec<&Outline> = others
        .into_iter()
        .filter(|p| p.bar_count() == count)
        .collect();
    let mut found = Vec::new();

    let key_others: Vec<Option<i32>> = (0..count)
        .map(|at| {
            let own = part.bars[at].key?;
            outvoted(own, others.iter().filter_map(|p| p.bars[at].key))
        })
        .collect();
    let distance = |at: usize| Some((key_others[at]? - part.bars[at].key?).rem_euclid(12));
    let instrument = distance(0).is_some() && (1..count).all(|at| distance(at) == distance(0));
    if instrument {
        found.push(Disagreement {
            bar: None,
            number: None,
            about: About::Instrument,
        });
    }

    for (at, bar) in part.bars.iter().enumerate() {
        // C and cut time are the same length, and printed either way.
        let length = |(beats, beat_type): (u8, u8)| (beats as u32 * 32) / beat_type.max(1) as u32;
        let differs = |at: usize| {
            let own = length(part.bars[at].time);
            let theirs = outvoted(own, others.iter().map(|p| length(p.bars[at].time)))?;
            others
                .iter()
                .map(|p| p.bars[at].time)
                .find(|&t| length(t) == theirs)
        };
        // Said once, where it starts.
        if let Some(theirs) = differs(at) {
            let before = &part.bars[at.saturating_sub(1)];
            if at == 0 || before.time != bar.time || differs(at - 1) != Some(theirs) {
                found.push(place(at, About::Time { others: theirs }));
            }
        }
        if let (Some(theirs), false) = (key_others[at], instrument) {
            let before = &part.bars[at.saturating_sub(1)];
            let same_as_before =
                at > 0 && before.written == bar.written && key_others[at - 1] == Some(theirs);
            if !same_as_before {
                let others = part.written(theirs);
                found.push(place(at, About::Key { others }));
            }
        }
        for mark in [
            Mark::RepeatStart,
            Mark::Ending,
            Mark::Segno,
            Mark::Coda,
            Mark::RepeatEnd,
            Mark::EndingEnd,
        ] {
            let own = bar.marks.contains(&mark);
            let theirs = outvoted(own, others.iter().map(|p| p.bars[at].marks.contains(&mark)));
            if let Some(theirs) = theirs {
                found.push(place(
                    at,
                    About::Mark {
                        mark,
                        others: theirs,
                    },
                ));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use transcribr_sanitize::{Bar, SystemBars};

    /// A part of `count` bars in 4/4 and `key`, on two lines.
    fn part(count: usize, key: i8) -> Structure {
        let bar = |i: usize| Bar {
            x0: i as u32 * 100,
            x1: i as u32 * 100 + 99,
            columns: Vec::new(),
            time: (i == 0).then_some((4, 4)),
            keys: vec![(i == 0).then_some(key)],
            clefs: Vec::new(),
            multi_rest: None,
            structure: Default::default(),
            flags: Vec::new(),
        };
        let line = |system, bars: std::ops::Range<usize>| SystemBars {
            page: 0,
            system,
            added: false,
            staves: vec![(0, 40)],
            bars: bars.map(bar).collect(),
            parts: Vec::new(),
            sources: Vec::new(),
            dropped: Vec::new(),
        };
        Structure {
            players: Vec::new(),
            removed: Vec::new(),
            systems: vec![line(0, 0..count / 2), line(1, count / 2..count)],
        }
    }

    fn bar(s: &mut Structure, at: usize) -> &mut Bar {
        s.systems
            .iter_mut()
            .flat_map(|s| &mut s.bars)
            .nth(at)
            .unwrap()
    }

    fn outline(s: &Structure, instrument: Option<&str>) -> Outline {
        let instrument = instrument.and_then(crate::instrument::parse);
        let drums = instrument.is_some_and(|i| i.name == "Drum Set");
        Outline::of(&[], s, &[], &[instrument.and_then(|i| i.transpose)], drums)
    }

    fn check(parts: &[(&Structure, Option<&str>)], own: usize) -> Vec<Disagreement> {
        let outlines: Vec<Outline> = parts.iter().map(|(s, i)| outline(s, *i)).collect();
        disagreements(&outlines, own)
    }

    #[test]
    fn parts_that_agree_have_nothing_to_look_at() {
        let (concert, b_flat, e_flat) = (part(8, -1), part(8, 1), part(8, 2));
        let mut resting = part(6, -1);
        bar(&mut resting, 2).multi_rest = Some(3);
        let parts = [
            (&concert, Some("trombone")),
            (&b_flat, Some("trumpet")),
            (&e_flat, Some("alto sax")),
            (&resting, Some("bass")),
        ];
        for own in 0..parts.len() {
            assert_eq!(check(&parts, own), vec![]);
        }
    }

    #[test]
    fn a_phantom_key_change_is_found_once_with_the_key_to_use() {
        let (trombone, bass) = (part(8, -1), part(8, -1));
        let mut trumpet = part(8, 1);
        bar(&mut trumpet, 3).keys = vec![Some(0)];
        bar(&mut trumpet, 6).keys = vec![Some(1)];
        let parts = [
            (&trombone, Some("trombone")),
            (&trumpet, Some("trumpet")),
            (&bass, Some("bass")),
        ];
        assert_eq!(
            check(&parts, 1),
            vec![Disagreement {
                bar: Some(3),
                number: Some(4),
                about: About::Key { others: 1 },
            }]
        );
        assert_eq!(check(&parts, 0), vec![]);
    }

    #[test]
    fn a_wrong_instrument_is_about_the_whole_part() {
        let (trombone, bass, clarinet) = (part(8, -1), part(8, -1), part(8, 1));
        let parts = [
            (&trombone, Some("trombone")),
            (&bass, Some("bass")),
            (&clarinet, None),
        ];
        let found = check(&parts, 2);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].about, About::Instrument);
        assert_eq!(found[0].bar, None);
    }

    #[test]
    fn a_missing_bar_is_placed_between_landmarks() {
        let mut full = part(12, 0);
        bar(&mut full, 2).structure.repeat_start = true;
        bar(&mut full, 8).structure.segno = true;
        let mut short = part(11, 0);
        bar(&mut short, 2).structure.repeat_start = true;
        bar(&mut short, 7).structure.segno = true;
        let parts = [(&full, None), (&full, None), (&short, None)];
        assert_eq!(
            check(&parts, 2),
            vec![Disagreement {
                bar: Some(7),
                number: Some(8),
                about: About::BarCount {
                    own: 11,
                    others: 12,
                    after: Some(3),
                },
            }]
        );
        // The parts it is compared with aren't blamed for it.
        assert_eq!(check(&parts, 0), vec![]);
    }

    #[test]
    fn repeats_and_times_go_by_the_vote() {
        let plain = part(8, 0);
        let mut odd = part(8, 0);
        bar(&mut odd, 4).structure.repeat_end = true;
        bar(&mut odd, 6).time = Some((3, 4));
        let found = check(&[(&plain, None), (&odd, None), (&plain, None)], 1);
        let about: Vec<_> = found.iter().map(|d| (d.number, d.about.clone())).collect();
        assert_eq!(
            about,
            vec![
                (
                    Some(5),
                    About::Mark {
                        mark: Mark::RepeatEnd,
                        others: false
                    }
                ),
                (Some(7), About::Time { others: (4, 4) }),
            ]
        );
        // The other way: most have it, one doesn't.
        let found = check(&[(&plain, None), (&odd, None), (&odd, None)], 0);
        assert_eq!(
            found[0].about,
            About::Mark {
                mark: Mark::RepeatEnd,
                others: true
            }
        );
    }

    #[test]
    fn a_bracket_read_as_the_end_of_an_ending_is_found() {
        let plain = part(8, 0);
        let mut odd = part(6, 0);
        // At the end of a multi-bar rest, so in its last bar.
        let resting = bar(&mut odd, 2);
        resting.multi_rest = Some(3);
        resting.structure.ending_stop = Some(("1".to_string(), true));
        let found = check(&[(&plain, None), (&odd, None), (&plain, None)], 1);
        assert_eq!(
            found,
            vec![Disagreement {
                bar: Some(2),
                number: Some(5),
                about: About::Mark {
                    mark: Mark::EndingEnd,
                    others: false
                },
            }]
        );
    }

    #[test]
    fn of_two_parts_that_differ_both_are_shown() {
        let plain = part(8, 0);
        let mut odd = part(8, 0);
        bar(&mut odd, 4).structure.coda = true;
        let parts = [(&plain, None), (&odd, None)];
        assert_eq!(check(&parts, 0).len(), 1);
        assert_eq!(check(&parts, 1).len(), 1);
    }

    #[test]
    fn percussion_and_mixed_scores_have_no_key_to_compare() {
        let concert = part(8, -1);
        let drums = part(8, 0);
        let mut mixed = part(8, 0);
        bar(&mut mixed, 0).keys = vec![Some(-1), Some(1)];
        let parts = [
            (&concert, Some("trombone")),
            (&concert, Some("bass")),
            (&drums, Some("drums")),
            (&mixed, None),
        ];
        assert_eq!(check(&parts, 2), vec![]);
        assert_eq!(check(&parts, 3), vec![]);
    }

    #[test]
    fn one_part_alone_is_not_compared() {
        assert_eq!(check(&[(&part(8, 0), None)], 0), vec![]);
        let empty = Structure::default();
        assert_eq!(check(&[(&part(8, 0), None), (&empty, None)], 1), vec![]);
    }
}

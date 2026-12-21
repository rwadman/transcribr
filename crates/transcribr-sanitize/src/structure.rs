//! The bars of recognized pages, as a person checks them before the
//! notes: where each bar is, its barlines, where the time and key change,
//! and how many bars a multi-bar rest stands for. Recognition gives the
//! first version ([`Structure::of`]); corrections are made to it and then
//! applied to the recognized pages ([`Structure::apply`]), which divides
//! each staff's notes among the corrected bars by where they are on the
//! page. The session is built from the result as usual: nothing here
//! looks at the page again.

use serde::{Deserialize, Serialize};
use transcribr_ir::Key;

use crate::session::{Bounds, Flag};
use crate::{
    consensus_time, past, RawChord, RawClef, RawEvent, RawMarking, RawMeasure, RawPage, RawStaff,
    RawStructure, RawSystem,
};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Structure {
    /// The systems whose bars could be placed on the page, in reading
    /// order.
    pub systems: Vec<SystemBars>,
}

/// One line of music.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SystemBars {
    /// Its page (counting from 0) and its index there among the systems
    /// recognized.
    pub page: usize,
    pub system: usize,
    /// Drawn in by hand: a line recognition missed (`system` is unused).
    /// Its bars have no notes until they're written.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub added: bool,
    /// Each staff's top and bottom line in pixels, top staff first.
    pub staves: Vec<(u32, u32)>,
    /// Its bars, left to right.
    pub bars: Vec<Bar>,
}

/// One bar as seen on the page, for every staff of its system.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bar {
    /// Its columns in pixels: from the barline before it (or the start
    /// of the system) to the barline after it.
    pub x0: u32,
    pub x1: u32,
    /// The time signature, where it changes (always on the first bar of
    /// the piece).
    pub time: Option<(u8, u8)>,
    /// Each staff's key signature where it changes (always on the first
    /// bar of the piece), in sharps (positive) or flats (negative).
    pub keys: Vec<Option<i8>>,
    /// Each staff's clef where it changes; on the first bar of the piece,
    /// the clef it starts in (`None` there: none was read). Empty in bars
    /// saved before clefs could be set: those keep the clefs read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clefs: Vec<Option<RawClef>>,
    /// The number of bars a multi-bar rest here stands for.
    pub multi_rest: Option<u32>,
    /// Its repeats, barline, ending and jumps.
    #[serde(default)]
    pub structure: RawStructure,
    /// Why recognition was unsure of this bar: its barlines, time
    /// signature or rest count, or a staff without it. Only for showing:
    /// [`Structure::apply`] takes every bar as checked.
    #[serde(default)]
    pub flags: Vec<Flag>,
}

impl Structure {
    /// The bars as recognized, with time and key changes where the
    /// session would make them. A system is left out if any of its
    /// measures has no place on the page.
    pub fn of(pages: &[RawPage]) -> Structure {
        let all: Vec<&RawSystem> = pages.iter().flat_map(|p| &p.systems).collect();
        let parts = all.iter().map(|s| s.staves.len()).max().unwrap_or(0);
        // As in the session: each part starts in the first key read for
        // it anywhere, and the piece in 4/4 if no time is read first.
        let mut keys: Vec<Option<i8>> = (0..parts)
            .map(|part| {
                all.iter()
                    .filter_map(|s| s.staves.get(part))
                    .flat_map(|s| &s.measures)
                    .filter_map(|m| m.key)
                    .find(|&k| Key::new(k).is_ok())
            })
            .collect();
        // Likewise each part's clef, if one is read anywhere.
        let mut clefs: Vec<Option<RawClef>> = (0..parts)
            .map(|part| {
                all.iter()
                    .filter_map(|s| s.staves.get(part))
                    .flat_map(|s| &s.measures)
                    .find_map(|m| m.clef)
            })
            .collect();
        let mut time: Option<(u8, u8)> = None;
        let mut first = true;

        let mut systems = Vec::new();
        for (page, p) in pages.iter().enumerate() {
            for (index, system) in p.systems.iter().enumerate() {
                let positions = system
                    .staves
                    .iter()
                    .map(|s| s.measures.len())
                    .max()
                    .unwrap_or(0);
                let Some(columns) = system
                    .staves
                    .iter()
                    .find(|s| s.measures.len() == positions)
                    .and_then(|s| {
                        s.measures
                            .iter()
                            .map(|m| m.bounds)
                            .collect::<Option<Vec<_>>>()
                    })
                else {
                    continue;
                };
                let Some(staves) = system
                    .staves
                    .iter()
                    .map(|s| s.measures.iter().find_map(|m| m.bounds))
                    .map(|b| b.map(|b| (b.y0, b.y1)))
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                if columns.is_empty() {
                    continue;
                }

                let mut bars = Vec::with_capacity(positions);
                for (position, column) in columns.iter().enumerate() {
                    let raws: Vec<Option<&RawMeasure>> = (0..parts)
                        .map(|k| system.staves.get(k).and_then(|s| s.measures.get(position)))
                        .collect();
                    let mut flags = Vec::new();
                    let mut flag = |f: Flag| {
                        if !flags.contains(&f) {
                            flags.push(f);
                        }
                    };
                    let present: Vec<&RawMeasure> = raws.iter().flatten().copied().collect();
                    if present.len() < system.staves.len() {
                        flag(Flag::MissingMeasure);
                    }
                    if present.iter().any(|r| r.uncertain) {
                        flag(Flag::UncertainBarline);
                    }

                    let (read, disputed) = consensus_time(&raws);
                    let read = read.map(|t| (t.beats(), t.beat_type()));
                    if disputed {
                        flag(Flag::DisputedTime);
                    }
                    let bar_time = if first {
                        Some(read.unwrap_or((4, 4)))
                    } else {
                        read.filter(|&t| Some(t) != time)
                    };
                    time = bar_time.or(time);

                    let bar_keys = (0..parts)
                        .map(|k| {
                            let read = raws[k]
                                .and_then(|r| r.key)
                                .filter(|&key| Key::new(key).is_ok());
                            if first {
                                let key = read.or(keys[k]).unwrap_or(0);
                                keys[k] = Some(key);
                                Some(key)
                            } else {
                                let changed = read.filter(|&key| Some(key) != keys[k]);
                                keys[k] = changed.or(keys[k]);
                                changed
                            }
                        })
                        .collect();

                    let bar_clefs = (0..parts)
                        .map(|k| {
                            let read = raws[k].and_then(|r| r.clef);
                            if first {
                                clefs[k] = read.or(clefs[k]);
                                clefs[k]
                            } else {
                                let changed = read.filter(|&c| Some(c) != clefs[k]);
                                clefs[k] = changed.or(clefs[k]);
                                changed
                            }
                        })
                        .collect();

                    let count = present
                        .iter()
                        .filter_map(|r| r.multi_rest)
                        .filter(|&c| c >= 2)
                        .max();
                    let shared = count.is_some()
                        && raws
                            .iter()
                            .all(|r| r.is_some_and(|r| r.multi_rest == count));
                    if present.iter().any(|r| r.count_uncertain)
                        || (present.iter().any(|r| r.multi_rest.is_some()) && !shared)
                    {
                        flag(Flag::MultiRestCount);
                    }

                    bars.push(Bar {
                        x0: column.x0,
                        x1: column.x1,
                        time: bar_time,
                        keys: bar_keys,
                        clefs: bar_clefs,
                        multi_rest: count,
                        // A system's staves share their barlines.
                        structure: present
                            .first()
                            .map(|r| r.structure.clone())
                            .unwrap_or_default(),
                        flags,
                    });
                    first = false;
                }
                systems.push(SystemBars {
                    page,
                    system: index,
                    added: false,
                    staves,
                    bars,
                });
            }
        }
        Structure { systems }
    }

    /// `pages` with the bars of every system here as given: each staff's
    /// notes and rests divided among them by where they are across the
    /// page, and the bars' times, keys, rest counts and barlines in place
    /// of what was read. Every such bar counts as checked. Each page's
    /// systems come in the order given here, lines drawn in by hand among
    /// them; recognized systems not here, or given no bars, stay as they
    /// are, in their place.
    pub fn apply(&self, pages: &[RawPage]) -> Vec<RawPage> {
        // Each staff's key so far: every system starts by stating it, as
        // on the page.
        let mut keys: Vec<Option<i8>> = Vec::new();
        // Each staff's clef so far.
        let mut clefs: Vec<Option<RawClef>> = Vec::new();
        // Each page's systems, with the recognized system each was.
        let mut placed: Vec<Vec<(Option<usize>, RawSystem)>> = vec![Vec::new(); pages.len()];
        for bars in &self.systems {
            let Some(page) = pages.get(bars.page) else {
                continue;
            };
            if bars.added {
                if !bars.bars.is_empty() {
                    let drawn = bars.cut(&RawSystem::default(), &mut keys, &mut clefs);
                    placed[bars.page].push((None, drawn));
                }
            } else if let Some(system) = page.systems.get(bars.system) {
                let system = if bars.bars.is_empty() {
                    system.clone()
                } else {
                    bars.cut(system, &mut keys, &mut clefs)
                };
                placed[bars.page].push((Some(bars.system), system));
            }
        }
        pages
            .iter()
            .zip(placed)
            .map(|(page, mut placed)| {
                for (index, system) in page.systems.iter().enumerate() {
                    if !placed.iter().any(|(i, _)| *i == Some(index)) {
                        let at = placed
                            .iter()
                            .position(|(i, _)| i.is_some_and(|i| i > index))
                            .unwrap_or(placed.len());
                        placed.insert(at, (Some(index), system.clone()));
                    }
                }
                RawPage {
                    systems: placed.into_iter().map(|(_, s)| s).collect(),
                }
            })
            .collect()
    }

    /// Bars saved before clefs could be set get the clefs read on
    /// `pages`, as [`Structure::of`] would give them: the first bar the
    /// one each staff starts in, and a line's first where it changes.
    pub fn read_clefs(&mut self, pages: &[RawPage]) {
        if self
            .systems
            .iter()
            .flat_map(|s| &s.bars)
            .any(|b| !b.clefs.is_empty())
        {
            return;
        }
        let read = |s: &SystemBars, k: usize| {
            let system = pages
                .get(s.page)?
                .systems
                .get(s.system)
                .filter(|_| !s.added)?;
            system.staves.get(k)?.measures.first()?.clef
        };
        let staves = self
            .systems
            .iter()
            .map(|s| s.staves.len())
            .max()
            .unwrap_or(0);
        let mut clefs: Vec<Option<RawClef>> = (0..staves)
            .map(|k| self.systems.iter().find_map(|s| read(s, k)))
            .collect();
        let mut first = true;
        for system in &mut self.systems {
            let starts: Vec<Option<RawClef>> = (0..staves).map(|k| read(system, k)).collect();
            for (i, bar) in system.bars.iter_mut().enumerate() {
                bar.clefs = (0..staves)
                    .map(|k| {
                        if first {
                            return clefs[k];
                        }
                        let changed = starts[k].filter(|&c| i == 0 && Some(c) != clefs[k]);
                        clefs[k] = changed.or(clefs[k]);
                        changed
                    })
                    .collect();
                first = false;
            }
        }
    }

    /// How many bars of music this stands for, counting each multi-bar
    /// rest in full.
    pub fn bar_count(&self) -> u32 {
        self.systems
            .iter()
            .flat_map(|s| &s.bars)
            .map(|b| b.multi_rest.filter(|&c| c >= 2).unwrap_or(1))
            .sum()
    }
}

impl SystemBars {
    /// `system` with these bars, keeping `keys` and `clefs` (each staff's
    /// key and clef so far) up to date.
    fn cut(
        &self,
        system: &RawSystem,
        keys: &mut Vec<Option<i8>>,
        clefs: &mut Vec<Option<RawClef>>,
    ) -> RawSystem {
        let mut bars: Vec<&Bar> = self.bars.iter().collect();
        bars.sort_by_key(|b| b.x0);
        let count = if self.added {
            self.staves.len().max(1)
        } else {
            system.staves.len()
        };
        let staves = count.max(bars.iter().map(|b| b.keys.len()).max().unwrap_or(0));
        keys.resize(keys.len().max(staves), None);
        clefs.resize(clefs.len().max(staves), None);
        // A line saved before clefs could be set keeps the clefs read.
        let as_read = self.bars.iter().all(|b| b.clefs.is_empty());
        // Each bar's clef per staff: where it changes, and at the start
        // of the line, as on the page.
        let bar_clefs: Vec<Vec<Option<RawClef>>> = bars
            .iter()
            .enumerate()
            .map(|(i, bar)| {
                (0..staves)
                    .map(|k| {
                        if as_read {
                            let first = system.staves.get(k).and_then(|s| s.measures.first());
                            let read = first.and_then(|m| m.clef).filter(|_| i == 0);
                            clefs[k] = read.or(clefs[k]);
                            return read;
                        }
                        let change = bar.clefs.get(k).copied().flatten();
                        clefs[k] = change.or(clefs[k]);
                        if i == 0 {
                            clefs[k]
                        } else {
                            change
                        }
                    })
                    .collect()
            })
            .collect();
        // Each bar's key per staff: where it changes, and at the start.
        let bar_keys: Vec<Vec<Option<i8>>> = bars
            .iter()
            .enumerate()
            .map(|(i, bar)| {
                (0..staves)
                    .map(|k| {
                        let change = bar.keys.get(k).copied().flatten();
                        keys[k] = change.or(keys[k]);
                        if i == 0 {
                            keys[k]
                        } else {
                            change
                        }
                    })
                    .collect()
            })
            .collect();
        let empty = RawStaff::default();
        let staves = (0..count)
            .map(|k| {
                let staff = system.staves.get(k).unwrap_or(&empty);
                let (y0, y1) = self.staves.get(k).copied().unwrap_or_default();
                // What isn't corrected here stays with a bar that still
                // starts where it did: a repeat sign ("%").
                let same_start = |bar: &Bar| {
                    staff
                        .measures
                        .iter()
                        .find(|m| m.bounds.is_some_and(|b| b.x0 == bar.x0))
                };
                let mut measures: Vec<RawMeasure> = bars
                    .iter()
                    .enumerate()
                    .map(|(i, bar)| RawMeasure {
                        multi_rest: bar.multi_rest.filter(|&c| c >= 2),
                        bounds: Some(Bounds {
                            x0: bar.x0,
                            y0,
                            x1: bar.x1,
                            y1,
                        }),
                        clef: bar_clefs[i][k],
                        key: bar_keys[i][k],
                        time: bar.time.map(|(b, t)| (b as u32, t as u32)),
                        structure: bar.structure.clone(),
                        repeat: same_start(bar).and_then(|m| m.repeat),
                        unread: self.added,
                        ..RawMeasure::default()
                    })
                    .collect();

                // The last bar starting at or before a column; anything
                // before the first bar goes into the first.
                let bar_at = |x: u32| bars.iter().rposition(|b| b.x0 <= x).unwrap_or(0);
                // Each event as (measure it was read in, its place there),
                // and the bar it goes to.
                let events: Vec<((usize, usize), &RawEvent, usize)> = staff
                    .measures
                    .iter()
                    .enumerate()
                    .flat_map(|(m, measure)| {
                        measure
                            .events
                            .iter()
                            .enumerate()
                            .map(move |(j, e)| ((m, j), e))
                    })
                    .map(|(at, e)| (at, e, bar_at(e.x)))
                    .collect();
                for &(_, event, bar) in &events {
                    // A multi-bar rest has no notes.
                    if measures[bar].multi_rest.is_none() {
                        measures[bar].events.push(event.clone());
                    }
                }

                // Chord symbols and markings were placed among the events
                // of the measure they were read in (before its `before`th
                // event, `at` across it): they go to the bar of that event
                // (or, after the last, the bar at their column) and are
                // placed again among its events.
                let column = |m: usize, at: f64| {
                    staff.measures[m].bounds.map_or(0.0, |b| {
                        b.x0 as f64 + at.clamp(0.0, 1.0) * (b.x1 - b.x0) as f64
                    })
                };
                let place = |m: usize, before: usize, at: f64| -> (usize, usize, usize, f64) {
                    let column = column(m, at);
                    let bar = events
                        .iter()
                        .find(|(at, _, _)| *at == (m, before))
                        .map_or_else(|| bar_at(column.round() as u32), |e| e.2);
                    let earlier: Vec<&RawEvent> = events
                        .iter()
                        .filter(|(at, _, b)| *b == bar && *at < (m, before))
                        .map(|e| e.1)
                        .filter(|_| bars[bar].multi_rest.is_none_or(|c| c < 2))
                        .collect();
                    let upper = earlier.iter().filter(|e| e.voice != Some(2)).count();
                    let b = bars[bar];
                    let width = (b.x1.saturating_sub(b.x0)).max(1) as f64;
                    let across = ((column - b.x0 as f64) / width).clamp(0.0, 1.0);
                    (bar, earlier.len(), upper, across)
                };
                for (m, measure) in staff.measures.iter().enumerate() {
                    for chord in &measure.chords {
                        let (bar, before, before_upper, at) = place(m, chord.before, chord.at);
                        measures[bar].chords.push(RawChord {
                            before,
                            before_upper,
                            at,
                            ..chord.clone()
                        });
                    }
                    for marking in &measure.markings {
                        let (bar, before, before_upper, at) = place(m, marking.before, marking.at);
                        // A bar moved or cut: how far a hairpin's end is
                        // between its notes there.
                        let past = match staff.measures[m].bounds {
                            Some(b) if (b.x0, b.x1) != (bars[bar].x0, bars[bar].x1) => {
                                let sp = b.y1.saturating_sub(b.y0) as f64 / 4.0;
                                let upper: Vec<f64> = events
                                    .iter()
                                    .filter(|(_, e, b)| *b == bar && e.voice != Some(2))
                                    .map(|(_, e, _)| e.x as f64)
                                    .collect();
                                let last = before_upper.checked_sub(1);
                                past(
                                    column(m, marking.at) + marking.kind.gap() * sp,
                                    last.and_then(|i| upper.get(i)).copied(),
                                    upper.get(before_upper).copied(),
                                    bars[bar].x1 as f64,
                                    sp,
                                )
                            }
                            _ => marking.past,
                        };
                        measures[bar].markings.push(RawMarking {
                            before,
                            before_upper,
                            at,
                            past,
                            ..marking.clone()
                        });
                    }
                }
                RawStaff { measures }
            })
            .collect();
        RawSystem { staves }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arb::arb_event;
    use crate::session::{ReadingEvent, SessionPitch, SignName};
    use crate::{RawClef, RawEvent, RawEventKind, RawHead, Session};
    use proptest::prelude::*;
    use transcribr_ir::{Rational, Score};

    const WIDTH: u32 = 100;

    fn xml(score: &Score) -> String {
        let verified = transcribr_musicxml::write_verified(score);
        assert!(!verified.fell_back_to_skeleton);
        verified.musicxml
    }

    fn quarter(x: u32) -> RawEvent {
        RawEvent {
            kind: RawEventKind::Notes(vec![RawHead::plain(4)]),
            durations: vec![(Rational::QUARTER, 0.0)],
            tuplet: None,
            voice: None,
            x,
        }
    }

    /// One staff of bars `WIDTH` pixels wide, the first in treble clef,
    /// C major and 4/4, holding `quarters[i]` quarters each.
    fn page(quarters: &[usize]) -> Vec<RawPage> {
        let measures = quarters
            .iter()
            .enumerate()
            .map(|(i, &n)| {
                let x0 = i as u32 * WIDTH;
                RawMeasure {
                    bounds: Some(Bounds {
                        x0,
                        y0: 40,
                        x1: x0 + WIDTH - 1,
                        y1: 80,
                    }),
                    clef: (i == 0).then_some(RawClef::Treble),
                    key: (i == 0).then_some(0),
                    time: (i == 0).then_some((4, 4)),
                    events: (0..n).map(|j| quarter(x0 + 5 + 10 * j as u32)).collect(),
                    ..RawMeasure::default()
                }
            })
            .collect();
        vec![RawPage {
            systems: vec![RawSystem {
                staves: vec![RawStaff { measures }],
            }],
        }]
    }

    fn session(structure: &Structure, pages: &[RawPage]) -> Session {
        Session::from_pages(&structure.apply(pages))
    }

    #[test]
    fn the_bars_are_read_off_the_recognized_pages() {
        let mut pages = page(&[4, 4]);
        pages[0].systems[0].staves[0].measures[1].uncertain = true;
        let structure = Structure::of(&pages);
        let system = &structure.systems[0];
        assert_eq!((system.page, system.system), (0, 0));
        assert_eq!(system.staves, vec![(40, 80)]);
        let bars = &system.bars;
        assert_eq!((bars[1].x0, bars[1].x1), (100, 199));
        assert_eq!(bars[0].time, Some((4, 4)));
        assert_eq!(bars[0].keys, vec![Some(0)]);
        assert_eq!((bars[1].time, bars[1].keys.clone()), (None, vec![None]));
        assert_eq!(bars[1].flags, vec![Flag::UncertainBarline]);
        assert_eq!(structure.bar_count(), 2);

        // Applied, the bars count as checked.
        let checked = session(&structure, &pages);
        assert!(checked.parts[0].measures[1].flags.is_empty());
    }

    #[test]
    fn removing_a_barline_joins_two_bars() {
        // A stem read as a barline split a bar of four quarters in two.
        let pages = page(&[2, 2]);
        let before = Session::from_pages(&pages);
        assert_eq!(before.flagged().len(), 2);

        let mut structure = Structure::of(&pages);
        let bars = &mut structure.systems[0].bars;
        bars[0].x1 = bars[1].x1;
        bars.remove(1);
        let after = session(&structure, &pages);
        assert_eq!(after.parts[0].measures.len(), 1);
        assert!(after.flagged().is_empty());
        assert_eq!(
            xml(&after.score()).matches("<type>quarter</type>").count(),
            4
        );
    }

    #[test]
    fn adding_a_barline_splits_a_bar() {
        // A missed barline left eight quarters in one 4/4 bar.
        let mut pages = page(&[0]);
        pages[0].systems[0].staves[0].measures[0].bounds = Some(Bounds {
            x0: 0,
            y0: 40,
            x1: 199,
            y1: 80,
        });
        pages[0].systems[0].staves[0].measures[0].events =
            (0..8).map(|j| quarter(5 + 20 * j)).collect();
        assert_eq!(Session::from_pages(&pages).flagged().len(), 1);

        let mut structure = Structure::of(&pages);
        let bars = &mut structure.systems[0].bars;
        let mut second = bars[0].clone();
        (second.x0, second.time, second.keys) = (85, None, vec![None]);
        bars[0].x1 = 84;
        bars.push(second);
        let after = session(&structure, &pages);
        assert_eq!(after.parts[0].measures.len(), 2);
        assert!(after.flagged().is_empty());
        let location = after.parts[0].measures[1].location.unwrap();
        assert_eq!((location.bounds.x0, location.bounds.x1), (85, 199));
    }

    #[test]
    fn time_and_key_changes_reach_the_rhythm_and_the_score() {
        // The second bar's 3/4 wasn't read, so its three quarters were
        // padded out to 4/4.
        let pages = page(&[4, 3]);
        assert_eq!(Session::from_pages(&pages).flagged(), vec![(0, 1)]);

        let mut structure = Structure::of(&pages);
        structure.systems[0].bars[1].time = Some((3, 4));
        structure.systems[0].bars[1].keys = vec![Some(-2)];
        let after = session(&structure, &pages);
        assert!(after.flagged().is_empty());
        // The window finds a measure's bar by these.
        let bounds = after.parts[0].measures[1].location.unwrap().bounds;
        let system = &structure.systems[0];
        assert_eq!(
            (bounds.x0, bounds.y0),
            (system.bars[1].x0, system.staves[0].0)
        );
        let xml = xml(&after.score());
        let second = &xml[xml.find("<measure number=\"2\"").unwrap()..];
        assert!(second.contains("<beats>3</beats>"), "{xml}");
        assert!(second.contains("<fifths>-2</fifths>"), "{xml}");
    }

    #[test]
    fn barlines_and_rest_counts_reach_the_score() {
        let mut pages = page(&[4, 0, 4]);
        pages[0].systems[0].staves[0].measures[1].multi_rest = Some(4);
        let mut structure = Structure::of(&pages);
        assert_eq!(structure.bar_count(), 6);

        let bars = &mut structure.systems[0].bars;
        bars[0].structure.double_bar = true;
        bars[1].multi_rest = Some(8);
        bars[1].structure.repeat_end = true;
        bars[2].structure.repeat_start = true;
        bars[2].structure.final_bar = true;
        assert_eq!(structure.bar_count(), 10);
        let score = session(&structure, &pages).score();
        assert_eq!(score.measure_count(), 10);
        let xml: String = xml(&score).lines().map(str::trim).collect();
        assert!(xml.contains("<multiple-rest>8</multiple-rest>"));
        let measure = |n: usize| {
            let start = xml.find(&format!("<measure number=\"{n}\"")).unwrap();
            let end = start + xml[start..].find("</measure>").unwrap();
            xml[start..end].to_string()
        };
        assert!(measure(1).contains("light-light"), "{xml}");
        // The rest's end repeat closes the last of its eight bars.
        assert!(!measure(2).contains("backward"), "{xml}");
        assert!(
            measure(9).contains("<repeat direction=\"backward\"/>"),
            "{xml}"
        );
        assert!(
            measure(10).contains("<repeat direction=\"forward\"/>"),
            "{xml}"
        );
        assert!(measure(10).contains("light-heavy"), "{xml}");
    }

    #[test]
    fn chords_stay_with_their_notes_when_bars_change() {
        // Bar 2's chord is before its second note; bar 1 has one at its
        // start.
        let mut pages = page(&[2, 2, 4]);
        let chord = |text: &str, before, at| RawChord {
            text: text.into(),
            before,
            before_upper: before,
            at,
        };
        let measures = &mut pages[0].systems[0].staves[0].measures;
        measures[0].chords = vec![chord("C7", 0, 0.0)];
        measures[1].chords = vec![chord("F7", 1, 0.2)];
        let mut structure = Structure::of(&pages);

        // Joined, the F7 is before the joined bar's fourth note.
        let bars = &mut structure.systems[0].bars;
        bars[0].x1 = bars[1].x1;
        bars.remove(1);
        let joined = structure.apply(&pages);
        let first = &joined[0].systems[0].staves[0].measures[0];
        let placed: Vec<(&str, usize)> = first
            .chords
            .iter()
            .map(|c| (c.text.as_str(), c.before))
            .collect();
        assert_eq!(placed, vec![("C7", 0), ("F7", 3)]);
        assert!(first.chords[1].at > 0.5 && first.chords[1].at < 1.0);
        xml(&Session::from_pages(&joined).score());

        // Split before the F7's note, it starts the second bar.
        let bars = &mut structure.systems[0].bars;
        let mut second = bars[0].clone();
        // (Bar 2's notes are at columns 105 and 115.)
        (second.x0, second.time, second.keys) = (110, None, vec![None]);
        bars[0].x1 = 109;
        bars.insert(1, second);
        let split = structure.apply(&pages);
        let measures = &split[0].systems[0].staves[0].measures;
        assert_eq!(measures[0].events.len(), 3);
        assert_eq!(measures[1].chords[0].text, "F7");
        assert_eq!(measures[1].chords[0].before, 0);
    }

    #[test]
    fn a_clef_set_by_hand_holds_until_the_next_change() {
        let mut pages = page(&[4, 4]);
        let line = pages[0].systems[0].clone();
        pages[0].systems.push(line);
        let mut structure = Structure::of(&pages);
        let clefs: Vec<_> = structure
            .systems
            .iter()
            .flat_map(|s| &s.bars)
            .map(|b| b.clefs.clone())
            .collect();
        // Read at the start, and not again where it doesn't change.
        assert_eq!(
            clefs,
            [
                vec![Some(RawClef::Treble)],
                vec![None],
                vec![None],
                vec![None]
            ]
        );

        structure.systems[0].bars[0].clefs = vec![Some(RawClef::Bass)];
        let clef = |s: &Session, m: usize| s.parts[0].measures[m].attributes.clef.map(|c| c.sign);
        let bass = session(&structure, &pages);
        assert_eq!(clef(&bass, 0), Some(SignName::F));
        // The second line's treble clef was read, but the person said bass.
        assert_eq!(clef(&bass, 2), None);

        structure.systems[1].bars[1].clefs = vec![Some(RawClef::Treble)];
        assert_eq!(clef(&session(&structure, &pages), 3), Some(SignName::G));

        // Bars saved before clefs could be set keep the clefs read.
        for bar in structure.systems.iter_mut().flat_map(|s| &mut s.bars) {
            bar.clefs.clear();
        }
        let mut filled = structure.clone();
        filled.read_clefs(&pages);
        assert_eq!(filled, Structure::of(&pages));
        let read = session(&structure, &pages);
        assert_eq!(clef(&read, 0), Some(SignName::G));
        assert!(read.parts[0]
            .measures
            .iter()
            .skip(1)
            .all(|m| m.attributes.clef.is_none()));
    }

    #[test]
    fn links_outlive_a_correction_elsewhere() {
        let pages = page(&[4, 4, 4, 3]);
        let mut first = Session::from_pages(&pages);
        first.link(0, 2, 0).unwrap();
        // The last bar is 3/4, and the first two become one bar of 8/4:
        // bar 3 (now the second) still follows bar 1.
        let mut structure = Structure::of(&pages);
        structure.systems[0].bars[3].time = Some((3, 4));
        let mut second = session(&structure, &pages);
        second.keep_choices(&first);
        assert_eq!(second.parts[0].measures[2].same_as, Some(0));

        let bars = &mut structure.systems[0].bars;
        bars[0].x1 = bars[1].x1;
        bars.remove(1);
        bars[0].time = Some((8, 4));
        let mut third = session(&structure, &pages);
        third.keep_choices(&second);
        // Its source is gone: no link.
        assert_eq!(third.parts[0].measures[1].same_as, None);
    }

    /// A bar's multi-bar rest count and time change, then each staff's
    /// events in each bar, and the key.
    type CleanSystem = (
        Vec<(Option<u32>, Option<(u32, u32)>)>,
        Vec<Vec<Vec<RawEvent>>>,
        i8,
    );

    #[test]
    fn a_missed_line_drawn_in_gets_bars_to_write() {
        // Two lines, the second recognized lower on the page.
        let mut pages = page(&[4, 4]);
        let mut second = pages[0].systems[0].clone();
        for m in &mut second.staves[0].measures {
            m.bounds = m.bounds.map(|b| Bounds {
                y0: 240,
                y1: 280,
                ..b
            });
            (m.clef, m.key, m.time) = (Some(RawClef::Treble), Some(0), None);
        }
        pages[0].systems.push(second);
        let mut structure = Structure::of(&pages);

        // The line between them was missed: drawn in, then split in two.
        let bar = |x0, x1| Bar {
            x0,
            x1,
            time: None,
            keys: vec![None],
            clefs: Vec::new(),
            multi_rest: None,
            structure: RawStructure::default(),
            flags: Vec::new(),
        };
        structure.systems.insert(
            1,
            SystemBars {
                page: 0,
                system: 0,
                added: true,
                staves: vec![(140, 180)],
                bars: vec![bar(0, 119), bar(120, 199)],
            },
        );
        assert_eq!(structure.bar_count(), 6);
        let session = session(&structure, &pages);
        let measures = &session.parts[0].measures;
        assert_eq!(measures.len(), 6);
        let tops: Vec<u32> = measures
            .iter()
            .map(|m| m.location.unwrap().bounds.y0)
            .collect();
        assert_eq!(tops, vec![40, 40, 140, 140, 240, 240]);
        assert!(measures[2].new_system && measures[4].new_system);
        assert_eq!(
            session.flagged(),
            vec![(0, 2), (0, 3)],
            "its bars are to be written"
        );
        assert!(measures[2].flags.contains(&Flag::NothingRecognized));
        xml(&session.score());

        // Without it, the page is as recognized.
        structure.systems.remove(1);
        assert_eq!(structure.apply(&pages)[0].systems.len(), 2);
        assert_eq!(
            xml(&Session::from_pages(&structure.apply(&pages)).score()),
            xml(&Session::from_pages(&pages).score())
        );
    }

    #[test]
    fn choices_outlive_a_correction_elsewhere() {
        let pages = page(&[4, 3]);
        let mut first = Session::from_pages(&pages);
        first.choose(0, 0, 0).unwrap();
        let reading = first.parts[0].measures[1].readings[0].clone();

        // Bar 2 is 3/4: bar 1 keeps its choice; bar 2's readings change.
        first.parts[0].measures[1].reviewed = true;
        let mut structure = Structure::of(&pages);
        structure.systems[0].bars[1].time = Some((3, 4));
        let mut second = session(&structure, &pages);
        second.keep_choices(&first);
        assert!(second.parts[0].measures[0].reviewed);
        assert!(!second.parts[0].measures[1].reviewed);
        assert_ne!(second.parts[0].measures[1].readings[0], reading);

        // A reading written by hand comes along.
        let mut hand = second.parts[0].measures[0].readings[0].clone();
        hand.voices[0].events.swap(0, 1);
        let index = second.edit(0, 0, hand.clone()).unwrap();
        let mut third = session(&structure, &pages);
        third.keep_choices(&second);
        assert_eq!(third.parts[0].measures[0].chosen, index);
        assert!(third.parts[0].measures[0].reading().by_hand);
    }

    #[test]
    fn choices_outlive_a_change_of_a_line_s_height() {
        let pages = page(&[4, 4]);
        let mut first = Session::from_pages(&pages);
        first.choose(0, 0, 0).unwrap();
        first.link(0, 1, 0).unwrap();
        let mut structure = Structure::of(&pages);
        assert_eq!(structure.systems[0].staves, vec![(40, 80)]);
        structure.systems[0].staves = vec![(30, 95)];
        let mut second = session(&structure, &pages);
        second.keep_choices(&first);
        let measures = &second.parts[0].measures;
        assert_eq!(measures[0].location.unwrap().bounds.y1, 95);
        assert!(measures[0].reviewed && measures[1].reviewed);
        assert_eq!(measures[1].same_as, Some(0));

        // Somewhere else on the page, it isn't the same line.
        structure.systems[0].staves = vec![(140, 180)];
        let mut moved = session(&structure, &pages);
        moved.keep_choices(&first);
        assert!(!moved.parts[0].measures[0].reviewed);
    }

    #[test]
    fn choices_outlive_a_corrected_key() {
        // Bars on C5, F5, F5, B4, really in G major: the key was missed.
        let mut pages = page(&[4, 4]);
        for measure in &mut pages[0].systems[0].staves[0].measures {
            for (event, position) in measure.events.iter_mut().zip([5, 8, 8, 4]) {
                event.kind = RawEventKind::Notes(vec![RawHead::plain(position)]);
            }
        }
        let mut first = Session::from_pages(&pages);
        first.choose(0, 0, 0).unwrap();
        // Bar 2 by hand: a natural-looking F, then a B flat before a B on
        // the same line, which that accidental holds for.
        let alters = |s: &Session, m: usize| -> Vec<i8> {
            let events = &s.parts[0].measures[m].reading().voices[0].events;
            let pitch = |e: &ReadingEvent| match e {
                ReadingEvent::Notes { pitches, .. } => pitches[0].alter,
                ReadingEvent::Rest { .. } => panic!("a rest"),
            };
            events.iter().map(pitch).collect()
        };
        let mut hand = first.parts[0].measures[1].readings[0].clone();
        let flat = SessionPitch {
            alter: -1,
            ..match &hand.voices[0].events[3] {
                ReadingEvent::Notes { pitches, .. } => pitches[0],
                ReadingEvent::Rest { .. } => panic!("a rest"),
            }
        };
        for (i, event) in hand.voices[0].events.iter_mut().enumerate().skip(2) {
            if let ReadingEvent::Notes { pitches, .. } = event {
                pitches[0] = flat;
                assert!(i < 4);
            }
        }
        first.edit(0, 1, hand).unwrap();
        assert_eq!(alters(&first, 1), vec![0, 0, -1, -1]);

        let mut structure = Structure::of(&pages);
        structure.systems[0].bars[0].keys = vec![Some(1)];
        let mut second = session(&structure, &pages);
        second.keep_choices(&first);
        assert!(second.parts[0].measures.iter().all(|m| m.reviewed));
        assert_eq!(alters(&second, 0), vec![0, 1, 1, 0]);
        assert!(second.parts[0].measures[1].reading().by_hand);
        assert_eq!(alters(&second, 1), vec![0, 1, -1, -1]);
        xml(&second.score());

        // Changed back, they are as they were.
        let mut third = session(&Structure::of(&pages), &pages);
        third.keep_choices(&second);
        assert_eq!(alters(&third, 1), vec![0, 0, -1, -1]);
    }

    /// Recognized pages as they come from a clean scan: every staff of a
    /// system has the same bars, each event lies within its bar, clefs
    /// and keys are read at every system start and the time on the first
    /// bar, and a multi-bar rest is on every staff.
    fn clean_pages() -> impl Strategy<Value = Vec<RawPage>> {
        let system = (1usize..3, 1usize..5, -3i8..=3).prop_flat_map(|(staves, bars, key)| {
            let bar = (
                prop::option::weighted(0.15, 2u32..6),
                prop::option::weighted(0.15, prop_oneof![Just((3, 4)), Just((2, 2)), Just((6, 8))]),
            );
            let events = prop::collection::vec(arb_event(), 0..6);
            (
                prop::collection::vec(bar, bars),
                prop::collection::vec(prop::collection::vec(events, bars), staves),
                Just(key),
            )
        });
        prop::collection::vec(prop::collection::vec(system, 1..3), 1..3).prop_map(build_pages)
    }

    fn build_pages(pages: Vec<Vec<CleanSystem>>) -> Vec<RawPage> {
        let mut first = true;
        let mut built = Vec::new();
        for systems in pages {
            let mut page = RawPage::default();
            for (bars, staves, key) in systems {
                let mut system = RawSystem::default();
                for (k, events) in staves.into_iter().enumerate() {
                    let y0 = 100 * k as u32;
                    let measures = bars
                        .iter()
                        .zip(events)
                        .enumerate()
                        .map(|(i, (&(rest, time), events))| {
                            let x0 = i as u32 * WIDTH;
                            RawMeasure {
                                bounds: Some(Bounds {
                                    x0,
                                    y0,
                                    x1: x0 + WIDTH - 1,
                                    y1: y0 + 40,
                                }),
                                clef: (i == 0).then_some(RawClef::Treble),
                                key: (i == 0).then_some(key),
                                time: if first && i == 0 { Some((4, 4)) } else { time },
                                multi_rest: rest,
                                events: match rest {
                                    Some(_) => Vec::new(),
                                    None => events
                                        .into_iter()
                                        .enumerate()
                                        .map(|(j, e)| RawEvent {
                                            x: x0 + 10 * j as u32,
                                            ..e
                                        })
                                        .collect(),
                                },
                                ..RawMeasure::default()
                            }
                        })
                        .collect();
                    system.staves.push(RawStaff { measures });
                }
                first = false;
                page.systems.push(system);
            }
            built.push(page);
        }
        built
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(200))]

        /// The bars as recognized, applied unchanged, give the score
        /// recognition gave.
        #[test]
        fn the_bars_as_recognized_change_nothing(pages in clean_pages()) {
            let structure = Structure::of(&pages);
            let session = Session::from_pages(&structure.apply(&pages));
            prop_assert_eq!(xml(&session.score()), xml(&Session::from_pages(&pages).score()));
        }

        /// Whatever is done to the bars, the score verifies and has as
        /// many bars as the structure says.
        #[test]
        fn any_bars_make_a_score(
            pages in clean_pages(),
            edits in prop::collection::vec((0usize..64, 0usize..6, 0u32..12), 0..12),
        ) {
            let mut structure = Structure::of(&pages);
            for (target, edit, n) in edits {
                let systems = structure.systems.len();
                let bars = &mut structure.systems[target % systems].bars;
                let i = target / systems % bars.len();
                match edit {
                    // Join it to the next bar.
                    0 if i + 1 < bars.len() => {
                        bars[i].x1 = bars[i + 1].x1;
                        bars.remove(i + 1);
                    }
                    // Split it.
                    1 if bars[i].x1 > bars[i].x0 + 1 => {
                        let mut second = bars[i].clone();
                        second.x0 = bars[i].x0 + 1 + n % (bars[i].x1 - bars[i].x0);
                        bars[i].x1 = second.x0 - 1;
                        bars.insert(i + 1, second);
                    }
                    2 => bars[i].time = Some(((n % 7 + 1) as u8, [2, 4, 8][n as usize % 3])),
                    // Draw in a line after it, of up to three bars.
                    5 => {
                        let page = structure.systems[target % systems].page;
                        let width = WIDTH * 3 / (n % 3 + 1);
                        let bars = (0..n % 3 + 1)
                            .map(|b| Bar {
                                x0: b * width,
                                x1: b * width + width - 1,
                                time: None,
                                keys: Vec::new(),
                                clefs: Vec::new(),
                                multi_rest: None,
                                structure: RawStructure::default(),
                                flags: Vec::new(),
                            })
                            .collect();
                        let line = SystemBars {
                            page,
                            system: 0,
                            added: true,
                            staves: vec![(500, 540)],
                            bars,
                        };
                        structure.systems.insert(target % systems + 1, line);
                    }
                    3 => bars[i].multi_rest = Some(n),
                    _ => {
                        let structure = &mut bars[i].structure;
                        structure.repeat_start = n % 2 == 0;
                        structure.repeat_end = n % 3 == 0;
                        structure.double_bar = n % 4 == 1;
                        structure.final_bar = n % 5 == 2;
                    }
                }
            }
            let score = Session::from_pages(&structure.apply(&pages)).score();
            xml(&score);
            prop_assert_eq!(score.measure_count() as u32, structure.bar_count());
        }
    }
}

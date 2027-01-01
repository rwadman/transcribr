//! The bars of recognized pages, as a person checks them before the
//! notes: where each bar is, its barlines, where the time and key change,
//! and how many bars a multi-bar rest stands for. Recognition gives the
//! first version ([`Structure::of`]); corrections are made to it and then
//! applied to the recognized pages ([`Structure::apply`]), which divides
//! each staff's notes among the corrected bars by where they are on the
//! page. Bars that aren't where recognition had them are worth reading
//! again ([`Structure::to_reread`]); what that finds ([`Reread`]) takes the
//! place of the notes divided so ([`Structure::apply_with`]). The session is
//! built from the result as usual: nothing here looks at the page itself.

use serde::{Deserialize, Serialize};
use transcribr_ir::Key;

use crate::session::{Bounds, Flag};
use crate::{
    consensus_time, known_parts, past, time_by_rhythm, RawChord, RawClef, RawEvent, RawMarking,
    RawMeasure, RawPage, RawStaff, RawStructure, RawSystem,
};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Structure {
    /// The systems whose bars could be placed on the page, in reading
    /// order.
    pub systems: Vec<SystemBars>,
    /// The systems recognized that a person took out, as they aren't
    /// music: each one's page and its index there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<(usize, usize)>,
    /// Who plays each part, by its number in [`SystemBars::parts`]: it
    /// follows the parts as staves are given to others. Empty in work saved
    /// before it was kept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub players: Vec<Player>,
}

/// What a part is called and played on, as in the session
/// ([`crate::SessionPart`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Player {
    pub name: Option<String>,
    pub instrument: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transposition: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub joined: bool,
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
    /// The part each staff belongs to, as in [`RawSystem::parts`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<usize>,
    /// Where each staff was recognized, once a person has put staves
    /// together or taken them apart: the system on its page and the staff
    /// in it, or `None` for one drawn in. Empty: they are those of
    /// `system`, in order. The bars' columns are those of `system`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Option<(usize, usize)>>,
    /// The columns, first and last, of bars taken out: what was read there
    /// goes with them, unless another bar has been put over it since.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dropped: Vec<(u32, u32)>,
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
    /// Its columns on each staff whose barlines a person set apart from the
    /// line's, on a page tilted or written by hand. Empty: on none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<Option<(u32, u32)>>,
    /// The time signature, where it changes (always on the first bar of
    /// the piece).
    pub time: Option<(u8, u8)>,
    /// Each part's key signature where it changes (always on the first
    /// bar of the piece), in sharps (positive) or flats (negative).
    pub keys: Vec<Option<i8>>,
    /// Each part's clef where it changes; on the first bar of the piece,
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

impl Bar {
    /// Its first and last column on staff `staff`.
    pub fn on(&self, staff: usize) -> (u32, u32) {
        let own = self.columns.get(staff).copied().flatten();
        own.unwrap_or((self.x0, self.x1))
    }
}

/// A bar of one staff as read again, once a person had said where it is.
/// It is known by its place: it counts for the bar that is exactly there,
/// and for none once that has moved.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reread {
    pub page: usize,
    /// The staff's top and bottom line, as in [`SystemBars::staves`].
    pub staff: (u32, u32),
    pub x0: u32,
    pub x1: u32,
    /// What was read there; no events if nothing was.
    pub measure: RawMeasure,
}

impl Reread {
    fn is_at(&self, line: &SystemBars, staff: usize, bar: &Bar) -> bool {
        self.page == line.page
            && Some(&self.staff) == line.staves.get(staff)
            && (self.x0, self.x1) == bar.on(staff)
    }

    /// Whether any music was read.
    fn has_music(&self) -> bool {
        !self.measure.events.is_empty() || self.measure.repeat.is_some()
    }
}

/// The bars of one line that are worth reading again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RereadLine {
    /// Its index in [`Structure::systems`].
    pub line: usize,
    /// (staff, bar), as they are indexed there.
    pub bars: Vec<(usize, usize)>,
}

impl Structure {
    /// The bars as recognized, with time and key changes where the
    /// session would make them. A system is left out if any of its
    /// measures has no place on the page.
    pub fn of(pages: &[RawPage]) -> Structure {
        let all: Vec<&RawSystem> = pages.iter().flat_map(|p| &p.systems).collect();
        let parts = all.iter().map(|s| s.part_count()).max().unwrap_or(0);
        // As in the session: each part starts in the first key read for
        // it anywhere, and the piece, if no time is read first, in the one
        // its rhythm tells, else 4/4.
        let guessed_time = time_by_rhythm(&all).map(|t| (t.beats(), t.beat_type()));
        let mut keys: Vec<Option<i8>> = (0..parts)
            .map(|part| {
                all.iter()
                    .filter_map(|s| s.staff_of(part))
                    .flat_map(|s| &s.measures)
                    .filter_map(|m| m.key)
                    .find(|&k| Key::new(k).is_ok())
            })
            .collect();
        // Likewise each part's clef, if one is read anywhere.
        let mut clefs: Vec<Option<RawClef>> = (0..parts)
            .map(|part| {
                all.iter()
                    .filter_map(|s| s.staff_of(part))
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
                        .map(|k| system.staff_of(k).and_then(|s| s.measures.get(position)))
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
                    if disputed || (first && guessed_time.is_some()) {
                        flag(Flag::DisputedTime);
                    }
                    let bar_time = if first {
                        Some(read.or(guessed_time).unwrap_or((4, 4)))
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
                        && raws.iter().enumerate().all(|(k, r)| {
                            system.leaves_out(k) || r.is_some_and(|r| r.multi_rest == count)
                        });
                    if present.iter().any(|r| r.count_uncertain)
                        || (present.iter().any(|r| r.multi_rest.is_some()) && !shared)
                    {
                        flag(Flag::MultiRestCount);
                    }

                    bars.push(Bar {
                        x0: column.x0,
                        x1: column.x1,
                        columns: Vec::new(),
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
                    parts: system.parts.clone(),
                    sources: Vec::new(),
                    dropped: Vec::new(),
                    bars,
                });
            }
        }
        Structure {
            systems,
            removed: Vec::new(),
            players: Vec::new(),
        }
    }

    /// `pages` without the systems taken out.
    pub fn without_removed(&self, pages: &[RawPage]) -> Vec<RawPage> {
        let mut pages = pages.to_vec();
        for (page, p) in pages.iter_mut().enumerate() {
            let mut index = 0..;
            p.systems
                .retain(|_| !index.next().is_some_and(|i| self.is_removed(page, i)));
        }
        pages
    }

    fn is_removed(&self, page: usize, system: usize) -> bool {
        self.removed.contains(&(page, system))
    }

    /// Whether any line here has staves of system `system` of page `page`.
    fn is_placed(&self, page: usize, system: usize) -> bool {
        let mut lines = self.systems.iter().filter(|l| l.page == page);
        lines.any(|l| (0..l.staves.len()).any(|k| l.source(k).is_some_and(|s| s.0 == system)))
    }

    /// `pages` with the bars of every system here as given: each staff's
    /// notes and rests divided among them by where they are across the
    /// page, and the bars' times, keys, rest counts and barlines in place
    /// of what was read. Every such bar counts as checked. Each page's
    /// systems come in the order given here, lines drawn in by hand among
    /// them; recognized systems not here, or given no bars, stay as they
    /// are, in their place, but for those taken out.
    pub fn apply(&self, pages: &[RawPage]) -> Vec<RawPage> {
        self.apply_with(pages, &[])
    }

    /// [`Structure::apply`], with the music of changed bars as in `reread`
    /// where they have been read again and anything was found.
    pub fn apply_with(&self, pages: &[RawPage], reread: &[Reread]) -> Vec<RawPage> {
        // Each part's key so far: every system starts by stating it, as
        // on the page.
        let mut keys: Vec<Option<i8>> = Vec::new();
        // Each part's clef so far.
        let mut clefs: Vec<Option<RawClef>> = Vec::new();
        // Each page's systems, with the recognized system each was.
        let mut placed: Vec<Vec<(Option<usize>, RawSystem)>> = vec![Vec::new(); pages.len()];
        for bars in &self.systems {
            let Some(page) = pages.get(bars.page) else {
                continue;
            };
            let Some(system) = bars.recognized(page) else {
                continue;
            };
            if !bars.bars.is_empty() {
                let cut = bars.cut(&system, reread, &mut keys, &mut clefs);
                let index = (!bars.added).then_some(bars.system);
                placed[bars.page].push((index, cut));
            } else if !bars.added {
                placed[bars.page].push((Some(bars.system), system));
            }
        }
        pages
            .iter()
            .zip(placed)
            .enumerate()
            .map(|(number, (page, mut placed))| {
                for (index, system) in page.systems.iter().enumerate() {
                    if !self.is_removed(number, index) && !self.is_placed(number, index) {
                        let at = placed
                            .iter()
                            .position(|(i, _)| i.is_some_and(|i| i > index))
                            .unwrap_or(placed.len());
                        placed.insert(at, (Some(index), system.clone()));
                    }
                }
                RawPage {
                    systems: placed.into_iter().map(|(_, s)| s).collect(),
                    heading: page.heading.clone(),
                }
            })
            .collect()
    }

    /// The bars to read again on the page, by line: those that aren't
    /// where one was recognized on `pages` ([`SystemBars::changed`]) and
    /// aren't in `reread` yet. A multi-bar rest has nothing to read. Pages
    /// in `exact` were read from the PDF's own glyphs, which looking at the
    /// image can't improve on: there, and on pages it doesn't cover, only
    /// lines and staves drawn in by hand are read.
    pub fn to_reread(
        &self,
        pages: &[RawPage],
        exact: &[bool],
        reread: &[Reread],
    ) -> Vec<RereadLine> {
        let mut lines = Vec::new();
        for (index, line) in self.systems.iter().enumerate() {
            let drawn = (0..line.staves.len()).any(|k| line.is_drawn(k));
            let seen = exact.get(line.page) == Some(&false);
            if !drawn && !seen {
                continue;
            }
            let system = match pages.get(line.page).and_then(|p| line.recognized(p)) {
                Some(system) => system,
                None if line.added => RawSystem::default(),
                None => continue,
            };
            let mut bars = Vec::new();
            for staff in (0..line.staves.len()).filter(|&k| seen || line.is_drawn(k)) {
                for (i, bar) in line.bars.iter().enumerate() {
                    if bar.multi_rest.is_none_or(|c| c < 2)
                        && line.changed(&system, staff, bar)
                        && !reread.iter().any(|r| r.is_at(line, staff, bar))
                    {
                        bars.push((staff, i));
                    }
                }
            }
            if !bars.is_empty() {
                lines.push(RereadLine { line: index, bars });
            }
        }
        lines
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

    /// Gives line `line`, drawn in by hand, the bars found there (`read`,
    /// with bounds) in place of its own, stating the time, keys and clefs
    /// that change in it. The line after it keeps the keys and clefs it
    /// had: each line shows its own. Its staves get the parts they look
    /// most like ([`Structure::match_parts`]). Returns whether there were
    /// any bars.
    pub fn fill_line(&mut self, line: usize, read: &RawSystem) -> bool {
        let empty = read.staves.iter().all(|s| s.measures.is_empty());
        if line >= self.systems.len() || empty {
            return false;
        }
        let looks: Vec<_> = read
            .staves
            .iter()
            .map(|s| s.measures.first().map_or((None, None), |m| (m.clef, m.key)))
            .collect();
        self.match_parts(line, &looks);
        let drawn = &self.systems[line];
        let page = drawn.page;
        let first = self.systems[..line].iter().all(|s| s.bars.is_empty());
        // The piece's first bar states what it starts in, if nothing is
        // read there: as it did before.
        let start = self.in_force(if first { line + 1 } else { line });
        let end = self.in_force(line + 1);

        let mut read = read.clone();
        read.parts = drawn.parts.clone();
        let placed: Vec<usize> = (0..read.staves.len()).map(|k| read.part_of(k)).collect();
        let unread = |m: Option<&RawMeasure>| m.is_none_or(|m| m.time.is_none());
        let no_time = read.staves.iter().all(|s| unread(s.measures.first()));
        for (k, staff) in read.staves.iter_mut().enumerate() {
            if let Some(m) = staff.measures.first_mut() {
                if no_time {
                    m.time = start.time.map(|(b, t)| (b as u32, t as u32));
                }
                m.key = m.key.filter(|&key| Key::new(key).is_ok());
                m.key = m.key.or(start.key(placed[k])).or(Some(0));
                m.clef = m.clef.or(start.clef(placed[k]));
            }
        }
        let found = Structure::of(&[RawPage {
            heading: Default::default(),
            systems: vec![read],
        }]);
        let Some(mut found) = found.systems.into_iter().next() else {
            return false;
        };
        found.page = page;
        found.added = true;
        // Nothing is read for the parts that have no staff there.
        let bar = &mut found.bars[0];
        for k in (0..bar.keys.len()).filter(|k| !placed.contains(k)) {
            bar.keys[k] = start.key(k);
            bar.clefs[k] = start.clef(k);
        }
        if !first {
            let bar = &mut found.bars[0];
            bar.time = bar.time.filter(|&t| t != start.time.unwrap_or((4, 4)));
            for (k, key) in bar.keys.iter_mut().enumerate() {
                *key = key.filter(|&key| key != start.key(k).unwrap_or(0));
            }
            for (k, clef) in bar.clefs.iter_mut().enumerate() {
                *clef = clef.filter(|&clef| Some(clef) != start.clef(k));
            }
        }
        self.systems[line] = found;

        let now = self.in_force(line + 1);
        let mut after = self.systems[line + 1..].iter_mut();
        if let Some(next) = after.find_map(|s| s.bars.first_mut()) {
            for (k, key) in next.keys.iter_mut().enumerate() {
                if now.key(k) != end.key(k) {
                    *key = key.or(end.key(k));
                }
            }
            for (k, clef) in next.clefs.iter_mut().enumerate() {
                if now.clef(k) != end.clef(k) {
                    *clef = clef.or(end.clef(k));
                }
            }
        }
        true
    }

    /// Gives the staves of line `line`, which start in the clefs and keys
    /// `looks`, the parts of the piece they are most likely to be, in
    /// order. The parts it has now are those of a line near it: they are
    /// preferred. Staves there are no parts for get new ones, each after
    /// that of the staff over it.
    pub fn match_parts(&mut self, line: usize, looks: &[(Option<RawClef>, Option<i8>)]) {
        let near = self.systems[line].parts.clone();
        let others = self.systems.iter().enumerate().filter(|(i, _)| *i != line);
        let count = others
            .flat_map(|(_, s)| (0..s.staves.len()).map(|k| s.part_of(k) + 1))
            .chain(near.iter().map(|p| p + 1))
            .max()
            .unwrap_or(0);
        let force = self.in_force(if line == 0 { 2 } else { line });
        let cost = |staff: usize, part: usize| {
            let (clef, key) = looks[staff];
            let differ = |known: bool, same: bool| if known && !same { 2 } else { 0 };
            differ(
                clef.is_some() && force.clef(part).is_some(),
                clef == force.clef(part),
            ) + differ(
                key.is_some() && force.key(part).is_some(),
                key == force.key(part),
            ) + (!near.is_empty() && !near.contains(&part)) as u32
        };
        let mut parts: Vec<usize> = Vec::new();
        let matched = in_order(looks.len(), count, cost);
        for (staff, part) in matched.iter().enumerate() {
            let new = matched[..staff].iter().filter(|p| p.is_none()).count();
            match part {
                Some(part) => parts.push(part + new),
                None => {
                    let at = parts.last().map_or(0, |p| p + 1);
                    self.insert_part(line, at, looks[staff]);
                    parts.push(at);
                }
            }
        }
        if near.is_empty() && parts.iter().copied().eq(0..parts.len()) {
            parts.clear();
        }
        self.systems[line].parts = parts;
    }

    /// Makes room for a new part `at`, which starts in this clef and key,
    /// on all lines but `line`.
    fn insert_part(&mut self, line: usize, at: usize, (clef, key): (Option<RawClef>, Option<i8>)) {
        let mut first = true;
        for (i, system) in self.systems.iter_mut().enumerate() {
            if i != line {
                let parts = (0..system.staves.len()).map(|k| system.part_of(k));
                let moved: Vec<usize> = parts.map(|p| p + (p >= at) as usize).collect();
                if !system.parts.is_empty() || !moved.iter().copied().eq(0..moved.len()) {
                    system.parts = moved;
                }
            }
            for bar in &mut system.bars {
                if bar.keys.len() >= at {
                    bar.keys.insert(at, key.or(Some(0)).filter(|_| first));
                }
                if !bar.clefs.is_empty() && bar.clefs.len() >= at {
                    bar.clefs.insert(at, clef.filter(|_| first));
                }
                first = false;
            }
        }
    }

    /// The time, keys and clefs in force after the first `lines` lines.
    fn in_force(&self, lines: usize) -> InForce {
        let mut now = InForce::default();
        for bar in self.systems.iter().take(lines).flat_map(|s| &s.bars) {
            now.time = bar.time.or(now.time);
            now.keys.resize(now.keys.len().max(bar.keys.len()), None);
            for (key, change) in now.keys.iter_mut().zip(&bar.keys) {
                *key = change.or(*key);
            }
            now.clefs.resize(now.clefs.len().max(bar.clefs.len()), None);
            for (clef, change) in now.clefs.iter_mut().zip(&bar.clefs) {
                *clef = change.or(*clef);
            }
        }
        now
    }

    /// Leaves out the parts that no staff belongs to, here or in the
    /// systems of `pages` that aren't here, and numbers the rest anew. The
    /// systems recognized get the parts these bars say. Returns the numbers
    /// the parts left had.
    pub fn drop_unused_parts(&mut self, pages: &mut [RawPage]) -> Vec<usize> {
        for line in &self.systems {
            let Some(page) = pages.get_mut(line.page) else {
                continue;
            };
            if line.sources.is_empty() {
                let system = page.systems.get_mut(line.system).filter(|_| !line.added);
                if let Some(system) = system {
                    system.parts.clone_from(&line.parts);
                }
                continue;
            }
            for k in 0..line.staves.len() {
                let Some((system, staff)) = line.source(k) else {
                    continue;
                };
                if let Some(system) = page.systems.get_mut(system) {
                    let mut parts: Vec<usize> = (0..system.staves.len())
                        .map(|k| system.part_of(k))
                        .collect();
                    if let Some(part) = parts.get_mut(staff) {
                        *part = line.part_of(k);
                        system.parts = parts;
                    }
                }
            }
        }
        let lines = self.systems.iter();
        let mut used: Vec<usize> = lines
            .flat_map(|s| (0..s.staves.len()).map(|k| s.part_of(k)))
            .collect();
        for (page, p) in pages.iter().enumerate() {
            for (index, system) in p.systems.iter().enumerate() {
                if !self.is_removed(page, index) && !self.is_placed(page, index) {
                    used.extend((0..system.staves.len()).map(|k| system.part_of(k)));
                }
            }
        }
        used.sort_unstable();
        used.dedup();
        let mut bars = self.systems.iter().flat_map(|s| &s.bars);
        let fit = bars.all(|b| b.keys.len().max(b.clefs.len()) <= used.len());
        if fit && used.iter().copied().eq(0..used.len()) {
            return used;
        }
        let now = |part: usize| used.binary_search(&part).unwrap_or(part);
        for system in pages.iter_mut().flat_map(|p| &mut p.systems) {
            system.parts = (0..system.staves.len())
                .map(|k| now(system.part_of(k)))
                .collect();
        }
        for line in &mut self.systems {
            line.parts = (0..line.staves.len())
                .map(|k| now(line.part_of(k)))
                .collect();
            for bar in &mut line.bars {
                let keys = used.iter().map(|&p| bar.keys.get(p).copied().flatten());
                bar.keys = keys.collect();
                if !bar.clefs.is_empty() {
                    let clefs = used.iter().map(|&p| bar.clefs.get(p).copied().flatten());
                    bar.clefs = clefs.collect();
                }
            }
        }
        used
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

/// The time and each part's key and clef at some point of the piece.
#[derive(Default)]
struct InForce {
    time: Option<(u8, u8)>,
    keys: Vec<Option<i8>>,
    clefs: Vec<Option<RawClef>>,
}

impl InForce {
    fn key(&self, part: usize) -> Option<i8> {
        self.keys.get(part).copied().flatten()
    }

    fn clef(&self, part: usize) -> Option<RawClef> {
        self.clefs.get(part).copied().flatten()
    }
}

/// The matching of `staves` staves to `parts` parts, both in order, with
/// the least `cost(staff, part)`. As few staves as can be get none.
fn in_order(staves: usize, parts: usize, cost: impl Fn(usize, usize) -> u32) -> Vec<Option<usize>> {
    const NONE: u32 = 1000;
    // best[i][j]: the least cost of the staves from i on in the parts from
    // j on.
    let mut best = vec![vec![0; parts + 1]; staves + 1];
    for i in (0..staves).rev() {
        best[i][parts] = best[i + 1][parts] + NONE;
        for j in (0..parts).rev() {
            best[i][j] = (cost(i, j) + best[i + 1][j + 1])
                .min(best[i][j + 1])
                .min(NONE + best[i + 1][j]);
        }
    }
    let mut j = 0;
    (0..staves)
        .map(|i| {
            while j < parts {
                if best[i][j] == cost(i, j) + best[i + 1][j + 1] {
                    j += 1;
                    return Some(j - 1);
                }
                if best[i][j] == NONE + best[i + 1][j] {
                    return None;
                }
                j += 1;
            }
            None
        })
        .collect()
}

impl SystemBars {
    /// Where staff `staff` was recognized: the system on its page and the
    /// staff in it. `None` if it was drawn in by hand.
    pub fn source(&self, staff: usize) -> Option<(usize, usize)> {
        if self.sources.len() == self.staves.len() {
            return self.sources.get(staff).copied().flatten();
        }
        (!self.added).then_some((self.system, staff))
    }

    /// Whether staff `staff` was drawn in by hand.
    fn is_drawn(&self, staff: usize) -> bool {
        self.source(staff).is_none()
    }

    /// Its staves as recognized on `page`, those drawn in being empty.
    /// `None` if it was recognized but isn't there.
    fn recognized(&self, page: &RawPage) -> Option<RawSystem> {
        if self.sources.is_empty() && !self.added {
            return page.systems.get(self.system).cloned();
        }
        let staff = |k| {
            let (system, staff) = self.source(k)?;
            page.systems.get(system)?.staves.get(staff).cloned()
        };
        Some(RawSystem {
            staves: (0..self.staves.len())
                .map(|k| staff(k).unwrap_or_default())
                .collect(),
            parts: self.parts.clone(),
        })
    }
    /// The part of staff `staff`.
    pub fn part_of(&self, staff: usize) -> usize {
        known_parts(&self.parts, self.staves.len()).map_or(staff, |p| p[staff])
    }

    /// Whether `bar` of staff `staff` isn't as recognized in `system`, so
    /// that its notes may not have been read, or not rightly: the line was
    /// drawn in or its staff's height corrected, no bar was recognized
    /// between these columns, or one was but as a multi-bar rest.
    fn changed(&self, system: &RawSystem, staff: usize, bar: &Bar) -> bool {
        if self.is_drawn(staff) {
            return true;
        }
        let Some(own) = system.staves.get(staff) else {
            return false;
        };
        let Some(read) = own.measures.iter().find_map(|m| m.bounds) else {
            return false;
        };
        if self.staves.get(staff) != Some(&(read.y0, read.y1)) {
            return true;
        }
        let here = |k: usize, m: &RawMeasure| m.bounds.is_some_and(|b| (b.x0, b.x1) == bar.on(k));
        match own.measures.iter().find(|m| here(staff, m)) {
            Some(m) => m.multi_rest.is_some_and(|c| c >= 2),
            // Its barlines were moved on this staff alone.
            None if bar.columns.get(staff).is_some_and(Option::is_some) => true,
            // A staff can lack a bar that others of its line have.
            None => !system
                .staves
                .iter()
                .enumerate()
                .any(|(k, s)| s.measures.iter().any(|m| here(k, m))),
        }
    }

    /// `system` with these bars, keeping `keys` and `clefs` (each part's
    /// key and clef so far) up to date. Its staves are the parts these bars
    /// say they are.
    fn cut(
        &self,
        system: &RawSystem,
        reread: &[Reread],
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
        // The part of each staff.
        let placed: Vec<usize> = match known_parts(&self.parts, count) {
            Some(parts) => parts.to_vec(),
            None => (0..count).collect(),
        };
        let stated = bars.iter().map(|b| b.keys.len().max(b.clefs.len())).max();
        let parts = placed.iter().map(|p| p + 1).max().max(stated).unwrap_or(0);
        keys.resize(keys.len().max(parts), None);
        clefs.resize(clefs.len().max(parts), None);
        // A line saved before clefs could be set keeps the clefs read.
        let as_read = self.bars.iter().all(|b| b.clefs.is_empty());
        // Each bar's clef per part: where it changes, and at the start
        // of the line, as on the page.
        let bar_clefs: Vec<Vec<Option<RawClef>>> = bars
            .iter()
            .enumerate()
            .map(|(i, bar)| {
                (0..parts)
                    .map(|k| {
                        if as_read {
                            let staff = placed.iter().position(|&p| p == k);
                            let staff = staff.and_then(|s| system.staves.get(s));
                            let first = staff.and_then(|s| s.measures.first());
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
        // Each bar's key per part: where it changes, and at the start.
        let bar_keys: Vec<Vec<Option<i8>>> = bars
            .iter()
            .enumerate()
            .map(|(i, bar)| {
                (0..parts)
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
                let space = y1.saturating_sub(y0) as f64 / 4.0;
                // A staff put on this line from another one can have its
                // barlines a little beside the line's, on a tilted page or
                // one written by hand: its bars are still the same ones.
                let moved = self.source(k).is_some_and(|s| s.0 != self.system);
                let same_bar = |m: &RawMeasure| {
                    let b = m.bounds.filter(|_| moved)?;
                    bars.iter().position(|bar| {
                        let (x0, x1) = bar.on(k);
                        let shared = (b.x1.min(x1) + 1).saturating_sub(b.x0.max(x0));
                        let longest = (b.x1 + 1).saturating_sub(b.x0);
                        let longest = longest.max((x1 + 1).saturating_sub(x0));
                        shared as f64 >= 0.8 * longest as f64
                    })
                };
                // What isn't corrected here stays with a bar that still
                // starts where it did: a repeat sign ("%").
                let same_start = |i: usize| {
                    staff.measures.iter().find(|m| {
                        m.bounds.is_some_and(|b| b.x0 == bars[i].on(k).0) || same_bar(m) == Some(i)
                    })
                };
                // What was found reading each bar again, if it was.
                let again: Vec<Option<&Reread>> = bars
                    .iter()
                    .map(|bar| {
                        Some(bar)
                            .filter(|b| b.multi_rest.is_none_or(|c| c < 2))
                            .filter(|b| self.changed(system, k, b))
                            .and_then(|b| reread.iter().find(|r| r.is_at(self, k, b)))
                    })
                    .collect();
                // If that was nothing, the notes read before stay.
                let music: Vec<Option<&RawMeasure>> = again
                    .iter()
                    .map(|r| r.filter(|r| r.has_music()).map(|r| &r.measure))
                    .collect();
                let mut measures: Vec<RawMeasure> = bars
                    .iter()
                    .enumerate()
                    .map(|(i, bar)| RawMeasure {
                        multi_rest: bar.multi_rest.filter(|&c| c >= 2),
                        bounds: Some(Bounds {
                            x0: bar.on(k).0,
                            y0,
                            x1: bar.on(k).1,
                            y1,
                        }),
                        clef: bar_clefs[i][placed[k]],
                        key: bar_keys[i][placed[k]],
                        time: bar.time.map(|(b, t)| (b as u32, t as u32)),
                        structure: bar.structure.clone(),
                        repeat: music[i]
                            .and_then(|m| m.repeat)
                            .or_else(|| same_start(i).and_then(|m| m.repeat)),
                        events: music[i].map(|m| m.events.clone()).unwrap_or_default(),
                        // A recognized line keeps the chords and markings
                        // it has, which may have been read exactly.
                        chords: again[i]
                            .filter(|_| self.is_drawn(k))
                            .map(|r| r.measure.chords.clone())
                            .unwrap_or_default(),
                        markings: again[i]
                            .filter(|_| self.is_drawn(k))
                            .map(|r| r.measure.markings.clone())
                            .unwrap_or_default(),
                        unread: self.is_drawn(k) && music[i].is_none(),
                        ..RawMeasure::default()
                    })
                    .collect();

                // The last bar starting at or before a column; anything
                // before the first bar goes into the first.
                let bar_at = |x: u32| bars.iter().rposition(|b| b.on(k).0 <= x).unwrap_or(0);
                // Where a bar was taken out.
                let gone = |x: u32| {
                    let within = |(x0, x1): (u32, u32)| (x0..=x1).contains(&x);
                    self.dropped.iter().any(|&d| within(d)) && !bars.iter().any(|b| within(b.on(k)))
                };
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
                    .filter_map(|(at, e)| {
                        let bar = same_bar(&staff.measures[at.0])
                            .or_else(|| (!gone(e.x)).then(|| bar_at(e.x)))?;
                        Some((at, e, bar))
                    })
                    .collect();
                for &(_, event, bar) in &events {
                    // A multi-bar rest has no notes.
                    if measures[bar].multi_rest.is_none() && music[bar].is_none() {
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
                // Those of a bar taken out go nowhere.
                type Placed = Option<(usize, usize, usize, f64)>;
                let place = |m: usize, before: usize, at: f64| -> Placed {
                    let column = column(m, at);
                    if gone(column.round() as u32) && same_bar(&staff.measures[m]).is_none() {
                        return None;
                    }
                    let bar = events
                        .iter()
                        .find(|(at, _, _)| *at == (m, before))
                        .map(|e| e.2)
                        .or_else(|| same_bar(&staff.measures[m]))
                        .unwrap_or_else(|| bar_at(column.round() as u32));
                    let earlier: Vec<&RawEvent> = match music[bar] {
                        // Among the events read again, by its column, as
                        // when it was first placed.
                        Some(read) => read
                            .events
                            .iter()
                            .filter(|e| (e.x as f64) < column + 0.3 * space)
                            .collect(),
                        None => events
                            .iter()
                            .filter(|(at, _, b)| *b == bar && *at < (m, before))
                            .map(|e| e.1)
                            .filter(|_| bars[bar].multi_rest.is_none_or(|c| c < 2))
                            .collect(),
                    };
                    let upper = earlier.iter().filter(|e| e.voice != Some(2)).count();
                    let (x0, x1) = bars[bar].on(k);
                    let width = (x1.saturating_sub(x0)).max(1) as f64;
                    let across = ((column - x0 as f64) / width).clamp(0.0, 1.0);
                    Some((bar, earlier.len(), upper, across))
                };
                for (m, measure) in staff.measures.iter().enumerate() {
                    for chord in &measure.chords {
                        let Some((bar, before, before_upper, at)) =
                            place(m, chord.before, chord.at)
                        else {
                            continue;
                        };
                        measures[bar].chords.push(RawChord {
                            before,
                            before_upper,
                            at,
                            ..chord.clone()
                        });
                    }
                    for marking in &measure.markings {
                        let Some((bar, before, before_upper, at)) =
                            place(m, marking.before, marking.at)
                        else {
                            continue;
                        };
                        // A bar moved, cut or read again: how far a hairpin's end is
                        // between its notes there.
                        let past = match staff.measures[m].bounds {
                            Some(b) if (b.x0, b.x1) != bars[bar].on(k) || music[bar].is_some() => {
                                let sp = b.y1.saturating_sub(b.y0) as f64 / 4.0;
                                let here: Vec<&RawEvent> = match music[bar] {
                                    Some(read) => read.events.iter().collect(),
                                    None => events
                                        .iter()
                                        .filter(|(_, _, b)| *b == bar)
                                        .map(|(_, e, _)| *e)
                                        .collect(),
                                };
                                let upper: Vec<f64> = here
                                    .iter()
                                    .filter(|e| e.voice != Some(2))
                                    .map(|e| e.x as f64)
                                    .collect();
                                let last = before_upper.checked_sub(1);
                                past(
                                    column(m, marking.at) + marking.kind.gap() * sp,
                                    last.and_then(|i| upper.get(i)).copied(),
                                    upper.get(before_upper).copied(),
                                    bars[bar].on(k).1 as f64,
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
        RawSystem {
            staves,
            parts: self.parts.clone(),
        }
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
            marks: Vec::new(),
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
            heading: Default::default(),
            systems: vec![RawSystem {
                staves: vec![RawStaff { measures }],
                parts: Vec::new(),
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
    fn a_bar_taken_out_goes_with_its_notes() {
        let pages = page(&[4, 4, 4]);
        for at in 0..3 {
            let mut structure = Structure::of(&pages);
            let line = &mut structure.systems[0];
            let bar = line.bars.remove(at);
            if at == 0 {
                line.bars[0].time = bar.time;
                line.bars[0].keys = bar.keys;
                line.bars[0].clefs = bar.clefs;
            }
            line.dropped = vec![(bar.x0, bar.x1)];
            let after = session(&structure, &pages);
            assert_eq!(after.parts[0].measures.len(), 2);
            assert!(after.flagged().is_empty());
            let quarters = |s: &Session| xml(&s.score()).matches("<type>quarter</type>").count();
            assert_eq!(quarters(&after), 8);

            // A bar put over it has what was read there again.
            let mut again = structure.systems[0].bars[1].clone();
            (again.x0, again.x1) = (bar.x0, bar.x1);
            structure.systems[0].bars.insert(at, again);
            assert_eq!(quarters(&session(&structure, &pages)), 12);
        }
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
            offset: None,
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
            columns: Vec::new(),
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
                parts: Vec::new(),
                sources: Vec::new(),
                dropped: Vec::new(),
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

    /// `line`'s bar `bar` read again as `n` quarters, 10 pixels apart.
    fn reread(line: &SystemBars, bar: usize, n: u32) -> Reread {
        let b = &line.bars[bar];
        Reread {
            page: line.page,
            staff: line.staves[0],
            x0: b.x0,
            x1: b.x1,
            measure: RawMeasure {
                clef: Some(RawClef::Bass),
                key: Some(5),
                time: Some((7, 8)),
                events: (0..n).map(|j| quarter(b.x0 + 5 + 10 * j)).collect(),
                ..RawMeasure::default()
            },
        }
    }

    fn json(pages: &[RawPage]) -> String {
        serde_json::to_string(pages).unwrap()
    }

    #[test]
    fn only_bars_that_changed_are_to_be_read_again() {
        let mut pages = page(&[4, 0, 4, 4]);
        pages[0].systems[0].staves[0].measures[1].multi_rest = Some(4);
        let mut structure = Structure::of(&pages);
        let wanted = |s: &Structure, exact: &[bool], have: &[Reread]| -> Vec<(usize, usize)> {
            let lines = s.to_reread(&pages, exact, have);
            lines
                .iter()
                .flat_map(|l| l.bars.iter().map(|b| (l.line, b.1)))
                .collect()
        };
        assert_eq!(wanted(&structure, &[false], &[]), []);

        // A key, a time or another count moves nothing.
        structure.systems[0].bars[2].keys = vec![Some(3)];
        structure.systems[0].bars[1].multi_rest = Some(6);
        assert_eq!(wanted(&structure, &[false], &[]), []);
        // No rest after all, and a barline moved.
        structure.systems[0].bars[1].multi_rest = None;
        structure.systems[0].bars[2].x1 += 10;
        structure.systems[0].bars[3].x0 += 10;
        assert_eq!(wanted(&structure, &[false], &[]), [(0, 1), (0, 2), (0, 3)]);
        // Not twice.
        let have = [reread(&structure.systems[0], 2, 0)];
        assert_eq!(wanted(&structure, &[false], &have), [(0, 1), (0, 3)]);

        // Read exactly, or not known: only a line drawn in.
        let mut line = structure.systems[0].clone();
        (line.added, line.staves) = (true, vec![(140, 180)]);
        line.bars[0].multi_rest = Some(2);
        structure.systems.push(line);
        for exact in [&[true][..], &[]] {
            assert_eq!(wanted(&structure, exact, &have), [(1, 1), (1, 2), (1, 3)]);
        }

        // Another height: all of the line's bars.
        let mut taller = Structure::of(&pages);
        taller.systems[0].staves = vec![(40, 90)];
        assert_eq!(wanted(&taller, &[false], &[]), [(0, 0), (0, 2), (0, 3)]);
    }

    #[test]
    fn bars_read_again_take_what_was_found() {
        let mut pages = page(&[2, 2, 4]);
        let measures = &mut pages[0].systems[0].staves[0].measures;
        measures[1].chords = vec![RawChord {
            text: "F7".into(),
            before: 1,
            before_upper: 1,
            at: 0.1,
            offset: None,
        }];
        measures[1].markings = vec![RawMarking {
            kind: crate::RawMarkingKind::Dynamic("mf".into()),
            before: 0,
            before_upper: 0,
            at: 0.0,
            past: 0.0,
            offset: None,
            below: true,
            lower: false,
        }];
        let as_read = Structure::of(&pages);
        let mut structure = as_read.clone();
        let bars = &mut structure.systems[0].bars;
        bars[0].x1 = bars[1].x1;
        bars.remove(1);

        // Joined, with more notes than were read before.
        let again = [reread(&structure.systems[0], 0, 12)];
        let applied = structure.apply_with(&pages, &again);
        let staff = &applied[0].systems[0].staves[0];
        let first = &staff.measures[0];
        assert_eq!(first.events.len(), 12);
        // What the person said about the bar holds.
        assert_eq!((first.clef, first.key), (Some(RawClef::Treble), Some(0)));
        assert_eq!(first.time, Some((4, 4)));
        // The F7 starts at column 110, over the head centred on 115.
        assert_eq!(
            (first.chords[0].before, first.chords[0].text.as_str()),
            (11, "F7")
        );
        assert_eq!(first.markings[0].before, 10);
        // The other bar is as it was, to the letter.
        let before = structure.apply(&pages);
        assert_eq!(
            serde_json::to_string(&staff.measures[1]).unwrap(),
            serde_json::to_string(&before[0].systems[0].staves[0].measures[1]).unwrap()
        );
        xml(&Session::from_pages(&applied).score());

        // Nothing found: the notes read before stay.
        let nothing = [reread(&structure.systems[0], 0, 0)];
        assert_eq!(json(&structure.apply_with(&pages, &nothing)), json(&before));
        // The change undone: as first read, whatever was found since. Even
        // there: a line drawn in over a deleted one leaves such a reading.
        let there = [again[0].clone(), reread(&as_read.systems[0], 0, 3)];
        assert_eq!(
            json(&as_read.apply_with(&pages, &there)),
            json(&as_read.apply(&pages))
        );
    }

    #[test]
    fn a_line_drawn_in_is_filled_with_the_bars_found() {
        let pages = page(&[4, 4]);
        let mut structure = Structure::of(&pages);
        let mut drawn = structure.systems[0].clone();
        drawn.added = true;
        drawn.bars.truncate(1);
        let bar = &mut drawn.bars[0];
        (bar.time, bar.keys, bar.clefs) = (None, vec![None], vec![None]);
        let mut next = drawn.clone();
        next.added = false;
        structure.systems.extend([drawn, next]);
        let before = structure.clone();
        let read = |change: &dyn Fn(&mut [RawMeasure])| {
            let mut system = page(&[4, 4, 4])[0].systems[0].clone();
            change(&mut system.staves[0].measures);
            system
        };

        // Nothing new said: nothing changes there.
        assert!(structure.fill_line(1, &read(&|_| {})));
        let line = &structure.systems[1];
        assert!(line.added && line.bars.len() == 3);
        let says = |b: &Bar| (b.time, b.keys[0], b.clefs[0]);
        assert!(line.bars.iter().all(|b| says(b) == (None, None, None)));
        assert_eq!(structure.systems[2], before.systems[2]);

        // The time goes on into the next line, which has its own key and
        // clef.
        let mut structure = before.clone();
        assert!(structure.fill_line(
            1,
            &read(&|m| {
                (m[0].clef, m[0].key) = (Some(RawClef::Bass), Some(2));
                m[1].time = Some((3, 4));
            })
        ));
        let bars = &structure.systems[1].bars;
        assert_eq!(says(&bars[0]), (None, Some(2), Some(RawClef::Bass)));
        assert_eq!(says(&bars[1]), (Some((3, 4)), None, None));
        assert_eq!(
            says(&structure.systems[2].bars[0]),
            (None, Some(0), Some(RawClef::Treble))
        );

        // The first line states what isn't read as it did before.
        let mut structure = before.clone();
        structure.systems[0].bars[0].keys = vec![Some(-3)];
        let unread = read(&|m| (m[0].clef, m[0].key, m[0].time) = (None, None, Some((2, 4))));
        assert!(structure.fill_line(0, &unread));
        assert_eq!(
            says(&structure.systems[0].bars[0]),
            (Some((2, 4)), Some(-3), Some(RawClef::Treble))
        );

        assert!(!structure.fill_line(0, &RawSystem::default()));
        assert!(!structure.fill_line(9, &unread));
    }

    #[test]
    fn a_line_drawn_in_has_the_music_read_there() {
        let pages = page(&[4]);
        let mut structure = Structure::of(&pages);
        let mut line = structure.systems[0].clone();
        (line.added, line.staves) = (true, vec![(140, 180)]);
        (line.bars[0].time, line.bars[0].keys) = (None, vec![None]);
        let mut second = line.bars[0].clone();
        (second.x0, second.x1) = (100, 199);
        line.bars.push(second);
        structure.systems.push(line);

        let chord = RawChord {
            text: "C7".into(),
            ..RawChord::default()
        };
        let mut again = [0, 1].map(|b| reread(&structure.systems[1], b, 4 * (1 - b as u32)));
        for r in &mut again {
            r.measure.chords = vec![chord.clone()];
        }
        let applied = structure.apply_with(&pages, &again);
        let measures = &applied[0].systems[1].staves[0].measures;
        assert_eq!(measures[0].events.len(), 4);
        assert_eq!((measures[0].unread, measures[1].unread), (false, true));
        assert!(measures.iter().all(|m| m.chords == [chord.clone()]));
        assert_eq!(measures[0].key, Some(0), "the key so far, not the one read");
        let session = Session::from_pages(&applied);
        assert_eq!(session.flagged(), vec![(0, 2)]);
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
    fn a_time_told_by_the_rhythm_is_kept_and_flagged() {
        let mut pages = page(&[3; 8]);
        pages[0].systems[0].staves[0].measures[0].time = None;
        let structure = Structure::of(&pages);
        let bars = &structure.systems[0].bars;
        assert_eq!(bars[0].time, Some((3, 4)));
        assert_eq!(bars[0].flags, vec![Flag::DisputedTime]);
        assert!(bars[1..].iter().all(|b| b.time.is_none()));
        // Confirmed as they are, the bars stay as recognized.
        let time = |s: &Session| s.parts[0].measures[0].attributes.time;
        assert_eq!(time(&Session::from_pages(&pages)), Some((3, 4)));
        assert_eq!(time(&session(&structure, &pages)), Some((3, 4)));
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
                                columns: Vec::new(),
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
                            parts: Vec::new(),
                            sources: Vec::new(),
                            dropped: Vec::new(),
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

    /// Two bars by a soloist (part 0), then two by two others (parts 1 and
    /// 2) without the soloist, the second a repeat's end.
    fn solo_then_two() -> Vec<RawPage> {
        let mut pages = page(&[4, 4]);
        let mut solo = pages[0].systems.remove(0);
        solo.parts = vec![0];
        let mut upper = solo.staves[0].clone();
        for m in &mut upper.measures {
            m.bounds = m.bounds.map(|b| Bounds {
                y0: 140,
                y1: 180,
                ..b
            });
        }
        upper.measures[1].structure.repeat_end = true;
        let mut lower = upper.clone();
        for m in &mut lower.measures {
            m.bounds = m.bounds.map(|b| Bounds {
                y0: 240,
                y1: 280,
                ..b
            });
        }
        lower.measures[0].clef = Some(RawClef::Bass);
        lower.measures[0].key = Some(-2);
        let others = RawSystem {
            staves: vec![upper, lower],
            parts: vec![1, 2],
        };
        pages[0].systems = vec![solo, others];
        pages
    }

    #[test]
    fn parts_without_a_staff_rest_unflagged() {
        let pages = solo_then_two();
        let structure = Structure::of(&pages);
        assert_eq!(structure.systems.len(), 2);
        assert_eq!(structure.systems[1].parts, [1, 2]);
        // Each part starts in the clef and key read once it plays.
        let first = &structure.systems[0].bars[0];
        assert_eq!(first.keys, [Some(0), Some(0), Some(-2)]);
        assert_eq!(first.clefs[2], Some(RawClef::Bass));
        assert_eq!(structure.systems[1].bars[0].keys, [None; 3]);

        for session in [Session::from_pages(&pages), session(&structure, &pages)] {
            assert_eq!(session.parts.len(), 3);
            assert!(session.flagged().is_empty());
            let plays = |p: usize| -> Vec<bool> {
                let measures = session.parts[p].measures.iter();
                measures.map(|m| !m.reading().voices.is_empty()).collect()
            };
            assert_eq!(plays(0), [true, true, false, false]);
            assert_eq!(plays(1), [false, false, true, true]);
            assert_eq!(plays(2), [false, false, true, true]);
            // The resting part has the repeat too.
            assert!(session.parts[0].measures[3].structure.repeat_end);
            xml(&session.score());
        }
    }

    #[test]
    fn a_rest_of_several_bars_is_shared_by_those_left_out() {
        let mut pages = solo_then_two();
        let bar = &mut pages[0].systems[0].staves[0].measures[1];
        bar.events.clear();
        bar.multi_rest = Some(8);
        let session = Session::from_pages(&pages);
        assert!(session.flagged().is_empty());
        assert!(session.parts.iter().all(|p| p.measures[1].multi_rest));
        assert!(Structure::of(&pages).systems[0].bars[1].flags.is_empty());
    }

    #[test]
    fn a_staff_given_to_another_part_keeps_what_was_chosen() {
        let pages = solo_then_two();
        let mut structure = Structure::of(&pages);
        let mut before = session(&structure, &pages);
        let empty = before.parts[1].measures[2].readings.len() - 1;
        before.choose(1, 2, empty).unwrap();
        // The soloist is the upper of the two after all.
        structure.systems[1].parts = vec![0, 2];
        let mut raw = pages.clone();
        assert_eq!(structure.drop_unused_parts(&mut raw), [0, 2]);
        assert_eq!(structure.systems[1].parts, [0, 1]);
        assert_eq!(structure.systems[0].bars[0].keys, [Some(0), Some(-2)]);
        let mut after = session(&structure, &raw);
        after.keep_choices(&before);
        assert_eq!(after.parts.len(), 2);
        assert!(after.parts[0].measures[2].reviewed);
        assert_eq!(after.parts[0].measures[2].chosen, empty);
    }

    #[test]
    fn a_line_taken_out_is_gone_from_the_score() {
        let pages = solo_then_two();
        let mut structure = Structure::of(&pages);
        let whole = structure.clone();
        structure.systems.remove(1);
        // Merely not here, it stays as it was read.
        assert_eq!(structure.apply(&pages)[0].systems.len(), 2);
        structure.removed.push((0, 1));
        assert_eq!(structure.apply(&pages)[0].systems.len(), 1);
        assert_eq!(structure.without_removed(&pages)[0].systems.len(), 1);
        assert!(structure.to_reread(&pages, &[false], &[]).is_empty());
        let after = session(&structure, &pages);
        assert_eq!(after.parts.len(), 1);
        assert_eq!(after.parts[0].measures.len(), 2);
        xml(&after.score());
        // Nor do its parts count.
        let mut raw = pages.clone();
        assert_eq!(structure.drop_unused_parts(&mut raw), [0]);
        assert_eq!(structure.systems[0].bars[0].keys, [Some(0)]);

        // Saved, it stays out; bars saved before have none taken out.
        let json = serde_json::to_string(&structure).unwrap();
        assert_eq!(serde_json::from_str::<Structure>(&json).unwrap(), structure);
        assert!(!serde_json::to_string(&whole).unwrap().contains("removed"));
    }

    /// How many events each measure of each part has.
    fn counts(session: &Session) -> Vec<Vec<usize>> {
        let of = |m: &crate::session::SessionMeasure| {
            m.reading().voices.iter().map(|v| v.events.len()).sum()
        };
        let parts = session.parts.iter();
        parts.map(|p| p.measures.iter().map(of).collect()).collect()
    }

    #[test]
    fn lines_grouped_into_one_play_together() {
        // The second line's barline is a little to the left, with a note
        // where the first line's bar still goes on.
        let mut pages = page(&[4, 3]);
        let mut lower = page(&[3, 4])[0].systems.remove(0);
        for m in &mut lower.staves[0].measures {
            let b = m.bounds.as_mut().unwrap();
            (b.y0, b.y1) = (140, 180);
        }
        let [first, second] = &mut lower.staves[0].measures[..] else {
            panic!()
        };
        first.bounds.as_mut().unwrap().x1 -= 10;
        second.bounds.as_mut().unwrap().x0 -= 10;
        second.events[0].x = WIDTH - 5;
        pages[0].systems.push(lower);

        let mut structure = Structure::of(&pages);
        let lower = structure.systems.remove(1);
        let line = &mut structure.systems[0];
        line.staves.extend(lower.staves);
        line.sources = vec![Some((0, 0)), Some((1, 0))];
        line.parts = vec![0, 1];
        assert!(structure.to_reread(&pages, &[false], &[]).is_empty());
        let applied = structure.apply(&pages);
        let events = applied[0].systems[0].staves.iter().map(|s| {
            let measures = s.measures.iter().map(|m| m.events.len());
            measures.collect::<Vec<_>>()
        });
        assert_eq!(events.collect::<Vec<_>>(), [[4, 3], [3, 4]]);
        let grouped = session(&structure, &pages);
        assert_eq!(grouped.parts.len(), 2);
        xml(&grouped.score());
        assert_eq!(structure.drop_unused_parts(&mut pages.clone()), [0, 1]);
    }

    #[test]
    fn a_staff_can_have_its_own_barlines() {
        let mut pages = solo_then_two();
        pages[0].systems.remove(0);
        pages[0].systems[0].parts = Vec::new();
        let mut structure = Structure::of(&pages);
        // The lower staff's barline is before the last note of its first bar.
        let at = pages[0].systems[0].staves[1].measures[0].events[3].x - 2;
        let bars = &mut structure.systems[0].bars;
        let (start, end) = (bars[0].x0, bars[1].x1);
        bars[0].columns = vec![None, Some((start, at - 1))];
        bars[1].columns = vec![None, Some((at, end))];
        let applied = structure.apply(&pages);
        let staves = &applied[0].systems[0].staves;
        let events = |k: usize| -> Vec<usize> {
            staves[k].measures.iter().map(|m| m.events.len()).collect()
        };
        assert_eq!((events(0), events(1)), (vec![4, 4], vec![3, 5]));
        assert_eq!(staves[1].measures[1].bounds.unwrap().x0, at);
        // Only that staff is read again, and what is found is for it.
        let wanted = structure.to_reread(&pages, &[false], &[]);
        assert_eq!(wanted[0].bars, [(1, 0), (1, 1)]);
        let line = &structure.systems[0];
        let mut found = reread(line, 0, 1);
        found.staff = line.staves[1];
        (found.x0, found.x1) = line.bars[0].on(1);
        let read = structure.apply_with(&pages, &[found]);
        let first = |k: usize| read[0].systems[0].staves[k].measures[0].events.len();
        assert_eq!((first(0), first(1)), (4, 1));
    }

    #[test]
    fn a_line_split_plays_one_after_the_other() {
        let mut pages = solo_then_two();
        pages[0].systems.remove(0);
        pages[0].systems[0].parts = Vec::new();
        let mut structure = Structure::of(&pages);
        let mut lower = structure.systems[0].clone();
        let upper = &mut structure.systems[0];
        upper.staves.truncate(1);
        upper.sources = vec![Some((0, 0))];
        lower.staves.remove(0);
        lower.sources = vec![Some((0, 1))];
        structure.systems.push(lower);
        let split = session(&structure, &pages);
        assert_eq!(counts(&split), [[4, 4, 4, 4]]);
        assert_eq!(structure.drop_unused_parts(&mut pages.clone()), [0]);

        // Without the lower one, its staff is gone.
        structure.systems.pop();
        assert_eq!(counts(&session(&structure, &pages)), [[4, 4]]);
    }

    #[test]
    fn a_staff_drawn_into_a_line_is_read() {
        let pages = page(&[4, 4]);
        let mut structure = Structure::of(&pages);
        let line = &mut structure.systems[0];
        line.staves.push((140, 180));
        line.sources = vec![Some((0, 0)), None];
        // Also on a page read exactly.
        let wanted = structure.to_reread(&pages, &[true], &[]);
        assert_eq!(wanted[0].bars, [(1, 0), (1, 1)]);
        let line = &structure.systems[0];
        let mut found = reread(line, 0, 2);
        found.staff = (140, 180);
        let applied = structure.apply_with(&pages, &[found]);
        let events = |k: usize| -> Vec<usize> {
            let measures = applied[0].systems[0].staves[k].measures.iter();
            measures.map(|m| m.events.len()).collect()
        };
        assert_eq!((events(0), events(1)), (vec![4, 4], vec![2, 0]));
        assert!(applied[0].systems[0].staves[1].measures[1].unread);
    }

    #[test]
    fn staves_found_get_the_parts_they_look_like() {
        let (treble, bass) = (Some(RawClef::Treble), Some(RawClef::Bass));
        let pages = solo_then_two();
        let whole = Structure::of(&pages);
        let matched = |near: &[usize], looks: &[(Option<RawClef>, Option<i8>)]| {
            let mut s = whole.clone();
            let mut line = s.systems[1].clone();
            line.added = true;
            line.staves = vec![(0, 0); looks.len()];
            line.parts = near.to_vec();
            s.systems.push(line);
            s.match_parts(2, looks);
            s
        };
        let parts = |s: &Structure| s.systems[2].parts.clone();
        assert_eq!(parts(&matched(&[1, 2], &[(treble, Some(0))])), [1]);
        assert_eq!(parts(&matched(&[1, 2], &[(bass, Some(-2))])), [2]);
        assert_eq!(
            parts(&matched(&[0], &[(treble, None), (bass, None)])),
            [0, 2]
        );
        // One more than there are parts: the one unlike the others is new.
        let looks = [treble, Some(RawClef::Percussion), treble, bass];
        let s = matched(&[1, 2], &looks.map(|c| (c, None)));
        assert_eq!(parts(&s), [0, 1, 2, 3]);
        assert_eq!(s.systems[1].parts, [2, 3]);
        let first = &s.systems[0].bars[0];
        assert_eq!(first.clefs, looks);
        assert_eq!(first.keys, [Some(0), Some(0), Some(0), Some(-2)]);
    }

    #[test]
    fn nonsense_parts_are_ignored() {
        for parts in [vec![1], vec![3, 3], vec![0, usize::MAX]] {
            let mut pages = solo_then_two();
            pages[0].systems[1].parts = parts;
            assert_eq!(Session::from_pages(&pages).parts.len(), 2);
            let mut structure = Structure::of(&pages);
            structure.systems[1].parts = vec![7, 7];
            assert_eq!(session(&structure, &pages).parts.len(), 2);
        }
    }

    #[test]
    fn a_line_filled_in_leaves_the_parts_not_on_it_alone() {
        let pages = solo_then_two();
        let mut structure = Structure::of(&pages);
        let read = pages[0].systems[1].clone();
        structure.systems[1].added = true;
        assert!(structure.fill_line(1, &read));
        assert_eq!(structure.systems[1].parts, [1, 2]);
        assert_eq!(structure.systems[1].bars[0].keys, [None; 3]);
        // The first line, by the soloist.
        structure.systems[0].added = true;
        assert!(structure.fill_line(0, &pages[0].systems[0]));
        assert_eq!(structure.systems[0].parts, [0]);
        assert!(!structure.systems[0].bars[0].keys.contains(&Some(5)));
        assert_eq!(structure.in_force(2).keys, [Some(0), Some(0), Some(-2)]);
    }
}

//! The open document: what was read from the input files, the review
//! session, and the page images its measure boxes refer to. Nothing
//! here knows about the window.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use transcribr_pipeline::compare::Outline;
use transcribr_pipeline::{Adjust, Instrument, PlacedSnippet, RecognizedPage};
use transcribr_sanitize::{
    Bar, BarMarkings, Bounds, ChoiceError, Marking, Player, RawPage, Reading, ReadingError, Reread,
    RereadLine, Session, SessionMeasure, Structure, SystemBars,
};

use crate::work::{Place, Step};

/// A bar being written by hand.
#[derive(Deserialize)]
pub struct DraftBar {
    measure: usize,
    reading: Reading,
    /// It filled up with rests, for when it's too short.
    padded: Option<Reading>,
}

/// How a [`DraftBar`] looks.
pub struct Drafted {
    pub drawn: Result<PlacedSnippet, ChoiceError>,
    /// It's too short: what is drawn is filled up.
    pub short: Option<ReadingError>,
}

/// A bar someone is done writing.
#[derive(Deserialize)]
pub struct EditedBar {
    measure: usize,
    /// `None`: nothing was changed in it.
    reading: Option<Reading>,
}

#[derive(Clone)]
pub struct Doc {
    /// Which document this is while the app runs. Another one when its
    /// pages change.
    pub id: u64,
    pub inputs: Vec<PathBuf>,
    /// What recognition read, which the session is built from.
    pub raw: Vec<RawPage>,
    /// Whether each page was read exactly, from its PDF's music glyphs.
    pub exact: Vec<bool>,
    /// The bars read again after their place was corrected.
    pub reread: Vec<Reread>,
    /// The bars, as recognized or as last corrected.
    pub structure: Structure,
    /// The bars have been checked: the session is built from them.
    pub bars_checked: bool,
    pub session: Session,
    /// Each page as PNG: the scan, straightened as recognition
    /// straightened it, so the measure boxes fit it. Shared with the
    /// document as it was before the last changes.
    pub pages: Vec<Arc<[u8]>>,
    pub sizes: Vec<PageSize>,
    /// Each page as it was scanned, as PNG, to put it straight otherwise;
    /// `None` where that is what [`Doc::pages`] has.
    pub originals: Vec<Option<Arc<[u8]>>>,
    /// How a person had each page put straight, if one did.
    pub adjusted: Vec<Option<Adjust>>,
    /// The instrument was picked by hand rather than guessed.
    pub instrument_picked: bool,
    /// Where someone was in the review when they left it.
    pub place: Option<Place>,
    /// The bars have been changed since the session was built from them.
    pub stale: bool,
    /// Its file holds other parts too: this one starts on this page of it
    /// (counting from 0).
    pub first_page: Option<usize>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct PageSize {
    pub width: u32,
    pub height: u32,
}

/// What the window is told about a newly opened document.
#[derive(Serialize)]
pub struct Opened {
    /// [`Doc::id`]: the pages are the same as long as it is.
    pub id: u64,
    pub pages: Vec<PageSize>,
    pub session: Session,
    pub flagged: Vec<(usize, usize)>,
    pub structure: Structure,
    pub bars_checked: bool,
    /// Instruments to choose from, for a single-part sheet (empty for a
    /// full score, whose parts aren't named yet).
    pub instruments: Vec<&'static str>,
    pub instrument_picked: bool,
    /// Where to go on, in a part left earlier.
    pub place: Option<Place>,
    /// For each page, whether it can be put straight otherwise: it is a
    /// picture, not read from what a PDF draws.
    pub adjustable: Vec<bool>,
    pub adjusted: Vec<Option<Adjust>>,
}

impl Doc {
    pub fn new(inputs: Vec<PathBuf>, recognized: &[RecognizedPage]) -> Doc {
        let raw: Vec<RawPage> = recognized.iter().map(|p| p.layout.to_raw_page()).collect();
        let mut structure = Structure::of(&raw);
        let mut session = transcribr_pipeline::session(recognized);
        if session.parts.len() == 1 {
            session.instrument = transcribr_pipeline::guess_instrument(&session, &inputs)
                .map(|i| i.name.to_string());
        }
        let pages = recognized.iter().map(|p| png(&p.display).into()).collect();
        let originals = recognized.iter().map(original_of).collect();
        let sizes = recognized.iter().map(size_of).collect();
        structure.players = session.players();
        Doc {
            id: next_id(),
            inputs,
            raw,
            exact: recognized.iter().map(|p| p.exact).collect(),
            reread: Vec::new(),
            structure,
            bars_checked: false,
            session,
            pages,
            sizes,
            originals,
            adjusted: vec![None; recognized.len()],
            instrument_picked: false,
            place: None,
            stale: false,
            first_page: None,
        }
    }

    pub fn opened(&self) -> Opened {
        Opened {
            id: self.id,
            pages: self.sizes.clone(),
            session: self.session.clone(),
            flagged: self.session.flagged(),
            structure: self.structure.clone(),
            bars_checked: self.bars_checked,
            instruments: if self.session.parts.len() == 1 {
                transcribr_pipeline::instrument::names().collect()
            } else {
                Vec::new()
            },
            instrument_picked: self.instrument_picked,
            place: self.place,
            adjustable: self.exact.iter().map(|exact| !exact).collect(),
            adjusted: self.adjusted.clone(),
        }
    }

    /// The first input's file name, without its extension, and if the
    /// file holds other parts too, which this is: its instrument, or
    /// else its pages.
    pub fn title(&self) -> String {
        let file = self
            .inputs
            .first()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "score".to_string());
        match (self.first_page, &self.session.instrument) {
            (None, _) => file,
            (Some(_), Some(instrument)) => format!("{file} - {instrument}"),
            (Some(first), None) => {
                let last = first + self.pages.len();
                if last == first + 1 {
                    format!("{file} - page {last}")
                } else {
                    format!("{file} - pages {}–{last}", first + 1)
                }
            }
        }
    }

    pub fn choose(
        &mut self,
        part: usize,
        measure: usize,
        reading: usize,
    ) -> Result<Vec<(usize, usize)>, ChoiceError> {
        self.session.choose(part, measure, reading)?;
        Ok(self.session.flagged())
    }

    /// The bars of `structure` to read again before it is set. Those that
    /// keep what a person chose or wrote in them are left alone: other
    /// notes would undo that.
    pub fn to_reread(&self, structure: &Structure) -> Vec<RereadLine> {
        let mut lines = structure.to_reread(&self.raw, &self.exact, &self.reread);
        if lines.is_empty() {
            return lines;
        }
        let session = self.session_of(structure);
        for wanted in &mut lines {
            let line = &structure.systems[wanted.line];
            wanted.bars.retain(|&(staff, bar)| {
                let (y0, y1) = line.staves[staff];
                let (x0, x1) = line.bars[bar].on(staff);
                let place = Bounds { x0, y0, x1, y1 };
                let here = |m: &SessionMeasure| {
                    m.location
                        .is_some_and(|l| l.page == line.page && l.bounds == place)
                };
                !session
                    .parts
                    .get(line.part_of(staff))
                    .is_some_and(|p| p.measures.iter().any(|m| m.reviewed && here(m)))
            });
        }
        lines.retain(|l| !l.bars.is_empty());
        lines
    }

    /// The session for the bars of `structure`, with the choices made in
    /// measures that haven't changed.
    fn session_of(&self, structure: &Structure) -> Session {
        let mut session = Session::from_pages(&structure.apply_with(&self.raw, &self.reread));
        session.keep_choices(&self.session);
        session
    }

    /// Rebuilds the session from the bars as checked, keeping the
    /// choices made in measures that haven't changed.
    pub fn set_structure(&mut self, structure: Structure) {
        let mut session = self.session_of(&structure);
        session.link_lookalikes();
        if structure.players.is_empty() {
            session.keep_players(&self.session, 0..);
        } else {
            session.set_players(&structure.players);
        }
        self.session = session;
        self.structure = structure;
        self.note_players();
        self.bars_checked = true;
        self.stale = false;
    }

    /// The bars say who plays, too, as the session does.
    fn note_players(&mut self) {
        self.structure.players = self.session.players();
    }

    /// Takes the bars as they are while still being checked: they are
    /// there to go on with later, and other parts are compared with them.
    /// Returns whether they are others than before.
    pub fn keep_bars(&mut self, structure: Structure) -> bool {
        let changed = structure != self.structure;
        if changed {
            self.structure = structure;
            self.bars_checked = false;
            self.stale = true;
        }
        changed
    }

    /// Bars changed but not finished with still count when the score is
    /// written.
    pub fn refresh(&mut self) {
        if self.stale {
            let checked = self.bars_checked;
            self.set_structure(self.structure.clone());
            self.bars_checked = checked;
        }
    }

    /// Where this document differs from `other`, itself at another time:
    /// the first bar that does, in the step the change was made in, if this
    /// is after it (`again`) or else before. `None` if its music is the same.
    pub fn change_from(&self, other: &Doc, again: bool) -> Option<Place> {
        if self.structure == other.structure
            && self.session == other.session
            && self.bars_checked == other.bars_checked
        {
            return None;
        }
        // Changing checked bars has them checked again: that was done among
        // the bars, but checking them leads to the notes.
        if self.bars_checked && (again || other.bars_checked) {
            let parts = self.session.parts.iter().zip(&other.session.parts);
            let selected = parts.enumerate().find_map(|(p, (a, b))| {
                let differs = |i: &usize| a.measures.get(*i) != b.measures.get(*i);
                Some((p, (0..a.measures.len()).find(differs)?))
            });
            return Some(Place {
                step: Step::Notes,
                selected,
            });
        }
        let (lines, others) = (&self.structure.systems, &other.structure.systems);
        let line = (0..lines.len()).find(|&i| others.get(i) != Some(&lines[i]));
        let selected = line.map(|i| {
            let before = others.get(i).map_or(&[][..], |l| &l.bars);
            let bar = (0..lines[i].bars.len()).find(|&j| before.get(j) != Some(&lines[i].bars[j]));
            (i, bar.unwrap_or(0))
        });
        Some(Place {
            step: Step::Bars,
            selected,
        })
    }

    /// How many measures a person has checked, by themselves or by the one
    /// whose music they play.
    pub fn checked(&self) -> usize {
        let flagged = self.session.flagged();
        let parts = self.session.parts.iter().enumerate();
        let checked = |(p, part): (usize, &transcribr_sanitize::SessionPart)| {
            let source = |mut i: usize| {
                // No further than there are measures, should they go round.
                for _ in 0..part.measures.len() {
                    match part.measures.get(i).and_then(|m| m.same_as) {
                        Some(to) => i = to,
                        None => break,
                    }
                }
                i
            };
            let all = part.measures.iter().enumerate();
            all.filter(|&(i, m)| {
                let reviewed = |i: usize| part.measures.get(i).is_some_and(|m| m.reviewed);
                !flagged.contains(&(p, i)) && (m.reviewed || reviewed(source(i)))
            })
            .count()
        };
        parts.map(checked).sum()
    }

    /// The bars have been checked and the notes read into them.
    pub fn bars_checked(&self) -> bool {
        self.bars_checked
    }

    /// The part as it compares with others.
    pub fn outline(&self) -> Outline {
        let players = self.players();
        let drums =
            matches!(players.as_slice(), [only] if only.instrument.as_deref() == Some("Drum Set"));
        Outline::of(
            &self.raw,
            &self.structure,
            &self.reread,
            &transcribr_pipeline::transposes(&players),
            drums,
        )
    }

    /// Adds the pages of `next` after this document's own: the same part
    /// goes on in them. What was checked in either has to be checked
    /// again.
    pub fn append(&mut self, next: Doc) {
        let first = self.raw.len();
        let mut added = next.structure;
        go_on(&mut added, &next.raw);
        self.inputs.extend(next.inputs);
        self.raw.extend(next.raw);
        self.exact.extend(next.exact);
        self.reread.extend(next.reread.into_iter().map(|r| Reread {
            page: r.page + first,
            ..r
        }));
        self.id = next_id();
        self.pages.extend(next.pages);
        self.sizes.extend(next.sizes);
        self.originals.extend(next.originals);
        self.adjusted.extend(next.adjusted);
        for system in &mut added.systems {
            system.page += first;
        }
        self.structure.systems.extend(added.systems);
        let removed = added.removed.into_iter();
        self.structure
            .removed
            .extend(removed.map(|(page, system)| (page + first, system)));
        // Those only it has.
        let more = added.players.into_iter().skip(self.structure.players.len());
        self.structure.players.extend(more);
        self.refresh_from_bars();
    }

    /// Takes the pages from `page` on (counting from 0) out of this
    /// document, as a part of their own. Both keep their bars, and what
    /// was checked in them.
    pub fn split_off(&mut self, page: usize) -> Result<Doc, String> {
        if page == 0 || page >= self.raw.len() {
            return Err("a part has to keep at least one page".into());
        }
        let mut raw = self.raw.split_off(page);
        let exact = self.exact.split_off(page);
        let (mut reread, own): (Vec<_>, Vec<_>) = std::mem::take(&mut self.reread)
            .into_iter()
            .partition(|r| r.page >= page);
        self.reread = own;
        for bar in &mut reread {
            bar.page -= page;
        }
        self.id = next_id();
        let pages = self.pages.split_off(page);
        let sizes = self.sizes.split_off(page);
        let originals = self.originals.split_off(page);
        let adjusted = self.adjusted.split_off(page);
        let (mut systems, own): (Vec<_>, Vec<_>) = std::mem::take(&mut self.structure.systems)
            .into_iter()
            .partition(|s| s.page >= page);
        self.structure.systems = own;
        for system in &mut systems {
            system.page -= page;
        }
        let (mut removed, own): (Vec<_>, Vec<_>) = std::mem::take(&mut self.structure.removed)
            .into_iter()
            .partition(|&(p, _)| p >= page);
        self.structure.removed = own;
        for (p, _) in &mut removed {
            *p -= page;
        }
        let mut structure = Structure {
            systems,
            removed,
            players: Vec::new(),
        };
        // Some may be gone from here: see below.
        self.structure.players.clear();
        // Its first bar states the time, key and clef: as read for it on
        // its own where it didn't change before, else as they were.
        let (mut time, mut keys, mut clefs) = (None, Vec::new(), Vec::new());
        for bar in self.structure.systems.iter().flat_map(|s| &s.bars) {
            time = bar.time.or(time);
            keys.resize(keys.len().max(bar.keys.len()), None);
            for (k, key) in bar.keys.iter().enumerate() {
                keys[k] = key.or(keys[k]);
            }
            clefs.resize(clefs.len().max(bar.clefs.len()), None);
            for (k, clef) in bar.clefs.iter().enumerate() {
                clefs[k] = clef.or(clefs[k]);
            }
        }
        // Some may play only before or only after.
        let used = structure.drop_unused_parts(&mut raw);
        let of_used = |p: &usize| (keys.get(*p).copied(), clefs.get(*p).copied());
        (keys, clefs) = used
            .iter()
            .map(of_used)
            .map(|(key, clef)| (key.flatten(), clef.flatten()))
            .unzip();
        let before = self.session.clone();
        let own = self.structure.drop_unused_parts(&mut self.raw);
        let read = Structure::of(&structure.without_removed(&raw));
        if let Some(read) = read.systems.first().and_then(|s| s.bars.first()) {
            time = read.time.or(time);
            for (k, key) in read.keys.iter().enumerate() {
                keys.resize(keys.len().max(k + 1), None);
                keys[k] = key.or(keys[k]);
            }
            for (k, clef) in read.clefs.iter().enumerate() {
                clefs.resize(clefs.len().max(k + 1), None);
                clefs[k] = clef.or(clefs[k]);
            }
        }
        if let Some(bar) = first_bar(&mut structure) {
            bar.time = bar.time.or(time).or(Some((4, 4)));
            let staves = bar.keys.len().max(keys.len());
            bar.keys.resize(staves, None);
            for (k, key) in bar.keys.iter_mut().enumerate() {
                *key = key.or(keys.get(k).copied().flatten()).or(Some(0));
            }
            if !bar.clefs.is_empty() || !clefs.is_empty() {
                bar.clefs.resize(bar.clefs.len().max(clefs.len()), None);
                for (k, clef) in bar.clefs.iter_mut().enumerate() {
                    *clef = clef.or(clefs.get(k).copied().flatten());
                }
            }
        }
        // The choices made: as if they were made in its own pages.
        let mut choices = before.clone();
        for measure in choices.parts.iter_mut().flat_map(|p| &mut p.measures) {
            measure.location = measure.location.and_then(|mut at| {
                at.page = at.page.checked_sub(page)?;
                Some(at)
            });
        }
        let mut rest = Doc {
            id: next_id(),
            inputs: self.inputs.clone(),
            raw,
            exact,
            reread,
            structure,
            bars_checked: self.bars_checked,
            session: choices,
            pages,
            sizes,
            originals,
            adjusted,
            instrument_picked: false,
            place: None,
            stale: true,
            first_page: Some(self.first_page.unwrap_or(0) + page),
        };
        rest.refresh();
        // Played on something else, most likely: what its page says.
        let printed = rest.session.heading.part.as_deref();
        let printed = printed
            .and_then(transcribr_pipeline::instrument::parse)
            .map(|i| i.name.to_string());
        if before.parts.len() > 1 {
            rest.session.keep_players(&before, used);
        }
        if rest.session.parts.len() == 1 && (printed.is_some() || before.parts.len() == 1) {
            rest.session.instrument = printed;
            rest.session.parts[0].label = None;
        }
        rest.note_players();
        self.first_page = self.first_page.or(Some(0));
        self.stale = true;
        self.refresh();
        if before.parts.len() > 1 {
            self.session.keep_players(&before, own);
        }
        self.note_players();
        Ok(rest)
    }

    /// Page `page` as it was scanned, as PNG.
    pub fn original(&self, page: usize) -> Option<&Arc<[u8]>> {
        self.originals
            .get(page)?
            .as_ref()
            .or_else(|| self.pages.get(page))
    }

    /// Page `page` was read again, put straight as `adjust` says. Its bars
    /// start over, and all have to be checked; the other pages keep theirs,
    /// with what was chosen and written in them.
    pub fn replace_page(
        &mut self,
        page: usize,
        read: &RecognizedPage,
        adjust: Adjust,
    ) -> Result<(), String> {
        if page >= self.raw.len() {
            return Err("no such page".into());
        }
        let raw = [read.layout.to_raw_page()];
        let mut own = Structure::of(&raw);
        let at = |s: &&SystemBars| s.page < page;
        let before = self.structure.systems.iter().filter(at).count();
        if before > 0 {
            go_on(&mut own, &raw);
        }
        for system in &mut own.systems {
            system.page = page;
        }
        let looks: Vec<Vec<_>> = raw[0]
            .systems
            .iter()
            .map(|s| {
                let first = s.staves.iter().map(|staff| staff.measures.first());
                first
                    .map(|m| m.map_or((None, None), |m| (m.clef, m.key)))
                    .collect()
            })
            .collect();
        let new = own.systems.len();
        self.structure.removed.retain(|&(p, _)| p != page);
        self.structure.systems.retain(|s| s.page != page);
        let parts = |s: &SystemBars| {
            let count = s.staves.len();
            (0..count).map(|k| s.part_of(k) + 1).max().unwrap_or(0)
        };
        let others = self.structure.systems.iter().map(parts).max().unwrap_or(0);
        self.structure.systems.splice(before..before, own.systems);
        // It was read as if there were no other pages: where some parts
        // rest, theirs say which these are.
        for (line, looks) in (before..before + new).zip(looks) {
            let system = &self.structure.systems[line];
            if others > 0 && system.staves.len() != others && looks.len() == system.staves.len() {
                self.structure.match_parts(line, &looks);
            }
        }
        let [raw] = raw;
        self.id = next_id();
        self.raw[page] = raw;
        self.exact[page] = false;
        self.reread.retain(|r| r.page != page);
        self.originals[page] = original_of(read);
        self.pages[page] = png(&read.display).into();
        self.sizes[page] = size_of(read);
        self.adjusted[page] = Some(adjust);
        // What is now in the same place on it is something else.
        for measure in self.session.parts.iter_mut().flat_map(|p| &mut p.measures) {
            measure.location = measure.location.filter(|l| l.page != page);
        }
        self.refresh_from_bars();
        if self.session.parts.len() == 1 && !self.instrument_picked {
            let guess = transcribr_pipeline::guess_instrument(&self.session, &self.inputs);
            if let Some(instrument) = guess {
                self.session.instrument = Some(instrument.name.to_string());
                self.note_players();
            }
        }
        Ok(())
    }

    fn refresh_from_bars(&mut self) {
        // The bars are to be checked again, from the start.
        self.place = self.place.map(|_| Place {
            step: Step::Bars,
            selected: None,
        });
        self.stale = true;
        self.bars_checked = false;
        self.refresh();
    }

    /// The bars of `part` being written by hand as notation, each as it
    /// will be with the others as written: a tie from one shows in the
    /// next.
    pub fn draft(&self, part: usize, bars: &[DraftBar]) -> Vec<Drafted> {
        let mut with_all = self.session.clone();
        let taken: Vec<(&Reading, Option<ReadingError>)> = bars
            .iter()
            .map(|bar| {
                let measure = self
                    .session
                    .parts
                    .get(part)
                    .and_then(|p| p.measures.get(bar.measure));
                match (measure.map(|m| m.check(&bar.reading)), &bar.padded) {
                    (Some(Err(short @ ReadingError::Short { .. })), Some(padded)) => {
                        (padded, Some(short))
                    }
                    _ => (&bar.reading, None),
                }
            })
            .collect();
        for (bar, (reading, _)) in bars.iter().zip(&taken) {
            // One that doesn't fit is left as it was, and refused below.
            if with_all.edit(part, bar.measure, (*reading).clone()).is_ok() {
                let _ = with_all.unlink(part, bar.measure);
            }
        }
        bars.iter()
            .zip(taken)
            .map(|(&DraftBar { measure, .. }, (reading, short))| Drafted {
                drawn: transcribr_pipeline::draft_musicxml(&with_all, part, measure, reading)
                    .and_then(|snippet| {
                        let placed = transcribr_pipeline::placed_musicxml(&with_all, part, measure)
                            .ok_or(ChoiceError::NoMeasure { part, measure })?;
                        Ok(PlacedSnippet { snippet, ..placed })
                    }),
                short,
            })
            .collect()
    }

    /// Takes the bars of `part` written by hand, all or (if one can't be
    /// taken) none, and marks them reviewed. One without a reading was right
    /// as it is; one with a reading plays that from now on, whatever it was
    /// the same as. Returns the index of each bar's reading.
    pub fn edit(&mut self, part: usize, bars: Vec<EditedBar>) -> Result<Vec<usize>, ChoiceError> {
        let mut session = self.session.clone();
        let mut readings = Vec::with_capacity(bars.len());
        for EditedBar { measure, reading } in bars {
            let m = session
                .parts
                .get(part)
                .ok_or(ChoiceError::NoPart(part))?
                .measures
                .get(measure)
                .ok_or(ChoiceError::NoMeasure { part, measure })?;
            let (chosen, linked) = (m.chosen, m.same_as.is_some());
            readings.push(match reading {
                None => {
                    session.choose(part, measure, chosen)?;
                    chosen
                }
                Some(reading) => {
                    if linked {
                        session.unlink(part, measure)?;
                    }
                    transcribr_pipeline::edit(&mut session, part, measure, reading)?
                }
            });
        }
        self.session = session;
        Ok(readings)
    }

    /// Replaces a measure's dynamics, hairpins and text; returns them as
    /// they now are.
    pub fn set_markings(
        &mut self,
        part: usize,
        measure: usize,
        markings: &[Marking],
    ) -> Result<BarMarkings, ChoiceError> {
        transcribr_pipeline::set_markings(&mut self.session, part, measure, markings)?;
        self.session.markings(part, measure)
    }

    /// Who plays each part, also as just set in the bars.
    pub fn players(&self) -> Vec<Player> {
        if !self.stale || self.structure.players.is_empty() {
            return self.session.players();
        }
        let mut players = self.structure.players.clone();
        // Nothing is known yet of a part just put in.
        let parts = self.structure.systems.iter();
        let count = parts.map(|l| {
            l.parts
                .iter()
                .map(|p| p + 1)
                .max()
                .unwrap_or(l.staves.len())
        });
        players.resize(count.max().unwrap_or(1).max(1), Player::default());
        players
    }

    /// Sets who plays `part`: what on, how that sounds, whether it's a staff
    /// of the part above, and what it's called (`None`: after its
    /// instrument).
    pub fn set_player(&mut self, part: usize, player: &Player) -> Result<(), String> {
        let instrument = known(player.instrument.as_deref())?.map(|i| i.name);
        let transposition = player.transposition.clone();
        if let Some(name) = &transposition {
            if !transcribr_pipeline::instrument::transpositions().any(|t| t.0 == name) {
                return Err(format!("unknown transposition {name:?}"));
            }
        }
        self.refresh();
        if part >= self.session.parts.len() {
            return Err("no such part".into());
        }
        let mut label = player
            .name
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty());
        if self.session.instrument_of(part) != instrument {
            self.instrument_picked = true;
            // "Alto Sax 1" no longer fits what is now a flute part.
            let says = label.and_then(transcribr_pipeline::instrument::parse);
            label = label.filter(|_| says.is_none_or(|i| Some(i.name) == instrument));
        }
        let instrument = instrument.map(str::to_string);
        self.session.set_instrument_of(part, instrument);
        self.session.parts[part].transposition = transposition;
        self.session.parts[part].joined = part > 0 && player.joined;
        self.session.parts[part].label = None;
        // A name it would have anyway goes on following the instrument.
        let own = transcribr_pipeline::part_name(&self.session, part);
        let label = label.filter(|l| own.as_deref() != Some(l));
        self.session.parts[part].label = label.map(str::to_string);
        self.note_players();
        Ok(())
    }

    /// The score with the choices made, written and verified, as
    /// `.mxl` if `mxl` is set.
    pub fn write(&mut self, mxl: bool) -> transcribr_pipeline::Written {
        self.refresh();
        let (score, _) = transcribr_pipeline::output_score(&self.session);
        transcribr_pipeline::write_session(&self.session, &score, mxl)
    }
}

/// The instrument called `name`; an error if there is none.
fn known(name: Option<&str>) -> Result<Option<Instrument>, String> {
    name.map(|name| {
        transcribr_pipeline::instrument::parse(name)
            .ok_or_else(|| format!("unknown instrument {name:?}"))
    })
    .transpose()
}

/// An id no other document has had.
pub fn next_id() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed)
}

/// Reads `lines` of `structure` again on `pages`, of which it needs those
/// the lines are on, as PNG. `on_line` is called before each line with its
/// index.
/// This takes a while.
pub fn reread(
    structure: &Structure,
    lines: &[RereadLine],
    pages: &BTreeMap<usize, Arc<[u8]>>,
    on_line: impl FnMut(usize),
) -> Vec<Reread> {
    let page = |index: usize| decoded(pages.get(&index)?);
    transcribr_pipeline::reread(structure, lines, page, on_line)
}

/// Finds the staves and bars of line `line` of `structure`, just drawn in
/// (or `clicked` at that row), on its page, given as PNG, and which parts
/// the staves are. Returns whether there were any staves. This takes a
/// moment.
pub fn find_bars(structure: &mut Structure, line: usize, png: &[u8], clicked: Option<u32>) -> bool {
    let Some(page) = decoded(png) else {
        return false;
    };
    let staves = transcribr_pipeline::find_staves(structure, line, &page, clicked);
    let any = staves.is_some();
    if let Some(staves) = staves {
        structure.systems[line].staves = staves;
    }
    let read = transcribr_pipeline::find_bars(structure, line, &page);
    if read.is_some_and(|read| structure.fill_line(line, &read)) {
        return true;
    }
    if any {
        let staves = structure.systems[line].staves.len();
        structure.match_parts(line, &vec![(None, None); staves]);
    }
    any
}

pub(crate) fn decoded(png: &[u8]) -> Option<image::GrayImage> {
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?;
    Some(image.into_luma8())
}

/// Reads a page again from its `original`, given as PNG, put straight as
/// `adjust` says. This takes a while.
pub fn read_adjusted(original: &[u8], adjust: &Adjust) -> Result<RecognizedPage, String> {
    let page = decoded(original).ok_or("the page can't be opened")?;
    transcribr_pipeline::read_adjusted(&page, 300.0, adjust)
}

fn original_of(page: &RecognizedPage) -> Option<Arc<[u8]>> {
    page.original.as_ref().map(|image| png(image).into())
}

fn size_of(page: &RecognizedPage) -> PageSize {
    PageSize {
        width: page.image.width(),
        height: page.image.height(),
    }
}

/// Makes `structure`, of the pages `raw`, one that goes on from pages before
/// them. On its own, its first bar had to state a time and key even if the
/// page doesn't.
fn go_on(structure: &mut Structure, raw: &[RawPage]) {
    let kept = structure.without_removed(raw);
    let mut read = Structure::of(&kept);
    let (Some(bar), Some(read)) = (first_bar(structure), first_bar(&mut read)) else {
        return;
    };
    let measures: Vec<_> = kept
        .iter()
        .find_map(|p| p.systems.first())
        .iter()
        .flat_map(|s| &s.staves)
        .map(|s| s.measures.first())
        .collect();
    let unread = |k: usize| {
        measures
            .get(k)
            .copied()
            .flatten()
            .is_none_or(|m| m.key.is_none())
    };
    if bar.time == read.time && measures.iter().flatten().all(|m| m.time.is_none()) {
        bar.time = None;
    }
    for (k, key) in bar.keys.iter_mut().enumerate() {
        if *key == read.keys.get(k).copied().flatten() && unread(k) {
            *key = None;
        }
    }
}

fn first_bar(structure: &mut Structure) -> Option<&mut Bar> {
    structure
        .systems
        .iter_mut()
        .find_map(|s| s.bars.first_mut())
}

pub(crate) fn png(image: &image::GrayImage) -> Vec<u8> {
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .expect("encoding a PNG in memory can't fail");
    bytes
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use transcribr_ir::Heading;
    use transcribr_sanitize::{RawClef, RawMeasure, RawStaff, RawSystem};

    pub(crate) fn blank_page() -> RecognizedPage {
        let image = image::GrayImage::from_pixel(200, 100, image::Luma([255]));
        let layout = transcribr_omr::analyze_page(&image);
        RecognizedPage {
            display: image.clone(),
            original: None,
            flattened: false,
            image,
            layout,
            dpi: 300.0,
            angle: 0.0,
            exact: false,
        }
    }

    #[test]
    fn a_blank_page_opens_and_writes() {
        let mut doc = Doc::new(
            vec![PathBuf::from("/x/All of Me - Tenor Saxophone.pdf")],
            &[blank_page()],
        );
        let opened = doc.opened();
        assert_eq!(doc.title(), "All of Me - Tenor Saxophone");
        assert_eq!(opened.pages[0].width, 200);
        assert_eq!(&doc.pages[0][1..4], b"PNG");
        let written = doc.write(false);
        assert!(written.bytes.starts_with(b"<?xml"));
        let mxl = doc.write(true);
        assert!(mxl.bytes.starts_with(b"PK"));
        // The session must reach the window as JSON.
        assert!(serde_json::to_string(&opened).is_ok());
    }

    #[test]
    fn markings_are_set_and_written() {
        let mut doc = Doc::new(vec![PathBuf::from("/x/a.pdf")], &[blank_page()]);
        // As the window sends them.
        let markings: Vec<Marking> = serde_json::from_str(
            r#"[{"kind": "dynamic", "text": "mf", "offset": {"num": 1, "den": 4}, "below": true},
                {"kind": "hairpin", "crescendo": true, "offset": {"num": 1, "den": 2},
                 "to_measure": 0, "to": {"num": 1, "den": 1}, "below": true},
                {"kind": "chord", "text": "F♯m7", "offset": {"num": 3, "den": 4}, "below": false}]"#,
        )
        .unwrap();
        let now = doc.set_markings(0, 0, &markings).unwrap();
        assert_eq!(now.markings, markings);
        let xml = String::from_utf8(doc.write(false).bytes).unwrap();
        assert!(xml.contains("<mf/>") && xml.contains(r#"type="crescendo""#));
        assert!(xml.contains("minor-seventh"));
        assert!(doc.set_markings(0, 7, &markings).is_err());
    }

    #[test]
    fn bars_next_to_each_other_are_written_together() {
        let measure = || RawMeasure::default();
        let page = RawPage {
            systems: vec![RawSystem {
                staves: vec![RawStaff {
                    measures: vec![measure(), measure(), measure()],
                }],
                parts: Vec::new(),
            }],
            heading: Heading::default(),
        };
        let mut doc = Doc::new(vec![PathBuf::from("/x/a.pdf")], &[blank_page()]);
        doc.session = Session::from_pages(&[page]);
        doc.session.link(0, 1, 0).unwrap();

        // As the window sends them: a note held into the next bar, which is
        // a beat short.
        let note = |den: u32, tied: &str| {
            format!(
                r#"{{"cost": 0, "flags": [], "by_hand": true, "voices": [{{"tuplets": [], "events": [
                {{"kind": "notes", "duration": {{"num": 1, "den": {den}}}, "tied": [{tied}],
                  "pitches": [{{"step": "B", "alter": 0, "octave": 4}}]}}]}}]}}"#
            )
        };
        let held = note(1, r#"{"step": "B", "alter": 0, "octave": 4}"#);
        let (short, full) = (note(2, ""), note(1, ""));
        let bars: Vec<DraftBar> = serde_json::from_str(&format!(
            r#"[{{"measure": 0, "reading": {held}, "padded": null}},
                {{"measure": 1, "reading": {short}, "padded": {full}}},
                {{"measure": 2, "reading": {short}, "padded": null}}]"#
        ))
        .unwrap();
        let before = doc.session.clone();
        let drafted = doc.draft(0, &bars);
        assert_eq!(doc.session, before);
        assert!(drafted[0].short.is_none() && drafted[1].short.is_some());
        let second = &drafted[1].drawn.as_ref().unwrap().snippet.musicxml;
        assert!(second.contains(r#"<tied type="stop"/>"#), "{second}");
        assert!(drafted[2].drawn.is_err());

        // None is taken if one can't be.
        let edits = |last: &str| -> Vec<EditedBar> {
            serde_json::from_str(&format!(
                r#"[{{"measure": 0, "reading": {held}}}, {{"measure": 1, "reading": {last}}},
                    {{"measure": 2, "reading": null}}]"#
            ))
            .unwrap()
        };
        assert!(doc.edit(0, edits(&short)).is_err());
        assert_eq!(doc.session, before);

        let readings = doc.edit(0, edits(&full)).unwrap();
        let measures = &doc.session.parts[0].measures;
        assert!(measures.iter().all(|m| m.reviewed));
        assert_eq!(measures[1].same_as, None);
        assert!(measures[1].readings[readings[1]].by_hand);
        assert!(!measures[2].readings[readings[2]].by_hand);
    }

    /// A page as photographed: `staves` staves with barlines, upside down.
    fn photo(staves: u32) -> image::GrayImage {
        image::GrayImage::from_fn(900, 200 + 150 * staves, |x, y| {
            let y = 199 + 150 * staves - y;
            let down = (y.max(100) - 100) % 150;
            let on = (100..100 + 150 * staves).contains(&y) && down <= 49;
            let line = down % 12 < 2;
            let bar = (x.max(80) - 80) % 180 < 2;
            let ink = on && (80..802).contains(&x) && (line || bar);
            image::Luma([if ink { 20 } else { 240 }])
        })
    }

    #[test]
    fn one_page_is_read_again_and_the_others_kept() {
        let read = |turns, staves| {
            let adjust = Adjust {
                turns,
                corners: None,
                flatten: false,
            };
            let page = photo(staves);
            transcribr_pipeline::read_adjusted(&page, 300.0, &adjust).unwrap()
        };
        let pages = [read(2, 2), read(1, 2), read(2, 1)];
        let mut doc = Doc::new(vec![PathBuf::from("/x/a.jpg")], &pages);
        let lines =
            |doc: &Doc| -> Vec<usize> { doc.structure.systems.iter().map(|s| s.page).collect() };
        // On its side, nothing is found on the second.
        assert_eq!(lines(&doc), [0, 0, 2]);
        assert_eq!(doc.opened().adjustable, [true; 3]);
        assert_eq!(doc.original(1), Some(&png(&photo(2)).into()));

        // The last bar, on the last page, is chosen.
        let last = doc.session.parts[0].measures.len() - 1;
        doc.choose(0, last, 0).unwrap();
        doc.structure.systems[0].bars.pop();
        let (id, kept) = (doc.id, doc.structure.systems[0].clone());
        let adjust: Adjust =
            serde_json::from_str(r#"{"turns": 2, "corners": null, "flatten": true}"#).unwrap();
        let again = read_adjusted(doc.original(1).unwrap(), &adjust).unwrap();
        doc.replace_page(1, &again, adjust.clone()).unwrap();
        assert_eq!(lines(&doc), [0, 0, 1, 1, 2]);
        assert_eq!(doc.structure.systems[0], kept);
        assert_ne!(doc.id, id);
        assert_eq!(doc.adjusted, [None, Some(adjust.clone()), None]);
        assert_eq!(doc.sizes[1].width, again.image.width());
        assert_eq!(doc.original(1), Some(&png(&photo(2)).into()));
        assert!(!doc.bars_checked);
        // It goes on from the page before: no time or key of its own.
        assert_eq!(doc.structure.systems[2].bars[0].time, None);
        assert_eq!(doc.structure.systems[2].bars[0].keys, [None]);
        let measures = &doc.session.parts[0].measures;
        assert!(measures[measures.len() - 1].reviewed);
        assert_eq!(measures.iter().filter(|m| m.reviewed).count(), 1);
        assert!(doc.replace_page(3, &again, adjust).is_err());
    }

    #[test]
    fn an_adjusted_page_is_undone() {
        let page = photo(2);
        let as_scanned: Adjust =
            serde_json::from_str(r#"{"turns": 0, "corners": null, "flatten": false}"#).unwrap();
        let read = transcribr_pipeline::read_adjusted(&page, 300.0, &as_scanned).unwrap();
        let mut project = crate::project::Project::default();
        project.add(vec![Doc::new(vec![PathBuf::from("/x/a.jpg")], &[read])]);
        let last = project.current().session.parts[0].measures.len() - 1;
        project.current().choose(0, last, 0).unwrap();
        let first = project.state();
        let look = |project: &mut crate::project::Project| {
            let doc = project.current();
            (
                doc.id,
                doc.structure.clone(),
                doc.session.clone(),
                doc.adjusted.clone(),
                doc.pages.clone(),
            )
        };
        let was = look(&mut project);

        let cut: Adjust = serde_json::from_str(
            r#"{"turns": 2, "corners": [[0, 0], [1, 0], [1, 0.6], [0, 0.6]], "flatten": false}"#,
        )
        .unwrap();
        let again = read_adjusted(project.current().original(0).unwrap(), &cut).unwrap();
        project.current().replace_page(0, &again, cut).unwrap();
        project.changed();
        project.remember(first);
        let adjusted = look(&mut project);
        assert_ne!(adjusted.1, was.1);
        assert_ne!(adjusted.4, was.4);

        assert!(project.step(false));
        assert!(look(&mut project) == was);
        assert!(project.step(true));
        assert!(look(&mut project) == adjusted);
    }

    #[test]
    fn checked_bars_rebuild_the_session() {
        let mut doc = Doc::new(
            vec![PathBuf::from("/x/All of Me - Tenor Saxophone.pdf")],
            &[blank_page()],
        );
        assert!(!doc.opened().bars_checked);
        let structure = doc.opened().structure;
        doc.set_structure(structure.clone());
        let opened = doc.opened();
        assert!(opened.bars_checked);
        assert_eq!(opened.structure, structure);
        assert_eq!(doc.session.instrument.as_deref(), Some("Tenor Saxophone"));
    }

    /// Someone without a name who plays `instrument`.
    pub fn on(instrument: Option<&str>) -> Player {
        Player {
            instrument: instrument.map(str::to_string),
            ..Player::default()
        }
    }

    #[test]
    fn the_instrument_is_guessed_and_can_be_changed() {
        let mut doc = Doc::new(
            vec![PathBuf::from("/x/All of Me - Tenor Saxophone.pdf")],
            &[blank_page()],
        );
        assert_eq!(doc.session.instrument.as_deref(), Some("Tenor Saxophone"));
        let tenor = String::from_utf8(doc.write(false).bytes).unwrap();
        assert!(tenor.contains("<octave-change>-1</octave-change>"));

        doc.set_player(0, &on(Some("alto sax"))).unwrap();
        assert_eq!(doc.session.instrument.as_deref(), Some("Alto Saxophone"));
        let alto = String::from_utf8(doc.write(false).bytes).unwrap();
        assert!(alto.contains("<part-name>Alto Saxophone</part-name>"));
        assert!(alto.contains("<chromatic>-9</chromatic>"));

        doc.set_player(0, &on(None)).unwrap();
        let plain = String::from_utf8(doc.write(false).bytes).unwrap();
        assert!(!plain.contains("<transpose>"));
        assert!(doc.set_player(0, &on(Some("kazoo"))).is_err());
    }

    #[test]
    fn what_the_page_says_goes_into_the_score() {
        let mut page = blank_page();
        page.layout.heading = Heading {
            title: Some("All of Me".into()),
            composer: Some("Gerald Marks".into()),
            part: Some("Tenor Sax 2".into()),
            ..Heading::default()
        };
        let lines = Structure::of(&[page.layout.to_raw_page()]);
        let mut doc = Doc::new(vec![PathBuf::from("/x/scan.pdf")], &[blank_page()]);
        doc.raw = vec![RawPage {
            systems: vec![RawSystem {
                staves: vec![RawStaff {
                    measures: vec![RawMeasure::default()],
                }],
                parts: Vec::new(),
            }],
            heading: page.layout.heading.clone(),
        }];
        doc.set_structure(lines);
        doc.set_player(0, &on(Some("tenor sax"))).unwrap();
        let score = String::from_utf8(doc.write(false).bytes).unwrap();
        assert!(score.contains("<work-title>All of Me</work-title>"));
        assert!(score.contains("Gerald Marks</creator>"));
        assert!(score.contains("<part-name>Tenor Sax 2</part-name>"));
        // Another instrument isn't called what the page says.
        doc.set_player(0, &on(Some("trumpet"))).unwrap();
        let score = String::from_utf8(doc.write(false).bytes).unwrap();
        assert!(score.contains("<part-name>Trumpet in B♭</part-name>"));
    }

    #[test]
    fn joined_pages_go_on_in_the_time_and_key_before_them() {
        // One bar on a page of its own, stating what is given.
        let page = |key, time| {
            let measure = RawMeasure {
                bounds: Some(Bounds {
                    x0: 0,
                    y0: 20,
                    x1: 99,
                    y1: 60,
                }),
                key,
                time,
                ..RawMeasure::default()
            };
            let staff = RawStaff {
                measures: vec![measure],
            };
            let mut doc = Doc::new(vec![PathBuf::from("/x/a.pdf")], &[blank_page()]);
            doc.raw = vec![RawPage {
                heading: Default::default(),
                systems: vec![RawSystem {
                    staves: vec![staff],
                    parts: Vec::new(),
                }],
            }];
            doc.structure = Structure::of(&doc.raw);
            doc
        };
        let mut doc = page(Some(2), Some((3, 4)));
        doc.append(page(None, None));
        doc.append(page(Some(-1), None));
        let bars: Vec<&Bar> = doc.structure.systems.iter().flat_map(|s| &s.bars).collect();
        let times: Vec<_> = bars.iter().map(|b| b.time).collect();
        assert_eq!(times, [Some((3, 4)), None, None]);
        let keys: Vec<_> = bars.iter().map(|b| b.keys[0]).collect();
        assert_eq!(keys, [Some(2), None, Some(-1)]);
        assert_eq!(doc.session.parts[0].measures.len(), 3);
    }

    /// A page with two lines of two bars, each bar with four quarters of
    /// their own staff position, as a scan.
    fn sheet() -> Doc {
        // Read by the pixel tests, whatever models are installed here.
        std::env::set_var("TRANSCRIBR_DETECTOR", "");
        let mut image = image::GrayImage::from_pixel(700, 400, image::Luma([255]));
        let mut fill = |x: std::ops::Range<u32>, y: std::ops::Range<u32>| {
            for y in y {
                for x in x.clone() {
                    image.put_pixel(x, y, image::Luma([0]));
                }
            }
        };
        for top in [80, 260] {
            for line in 0..5 {
                fill(40..660, top + 16 * line..top + 16 * line + 2);
            }
            for x in [350, 658] {
                fill(x..x + 2, top..top + 66);
            }
            for i in 0..8 {
                // Heads on the middle line, stems up.
                let x = 100 + 65 * i + 20 * (i / 4);
                fill(x..x + 19, top + 26..top + 41);
                fill(x + 17..x + 19, top - 16..top + 33);
            }
        }
        let page = RecognizedPage {
            layout: transcribr_omr::analyze_page(&image),
            display: image.clone(),
            original: None,
            flattened: false,
            image,
            dpi: 300.0,
            angle: 0.0,
            exact: false,
        };
        Doc::new(vec![PathBuf::from("/x/a.png")], &[page])
    }

    /// Reads what `structure` needs read, then sets it, as the window has
    /// it done. Returns how many bars were read.
    fn confirm(doc: &mut Doc, structure: &Structure) -> usize {
        let lines = doc.to_reread(structure);
        let pages = doc.pages.iter().cloned().enumerate().collect();
        let found = reread(structure, &lines, &pages, |_| {});
        let count = found.len();
        doc.reread.extend(found);
        doc.set_structure(structure.clone());
        count
    }

    fn json(value: &impl Serialize) -> String {
        serde_json::to_string(value).unwrap()
    }

    #[test]
    fn a_line_deleted_and_drawn_in_again_reads_the_same() {
        let mut doc = sheet();
        let as_read = doc.structure.clone();
        assert_eq!(as_read.systems.len(), 2);
        assert_eq!(as_read.systems[1].bars.len(), 2);
        let raw = doc.raw.clone();
        let events = |doc: &Doc| -> Vec<String> {
            let applied = doc.structure.apply_with(&doc.raw, &doc.reread);
            let staff = &applied[0].systems[1].staves[0];
            staff.measures.iter().map(|m| json(&m.events)).collect()
        };
        assert_eq!(confirm(&mut doc, &as_read), 0, "nothing has changed");
        let before = events(&doc);
        assert_eq!(raw[0].systems[1].staves[0].measures[1].events.len(), 4);

        // Drawn a third of a space too high.
        let mut structure = as_read.clone();
        let line = &mut structure.systems[1];
        line.added = true;
        line.staves[0] = (line.staves[0].0 - 5, line.staves[0].1 - 5);
        assert_eq!(confirm(&mut doc, &structure), 2);
        assert_eq!(events(&doc), before);
        let session = json(&doc.session);
        // Not again, and what someone says about a bar needs no reading.
        structure.systems[1].bars[1].keys = vec![Some(2)];
        assert_eq!(confirm(&mut doc, &structure), 0);

        // The recognized line back: all as it was.
        assert_eq!(confirm(&mut doc, &as_read), 0);
        assert_ne!(json(&doc.session), session);
        assert_eq!(json(&doc.raw), json(&raw));
        let mut fresh = Session::from_pages(&as_read.apply(&raw));
        fresh.link_lookalikes();
        assert_eq!(json(&doc.session.parts), json(&fresh.parts));
    }

    #[test]
    fn a_line_drawn_in_gets_its_bars() {
        let doc = sheet();
        let as_read = &doc.structure;
        // Drawn over the staff exactly, loosely around the notes, and too
        // narrow.
        for (staff, x0, x1) in [
            ((260, 325), 40, 659),
            ((225, 345), 20, 680),
            ((262, 320), 200, 500),
        ] {
            let mut structure = as_read.clone();
            let line = &mut structure.systems[1];
            line.added = true;
            line.staves = vec![staff];
            line.bars.truncate(1);
            (line.bars[0].x0, line.bars[0].x1) = (x0, x1);
            // Two staves are expected, but there is one.
            if x0 == 20 {
                structure.systems[1].staves = vec![(225, 284), (285, 345)];
            }
            assert!(find_bars(&mut structure, 1, &doc.pages[0], None));
            let line = &mut structure.systems[1];
            assert!(line.added);
            (line.added, line.system) = (false, 1);
            // Its staff lines' ends, give or take a pixel.
            let left = &mut line.bars[0].x0;
            assert!((39..=41).contains(left), "drawn at {staff:?}: {left}");
            *left = 40;
            assert_eq!(&structure, as_read, "drawn at {staff:?}");
        }
        // Clicked on, with two staves guessed around it.
        let mut structure = as_read.clone();
        structure.systems[1].added = true;
        structure.systems[1].staves = vec![(265, 305), (320, 360)];
        structure.systems[1].bars.truncate(1);
        assert!(find_bars(&mut structure, 1, &doc.pages[0], Some(290)));
        assert_eq!(structure.systems[1].staves, as_read.systems[1].staves);
        assert_eq!(structure.systems[1].bars.len(), 2);
        // No staff there: it stays as drawn.
        let mut structure = as_read.clone();
        structure.systems[1].staves = vec![(365, 395)];
        let drawn = structure.clone();
        assert!(!find_bars(&mut structure, 1, &doc.pages[0], None));
        assert_eq!(structure, drawn);
    }

    #[test]
    fn bars_someone_has_checked_are_not_read_again() {
        let mut doc = sheet();
        let mut structure = doc.structure.clone();
        confirm(&mut doc, &structure);
        doc.choose(0, 2, 0).unwrap();
        // The second line's height is corrected: its first bar is checked.
        structure.systems[1].staves[0].1 += 3;
        let lines = doc.to_reread(&structure);
        assert_eq!(lines.len(), 1);
        assert_eq!((lines[0].line, &lines[0].bars[..]), (1, &[(0, 1)][..]));
        assert_eq!(confirm(&mut doc, &structure), 1);
        assert!(doc.session.parts[0].measures[2].reviewed);

        // Its bars joined, that choice is gone, and it is read again; one
        // on the other line stays.
        doc.choose(0, 0, 0).unwrap();
        let line: &mut SystemBars = &mut structure.systems[1];
        line.bars[0].x1 = line.bars[1].x1;
        line.bars.pop();
        assert_eq!(confirm(&mut doc, &structure), 1);
        let measures = &doc.session.parts[0].measures;
        assert_eq!(measures.len(), 3);
        assert!(measures[0].reviewed && !measures[2].reviewed);
    }

    #[test]
    fn bars_read_again_go_with_their_page() {
        let mut doc = sheet();
        let mut structure = doc.structure.clone();
        structure.systems[1].added = true;
        assert_eq!(confirm(&mut doc, &structure), 2);
        let id = doc.id;
        let mut first = sheet();
        first.append(doc);
        assert_eq!((first.raw.len(), first.exact.len()), (2, 2));
        assert!(first.reread.iter().all(|r| r.page == 1));
        let joined = first.structure.clone();
        assert_eq!(confirm(&mut first, &joined), 0);
        let second = first.split_off(1).unwrap();
        assert!(first.reread.is_empty());
        assert_eq!((second.reread.len(), second.exact.len()), (2, 1));
        assert!(second.reread.iter().all(|r| r.page == 0));
        assert!(second.to_reread(&second.structure).is_empty());
        assert!(second.id != id && second.id != first.id);
    }

    #[test]
    fn splitting_off_pages_leaves_each_document_the_parts_that_play_in_it() {
        // A soloist in treble on the first page, then two others.
        let staff = |y0: u32, clef, key| RawStaff {
            measures: vec![RawMeasure {
                bounds: Some(Bounds {
                    x0: 10,
                    y0,
                    x1: 90,
                    y1: y0 + 20,
                }),
                clef: Some(clef),
                key: Some(key),
                time: Some((4, 4)),
                ..RawMeasure::default()
            }],
        };
        let page = |staves, parts| RawPage {
            systems: vec![RawSystem { staves, parts }],
            ..RawPage::default()
        };
        let (treble, bass) = (RawClef::Treble, RawClef::Bass);
        let mut first = sheet();
        first.raw = vec![
            page(vec![staff(10, treble, 1)], vec![0]),
            page(vec![staff(10, treble, 2), staff(50, bass, 3)], vec![1, 2]),
        ];
        first.exact = vec![true; 2];
        first.pages = vec![Vec::new().into(); 2];
        let size = PageSize {
            width: 100,
            height: 100,
        };
        first.sizes = vec![size; 2];
        first.structure = Structure::of(&first.raw);
        first.session = Session::from_pages(&first.raw);
        assert_eq!(first.session.parts.len(), 3);

        let second = first.split_off(1).unwrap();
        assert_eq!(
            (first.session.parts.len(), second.session.parts.len()),
            (1, 2)
        );
        assert_eq!(first.structure.systems[0].bars[0].keys, [Some(1)]);
        let bar = &second.structure.systems[0].bars[0];
        assert_eq!(bar.keys, [Some(2), Some(3)]);
        assert_eq!(bar.clefs, [Some(treble), Some(bass)]);
    }

    #[test]
    fn names_follow_the_parts_as_the_bars_say() {
        let player = |name: &str| Player {
            name: Some(name.into()),
            ..Player::default()
        };
        let names = |doc: &Doc| -> Vec<Option<String>> {
            let parts = doc.session.parts.iter();
            parts.map(|p| p.label.clone()).collect()
        };
        let mut doc = sheet();
        let mut structure = doc.structure.clone();
        structure.players = vec![player("Lead")];
        doc.set_structure(structure.clone());
        assert_eq!(names(&doc), [Some("Lead".to_string())]);

        // Another part is put above it, on the first line.
        let line = &mut structure.systems[0];
        line.staves.insert(0, (1, 5));
        line.sources = vec![None, Some((line.system, 0))];
        line.parts = vec![0, 1];
        for line in &mut structure.systems[1..] {
            line.parts = vec![1];
        }
        for bar in structure.systems.iter_mut().flat_map(|l| &mut l.bars) {
            bar.keys.insert(0, bar.keys[0]);
            if !bar.clefs.is_empty() {
                bar.clefs.insert(0, bar.clefs[0]);
            }
        }
        structure.players = vec![Player::default(), player("Lead")];
        doc.set_structure(structure);
        assert_eq!(names(&doc), [None, Some("Lead".to_string())]);

        // Named afterwards, the bars say so too.
        let solo = Player {
            instrument: Some("Flute".into()),
            ..player("Solo")
        };
        doc.set_player(0, &solo).unwrap();
        assert_eq!(doc.structure.players, doc.session.players());
        assert_eq!(doc.structure.players[0].name.as_deref(), Some("Solo"));

        // As one instrument, at a pitch of its own.
        let piano = Player {
            instrument: Some("Piano".into()),
            transposition: Some("b-flat".into()),
            ..Player::default()
        };
        doc.set_player(0, &piano).unwrap();
        let below = Player {
            joined: true,
            ..Player::default()
        };
        doc.set_player(1, &below).unwrap();
        let xml = String::from_utf8(doc.write(false).bytes).unwrap();
        for (what, count) in [
            ("<score-part ", 1),
            ("<staves>2</staves>", 1),
            ("<chromatic>-2</chromatic>", 1),
        ] {
            assert_eq!(xml.matches(what).count(), count, "{what}");
        }
        // The first has none above it, and not every name is one.
        doc.set_player(0, &below).unwrap();
        assert!(!doc.session.parts[0].joined);
        let odd = Player {
            transposition: Some("h".into()),
            ..Player::default()
        };
        assert!(doc.set_player(0, &odd).is_err());
    }

    #[test]
    fn lines_taken_out_stay_out_when_parts_are_joined_and_split() {
        let mut first = sheet();
        let mut second = sheet();
        let lines = second.structure.systems.len();
        let gone = second.structure.systems.remove(1);
        second.structure.removed.push((0, gone.system));
        second.set_structure(second.structure.clone());
        let alone = second.session.parts[0].measures.len();
        let before = first.session.parts[0].measures.len();
        assert!(alone < before);

        first.append(second);
        assert_eq!(first.structure.removed, [(1, gone.system)]);
        assert_eq!(first.session.parts[0].measures.len(), before + alone);

        let second = first.split_off(1).unwrap();
        assert!(first.structure.removed.is_empty());
        assert_eq!(second.structure.removed, [(0, gone.system)]);
        assert_eq!(second.structure.systems.len(), lines - 1);
        assert_eq!(second.session.parts[0].measures.len(), alone);
    }
}

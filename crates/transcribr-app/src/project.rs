//! The score being made: one or more parts of the same piece, each a
//! [`Doc`] of its own, in the order they have in the score. One of them
//! is being worked on. Nothing here knows about the window.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use transcribr_musicxml::{assemble, common_prefix, own_part, Assembly, Files, MergeInput};
use transcribr_pipeline::compare::{self, Disagreement, Outline};
use transcribr_pipeline::instrument::{parse, score_order};
use transcribr_sanitize::{Player, Session};

use crate::doc::Doc;
use crate::work;

/// How many changes can be undone.
const STEPS: usize = 100;

#[derive(Default)]
pub struct Project {
    /// Shared with the score as it was before the last changes, so that
    /// only the parts changed are there several times.
    docs: Vec<Arc<Doc>>,
    current: usize,
    /// The score before each of the last changes, and after each of those
    /// undone.
    undo: Vec<State>,
    redo: Vec<State>,
    /// Where the score was last saved, if nothing has changed since: one
    /// file, or several.
    saved: Vec<PathBuf>,
    /// How it is made into files.
    pub making: Making,
    /// How many times the score has changed.
    changes: u64,
    /// The file the work was last saved to or opened from.
    pub file: Option<PathBuf>,
}

/// How the score is made into files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Making {
    pub files: Split,
    /// Write out the repeats of parts where others have them written out.
    pub write_out_repeats: bool,
    /// Give all parts the same key signatures; the notes stay the same.
    pub same_keys: bool,
}

/// Which files to make.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Split {
    One,
    /// Parts that don't agree with the others in files of their own.
    Disagreeing,
    Each,
}

impl Default for Making {
    fn default() -> Making {
        Making {
            files: Split::One,
            write_out_repeats: true,
            same_keys: true,
        }
    }
}

impl From<Making> for Assembly {
    fn from(making: Making) -> Assembly {
        Assembly {
            files: match making.files {
                Split::One => Files::One,
                Split::Disagreeing => Files::Agreeing,
                Split::Each => Files::Each,
            },
            write_out_repeats: making.write_out_repeats,
            same_keys: making.same_keys,
        }
    }
}

/// The score at some time.
#[derive(Clone)]
pub struct State {
    docs: Vec<Arc<Doc>>,
    current: usize,
}

/// What the window is told about the score.
#[derive(Debug, Serialize)]
pub struct ProjectView {
    pub title: String,
    /// From the top.
    pub parts: Vec<PartView>,
}

/// What the window lists about a part.
#[derive(Debug, Serialize)]
pub struct PartView {
    /// The name it was given, or else its file's, without what all the
    /// parts' names share.
    pub label: String,
    /// Who plays each of its staves: one, or those of a score.
    pub players: Vec<Player>,
    pub bars: usize,
    pub bars_checked: bool,
    /// Measures recognition is unsure of, not checked yet.
    pub flagged: usize,
    /// Measures whose reading a person picked or wrote.
    pub reviewed: usize,
    /// Measures, and how many of them a person has checked: itself or the
    /// one whose music it plays.
    pub measures: usize,
    pub checked: usize,
    /// How many things about it the other parts contradict.
    pub disagreements: usize,
    pub current: bool,
}

/// A part of the score and who plays it: a file can hold several.
#[derive(Debug, PartialEq, Serialize)]
pub struct PlayerView {
    /// Which of the files' parts it is in, and which staff there.
    pub doc: usize,
    pub part: usize,
    /// What it is called in the score.
    pub name: String,
    /// That was printed or given, and isn't just the instrument's name.
    pub named: bool,
    pub instrument: Option<String>,
    /// How it sounds, if not as its instrument usually does.
    pub transposition: Option<String>,
    /// It is a further staff of the part above.
    pub joined: bool,
}

/// A score of some or all of the parts, written out.
pub struct ScoreFile {
    pub musicxml: String,
    /// What its parts are called.
    pub parts: Vec<String>,
    pub bars: usize,
    pub warnings: Vec<String>,
}

/// The score, written out.
pub struct Output {
    /// At least one.
    pub files: Vec<ScoreFile>,
    /// What was done to parts so that they fit with the others.
    pub mended: Vec<String>,
    /// The parts that failed verification and are blank for that reason.
    pub blank: Vec<String>,
    /// There is a file for each part.
    pub each: bool,
    /// How many times the score had changed, for [`Project::saved_as`].
    pub changes: u64,
}

impl Output {
    /// Where each file goes, if `path` is where the score is to be.
    pub fn paths(&self, path: &Path) -> Vec<PathBuf> {
        let names: Vec<Vec<String>> = self.files.iter().map(|f| f.parts.clone()).collect();
        transcribr_pipeline::merge::outputs(path, &names, self.each)
    }
}

/// Which of `paths` belong together: each PDF is a part, and images are
/// the pages of one, as a scanner makes them. Saved work is on its own,
/// with the parts it has.
pub fn group(paths: Vec<PathBuf>) -> Vec<Vec<PathBuf>> {
    let mut groups: Vec<Vec<PathBuf>> = Vec::new();
    let mut images: Option<usize> = None;
    for path in paths {
        let is_pdf = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
        match images {
            _ if is_pdf || work::is_work(&path) => groups.push(vec![path]),
            Some(at) => groups[at].push(path),
            None => {
                images = Some(groups.len());
                groups.push(vec![path]);
            }
        }
    }
    groups
}

impl State {
    /// As a score of its own.
    pub fn into_project(self) -> Project {
        Project {
            docs: self.docs,
            current: self.current,
            ..Project::default()
        }
    }

    /// Selects the part that differs from `now`, and the bar in it. With
    /// other parts than now, it stays where it was.
    fn go_to_change(&mut self, now: &State, again: bool) {
        let same_parts = self.docs.len() == now.docs.len()
            && self.docs.iter().zip(&now.docs).all(|(a, b)| a.id == b.id);
        if !same_parts {
            return;
        }
        self.current = now.current;
        // The one being worked on first.
        let mut order: Vec<usize> = (0..self.docs.len()).collect();
        order.sort_by_key(|&i| i != now.current);
        for i in order {
            if let Some(place) = self.docs[i].change_from(&now.docs[i], again) {
                Arc::make_mut(&mut self.docs[i]).place = Some(place);
                self.current = i;
                return;
            }
        }
        // Something else about them, like who plays: stay.
        let place = now.docs[self.current].place;
        Arc::make_mut(&mut self.docs[self.current]).place = place;
    }
}

impl Project {
    /// The parts of saved work, at least one, in their order.
    pub fn new(docs: Vec<Doc>, current: usize) -> Project {
        let current = current.min(docs.len() - 1);
        Project {
            docs: docs.into_iter().map(Arc::new).collect(),
            current,
            ..Project::default()
        }
    }

    pub fn docs(&self) -> &[Arc<Doc>] {
        &self.docs
    }

    pub fn into_docs(self) -> Vec<Doc> {
        self.docs.into_iter().map(Arc::unwrap_or_clone).collect()
    }

    /// The score as it is, to [`Project::remember`] once it has changed or
    /// to save meanwhile.
    pub fn state(&self) -> State {
        State {
            docs: self.docs.clone(),
            current: self.current,
        }
    }

    /// How many times the score has changed.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// The score was `before` until the change just made, which can now be
    /// undone.
    pub fn remember(&mut self, before: State) {
        self.redo.clear();
        // Nothing was open.
        if before.docs.is_empty() {
            return;
        }
        if self.undo.len() == STEPS {
            self.undo.remove(0);
        }
        self.undo.push(before);
    }

    /// Whether there is something to undo, and to redo.
    pub fn history(&self) -> (bool, bool) {
        (!self.undo.is_empty(), !self.redo.is_empty())
    }

    /// Undoes the last change, or with `again` makes the last one undone
    /// again, and goes to where it was. False if there is none.
    pub fn step(&mut self, again: bool) -> bool {
        let from = if again {
            &mut self.redo
        } else {
            &mut self.undo
        };
        let Some(mut to) = from.pop() else {
            return false;
        };
        let now = self.state();
        to.go_to_change(&now, again);
        let other = if again {
            &mut self.undo
        } else {
            &mut self.redo
        };
        other.push(now);
        self.docs = to.docs;
        self.current = to.current;
        self.changed();
        true
    }

    /// Which of [`Project::docs`] is being worked on.
    pub fn current_index(&self) -> usize {
        self.current
    }

    /// Adds parts, each at its instrument's place in a score, and selects
    /// the topmost of them.
    pub fn add(&mut self, docs: Vec<Doc>) {
        let mut first = None;
        for doc in docs {
            let order = |d: &Doc| score_order(d.session.instrument.as_deref());
            let own = order(&doc);
            // After those before it, wherever a person has moved them.
            let at = self
                .docs
                .iter()
                .rposition(|d| order(d) <= own)
                .map_or(0, |i| i + 1);
            self.docs.insert(at, Arc::new(doc));
            first = Some(match first {
                Some(first) if at > first => first,
                _ => at,
            });
        }
        self.current = first.unwrap_or(self.current);
        self.changed();
    }

    /// The part being worked on. There is always one once parts have been
    /// added.
    pub fn current(&mut self) -> &mut Doc {
        Arc::make_mut(&mut self.docs[self.current])
    }

    pub fn part(&mut self, index: usize) -> Result<&mut Doc, String> {
        let doc = self.docs.get_mut(index).ok_or("no such part")?;
        Ok(Arc::make_mut(doc))
    }

    pub fn select(&mut self, index: usize) -> Result<(), String> {
        self.part(index)?;
        self.current = index;
        Ok(())
    }

    pub fn move_part(&mut self, from: usize, to: usize) -> Result<(), String> {
        self.part(from)?;
        self.part(to)?;
        let doc = self.docs.remove(from);
        self.docs.insert(to, doc);
        self.current = match self.current {
            c if c == from => to,
            c if from < c && c <= to => c - 1,
            c if to <= c && c < from => c + 1,
            c => c,
        };
        self.changed();
        Ok(())
    }

    pub fn remove(&mut self, index: usize) -> Result<(), String> {
        self.part(index)?;
        if self.docs.len() == 1 {
            return Err("it is the only part".into());
        }
        self.docs.remove(index);
        if self.current > index || self.current == self.docs.len() {
            self.current -= 1;
        }
        self.changed();
        Ok(())
    }

    /// Makes part `index` more pages of the part above it, and selects
    /// that.
    pub fn join(&mut self, index: usize) -> Result<(), String> {
        self.part(index)?;
        let above = index.checked_sub(1).ok_or("there is no part above it")?;
        let doc = Arc::unwrap_or_clone(self.docs.remove(index));
        Arc::make_mut(&mut self.docs[above]).append(doc);
        self.current = above;
        self.changed();
        Ok(())
    }

    /// Makes the pages of part `index` from `page` on (counting from 0) a
    /// part of their own, after it, and selects that: a file can hold
    /// several parts, one after the other.
    pub fn split(&mut self, index: usize, page: usize) -> Result<(), String> {
        let rest = self.part(index)?.split_off(page)?;
        self.docs.insert(index + 1, Arc::new(rest));
        self.current = index + 1;
        self.changed();
        Ok(())
    }

    /// The score isn't as it was saved any more.
    pub fn changed(&mut self) {
        self.saved.clear();
        self.changes += 1;
    }

    /// The score was saved at `paths` as [`Project::write`] gave it, after
    /// `changes` changes. It may have changed while it was being saved.
    pub fn saved_as(&mut self, paths: Vec<PathBuf>, changes: u64) {
        if changes == self.changes {
            self.saved = paths;
        }
    }

    /// The files the score is saved in as it is now; none if they aren't
    /// all there still.
    pub fn saved(&self) -> Vec<PathBuf> {
        if self.saved.iter().all(|p| p.is_file()) {
            self.saved.clone()
        } else {
            Vec::new()
        }
    }

    /// Sets how the score is made into files.
    pub fn set_making(&mut self, making: Making) {
        if self.making != making {
            self.making = making;
            self.changed();
        }
    }

    /// The folder to offer for saving in: the sheets', or if that is
    /// gone, the saved work's.
    pub fn folder(&self) -> Option<PathBuf> {
        let sheets = self.docs.iter().filter_map(|d| d.inputs.first());
        sheets
            .chain(&self.file)
            .filter_map(|f| f.parent())
            .find(|dir| dir.is_dir())
            .map(PathBuf::from)
    }

    /// Each part's file name, and how much of the start is the same.
    fn titles(&self) -> (Vec<String>, usize) {
        let mut titles: Vec<String> = self.docs.iter().map(|d| d.title()).collect();
        // Two parts for the same instrument in one file: numbered.
        let named = titles.clone();
        for (i, title) in titles.iter_mut().enumerate() {
            let alike = |t: &&String| *t == &named[i];
            if named.iter().filter(alike).count() > 1 {
                let number = named[..i].iter().filter(alike).count() + 1;
                *title = format!("{title} {number}");
            }
        }
        let common = common_prefix(&titles.iter().map(String::as_str).collect::<Vec<_>>());
        (titles, common)
    }

    /// The piece: the only file's name, or what the names share.
    pub fn title(&self) -> String {
        let (titles, common) = self.titles();
        match titles.as_slice() {
            [only] => only.clone(),
            [first, ..] => {
                let shared = first[..common].replace('_', " ");
                let shared = shared.trim_matches(|c: char| !c.is_alphanumeric());
                if shared.is_empty() { "score" } else { shared }.to_string()
            }
            [] => "score".to_string(),
        }
    }

    pub fn view(&self) -> ProjectView {
        ProjectView {
            title: self.title(),
            parts: self.parts(),
        }
    }

    fn parts(&self) -> Vec<PartView> {
        let (titles, common) = self.titles();
        let outlines: Vec<Outline> = self.docs.iter().map(|d| d.outline()).collect();
        self.docs
            .iter()
            .enumerate()
            .map(|(index, doc)| (index, doc, doc.players()))
            .map(|(index, doc, players)| PartView {
                label: given_name(&players).unwrap_or_else(|| own_part(&titles[index], common)),
                players,
                bars: outlines[index].bar_count(),
                bars_checked: doc.bars_checked(),
                flagged: doc.session.flagged().len(),
                reviewed: doc
                    .session
                    .parts
                    .iter()
                    .flat_map(|p| &p.measures)
                    .filter(|m| m.reviewed)
                    .count(),
                measures: doc.session.parts.iter().map(|p| p.measures.len()).sum(),
                checked: doc.checked(),
                disagreements: compare::disagreements(&outlines, index).len(),
                current: index == self.current,
            })
            .collect()
    }

    /// Bars changed but not finished with count.
    pub fn refresh(&mut self) {
        for doc in self.docs.iter_mut().filter(|d| d.stale) {
            Arc::make_mut(doc).refresh();
        }
    }

    /// Every part of the score, from the top.
    pub fn players(&self) -> Vec<PlayerView> {
        let (titles, common) = self.titles();
        let mut players = Vec::new();
        for (index, doc) in self.docs.iter().enumerate() {
            let session = &doc.session;
            for part in 0..session.parts.len() {
                let name = transcribr_pipeline::part_name(session, part);
                let label = own_part(&titles[index], common);
                let name = match (name, session.instrument_of(part)) {
                    (Some(name), Some(instrument)) => numbered(name, session, instrument, &label),
                    (Some(name), None) => name,
                    // As the merged score names it.
                    (None, _) if session.parts.len() == 1 && self.docs.len() > 1 => label,
                    (None, _) => session.parts[part].name.clone(),
                };
                players.push(PlayerView {
                    doc: index,
                    part,
                    name,
                    named: session.parts[part].label.is_some(),
                    instrument: session.instrument_of(part).map(str::to_string),
                    transposition: session.parts[part].transposition.clone(),
                    joined: session.parts[part].joined,
                });
            }
        }
        players
    }

    /// Where the selected part differs from what the others say.
    pub fn disagreements(&self) -> Vec<Disagreement> {
        let outlines: Vec<Outline> = self.docs.iter().map(|d| d.outline()).collect();
        compare::disagreements(&outlines, self.current)
    }

    /// The score, in as many files and mended as [`Project::making`] says.
    pub fn write(&mut self) -> Result<Output, String> {
        let (titles, common) = self.titles();
        let alone = self.docs.len() == 1;
        let mut blank = Vec::new();
        let mut inputs = Vec::new();
        for (doc, title) in self.docs.iter_mut().zip(titles) {
            let label = own_part(&title, common);
            let written = Arc::make_mut(doc).write(false);
            if written.fell_back_to_skeleton {
                blank.push(label.clone());
            }
            let mut musicxml =
                String::from_utf8(written.bytes).map_err(|e| format!("{label}: {e}"))?;
            if let (false, Some(name)) = (alone, doc.session.instrument_of(0)) {
                musicxml = with_desk(
                    musicxml,
                    name,
                    &numbered(name.into(), &doc.session, name, &label),
                );
            }
            inputs.push(MergeInput {
                name: title,
                musicxml,
            });
        }
        // The only part's own, unless something is done to it.
        let own = inputs.first().filter(|_| alone).map(|i| i.musicxml.clone());
        let made = assemble(&inputs, self.making.into()).map_err(|e| e.to_string())?;
        let untouched = made.scores.len() == 1 && made.repeats.is_empty() && made.keys.is_empty();
        let mut files: Vec<ScoreFile> = made
            .scores
            .into_iter()
            .map(|score| ScoreFile {
                musicxml: score.musicxml,
                parts: score.parts,
                bars: score.measures,
                warnings: score.warnings,
            })
            .collect();
        if let (true, Some(own)) = (untouched, own) {
            files[0].musicxml = own;
        }
        Ok(Output {
            files,
            mended: made.repeats.into_iter().chain(made.keys).collect(),
            blank,
            each: self.making.files == Split::Each,
            changes: self.changes,
        })
    }
}

/// What a sheet is called after who plays it: if that is one, with a name.
fn given_name(players: &[Player]) -> Option<String> {
    let (first, rest) = players.split_first()?;
    first.name.clone().filter(|_| rest.iter().all(|p| p.joined))
}

/// `name`, or "Alto Saxophone 2" if that is just the instrument's and the
/// part's file is called "Alto Sax 2" (`label`): which of several alike it
/// is, the instrument alone doesn't say.
fn numbered(name: String, session: &Session, instrument: &str, label: &str) -> String {
    let given = session.parts.iter().any(|p| p.label.is_some());
    if given || session.parts.len() != 1 || name != instrument {
        return name;
    }
    let numbers: Vec<&str> = label
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() == 1 && w.chars().all(|c| ('1'..='9').contains(&c)))
        .collect();
    match (numbers.as_slice(), parse(label)) {
        ([number], Some(_)) => format!("{name} {number}"),
        _ => name,
    }
}

/// Calls the part named after its `instrument` alone `name` instead.
fn with_desk(musicxml: String, instrument: &str, name: &str) -> String {
    let named = |name: &str| format!("<part-name>{name}</part-name>");
    let (old, new) = (named(instrument), named(name));
    if name == instrument || !musicxml.contains(&old) {
        return musicxml;
    }
    let musicxml = musicxml.replacen(&old, &new, 1);
    let Some(instrument) = parse(instrument) else {
        return musicxml;
    };
    let short = |name| {
        let short = instrument.sound_as(name).short_name;
        format!("<part-abbreviation>{short}</part-abbreviation>")
    };
    musicxml.replacen(&short(instrument.name), &short(name), 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::tests::blank_page;
    use transcribr_sanitize::{Bar, Structure, SystemBars};

    fn doc(path: &str) -> Doc {
        Doc::new(vec![PathBuf::from(path)], &[blank_page()])
    }

    /// Bars for a blank page: one line of `count`, in `key`.
    fn bars(count: u32, key: i8) -> Structure {
        Structure {
            players: Vec::new(),
            removed: Vec::new(),
            systems: vec![SystemBars {
                page: 0,
                system: 0,
                added: true,
                staves: vec![(20, 40)],
                parts: Vec::new(),
                sources: Vec::new(),
                dropped: Vec::new(),
                bars: (0..count)
                    .map(|i| Bar {
                        x0: i * 20,
                        x1: i * 20 + 19,
                        columns: Vec::new(),
                        time: (i == 0).then_some((4, 4)),
                        keys: vec![(i == 0).then_some(key)],
                        clefs: Vec::new(),
                        multi_rest: None,
                        structure: Default::default(),
                        flags: Vec::new(),
                    })
                    .collect(),
            }],
        }
    }

    fn player(instrument: Option<&str>, name: Option<&str>) -> Player {
        Player {
            instrument: instrument.map(str::to_string),
            name: name.map(str::to_string),
            ..Player::default()
        }
    }

    #[test]
    fn parts_that_disagree_can_have_files_of_their_own() {
        let mut p = project(&["Song-Flute", "Song-Oboe", "Song-Bass"]);
        for (i, (count, key)) in [(4, 0), (4, 2), (3, 0)].into_iter().enumerate() {
            p.part(i).unwrap().keep_bars(bars(count, key));
        }
        let paths = |p: &mut Project| -> Vec<String> {
            let output = p.write().unwrap();
            let paths = output.paths(Path::new("/x/Song.mscz"));
            paths.iter().map(|p| p.display().to_string()).collect()
        };
        assert_eq!(paths(&mut p), ["/x/Song.mscz"]);
        let changes = p.changes();
        p.set_making(Making {
            files: Split::Disagreeing,
            ..Making::default()
        });
        assert!(p.changes() > changes);
        // The key is mended, and the bar missing isn't.
        assert_eq!(p.write().unwrap().mended.len(), 1);
        assert_eq!(paths(&mut p), ["/x/Song.mscz", "/x/Song - Bass.mscz"]);
        p.set_making(Making {
            files: Split::Each,
            ..p.making
        });
        assert_eq!(paths(&mut p).len(), 3);
    }

    fn project(names: &[&str]) -> Project {
        let mut project = Project::default();
        project.add(names.iter().map(|n| doc(&format!("/x/{n}.pdf"))).collect());
        project
    }

    fn labels(project: &Project) -> Vec<String> {
        project.parts().into_iter().map(|p| p.label).collect()
    }

    #[test]
    fn pdfs_are_parts_and_images_are_pages() {
        let paths = ["a.pdf", "1.png", "b.PDF", "2.jpg"].map(PathBuf::from);
        let groups: Vec<Vec<String>> = group(paths.to_vec())
            .into_iter()
            .map(|g| g.iter().map(|p| p.display().to_string()).collect())
            .collect();
        assert_eq!(
            groups,
            [vec!["a.pdf"], vec!["1.png", "2.jpg"], vec!["b.PDF"]]
        );
    }

    #[test]
    fn parts_come_in_score_order() {
        let mut p = project(&["Song-Bass", "Song-Alto_Sax_1", "Song-Trombone"]);
        assert_eq!(p.title(), "Song");
        assert_eq!(labels(&p), ["Alto Sax 1", "Trombone", "Bass"]);
        // Added later, and the one to go on with.
        p.add(vec![doc("/x/Song-Alto_Sax_2.pdf")]);
        assert_eq!(labels(&p), ["Alto Sax 1", "Alto Sax 2", "Trombone", "Bass"]);
        assert!(p.parts()[1].current);
    }

    #[test]
    fn a_part_is_listed_by_the_name_it_was_given() {
        let mut p = project(&["Song-1", "Song-2"]);
        let before = labels(&p);
        let named = player(Some("Trumpet in B♭"), Some("Lead"));
        p.part(1).unwrap().set_player(0, &named).unwrap();
        assert_eq!(labels(&p), [before[0].as_str(), "Lead"]);
        assert_eq!(p.parts()[1].players, [named]);
        // Also as just given in its bars, and without one as before.
        let mut lines = bars(4, 0);
        lines.players = vec![player(None, Some("Solo"))];
        p.part(1).unwrap().keep_bars(lines);
        assert_eq!(labels(&p)[1], "Solo");
        p.part(1)
            .unwrap()
            .set_player(0, &player(None, None))
            .unwrap();
        assert_eq!(labels(&p), before);
    }

    #[test]
    fn the_selected_part_stays_selected_when_others_move() {
        let mut p = project(&["Song-Alto", "Song-Tenor", "Song-Bass"]);
        p.select(1).unwrap();
        p.move_part(0, 2).unwrap();
        assert_eq!(labels(&p), ["Tenor", "Bass", "Alto"]);
        assert!(p.parts()[0].current);
        p.move_part(2, 0).unwrap();
        assert!(p.parts()[1].current);
        p.remove(0).unwrap();
        assert!(p.parts()[0].current);
        p.select(1).unwrap();
        p.remove(1).unwrap();
        assert!(p.parts()[0].current);
        assert!(p.remove(0).is_err());
        assert!(p.select(3).is_err() && p.move_part(0, 3).is_err());
    }

    #[test]
    fn a_part_is_compared_with_the_others_as_it_is_edited() {
        let mut p = project(&["Song-Trombone", "Song-Bass", "Song-Guitar"]);
        for (i, count) in [4, 4, 3].into_iter().enumerate() {
            p.part(i).unwrap().keep_bars(bars(count, 0));
        }
        assert_eq!(labels(&p), ["Trombone", "Guitar", "Bass"]);
        let counts: Vec<usize> = p.parts().iter().map(|v| v.disagreements).collect();
        assert_eq!(counts, [0, 0, 1]);
        p.select(2).unwrap();
        assert_eq!(p.disagreements().len(), 1);
        p.current().keep_bars(bars(4, 0));
        assert_eq!(p.disagreements(), vec![]);
        assert!(!p.parts()[2].bars_checked);
    }

    #[test]
    fn several_parts_are_written_as_one_score() {
        let mut p = project(&["Song-Alto_Sax_1", "Song-Alto_Sax_2", "Song-Bass"]);
        for (i, count) in [4, 4, 3].into_iter().enumerate() {
            p.part(i).unwrap().keep_bars(bars(count, 0));
        }
        let output = p.write().unwrap();
        assert!(output.blank.is_empty());
        let output = &output.files[0];
        for name in ["Alto Saxophone 1", "Alto Saxophone 2", "Bass"] {
            let part = format!("<part-name>{name}</part-name>");
            assert_eq!(output.musicxml.matches(&part).count(), 1, "{name}");
        }
        assert!(output.musicxml.contains("<work-title>Song</work-title>"));
        // Bars not finished with count too, and the bass gets a fourth.
        assert_eq!(output.musicxml.matches("<measure ").count(), 12);
        assert!(output.warnings.iter().any(|w| w.starts_with("Bass")));
    }

    #[test]
    fn who_plays_can_be_changed_and_named() {
        let mut p = project(&["Song-Alto_Sax_1", "Song-Alto_Sax_2", "Song-Reeds"]);
        let names =
            |p: &Project| -> Vec<String> { p.players().into_iter().map(|v| v.name).collect() };
        assert_eq!(names(&p), ["Alto Saxophone 1", "Alto Saxophone 2", "Reeds"]);
        let reeds = p.part(2).unwrap();
        reeds
            .set_player(0, &player(Some("Flute"), Some(" Reed 3 ")))
            .unwrap();
        assert!(reeds.set_player(1, &player(None, None)).is_err());
        assert!(reeds.set_player(0, &player(Some("kazoo"), None)).is_err());
        p.part(1)
            .unwrap()
            .set_player(0, &player(Some("Clarinet in B♭"), None))
            .unwrap();
        assert_eq!(
            names(&p),
            ["Alto Saxophone 1", "Clarinet in B♭ 2", "Reed 3"]
        );
        let xml = p.write().unwrap().files[0].musicxml.clone();
        for wanted in [
            "<part-name>Reed 3</part-name>",
            "<instrument-sound>wind.flutes.flute</instrument-sound>",
            "<part-abbreviation>A. Sax. 1</part-abbreviation>",
            "<part-name>Clarinet in B♭ 2</part-name>",
        ] {
            assert!(xml.contains(wanted), "{wanted}");
        }
        // The name it would have anyway isn't one that stays.
        p.part(0)
            .unwrap()
            .set_player(0, &player(Some("Trombone"), Some("Trombone")))
            .unwrap();
        assert_eq!(p.part(0).unwrap().session.parts[0].label, None);
    }

    #[test]
    fn a_part_can_go_on_in_another_file() {
        let mut p = project(&["Song page 1", "Song page 2"]);
        for i in 0..2 {
            p.part(i).unwrap().keep_bars(bars(4, 0));
        }
        p.join(1).unwrap();
        assert_eq!(p.parts().len(), 1);
        let opened = p.current().opened();
        assert_eq!(opened.pages.len(), 2);
        let pages: Vec<usize> = opened.structure.systems.iter().map(|s| s.page).collect();
        assert_eq!(pages, [0, 1]);
        assert_eq!(opened.session.parts[0].measures.len(), 8);
        assert!(p.join(0).is_err());
    }

    #[test]
    fn a_file_of_several_parts_is_split_into_them() {
        let pages: Vec<_> = (0..3).map(|_| blank_page()).collect();
        let mut p = Project::default();
        p.add(vec![Doc::new(vec![PathBuf::from("/x/Song.pdf")], &pages)]);
        // A line of four bars on the first and the last page, in 2 sharps.
        let mut lines = bars(4, 2);
        let mut last = lines.systems[0].clone();
        last.page = 2;
        last.bars[0].keys = vec![None];
        last.bars[0].time = None;
        lines.systems.push(last);
        p.current().keep_bars(lines);

        assert!(p.split(0, 0).is_err() && p.split(0, 3).is_err());
        p.split(0, 1).unwrap();
        assert_eq!(labels(&p), ["page 1", "pages 2–3"]);
        assert_eq!(p.title(), "Song");
        assert!(p.parts()[1].current);
        let second = p.current().opened();
        assert_eq!(second.pages.len(), 2);
        let line = &second.structure.systems[0];
        assert_eq!(line.page, 1);
        // It states the time and key it starts in: those before it.
        assert_eq!(
            (line.bars[0].time, line.bars[0].keys.clone()),
            (Some((4, 4)), vec![Some(2)])
        );
        assert_eq!(second.session.parts[0].measures.len(), 4);
        assert_eq!(
            p.part(0).unwrap().opened().session.parts[0].measures.len(),
            4
        );

        // Named by what they're played on, once that is set.
        p.part(0)
            .unwrap()
            .set_player(0, &player(Some("alto sax"), None))
            .unwrap();
        p.part(1)
            .unwrap()
            .set_player(0, &player(Some("alto sax"), None))
            .unwrap();
        assert_eq!(labels(&p), ["Alto Saxophone 1", "Alto Saxophone 2"]);
        let output = p.write().unwrap();
        assert!(output.files[0]
            .musicxml
            .contains("<part-name>Alto Saxophone 2</part-name>"));
    }

    #[test]
    fn a_saved_score_is_current_until_something_changes() {
        let mut p = project(&["Song-Bass"]);
        let here = PathBuf::from(file!());
        let here = here
            .file_name()
            .map(|n| PathBuf::from("src").join(n))
            .unwrap();
        let written = p.write().unwrap().changes;
        p.saved_as(vec![here.clone()], written);
        assert_eq!(p.saved(), std::slice::from_ref(&here));
        p.changed();
        assert!(p.saved().is_empty());
        // Changed while it was being saved: the file isn't current.
        p.saved_as(vec![here], written);
        assert!(p.saved().is_empty());
    }

    #[test]
    fn changes_are_undone_and_redone_where_they_were() {
        let mut p = project(&["Song-Trombone", "Song-Bass"]);
        assert_eq!(p.history(), (false, false));
        let change = |p: &mut Project, count| {
            let before = p.state();
            p.current().keep_bars(bars(count, 0));
            p.changed();
            p.remember(before);
        };
        change(&mut p, 3);
        change(&mut p, 4);
        p.select(1).unwrap();
        change(&mut p, 2);
        p.select(0).unwrap();

        // The bass's, though the trombone is shown.
        assert!(p.step(false) && p.current_index() == 1);
        assert!(p.step(false) && p.current_index() == 0);
        assert_eq!(p.docs()[0].structure, bars(3, 0));
        assert!(p.step(true));
        assert_eq!(p.docs()[0].structure, bars(4, 0));
        // At the bar that is new.
        let place = p.current().place.unwrap();
        assert_eq!(place.selected, Some((0, 3)));
        assert_eq!(p.history(), (true, true));
        // After another change there is nothing to redo.
        change(&mut p, 5);
        assert_eq!(p.history(), (true, false));
        assert!(!p.step(true));
    }

    #[test]
    fn a_removed_part_comes_back() {
        let mut p = project(&["Song-Trombone", "Song-Bass"]);
        let before = p.state();
        p.remove(1).unwrap();
        p.remember(before);
        assert!(p.step(false));
        assert_eq!(labels(&p), ["Trombone", "Bass"]);
        assert!(p.step(true));
        assert_eq!(p.docs().len(), 1);
    }
}

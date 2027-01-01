//! Merging scores: several MusicXML files, usually one part each, into
//! one full score.
//!
//! The files are merged as documents rather than through our score model,
//! so everything another program wrote in them survives. What a full
//! score has once, but every part file repeats, is put right:
//!
//! - Tempo and rehearsal marks, segno/coda/D.S. and endings go above the
//!   top part only. Repeats and double bars go in every part, the same in
//!   all. Where the files disagree, the marks of the one most like the
//!   others are used.
//! - Bars line up by counting: bar 12 is bar 12 in every part. A part
//!   with fewer bars, or with a shorter one, gets rests. Multi-bar rests
//!   are written out, since they rarely fall together.
//! - The time signatures are the same in every part: the ones most have.
//! - Line and page breaks and the page setup, made for the part, go.
//!
//! Parts that disagree still make a score that opens, with a warning
//! saying which bar to look at.

use std::collections::{BTreeMap, BTreeSet};

use thiserror::Error;
use transcribr_ir::Rational;

use crate::note_type::type_and_dots;
use crate::tree::Element;

/// A score to merge.
pub struct MergeInput {
    /// The file's name without its extension: names a part that has no
    /// name of its own, and the file in messages.
    pub name: String,
    pub musicxml: String,
}

#[derive(Debug)]
pub struct Merged {
    pub musicxml: String,
    /// The parts' names, from the top.
    pub parts: Vec<String>,
    pub measures: usize,
    /// Where the files don't agree, for a person to look at.
    pub warnings: Vec<String>,
}

#[derive(Error, Debug, PartialEq, Eq)]
pub enum MergeError {
    #[error("no scores to merge")]
    Nothing,
    #[error("{name}: not a readable MusicXML file ({reason})")]
    Unreadable { name: String, reason: String },
    #[error("{0}: only partwise MusicXML can be merged; open it in MuseScore and export it again")]
    NotPartwise(String),
    #[error("{0}: there are no bars in it")]
    Empty(String),
}

struct Part {
    name: String,
    score_part: Element,
    measures: Vec<Element>,
    /// Per measure, its length as written.
    lengths: Vec<Rational>,
    /// Per measure, how many divisions a whole note has at its start.
    whole: Vec<i64>,
    /// Per measure, the time signature in force.
    times: Vec<Option<Element>>,
}

/// Merges `inputs` into one score, with the parts in the order given.
pub fn merge(inputs: &[MergeInput]) -> Result<Merged, MergeError> {
    let roots = read(inputs)?;
    let names: Vec<&str> = inputs.iter().map(|i| i.name.as_str()).collect();
    merge_read(&names, &roots, common_prefix(&names))
}

/// The documents of `inputs`, at least one.
pub(crate) fn read(inputs: &[MergeInput]) -> Result<Vec<Element>, MergeError> {
    let mut roots = Vec::new();
    for input in inputs {
        let root = Element::parse(&input.musicxml).map_err(|reason| MergeError::Unreadable {
            name: input.name.clone(),
            reason,
        })?;
        match root.name.as_str() {
            "score-partwise" => roots.push(root),
            "score-timewise" => return Err(MergeError::NotPartwise(input.name.clone())),
            _ => {
                return Err(MergeError::Unreadable {
                    name: input.name.clone(),
                    reason: "it isn't a score".to_string(),
                })
            }
        }
    }
    if roots.is_empty() {
        return Err(MergeError::Nothing);
    }
    Ok(roots)
}

/// Merges the documents of files called `names`, which have the start up to
/// `common` in common.
pub(crate) fn merge_read(
    names: &[&str],
    roots: &[Element],
    common: usize,
) -> Result<Merged, MergeError> {
    let mut part_list = Element::new("part-list");
    let mut parts: Vec<Part> = Vec::new();
    for (name, root) in names.iter().zip(roots) {
        let own_name = own_part(name, common);
        let before = parts.len();
        for entry in root.find("part-list").iter().flat_map(|l| &l.children) {
            if entry.is("part-group") {
                part_list.children.push(entry.clone());
            }
            let Some(id) = entry.get("id").filter(|_| entry.is("score-part")) else {
                continue;
            };
            let Some(part) = root.all("part").find(|p| p.get("id") == Some(id)) else {
                continue;
            };
            let part = read_part(entry, part, &own_name, parts.len());
            if !part.measures.is_empty() {
                // Its final form goes in once the parts have their names.
                part_list.children.push(Element::new("score-part"));
                parts.push(part);
            }
        }
        if parts.len() == before {
            return Err(MergeError::Empty(name.to_string()));
        }
    }
    number_same_names(&mut parts);

    let mut warnings = Vec::new();
    compare_keys(&parts, &mut warnings);
    compare_rehearsal_marks(&parts, &mut warnings);
    same_bar_count(&mut parts, &mut warnings);
    same_times(&mut parts, &mut warnings);
    same_lengths(&mut parts, &mut warnings);
    same_barlines(&mut parts, &mut warnings);
    marks_on_top(&mut parts);

    let title = &names[0][..common];
    let names: Vec<String> = parts.iter().map(|p| p.name.clone()).collect();
    let measures = parts[0].measures.len();
    let titled = roots.iter().find(|r| has_title(r)).unwrap_or(&roots[0]);
    let mut score = head(titled, title, &parts);
    let mut entries = parts.iter().map(|p| p.score_part.clone());
    for entry in part_list.children.iter_mut().filter(|e| e.is("score-part")) {
        *entry = entries.next().expect("one entry was made per part");
    }
    score.children.push(part_list);
    for (index, part) in parts.into_iter().enumerate() {
        let mut element = Element::new("part").attribute("id", &format!("P{}", index + 1));
        element.children = part.measures;
        score.children.push(element);
    }
    Ok(Merged {
        musicxml: score.write(),
        parts: names,
        measures,
        warnings,
    })
}

/// How much of the start of every name is the same: the song, in "Tundra -
/// Bass" and "Tundra - Piano". Up to the last dash they share, else the
/// end of a word, and never so far that only a number is left of a name
/// ("Alto 1", "Alto 2").
pub fn common_prefix(names: &[&str]) -> usize {
    let [first, others @ ..] = names else {
        return 0;
    };
    if others.is_empty() {
        return 0;
    }
    let (mut dash, mut word) = (0, 0);
    for (at, c) in first.char_indices() {
        let next = at + c.len_utf8();
        if !others
            .iter()
            .all(|n| n.as_bytes().starts_with(&first.as_bytes()[..next]))
            || !names
                .iter()
                .all(|n| n[next..].chars().any(char::is_alphabetic))
        {
            break;
        }
        if !c.is_alphanumeric() {
            word = next;
            if matches!(c, '-' | '–' | '—') {
                dash = next;
            }
        }
    }
    if dash > 0 {
        dash
    } else {
        word
    }
}

/// What a file's name says beyond what all the names share, as a person
/// would write it: "Tenor Sax 1" for "Tundra-Tenor_Sax_1".
pub fn own_part(name: &str, common: usize) -> String {
    let own = name[common..].replace('_', " ");
    let own = own.trim();
    if own.is_empty() { name } else { own }.to_string()
}

/// The part's own copy, with ids that are unique in the merged score and
/// without what was only for its own page.
fn read_part(entry: &Element, part: &Element, file_part: &str, index: usize) -> Part {
    let old = entry.get("id").unwrap_or_default().to_string();
    let new = format!("P{}", index + 1);
    let mut rename = |e: &mut Element| {
        if let Some(id) = e.get("id").map(str::to_string) {
            let rest = id.strip_prefix(&old).unwrap_or(&id);
            let id = match rest.chars().next() {
                None => new.clone(),
                Some('-') => format!("{new}{rest}"),
                Some(_) => format!("{new}-{id}"),
            };
            e.set("id", &id);
        }
    };
    let mut score_part = entry.clone();
    score_part.visit_mut(&mut rename);
    score_part.children.retain(|c| !c.is("part-link"));

    // "Part 1" is what programs, ours included, call a part whose name
    // they don't know.
    let name = entry.text_of("part-name").unwrap_or_default();
    let unknown = name
        .strip_prefix("Part")
        .unwrap_or(name)
        .trim()
        .chars()
        .all(|c| c.is_ascii_digit());
    let name = if unknown { file_part } else { name }.to_string();

    let mut measures: Vec<Element> = part.all("measure").cloned().collect();
    let mut lengths = Vec::new();
    let mut wholes = Vec::new();
    let mut times = Vec::new();
    let mut whole = 4;
    let mut time: Option<Element> = None;
    for measure in &mut measures {
        measure.visit_mut(&mut rename);
        measure.attributes.retain(|(n, _)| n != "width");
        measure.children.retain(|c| !c.is("print"));
        for attributes in measure.children.iter_mut() {
            if !attributes.is("attributes") {
                continue;
            }
            for style in &mut attributes.children {
                if style.is("measure-style") {
                    style.children.retain(|c| !c.is("multiple-rest"));
                }
            }
            attributes
                .children
                .retain(|c| !c.is("measure-style") || !c.children.is_empty());
            if let Some(t) = attributes.find("time") {
                time = Some(t.clone());
            }
        }
        let mut cursor = Cursor::new(whole);
        for child in &measure.children {
            cursor.pass(child);
        }
        let starts_with = measure
            .children
            .iter()
            .take_while(|c| !c.is("note"))
            .find_map(|c| c.number_of("divisions"))
            .map_or(whole, |d| d.max(1) * 4);
        whole = cursor.whole;
        lengths.push(cursor.furthest);
        wholes.push(starts_with);
        times.push(time.clone());
    }
    Part {
        name,
        score_part,
        measures,
        lengths,
        whole: wholes,
        times,
    }
}

/// Follows the time through a measure.
pub(crate) struct Cursor {
    pub(crate) whole: i64,
    pub(crate) at: Rational,
    furthest: Rational,
}

impl Cursor {
    pub(crate) fn new(whole: i64) -> Cursor {
        Cursor {
            whole,
            at: Rational::ZERO,
            furthest: Rational::ZERO,
        }
    }

    /// Where a direction met here is.
    pub(crate) fn at_offset(&self, direction: &Element) -> Rational {
        let offset = direction.number_of("offset").unwrap_or(0);
        (self.at + Rational::new(offset, self.whole)).max(Rational::ZERO)
    }

    pub(crate) fn pass(&mut self, e: &Element) {
        let duration = Rational::new(e.number_of("duration").unwrap_or(0), self.whole);
        match e.name.as_str() {
            "attributes" => {
                if let Some(divisions) = e.number_of("divisions") {
                    self.whole = divisions.max(1) * 4;
                }
            }
            "backup" => self.at = (self.at - duration).max(Rational::ZERO),
            "forward" => self.at = self.at + duration,
            "note" if e.find("chord").is_none() => self.at = self.at + duration,
            _ => {}
        }
        self.furthest = self.furthest.max(self.at);
    }
}

/// "Trumpet" and "Trumpet" become "Trumpet 1" and "Trumpet 2".
fn number_same_names(parts: &mut [Part]) {
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for part in parts.iter() {
        *count.entry(part.name.clone()).or_default() += 1;
    }
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for part in parts.iter_mut() {
        if count[&part.name] > 1 {
            let n = seen.entry(part.name.clone()).or_default();
            *n += 1;
            part.name = format!("{} {n}", part.name);
        }
        if part.score_part.text_of("part-name") == Some(part.name.as_str()) {
            continue;
        }
        // A number put after the name goes after the short one too; else
        // the shown forms of the old name would hide the new one.
        let number = part
            .score_part
            .text_of("part-name")
            .and_then(|old| part.name.strip_prefix(old))
            .filter(|rest| !rest.trim().is_empty())
            .map(str::to_string);
        let short = part
            .score_part
            .text_of("part-abbreviation")
            .zip(number)
            .map(|(short, number)| format!("{short}{number}"));
        part.score_part.children.retain(|c| {
            !matches!(
                c.name.as_str(),
                "part-name-display" | "part-abbreviation" | "part-abbreviation-display"
            )
        });
        let name = Element::with_text("part-name", part.name.as_str());
        match part.score_part.find_mut("part-name") {
            Some(old) => *old = name,
            None => {
                let at = part
                    .score_part
                    .children
                    .iter()
                    .take_while(|c| c.is("identification"))
                    .count();
                part.score_part.children.insert(at, name);
            }
        }
        if let Some(short) = short {
            let children = &mut part.score_part.children;
            let at = children.iter().position(|c| c.is("part-name"));
            let short = Element::with_text("part-abbreviation", short);
            children.insert(at.map_or(0, |i| i + 1), short);
        }
    }
}

/// The number a bar is shown with: a pickup is bar 0.
fn bar_number(part: &Part, bar: usize) -> String {
    part.measures[bar]
        .get("number")
        .filter(|n| n.parse::<u32>().is_ok())
        .map_or_else(|| (bar + 1).to_string(), str::to_string)
}

/// "bar 3", "bars 3 and 5", "bars 3, 5, 9, 12 and 4 more".
fn bar_list(part: &Part, bars: impl IntoIterator<Item = usize>) -> String {
    let bars: Vec<String> = bars.into_iter().map(|b| bar_number(part, b)).collect();
    match bars.as_slice() {
        [] => String::new(),
        [one] => format!("bar {one}"),
        [first @ .., last] if bars.len() <= 5 => format!("bars {} and {last}", first.join(", ")),
        _ => format!("bars {} and {} more", bars[..4].join(", "), bars.len() - 4),
    }
}

/// The most frequent of `values`; the earliest of them if several are.
pub(crate) fn majority<T: PartialEq + Clone>(values: &[T]) -> Option<T> {
    let count = |v: &T| values.iter().filter(|o| *o == v).count();
    let mut best: Option<(usize, &T)> = None;
    for value in values {
        let n = count(value);
        if best.is_none_or(|(b, _)| n > b) {
            best = Some((n, value));
        }
    }
    best.map(|(_, v)| v.clone())
}

/// The part whose marks are most like the other parts', so that one
/// part's mistake doesn't spread: the one with the fewest differences
/// from the rest. Among equals, the one with the most marks, then the
/// first. `None` if no part has any.
fn most_agreed<T: Ord>(marks: &[BTreeSet<T>]) -> Option<usize> {
    let differences = |own: &BTreeSet<T>| -> usize {
        marks
            .iter()
            .map(|other| own.symmetric_difference(other).count())
            .sum()
    };
    marks
        .iter()
        .enumerate()
        .min_by_key(|(_, own)| (differences(own), std::cmp::Reverse(own.len())))
        .map(|(index, _)| index)
        .filter(|_| marks.iter().any(|m| !m.is_empty()))
}

/// [`most_agreed`] among the parts that have any marks: not every part
/// need show them, and recognition may miss them.
pub(crate) fn most_agreed_shown<T: Ord + Clone>(marks: &[BTreeSet<T>]) -> Option<usize> {
    let (shown, sets): (Vec<usize>, Vec<BTreeSet<T>>) = marks
        .iter()
        .cloned()
        .enumerate()
        .filter(|(_, m)| !m.is_empty())
        .unzip();
    Some(shown[most_agreed(&sets)?])
}

/// The key each bar sounds in, as steps around the circle of fifths; `None`
/// for percussion and where there is none.
/// In a score printed at `concert` pitch that is the one written.
pub(crate) fn sounding_keys<'a>(
    measures: impl Iterator<Item = &'a Element>,
    concert: bool,
) -> Vec<Option<i64>> {
    let (mut fifths, mut shift, mut percussion) = (None, 0, false);
    measures
        .map(|m| {
            for a in m.all("attributes") {
                if let Some(key) = a.find("key") {
                    fifths = key.number_of("fifths");
                }
                if let Some(t) = a.find("transpose").filter(|_| !concert) {
                    shift = t.number_of("chromatic").unwrap_or(0) * 7;
                }
                if let Some(clef) = a.find("clef") {
                    percussion = clef.text_of("sign") == Some("percussion");
                }
            }
            fifths
                .filter(|_| !percussion)
                .map(|f| (f + shift).rem_euclid(12))
        })
        .collect()
}

/// Warns about a part whose key, as it sounds, isn't the others': most
/// often a part whose transposing instrument wasn't set.
fn compare_keys(parts: &[Part], warnings: &mut Vec<String>) {
    // Per part and bar, the sounding key as steps around the circle of
    // fifths; `None` for percussion and parts without a key.
    let sounding: Vec<Vec<Option<i64>>> = parts
        .iter()
        .map(|part| sounding_keys(part.measures.iter(), false))
        .collect();
    for (index, part) in parts.iter().enumerate() {
        let differs = (0..part.measures.len()).find(|&bar| {
            let all: Vec<i64> = sounding.iter().filter_map(|s| *s.get(bar)?).collect();
            match (sounding[index][bar], majority(&all)) {
                (Some(own), Some(most)) => own != most,
                _ => false,
            }
        });
        if let Some(bar) = differs {
            warnings.push(format!(
                "{}: from bar {} it sounds in another key than the other parts; \
                 is its instrument (transposition) or key signature right?",
                part.name,
                bar_number(part, bar)
            ));
        }
    }
}

/// Every mark of a kind in a part: its bar and what it says.
pub(crate) fn marks_of<'a>(
    measures: impl Iterator<Item = &'a Element>,
    kind: Mark,
) -> BTreeSet<(usize, String)> {
    measures
        .enumerate()
        .flat_map(|(bar, m)| m.children.iter().map(move |c| (bar, c)))
        .filter(|(_, c)| mark(c) == Some(kind))
        .map(|(bar, c)| (bar, words(c)))
        .collect()
}

/// Warns about a part with a rehearsal mark in another bar than the
/// other parts have it. If it also has more or fewer bars than they do,
/// the mark tells about where the bar is missing or too many.
fn compare_rehearsal_marks(parts: &[Part], warnings: &mut Vec<String>) {
    let marks: Vec<_> = parts
        .iter()
        .map(|p| marks_of(p.measures.iter(), Mark::Rehearsal))
        .collect();
    let Some(source) = most_agreed_shown(&marks) else {
        return;
    };
    let bars = |part: usize, mark: &str| -> BTreeSet<usize> {
        marks[part]
            .iter()
            .filter(|(_, m)| m == mark)
            .map(|(bar, _)| *bar)
            .collect()
    };
    for (index, part) in parts.iter().enumerate() {
        // The marks after the first that's off are off for the same reason.
        let moved = marks[index].iter().find_map(|(bar, mark)| {
            let theirs = bars(source, mark);
            let first = *theirs.first()?;
            theirs
                .is_disjoint(&bars(index, mark))
                .then(|| (mark.to_uppercase(), *bar, first))
        });
        if let Some((mark, bar, theirs)) = moved {
            let why = if part.measures.len() == parts[source].measures.len() {
                "they have as many bars, so probably only the mark is in the wrong place"
            } else {
                "a bar before it is missing or too many"
            };
            warnings.push(format!(
                "{}: rehearsal mark {mark} is at bar {}, but at bar {} in {}; {why}",
                part.name,
                bar_number(part, bar),
                bar_number(&parts[source], theirs),
                parts[source].name
            ));
        }
    }
}

/// Fills the parts that end early with bars of rest.
fn same_bar_count(parts: &mut [Part], warnings: &mut Vec<String>) {
    let longest = parts.iter().map(|p| p.measures.len()).max().unwrap_or(0);
    for part in parts {
        let own = part.measures.len();
        if own == longest {
            continue;
        }
        warnings.push(format!(
            "{}: it has {own} bars and the longest part has {longest}; \
             bars of rest were added at the end",
            part.name
        ));
        let (whole, time) = (part.whole[own - 1], part.times[own - 1].clone());
        for bar in own..longest {
            // `same_lengths` fills it.
            let number = (bar + 1).to_string();
            part.measures
                .push(Element::new("measure").attribute("number", &number));
            part.lengths.push(Rational::ZERO);
            part.whole.push(whole);
            part.times.push(time.clone());
        }
    }
}

/// How long a bar is in a time signature; `None` for senza misura.
fn time_length(time: &Element) -> Option<Rational> {
    let mut length = Rational::ZERO;
    let types = time.all("beat-type");
    for (beats, beat_type) in time.all("beats").zip(types) {
        let beat_type = beat_type.text.trim().parse().ok().filter(|&t| t > 0)?;
        for beats in beats.text.split('+') {
            length = length + Rational::new(beats.trim().parse().ok()?, beat_type);
        }
    }
    length.is_positive().then_some(length)
}

/// Gives every part the time signatures most parts have.
fn same_times(parts: &mut [Part], warnings: &mut Vec<String>) {
    let bars = parts[0].measures.len();
    let mut differ: Vec<Vec<usize>> = vec![Vec::new(); parts.len()];
    let mut before: Option<Element> = None;
    for bar in 0..bars {
        let lengths: Vec<Rational> = parts
            .iter()
            .filter_map(|p| p.times[bar].as_ref().and_then(time_length))
            .collect();
        let Some(length) = majority(&lengths) else {
            continue;
        };
        for (index, part) in parts.iter().enumerate() {
            let own = part.times[bar].as_ref().and_then(time_length);
            if own.is_some_and(|own| own != length) {
                differ[index].push(bar);
            }
        }
        // 4/4 or C, and 2/2 or cut time: as the first part has it.
        let time = parts
            .iter()
            .filter_map(|p| p.times[bar].as_ref())
            .find(|t| time_length(t) == Some(length))
            .cloned();
        let changes = time != before;
        for part in parts.iter_mut() {
            let measure = &mut part.measures[bar];
            for a in measure.children.iter_mut().filter(|c| c.is("attributes")) {
                a.children.retain(|c| !c.is("time"));
            }
            if let (true, Some(time)) = (changes, &time) {
                insert_attribute(measure, time.clone());
            }
            measure
                .children
                .retain(|c| !c.is("attributes") || !c.children.is_empty());
        }
        before = time;
    }
    for (part, bars) in parts.iter().zip(differ) {
        if !bars.is_empty() {
            warnings.push(format!(
                "{}: its time signature isn't the other parts' in {}; theirs is used",
                part.name,
                bar_list(part, bars)
            ));
        }
    }
}

/// Puts `new` in the measure's opening `<attributes>`, in the order the
/// schema wants.
fn insert_attribute(measure: &mut Element, new: Element) {
    const BEFORE_TIME: &[&str] = &["footnote", "level", "divisions", "key"];
    if !measure.children.first().is_some_and(|c| c.is("attributes")) {
        measure.children.insert(0, Element::new("attributes"));
    }
    let attributes = &mut measure.children[0];
    let at = attributes
        .children
        .iter()
        .take_while(|c| BEFORE_TIME.contains(&c.name.as_str()))
        .count();
    attributes.children.insert(at, new);
}

fn has_notes(measure: &Element) -> bool {
    measure.all("note").any(|n| n.find("rest").is_none())
}

/// Makes every bar as long in all parts. A part that only rests there
/// gets a new rest; one that plays gets rests after its notes, or before
/// them in the first bar, where the notes of a pickup end together.
fn same_lengths(parts: &mut [Part], warnings: &mut Vec<String>) {
    let bars = parts[0].measures.len();
    let mut padded: Vec<Vec<usize>> = vec![Vec::new(); parts.len()];
    for bar in 0..bars {
        let playing = parts
            .iter()
            .filter(|p| has_notes(&p.measures[bar]))
            .map(|p| p.lengths[bar])
            .max();
        let written: Vec<Rational> = parts
            .iter()
            .map(|p| p.lengths[bar])
            .filter(|l| l.is_positive())
            .collect();
        let time = parts
            .iter()
            .find_map(|p| time_length(p.times[bar].as_ref()?));
        let length = playing
            .or_else(|| majority(&written))
            .or(time)
            .unwrap_or(Rational::WHOLE);
        // The bar's number, and whether it counts, as a part that has it
        // this long says.
        let numbered = parts
            .iter()
            .find(|p| p.lengths[bar] == length)
            .map(|p| p.measures[bar].attributes.clone());
        for (index, part) in parts.iter_mut().enumerate() {
            let own = part.lengths[bar];
            let measure = &mut part.measures[bar];
            if let Some(numbered) = &numbered {
                measure
                    .attributes
                    .retain(|(n, _)| n != "number" && n != "implicit");
                for (name, value) in numbered {
                    if name == "number" || name == "implicit" {
                        measure.set(name, value);
                    }
                }
            }
            if own == length {
                mend_rests(measure, length, part.whole[bar]);
                continue;
            }
            let playing = has_notes(measure);
            if playing {
                padded[index].push(bar);
            }
            // Tuplets, say, that the divisions can't count.
            let whole = part.whole[bar];
            if (length.num() * whole) % length.den() != 0 {
                rescale(&mut part.measures[bar..], whole, length.den());
                for w in &mut part.whole[bar..] {
                    *w *= length.den();
                }
            }
            let whole = part.whole[bar];
            let staves = staves(&part.measures[..=bar]);
            let measure = &mut part.measures[bar];
            if playing {
                pad(measure, own, length, bar == 0, whole, staves);
            } else {
                rest(measure, length, whole, staves);
            }
        }
    }
    for (part, bars) in parts.iter().zip(padded) {
        if !bars.is_empty() {
            warnings.push(format!(
                "{}: {} shorter than in the other parts, and filled with rests",
                part.name,
                match bars.as_slice() {
                    [_] => format!("{} is", bar_list(part, bars)),
                    _ => format!("{} are", bar_list(part, bars)),
                }
            ));
        }
    }
}

/// Makes a rest that lasts the whole bar say so, if it is written as
/// something shorter: MuseScore exports a 3/4 bar inside a multi-bar rest
/// as a half rest.
fn mend_rests(measure: &mut Element, length: Rational, whole: i64) {
    let written = type_and_dots(length);
    for note in measure.children.iter_mut().filter(|c| c.is("note")) {
        let dots = note.all("dot").count();
        let right = written
            .is_some_and(|(name, d)| note.text_of("type") == Some(name) && usize::from(d) == dots);
        let fills = Rational::new(note.number_of("duration").unwrap_or(0), whole) == length;
        if right || !fills || note.find("type").is_none() {
            continue;
        }
        if let Some(rest) = note.find_mut("rest") {
            rest.set("measure", "yes");
            note.children.retain(|c| !c.is("type") && !c.is("dot"));
        }
    }
}

/// Counts time in `measures` `by` times finer. `whole` is what a whole
/// note has at the start.
fn rescale(measures: &mut [Element], whole: i64, by: i64) {
    let mut scale = |e: &mut Element| {
        if matches!(e.name.as_str(), "duration" | "divisions" | "offset") {
            if let Ok(ticks) = e.text.trim().parse::<i64>() {
                e.text = (ticks * by).to_string();
            }
        }
    };
    let mut stated = false;
    for (index, measure) in measures.iter_mut().enumerate() {
        if index == 0 {
            stated = measure
                .children
                .iter()
                .take_while(|c| !c.is("note"))
                .any(|c| c.find("divisions").is_some());
        }
        for child in &mut measure.children {
            child.visit_mut(&mut scale);
        }
    }
    if !stated {
        let first = &mut measures[0];
        if !first.children.first().is_some_and(|c| c.is("attributes")) {
            first.children.insert(0, Element::new("attributes"));
        }
        first.children[0].children.insert(
            0,
            Element::with_text("divisions", (whole / 4 * by).to_string()),
        );
    }
}

/// How many staves the part has.
fn staves(measures: &[Element]) -> i64 {
    measures
        .iter()
        .rev()
        .flat_map(|m| m.all("attributes"))
        .find_map(|a| a.number_of("staves"))
        .unwrap_or(1)
        .max(1)
}

fn move_by(name: &str, by: Rational, whole: i64) -> Element {
    Element::new(name).child(Element::with_text(
        "duration",
        (by.num() * whole / by.den()).to_string(),
    ))
}

fn rest_note(
    duration: Rational,
    whole: i64,
    voice: &str,
    staff: Option<i64>,
    whole_bar: bool,
) -> Element {
    let mut rest = Element::new("rest");
    if whole_bar {
        rest.set("measure", "yes");
    }
    let mut note = move_by("note", duration, whole);
    note.children.insert(0, rest);
    note.children.push(Element::with_text("voice", voice));
    if let (false, Some((name, dots))) = (whole_bar, type_and_dots(duration)) {
        note.children.push(Element::with_text("type", name));
        for _ in 0..dots {
            note.children.push(Element::new("dot"));
        }
    }
    if let Some(staff) = staff {
        note.children
            .push(Element::with_text("staff", staff.to_string()));
    }
    note
}

/// Makes the bar a bar of rest, `length` long.
fn rest(measure: &mut Element, length: Rational, whole: i64, staves: i64) {
    measure
        .children
        .retain(|c| !matches!(c.name.as_str(), "note" | "backup" | "forward"));
    let at = end_of(measure);
    let mut new = Vec::new();
    for staff in 1..=staves {
        if staff > 1 {
            new.push(move_by("backup", length, whole));
        }
        let voice = ((staff - 1) * 4 + 1).to_string();
        let staff = (staves > 1).then_some(staff);
        new.push(rest_note(length, whole, &voice, staff, true));
    }
    measure.children.splice(at..at, new);
}

/// Where the music of a measure ends: before its right barline.
fn end_of(measure: &Element) -> usize {
    let right = measure
        .children
        .iter()
        .rev()
        .take_while(|c| c.is("barline") && side(c) == Some(Side::Right))
        .count();
    measure.children.len() - right
}

/// Where the music of a measure starts: after what sets it up.
fn start_of(measure: &Element) -> usize {
    measure
        .children
        .iter()
        .take_while(|c| c.is("attributes") || (c.is("barline") && side(c) == Some(Side::Left)))
        .count()
}

/// Makes a bar with notes `length` long, from `own`, with rests in the
/// first voice of every staff.
fn pad(
    measure: &mut Element,
    own: Rational,
    length: Rational,
    before: bool,
    whole: i64,
    staves: i64,
) {
    let missing = length - own;
    let mut pieces = Vec::new();
    let mut left = missing;
    'pieces: while left.is_positive() {
        for den in [1, 2, 4, 8, 16, 32, 64] {
            let piece = Rational::new(1, den);
            if piece <= left && whole % den == 0 {
                pieces.push(piece);
                left = left - piece;
                continue 'pieces;
            }
        }
        // Too short to write as a rest: one without a type.
        pieces.push(left);
        break;
    }
    if before {
        // Short to long, up to the beat.
        pieces.reverse();
    }
    let voice_on = |staff: i64| {
        measure
            .all("note")
            .find(|n| n.number_of("staff").unwrap_or(1) == staff)
            .and_then(|n| n.text_of("voice"))
            .map_or_else(|| ((staff - 1) * 4 + 1).to_string(), str::to_string)
    };
    let mut rests = Vec::new();
    for staff in 1..=staves {
        if staff > 1 {
            rests.push(move_by("backup", missing, whole));
        }
        let voice = voice_on(staff);
        for piece in &pieces {
            let staff = (staves > 1).then_some(staff);
            rests.push(rest_note(*piece, whole, &voice, staff, false));
        }
    }
    let at = if before {
        start_of(measure)
    } else {
        // The last voice may have stopped before the bar did.
        let mut cursor = Cursor::new(whole);
        for child in &measure.children {
            cursor.pass(child);
        }
        if cursor.at < own {
            rests.insert(0, move_by("forward", own - cursor.at, whole));
        }
        end_of(measure)
    };
    measure.children.splice(at..at, rests);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Side {
    Left,
    Right,
}

/// Which side of the bar a barline is on; `None` for one inside it.
pub(crate) fn side(barline: &Element) -> Option<Side> {
    match barline.get("location") {
        Some("left") => Some(Side::Left),
        Some("middle") => None,
        _ => Some(Side::Right),
    }
}

/// Gives every part the same barlines, with the repeats and endings most
/// parts agree on. Endings are only shown above the top part.
fn same_barlines(parts: &mut [Part], warnings: &mut Vec<String>) {
    let find = |measure: &Element, s: Side| -> Option<Element> {
        measure.all("barline").find(|b| side(b) == Some(s)).cloned()
    };
    let is_repeat = |c: &Element| c.is("repeat") || c.is("ending");
    let repeats = |part: &Part| -> BTreeSet<(usize, String)> {
        let mut found = BTreeSet::new();
        for (bar, measure) in part.measures.iter().enumerate() {
            for barline in measure.all("barline") {
                for c in barline.children.iter().filter(|c| is_repeat(c)) {
                    let kind = c.get("direction").or(c.get("number")).unwrap_or_default();
                    found.insert((bar, format!("{} {kind}", c.name)));
                }
            }
        }
        found
    };
    let of_each: Vec<_> = parts.iter().map(repeats).collect();
    let source = most_agreed(&of_each);
    if let Some(source) = source {
        for (index, own) in of_each.iter().enumerate() {
            let bars: BTreeSet<usize> = own
                .symmetric_difference(&of_each[source])
                .map(|(bar, _)| *bar)
                .collect();
            if !bars.is_empty() {
                warnings.push(format!(
                    "{}: its repeats or endings aren't those of {} in {}; {}'s are used",
                    parts[index].name,
                    parts[source].name,
                    bar_list(&parts[index], bars),
                    parts[source].name
                ));
            }
        }
    }
    for bar in 0..parts[0].measures.len() {
        for s in [Side::Left, Side::Right] {
            let from_source = source.and_then(|p| find(&parts[p].measures[bar], s));
            let chosen = from_source.or_else(|| {
                parts.iter().find_map(|p| {
                    let barline = find(&p.measures[bar], s)?;
                    (!barline.children.iter().any(is_repeat)).then_some(barline)
                })
            });
            for (index, part) in parts.iter_mut().enumerate() {
                let measure = &mut part.measures[bar];
                measure
                    .children
                    .retain(|c| !c.is("barline") || side(c) != Some(s));
                let Some(mut barline) = chosen.clone() else {
                    continue;
                };
                if index > 0 {
                    barline.children.retain(|c| !c.is("ending"));
                }
                barline.attributes.retain(|(n, _)| n != "id");
                if barline.children.is_empty() {
                    continue;
                }
                let at = match s {
                    Side::Left => measure
                        .children
                        .iter()
                        .take_while(|c| c.is("attributes"))
                        .count(),
                    Side::Right => measure.children.len(),
                };
                measure.children.insert(at, barline);
            }
        }
    }
}

/// The marks that hold for the whole score.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mark {
    Rehearsal,
    Tempo,
    /// Segno, coda, D.S., D.C., fine: they only make sense together.
    Jump,
    /// Other text its program marked as the whole score's.
    Text,
}

pub(crate) fn mark(direction: &Element) -> Option<Mark> {
    if !direction.is("direction") {
        return None;
    }
    let has = |name: &str| {
        direction
            .all("direction-type")
            .any(|t| t.find(name).is_some())
    };
    let jumps = direction.any(&|e| {
        e.is("sound")
            && ["segno", "coda", "tocoda", "dalsegno", "dacapo", "fine"]
                .iter()
                .any(|a| e.get(a).is_some())
    });
    if jumps || has("segno") || has("coda") {
        Some(Mark::Jump)
    } else if has("rehearsal") {
        Some(Mark::Rehearsal)
    } else if has("metronome") {
        Some(Mark::Tempo)
    } else if direction.get("system") == Some("only-top") {
        Some(Mark::Text)
    } else {
        None
    }
}

/// The text of a direction, for telling if two say the same.
pub(crate) fn words(direction: &Element) -> String {
    direction
        .all("direction-type")
        .flat_map(|t| &t.children)
        .flat_map(|c| c.text.chars())
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Leaves tempo and rehearsal marks, segnos and codas above the top part
/// only: of each kind, those of the part most others agree with.
fn marks_on_top(parts: &mut [Part]) {
    for kind in [Mark::Jump, Mark::Rehearsal, Mark::Tempo] {
        let marks: Vec<_> = parts
            .iter()
            .map(|p| marks_of(p.measures.iter(), kind))
            .collect();
        let Some(source) = most_agreed_shown(&marks) else {
            continue;
        };
        for bar in 0..parts[0].measures.len() {
            let mut found = Vec::new();
            if source > 0 {
                let from = &parts[source];
                let mut cursor = Cursor::new(from.whole[bar]);
                for child in &from.measures[bar].children {
                    if mark(child) == Some(kind) {
                        let at = cursor.at_offset(child).min(bar_end(from, bar));
                        found.push((at, child.clone()));
                    }
                    cursor.pass(child);
                }
            }
            for (index, part) in parts.iter_mut().enumerate() {
                if index != 0 || source != 0 {
                    part.measures[bar]
                        .children
                        .retain(|c| mark(c) != Some(kind));
                }
            }
            let end = bar_end(&parts[0], bar);
            let top = &mut parts[0];
            for (at, direction) in found {
                put_at(&mut top.measures[bar], direction, at, end, top.whole[bar]);
            }
        }
    }
    let on_top: BTreeSet<String> = parts[0]
        .measures
        .iter()
        .flat_map(|m| &m.children)
        .filter(|c| mark(c) == Some(Mark::Text))
        .map(words)
        .collect();
    for part in &mut parts[1..] {
        for measure in &mut part.measures {
            measure
                .children
                .retain(|c| mark(c) != Some(Mark::Text) || !on_top.contains(&words(c)));
        }
    }
}

/// How long a bar of a part is, as it now stands.
fn bar_end(part: &Part, bar: usize) -> Rational {
    bar_end_of(&part.measures[bar], part.whole[bar]).0
}

/// How long a bar is, and what a whole note is at the end of it, if that is
/// `whole` at the start.
pub(crate) fn bar_end_of(measure: &Element, whole: i64) -> (Rational, i64) {
    let mut cursor = Cursor::new(whole);
    for child in &measure.children {
        cursor.pass(child);
    }
    (cursor.furthest, cursor.whole)
}

/// Puts a direction from another part `at` a point in the measure.
pub(crate) fn put_at(
    measure: &mut Element,
    mut direction: Element,
    at: Rational,
    length: Rational,
    whole: i64,
) {
    direction
        .children
        .retain(|c| !matches!(c.name.as_str(), "offset" | "voice" | "staff"));
    let position = if at.is_positive() && at == length {
        end_of(measure)
    } else {
        let offset = at.num() * whole / at.den();
        if offset != 0 {
            let types = direction
                .children
                .iter()
                .take_while(|c| c.is("direction-type"))
                .count();
            direction
                .children
                .insert(types, Element::with_text("offset", offset.to_string()));
        }
        // After those put there already, to keep their order.
        start_of(measure)
            + measure.children[start_of(measure)..]
                .iter()
                .take_while(|c| mark(c).is_some())
                .count()
    };
    measure.children.insert(position, direction);
}

pub(crate) fn has_title(score: &Element) -> bool {
    score.children.iter().any(|c| {
        c.is("movement-title") && !c.text.trim().is_empty()
            || c.text_of("work-title").is_some_and(|t| !t.is_empty())
    })
}

/// The title by what the files' names share, if that says anything.
pub(crate) fn title_element(shared: &str) -> Option<Element> {
    let title = shared.replace('_', " ");
    let title = title.trim_matches(|c: char| !c.is_alphanumeric());
    let work = || Element::new("work").child(Element::with_text("work-title", title));
    (!title.is_empty()).then(work)
}

/// The score up to its part list: titles and names from the first file
/// that has a title, and staves small enough for a page to hold all the
/// parts.
fn head(first: &Element, title: &str, parts: &[Part]) -> Element {
    let mut score = Element::new("score-partwise").attribute("version", "4.0");
    for child in &first.children {
        match child.name.as_str() {
            "work" | "movement-number" | "movement-title" => score.children.push(child.clone()),
            "identification" => {
                let mut identification = child.clone();
                for c in &mut identification.children {
                    if c.is("miscellaneous") {
                        c.children.retain(|f| f.get("name") != Some("partName"));
                    }
                }
                identification
                    .children
                    .retain(|c| !c.is("miscellaneous") || !c.children.is_empty());
                score.children.push(identification);
            }
            _ => {}
        }
    }
    if let Some(work) = title_element(title).filter(|_| !has_title(&score)) {
        score
            .children
            .retain(|c| !c.is("work") && !c.is("movement-title"));
        score.children.insert(0, work);
    }

    let staves: i64 = parts.iter().map(|p| staves(&p.measures[..1])).sum();
    // A staff and the space to the next take about 2.6 staff heights, and
    // an A4 page has some 250 mm for them.
    let height = (250.0 / (staves as f64 * 2.6)).clamp(3.0, 7.0);
    let mut defaults = Element::new("defaults").child(
        Element::new("scaling")
            .child(Element::with_text("millimeters", format!("{height:.2}")))
            .child(Element::with_text("tenths", "40")),
    );
    for font in first
        .find("defaults")
        .iter()
        .flat_map(|d| &d.children)
        .filter(|c| c.is("music-font") || c.is("word-font"))
    {
        defaults.children.push(font.clone());
    }
    score.children.push(defaults);
    score
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_song_is_what_the_names_share() {
        let split = |names: &[&str]| {
            let common = common_prefix(names);
            let own: Vec<String> = names.iter().map(|n| own_part(n, common)).collect();
            (names[0][..common].to_string(), own.join(", "))
        };
        let expect = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            split(&["Tundra - Bass", "Tundra - Piano"]),
            expect("Tundra -", "Bass, Piano")
        );
        assert_eq!(
            split(&["All of Me-Alto_Sax_1", "All of Me-Alto_Sax_2"]),
            expect("All of Me-", "Alto Sax 1, Alto Sax 2")
        );
        assert_eq!(
            split(&["Tundra Alto 1", "Tundra Alto 2"]),
            expect("Tundra ", "Alto 1, Alto 2")
        );
        assert_eq!(
            split(&["Tundra", "Tundra Bass"]),
            expect("", "Tundra, Tundra Bass")
        );
        assert_eq!(split(&["ö1", "ö2"]), expect("", "ö1, ö2"));
        assert_eq!(split(&["Alone"]), expect("", "Alone"));
    }
}

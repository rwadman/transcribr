//! Making scores of the parts of a piece: one of them all, or several where
//! they don't fit together, after mending what can be ([`crate::mend`]).

use std::collections::BTreeMap;

use crate::mend::{
    at_concert_pitch, bars_written_out, same_keys, to_write_out, write_out, Form, Parts,
};
use crate::merge::{
    bar_end_of, common_prefix, has_title, majority, mark, marks_of, merge_read, most_agreed_shown,
    own_part, put_at, read, title_element, Cursor, Mark, MergeError, MergeInput, Merged,
};
use crate::tree::Element;

/// Which scores to make.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Files {
    /// One, where parts that are too short get bars of rest.
    #[default]
    One,
    /// One for the parts that are as long and in the same key, and others
    /// for those that aren't.
    Agreeing,
    /// One for each part.
    Each,
}

/// How to make scores of several parts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Assembly {
    pub files: Files,
    /// Write out repeats that other parts have written out.
    pub write_out_repeats: bool,
    /// Give all parts the same key signatures, the notes staying the same.
    pub same_keys: bool,
}

#[derive(Debug, Default)]
pub struct Assembled {
    /// The one with the most parts first, unless there's one for each.
    pub scores: Vec<Merged>,
    /// The repeats written out, and the key signatures changed: each says
    /// which part it was done to.
    pub repeats: Vec<String>,
    pub keys: Vec<String>,
}

/// Makes the scores of `inputs` that `how` asks for.
pub fn assemble(inputs: &[MergeInput], how: Assembly) -> Result<Assembled, MergeError> {
    let mut roots = read(inputs)?;
    let names: Vec<&str> = inputs.iter().map(|i| i.name.as_str()).collect();
    let common = common_prefix(&names);
    name_parts(&mut roots, &names, common);

    let mut made = Assembled::default();
    if how.write_out_repeats {
        made.repeats = mend_repeats(&mut roots);
    }
    if how.same_keys {
        made.keys = mend_keys(&mut roots);
    }
    if how.files != Files::One {
        roots.iter_mut().for_each(share_marks);
    }

    let parts = parts_of(&roots);
    let unsure = roots.iter().any(|r| at_concert_pitch(r) && has_key(r));
    let groups: Vec<Vec<usize>> = match how.files {
        Files::One => vec![(0..parts.len()).collect()],
        Files::Each => (0..parts.len()).map(|p| vec![p]).collect(),
        Files::Agreeing => agreeing(&roots, &parts),
    };
    let titled = roots.iter().find(|r| has_title(r)).unwrap_or(&roots[0]);
    let title = &names[0][..common];
    for group in groups {
        let mut own: Vec<(usize, Element)> = Vec::new();
        for (index, root) in roots.iter().enumerate() {
            let ids: Vec<&str> = group
                .iter()
                .map(|&p| &parts[p])
                .filter(|p| p.0 == index)
                .map(|p| p.1.as_str())
                .collect();
            if !ids.is_empty() {
                own.push((index, only(root, &ids)));
            }
        }
        made.scores.push(if own.len() == 1 {
            let (_, mut score) = own.remove(0);
            if inputs.len() > 1 && !has_title(&score) {
                entitle(&mut score, titled, title);
            }
            as_is(&score)
        } else {
            let names: Vec<&str> = own.iter().map(|(i, _)| names[*i]).collect();
            let mut read: Vec<Element> = own.into_iter().map(|o| o.1).collect();
            if !read.iter().any(has_title) {
                entitle(&mut read[0], titled, title);
            }
            merge_read(&names, &read, common)?
        });
    }
    if let Some(first) = made.scores.first_mut().filter(|_| unsure) {
        first.warnings.push(CONCERT.to_string());
    }
    Ok(made)
}

const CONCERT: &str = "The staves of a score have the same key signature, though some of its \
    instruments transpose. If it is written at concert pitch, set those to sound at concert pitch.";

/// Whether any key signature has sharps or flats.
fn has_key(root: &Element) -> bool {
    root.any(&|e| e.is("fifths") && e.text.trim() != "0")
}

/// Each part's input and id, from the top.
fn parts_of(roots: &[Element]) -> Vec<(usize, String)> {
    let mut parts = Vec::new();
    for (index, root) in roots.iter().enumerate() {
        for entry in root
            .find("part-list")
            .iter()
            .flat_map(|l| l.all("score-part"))
        {
            let id = entry.get("id").unwrap_or_default();
            let there = root
                .all("part")
                .any(|p| p.get("id") == Some(id) && p.find("measure").is_some());
            if there {
                parts.push((index, id.to_string()));
            }
        }
    }
    parts
}

fn part<'a>(roots: &'a [Element], (index, id): &(usize, String)) -> &'a Element {
    let part = roots[*index].all("part").find(|p| p.get("id") == Some(id));
    part.expect("it was found there")
}

fn part_name(roots: &[Element], (index, id): &(usize, String)) -> String {
    let list = roots[*index].find("part-list");
    let entry = list
        .iter()
        .flat_map(|l| l.all("score-part"))
        .find(|e| e.get("id") == Some(id));
    let name = entry.and_then(|e| e.text_of("part-name"));
    name.unwrap_or_default().to_string()
}

/// Calls the only part of a file that doesn't say after the file.
fn name_parts(roots: &mut [Element], names: &[&str], common: usize) {
    if roots.len() < 2 {
        return;
    }
    for (root, name) in roots.iter_mut().zip(names) {
        let Some(list) = root.find_mut("part-list") else {
            continue;
        };
        if list.all("score-part").count() != 1 {
            continue;
        }
        let entry = list.find_mut("score-part").expect("there is one");
        let own = entry.text_of("part-name").unwrap_or_default();
        let number = own.strip_prefix("Part").unwrap_or(own).trim();
        if !number.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if let Some(e) = entry.find_mut("part-name") {
            e.text = own_part(name, common);
        }
    }
}

/// Writes out the repeats some files have written out and others not.
fn mend_repeats(roots: &mut [Element]) -> Vec<String> {
    // The parts of one have the same bars: any with repeats says which.
    let forms: Vec<Form> = roots
        .iter()
        .map(|root| {
            let signs = |p: &&Element| {
                let barlines = p.all("measure").flat_map(|m| m.all("barline"));
                barlines.flat_map(|b| b.all("repeat")).count()
            };
            let most = root.all("part").max_by_key(signs);
            let measures: Vec<Element> = most
                .iter()
                .flat_map(|p| p.all("measure"))
                .cloned()
                .collect();
            Form::of(&measures)
        })
        .collect();
    let mut done = Vec::new();
    let parts = parts_of(roots);
    for (index, (form, plan)) in forms.iter().zip(to_write_out(&forms)).enumerate() {
        if !plan.contains(&true) {
            continue;
        }
        let names: Vec<String> = parts
            .iter()
            .filter(|p| p.0 == index)
            .map(|p| part_name(roots, p))
            .collect();
        let bars = bars_written_out(form, &plan);
        done.push(format!(
            "{}: the repeat of {bars} is written out",
            names.join(", ")
        ));
        let root = &mut roots[index];
        for part in root.children.iter_mut().filter(|c| c.is("part")) {
            write_out(part, form, &plan);
        }
    }
    done
}

/// How many bars most parts have.
fn usual_length(roots: &[Element], parts: &[(usize, String)]) -> Option<usize> {
    let lengths: Vec<usize> = parts
        .iter()
        .map(|p| part(roots, p).all("measure").count())
        .collect();
    majority(&lengths)
}

/// Gives the parts that are as long the same key signatures.
fn mend_keys(roots: &mut [Element]) -> Vec<String> {
    let all = parts_of(roots);
    let Some(length) = usual_length(roots, &all) else {
        return Vec::new();
    };
    let concert: Vec<bool> = roots.iter().map(at_concert_pitch).collect();
    let compared: Vec<(usize, String)> = all
        .into_iter()
        .filter(|p| part(roots, p).all("measure").count() == length)
        .collect();
    let names: Vec<String> = compared.iter().map(|p| part_name(roots, p)).collect();
    let entries: Vec<Element> = compared
        .iter()
        .map(|(index, id)| {
            let list = roots[*index].find("part-list");
            let mut entries = list.iter().flat_map(|l| l.all("score-part"));
            let entry = entries.find(|e| e.get("id") == Some(id));
            entry.cloned().unwrap_or_default()
        })
        .collect();
    let mut there: BTreeMap<(usize, String), &mut Element> = BTreeMap::new();
    for (index, root) in roots.iter_mut().enumerate() {
        for part in root.children.iter_mut().filter(|c| c.is("part")) {
            let id = part.get("id").unwrap_or_default().to_string();
            there.insert((index, id), part);
        }
    }
    let mut parts: Parts = entries
        .iter()
        .zip(&compared)
        .filter_map(|(entry, p)| Some((entry, there.remove(p)?, concert[p.0])))
        .collect();
    same_keys(&mut parts)
        .into_iter()
        .map(|(index, what)| format!("{}: {what}", names[index]))
        .collect()
}

/// The parts that go together, the most of them first: as long as each
/// other and in the same key.
fn agreeing(roots: &[Element], parts: &[(usize, String)]) -> Vec<Vec<usize>> {
    let all: Vec<&Element> = parts.iter().map(|p| part(roots, p)).collect();
    let known: Vec<bool> = parts
        .iter()
        .map(|(index, id)| {
            let list = roots[*index].find("part-list");
            let mut entries = list.iter().flat_map(|l| l.all("score-part"));
            entries.any(|e| e.get("id") == Some(id) && e.find("score-instrument").is_some())
        })
        .collect();
    let concert: Vec<bool> = roots.iter().map(at_concert_pitch).collect();
    let keys: Vec<Vec<Option<i64>>> = all
        .iter()
        .zip(known)
        .zip(parts)
        .map(|((p, known), (index, _))| {
            let keys = crate::merge::sounding_keys(p.all("measure"), concert[*index]);
            // With no instrument, it can't be said what it sounds in.
            keys.into_iter().map(|k| k.filter(|_| known)).collect()
        })
        .collect();
    let agree = |a: usize, b: usize| {
        keys[a].len() == keys[b].len()
            && keys[a].iter().zip(&keys[b]).all(|(a, b)| match (a, b) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            })
    };
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for index in 0..parts.len() {
        // With most of those it can go with.
        let fitting = groups
            .iter_mut()
            .filter(|g| g.iter().all(|&other| agree(index, other)))
            .max_by_key(|g| g.len());
        match fitting {
            Some(group) => group.push(index),
            None => groups.push(vec![index]),
        }
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.len()));
    groups
}

/// Gives every part of a score the marks of the whole of it, which are over
/// one of them, for when they are apart.
fn share_marks(root: &mut Element) {
    let count = root.all("part").count();
    for kind in [Mark::Jump, Mark::Rehearsal, Mark::Tempo] {
        let parts: Vec<&Element> = root.all("part").collect();
        let marks: Vec<_> = parts
            .iter()
            .map(|p| marks_of(p.all("measure"), kind))
            .collect();
        let Some(source) = most_agreed_shown(&marks).filter(|_| count > 1) else {
            continue;
        };
        let mut found: Vec<Vec<_>> = Vec::new();
        let mut whole = 4;
        for measure in parts[source].all("measure") {
            let mut cursor = Cursor::new(whole);
            let mut here = Vec::new();
            for child in &measure.children {
                if mark(child) == Some(kind) {
                    here.push((cursor.at_offset(child), child.clone()));
                }
                cursor.pass(child);
            }
            whole = cursor.whole;
            found.push(here);
        }
        let others = root.children.iter_mut().filter(|c| c.is("part"));
        for (_, part) in others.enumerate().filter(|(i, _)| marks[*i].is_empty()) {
            let mut whole = 4;
            let measures = part.children.iter_mut().filter(|c| c.is("measure"));
            for (measure, here) in measures.zip(&found) {
                let (end, now) = bar_end_of(measure, whole);
                whole = now;
                for (at, direction) in here {
                    put_at(measure, direction.clone(), (*at).min(end), end, whole);
                }
            }
        }
    }
}

/// The score with only the parts `ids`.
fn only(root: &Element, ids: &[&str]) -> Element {
    let mut score = root.clone();
    let kept = |e: &Element| e.get("id").is_some_and(|id| ids.contains(&id));
    let all = root.all("part").all(&kept);
    score.children.retain(|c| !c.is("part") || kept(c));
    if let Some(list) = score.find_mut("part-list").filter(|_| !all) {
        // What braces some of them may have lost an end.
        list.children.retain(|e| e.is("score-part") && kept(e));
    }
    score
}

/// Gives a score without a title that of another, or else `title`.
fn entitle(score: &mut Element, titled: &Element, title: &str) {
    let own = ["work", "movement-number", "movement-title"];
    let of_other: Vec<Element> = titled
        .children
        .iter()
        .filter(|c| own.contains(&c.name.as_str()))
        .cloned()
        .collect();
    let new = if has_title(titled) {
        of_other
    } else {
        title_element(title).into_iter().collect()
    };
    if new.is_empty() {
        return;
    }
    score.children.retain(|c| !own.contains(&c.name.as_str()));
    score.children.splice(0..0, new);
}

fn as_is(score: &Element) -> Merged {
    let list = score.find("part-list");
    Merged {
        musicxml: score.write(),
        parts: list
            .iter()
            .flat_map(|l| l.all("score-part"))
            .map(|e| e.text_of("part-name").unwrap_or_default().to_string())
            .collect(),
        measures: score.find("part").map_or(0, |p| p.all("measure").count()),
        warnings: Vec::new(),
    }
}

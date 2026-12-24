//! Which part each staff belongs to. Who plays can change through a piece:
//! a soloist alone, then a choir without the soloist, then all of them. A
//! score also leaves out the staves of parts that rest for a whole system,
//! and a part can show a cue staff above its own on some systems only. So
//! the n-th staff of a system isn't always the n-th part.
//!
//! First the parts of the whole piece are gathered: those of the system
//! with the most staves, and any staff of another system that can't be one
//! of them, going by the name printed beside it. Then each system's staves
//! are matched to the parts, in order, by name, clef and key, by what they
//! hold, and by who played in the system before.

use transcribr_sanitize::RawClef;

use crate::layout::{PageLayout, SystemLayout};
use crate::notes::HeadKind;

/// What tells a staff's part from another's, across systems.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StaffLook {
    /// The instrument name or abbreviation printed to its left.
    pub label: String,
    pub clef: Option<RawClef>,
    pub key: Option<i8>,
    /// It has rhythm slashes.
    pub slashes: bool,
    /// Its only notes are small ones (a cue).
    pub cue_only: bool,
}

/// What it costs to take a staff for a part with another name.
const OTHER_NAME: f64 = 4.0;
/// The same if one can be an unusual abbreviation of the other.
const MAYBE_OTHER_NAME: f64 = 2.0;
/// What a part of its own costs: less than another name does, but more
/// than all else a staff can differ in.
const NEW_PART: f64 = 3.5;
/// The same for a staff no name tells anything about: only where there are
/// more staves than parts.
const NEW_UNNAMED_PART: f64 = 100.0;
/// What it costs, where as many play as in the system before, to take a
/// staff for a part that didn't: a change of clef or key alone doesn't
/// make it another part.
const ABSENT_BEFORE: f64 = 1.5;
/// The same where the number changes.
const ABSENT_AS_IT_CHANGED: f64 = 0.5;

/// Whether the number of staves changes between the systems of `pages`,
/// so that it matters what their names are.
pub fn staves_change<'a>(pages: impl IntoIterator<Item = &'a PageLayout>) -> bool {
    let mut counts = pages
        .into_iter()
        .flat_map(|p| &p.systems)
        .map(|s| s.staves.len());
    let first = counts.next();
    counts.any(|c| Some(c) != first)
}

/// Sets [`SystemLayout::parts`] on every system of a document's `pages`.
pub fn assign(pages: &mut [&mut PageLayout]) {
    let looks: Vec<Vec<StaffLook>> = pages
        .iter()
        .flat_map(|p| &p.systems)
        .map(looks_of)
        .collect();
    let systems = pages.iter_mut().flat_map(|p| &mut p.systems);
    for (system, parts) in systems.zip(match_parts(&looks)) {
        system.parts = parts;
    }
}

/// How the staves of `system` look: as told, or else by what was read.
fn looks_of(system: &SystemLayout) -> Vec<StaffLook> {
    if system.looks.len() == system.staves.len() {
        return system.looks.clone();
    }
    (0..system.staves.len())
        .map(|k| look_of(system, k, String::new()))
        .collect()
}

/// How staff `k` of `system` looks by what was read on it, with `label`
/// beside it.
pub fn look_of(system: &SystemLayout, k: usize, label: String) -> StaffLook {
    let start = system.measures.first().and_then(|m| m.signatures.get(k));
    StaffLook {
        label,
        clef: start.and_then(|s| s.clef),
        key: start.and_then(|s| s.key),
        slashes: system
            .measures
            .iter()
            .filter_map(|m| m.heads.get(k))
            .flatten()
            .any(|h| h.kind == HeadKind::Slash),
        cue_only: false,
    }
}

/// A part of the piece, as far as it is known.
#[derive(Clone, Debug)]
struct Part {
    look: StaffLook,
    /// All the names it has been seen with.
    names: Vec<String>,
    /// The first system it is in.
    first: usize,
    /// Seen only before any names were printed.
    unnamed: bool,
}

impl Part {
    fn of(look: &StaffLook, system: usize, unnamed: bool) -> Part {
        Part {
            look: look.clone(),
            names: name(look).map(str::to_string).into_iter().collect(),
            first: system,
            unnamed,
        }
    }

    fn see(&mut self, look: &StaffLook, system: usize) {
        self.first = self.first.min(system);
        if let Some(name) = name(look) {
            if !self.names.iter().any(|n| n == name) {
                self.names.push(name.to_string());
            }
        }
    }

    /// How unlikely it is that `look` is a staff of this part. `unnamed`:
    /// it is in a system before any names were printed.
    fn cost(&self, look: &StaffLook, unnamed: bool) -> f64 {
        let mut cost = match name(look) {
            Some(_) if self.unnamed => OTHER_NAME,
            None if unnamed && !self.names.is_empty() => OTHER_NAME,
            Some(name) if !self.names.is_empty() => {
                let costs = self.names.iter().map(|own| {
                    if same_instrument(name, own) {
                        0.0
                    } else if maybe_same(name, own) {
                        MAYBE_OTHER_NAME
                    } else {
                        OTHER_NAME
                    }
                });
                costs.fold(OTHER_NAME, f64::min)
            }
            // Rather one with the same name, if there is one.
            Some(_) => 0.25,
            None => 0.0,
        };
        if let (Some(a), Some(b)) = (look.clef, self.look.clef) {
            cost += (a != b) as u8 as f64;
        }
        if let (Some(a), Some(b)) = (look.key, self.look.key) {
            cost += (a != b) as u8 as f64;
        }
        // Neither makes a staff another part by itself.
        cost += 0.7 * (look.slashes != self.look.slashes) as u8 as f64;
        cost + 0.7 * (look.cue_only != self.look.cue_only) as u8 as f64
    }
}

/// The name beside a staff, unless it's only a number (of a bar).
fn name(look: &StaffLook) -> Option<&str> {
    let label = look.label.trim();
    label.chars().any(char::is_alphabetic).then_some(label)
}

/// The part of each staff of each system. Empty for all if there's
/// nothing to tell: every system has one staff, or the same ones.
fn match_parts(systems: &[Vec<StaffLook>]) -> Vec<Vec<usize>> {
    let most = systems.iter().map(Vec::len).max().unwrap_or(0);
    if most < 2 {
        return vec![Vec::new(); systems.len()];
    }
    // Systems before any names are printed, where other staves get them:
    // the names were for those that hadn't played yet.
    let named = |s: &Vec<StaffLook>| s.iter().any(|l| name(l).is_some());
    let first_named = systems.iter().position(named).unwrap_or(0);
    let unnamed: Vec<bool> = systems
        .iter()
        .enumerate()
        .map(|(i, s)| i < first_named && s.len() != systems[first_named].len())
        .collect();

    // The largest system has the most of the parts; of those as large,
    // the one that names the most.
    let mut order: Vec<usize> = (0..systems.len()).collect();
    let names = |i: &usize| systems[*i].iter().filter(|l| name(l).is_some()).count();
    order.sort_by_key(|i| std::cmp::Reverse((systems[*i].len(), names(i))));
    let mut parts: Vec<Part> = Vec::new();
    for i in order {
        gather(&mut parts, &systems[i], i, unnamed[i]);
    }

    let mut playing: Vec<usize> = Vec::new();
    let mut matched: Vec<Vec<usize>> = Vec::with_capacity(systems.len());
    for (staves, &unnamed) in systems.iter().zip(&unnamed) {
        let absent = if staves.len() == playing.len() {
            ABSENT_BEFORE
        } else {
            ABSENT_AS_IT_CHANGED
        };
        let cost = |k: usize, p: usize| {
            let new = !playing.is_empty() && !playing.contains(&p);
            parts[p].cost(&staves[k], unnamed) + if new { absent } else { 0.0 }
        };
        let found: Vec<usize> = align(staves.len(), parts.len(), cost, |_| f64::INFINITY)
            .into_iter()
            .flatten()
            .collect();
        for (look, &p) in staves.iter().zip(&found) {
            // What it is compared with next: its latest clef and key.
            let own = &mut parts[p].look;
            own.clef = look.clef.or(own.clef);
            own.key = look.key.or(own.key);
        }
        if !found.is_empty() {
            playing.clone_from(&found);
        }
        matched.push(found);
    }

    // Only parts that play.
    let mut used: Vec<usize> = matched.iter().flatten().copied().collect();
    used.sort_unstable();
    used.dedup();
    for part in matched.iter_mut().flatten() {
        *part = used.binary_search(part).unwrap_or(*part);
    }
    if matched.iter().all(|m| m.iter().copied().eq(0..used.len())) {
        return vec![Vec::new(); systems.len()];
    }
    matched
}

/// Whether `staves` are the `parts` there are, whatever their names say:
/// there are as many, and no name says that a staff is another of the
/// parts or that half of them are other instruments. So the rest are other ways
/// to write the parts' names ("Vc." for "Cello", "S.D." for "Joe 1").
fn same_line_up(parts: &[Part], staves: &[StaffLook]) -> bool {
    let is = |part: &Part, name: &str| part.names.iter().any(|own| same_instrument(name, own));
    if staves.len() != parts.len() {
        return false;
    }
    let as_named = |(look, part): &(&StaffLook, &Part)| name(look).is_some_and(|n| is(part, n));
    let (own, changed): (Vec<_>, Vec<_>) = staves.iter().zip(parts).partition(as_named);
    if own.len() > changed.len() {
        let differ = |a: Option<RawClef>, b: Option<RawClef>| a.is_some() && b.is_some() && a != b;
        return 3 * changed.len() < own.len()
            || !changed.iter().any(|(l, p)| differ(l.clef, p.look.clef));
    }
    let mut others = 0;
    for (k, look) in staves.iter().enumerate() {
        let (Some(name), Some(own)) = (name(look), parts.get(k)) else {
            continue;
        };
        if is(own, name) {
            continue;
        }
        if parts.iter().any(|p| is(p, name)) {
            return false;
        }
        others += (is_spelled_out(name) && own.names.iter().any(|n| is_spelled_out(n))) as usize;
    }
    2 * others < staves.len()
}

/// Whether a name isn't an abbreviation, as far as can be seen.
fn is_spelled_out(name: &str) -> bool {
    !name.contains('.') && words(name).iter().any(|w| w.chars().count() >= 5)
}

/// Adds what is new in `staves`, those of system `system`, to `parts`.
fn gather(parts: &mut Vec<Part>, staves: &[StaffLook], system: usize, unnamed: bool) {
    let found = if same_line_up(parts, staves) {
        (0..staves.len()).map(Some).collect()
    } else {
        let cost = |k: usize, p: usize| parts[p].cost(&staves[k], unnamed);
        let new = |k: usize| {
            if unnamed || name(&staves[k]).is_some() {
                NEW_PART
            } else {
                NEW_UNNAMED_PART
            }
        };
        align(staves.len(), parts.len(), cost, new)
    };
    let mut parts_left = std::mem::take(parts).into_iter().enumerate().peekable();
    for (k, look) in staves.iter().enumerate() {
        match found[k] {
            Some(own) => {
                for (p, mut part) in parts_left.by_ref() {
                    if p == own {
                        part.see(look, system);
                    }
                    parts.push(part);
                    if p == own {
                        break;
                    }
                }
            }
            None => {
                // Between those of the staves around it, after the parts
                // that play before it does.
                let next = found[k..].iter().flatten().next().copied();
                while let Some((_, part)) =
                    parts_left.next_if(|(p, part)| Some(*p) != next && part.first < system)
                {
                    parts.push(part);
                }
                parts.push(Part::of(look, system, unnamed && name(look).is_none()));
            }
        }
    }
    parts.extend(parts_left.map(|(_, part)| part));
}

/// The order-preserving matching of `n` staves to `m` parts with the least
/// `cost(staff, part)`, where a staff that is none of them costs `new(staff)`.
fn align(
    n: usize,
    m: usize,
    cost: impl Fn(usize, usize) -> f64,
    new: impl Fn(usize) -> f64,
) -> Vec<Option<usize>> {
    // best[i][j]: the least cost of placing the first i staves in the
    // first j parts.
    let mut best = vec![vec![0.0f64; m + 1]; n + 1];
    for i in 1..=n {
        let new = new(i - 1);
        best[i][0] = best[i - 1][0] + new;
        for j in 1..=m {
            let skip = best[i][j - 1];
            let take = best[i - 1][j - 1] + cost(i - 1, j - 1);
            best[i][j] = skip.min(take).min(best[i - 1][j] + new);
        }
    }
    let mut found = vec![None; n];
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        let new = new(i - 1);
        if best[i][j] == best[i][j - 1] && (new.is_finite() || j > i) {
            j -= 1;
        } else if best[i][j] == best[i - 1][j] + new && new.is_finite() {
            i -= 1;
        } else {
            found[i - 1] = Some(j - 1);
            i -= 1;
            j -= 1;
        }
    }
    found
}

/// The words of a name, in lower case, split at anything not a letter or
/// digit and between letters and digits ("Piano2" is "piano", "2").
fn words(s: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut last: Option<bool> = None;
    for c in s.chars() {
        if !c.is_alphanumeric() {
            last = None;
            continue;
        }
        let digit = c.is_ascii_digit();
        if last != Some(digit) {
            words.push(String::new());
        }
        if let Some(word) = words.last_mut() {
            word.extend(c.to_lowercase());
        }
        last = Some(digit);
    }
    words
}

/// Whether two instrument labels name the same instrument: equal, or one
/// abbreviates the other ("T. Sx. 1" and "Tenor Saxophone 1"): each of
/// its words is the start of the other's word in the same place, letters
/// in order, and numbers equal.
pub fn same_instrument(a: &str, b: &str) -> bool {
    // Numbers last, wherever they are printed ("1. Soprano" and "S1").
    let in_order = |name: &str| {
        let (numbers, mut words): (Vec<_>, Vec<_>) =
            words(name).into_iter().partition(|w| is_number(w));
        words.extend(numbers);
        words
    };
    let (a, b) = (in_order(a), in_order(b));
    if a == b {
        return true;
    }
    // Each word of the shorter name abbreviates a word of the longer,
    // in order.
    let shortens = |short: &[String], long: &[String]| {
        let mut rest = long.iter();
        !short.is_empty()
            && short.len() <= long.len()
            && short.iter().all(|w| rest.any(|l| abbreviates(w, l)))
    };
    shortens(&a, &b) || shortens(&b, &a)
}

fn is_number(word: &str) -> bool {
    word.chars().all(|c| c.is_ascii_digit())
}

fn abbreviates(short: &str, long: &str) -> bool {
    if is_number(short) || is_number(long) {
        return short == long;
    }
    // "S." beside a staff is the soprano, not the soloist.
    if short == "s" && long.starts_with("sol") {
        return false;
    }
    let mut letters = long.chars();
    (short.chars().next() == long.chars().next() && short.chars().all(|c| letters.any(|l| l == c)))
        || misread(short, long)
}

/// Whether two long words are the same but for one letter.
fn misread(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[start..], &b[start..]);
    let end = a.iter().rev().zip(b.iter().rev());
    let end = end.take_while(|(x, y)| x == y).count();
    start + end >= 4 && a.len() - end <= 1 && b.len() - end <= 1
}

/// Whether one of two names can be a short form of the other that
/// [`same_instrument`] doesn't know ("D. Set" and "Drumset"): it is short,
/// starts with the same letter and has the same numbers.
fn maybe_same(a: &str, b: &str) -> bool {
    let (wa, wb) = (words(a), words(b));
    let short = |name: &str, words: &[String]| {
        name.contains('.') || words.iter().all(|w| w.chars().count() <= 3)
    };
    let numbers = |words: &[String]| -> Vec<String> {
        words.iter().filter(|w| is_number(w)).cloned().collect()
    };
    let initial = |words: &[String]| words.first().and_then(|w| w.chars().next());
    let soloist = |a: &[String], b: &[String]| a == ["s"] && b.iter().any(|w| w.starts_with("sol"));
    (short(a, &wa) || short(b, &wb))
        && initial(&wa) == initial(&wb)
        && numbers(&wa) == numbers(&wb)
        && !soloist(&wa, &wb)
        && !soloist(&wb, &wa)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(label: &str, slashes: bool, cue_only: bool) -> StaffLook {
        StaffLook {
            label: label.into(),
            slashes,
            cue_only,
            ..StaffLook::default()
        }
    }

    fn system(labels: &[&str]) -> Vec<StaffLook> {
        labels.iter().map(|l| look(l, false, false)).collect()
    }

    fn matched(systems: &[&[&str]]) -> Vec<Vec<usize>> {
        match_parts(&systems.iter().map(|s| system(s)).collect::<Vec<_>>())
    }

    #[test]
    fn abbreviations_name_the_same_instrument() {
        assert!(same_instrument("T. Sx. 1", "Tenor Saxophone 1"));
        assert!(same_instrument("Tpt. 2", "Trumpet in B♭ 2"));
        assert!(!same_instrument("Tpt. 1", "Trumpet in B♭ 2"));
        assert!(!same_instrument("A. Sx.", "Tenor Saxophone"));
        assert!(same_instrument("Piano2", "Pno. 2"));
        assert!(same_instrument("Soprana", "Soprano"));
        assert!(!same_instrument("Viola", "Violin"));
        assert!(same_instrument("S.", "Soprano"));
        assert!(!same_instrument("S.", "Solo"));
    }

    #[test]
    fn a_missing_staff_is_skipped_by_its_name() {
        let parts = matched(&[&["Trumpet", "Trombone", "Bass"], &["Tpt.", "Bass"]]);
        assert_eq!(parts, [vec![0, 1, 2], vec![0, 2]]);
    }

    #[test]
    fn a_comping_staff_without_its_cue_staff_keeps_its_part() {
        let both = vec![look("", false, true), look("", true, false)];
        let parts = match_parts(&[both, vec![look("", true, false)]]);
        assert_eq!(parts, [vec![0, 1], vec![1]]);
    }

    #[test]
    fn a_soloist_who_stops_when_the_choir_starts_is_a_part() {
        let parts = matched(&[
            &["Solo"],
            &[""],
            &["S.", "A.", "T.", "B."],
            &["", "", "", ""],
            &["Solo"],
            &["Solo", "S.", "A.", "T.", "B."],
        ]);
        let choir = vec![1, 2, 3, 4];
        let all = vec![0, 1, 2, 3, 4];
        assert_eq!(
            parts,
            [vec![0], vec![0], choir.clone(), choir, vec![0], all]
        );
        // Also if they never play together, or the soloist isn't named.
        let choir = vec![1, 2, 3, 4];
        for solo in ["Violin", ""] {
            let parts = matched(&[&[solo], &[""], &["S", "A", "T", "B"], &["", "", "", ""]]);
            assert_eq!(parts, [vec![0], vec![0], choir.clone(), choir.clone()]);
        }
    }

    #[test]
    fn one_who_joins_later_comes_after_those_before() {
        let parts = matched(&[&["S", "A"], &["Flute"], &["S", "A"]]);
        assert_eq!(parts, [vec![0, 1], vec![2], vec![0, 1]]);
    }

    #[test]
    fn unnamed_staves_make_no_more_parts_than_needed() {
        let parts = matched(&[&[""], &["", "", "", ""], &["", ""]]);
        assert_eq!(parts, [vec![0], vec![0, 1, 2, 3], vec![0, 1]]);
        assert_eq!(matched(&[&["", ""], &["", ""]]), [vec![], vec![]]);
        assert_eq!(matched(&[&["Flute"], &["12"], &["Oboe"]]), vec![vec![]; 3]);
    }

    #[test]
    fn a_soloist_who_changes_clef_stays_the_same_part() {
        let staff = |label: &str, clef| StaffLook {
            clef: Some(clef),
            ..look(label, false, false)
        };
        let (g, f) = (RawClef::Treble, RawClef::Bass);
        let choir = vec![staff("S", g), staff("A", g), staff("T", g), staff("B", f)];
        let parts = match_parts(&[vec![staff("Cello", f)], vec![staff("", g)], choir]);
        assert_eq!(parts, [vec![0], vec![0], vec![1, 2, 3, 4]]);
    }

    #[test]
    fn unusual_abbreviations_are_not_new_parts() {
        let parts = matched(&[
            &["Violin", "Viola", "Cello"],
            &["Vln.", "Vla.", "Vc."],
            &["Vln.", "Vc."],
        ]);
        assert_eq!(parts, [vec![0, 1, 2], vec![0, 1, 2], vec![0, 2]]);
        let parts = matched(&[&["Flute", "Drumset"], &["D. Set"]]);
        assert_eq!(parts, [vec![0, 1], vec![1]]);
    }

    #[test]
    fn a_line_up_named_otherwise_is_the_same() {
        assert!(same_instrument("1. Soprano", "S1"));
        let same = matched(&[
            &["Solo", "Tenor I", "Tenor II", "Baritone"],
            &["S.", "TI", "TII.", "Br."],
            &["TI", "Br."],
        ]);
        assert_eq!(same[1..], [vec![0, 1, 2, 3], vec![1, 3]]);
        let others = matched(&[&["Violin", "Cello"], &["Flute", "Oboe"]]);
        assert_eq!(others, [vec![0, 1], vec![2, 3]]);
    }

    #[test]
    fn a_new_key_or_clef_makes_no_new_parts() {
        let staves = |clefs: &[RawClef], key| -> Vec<StaffLook> {
            let staff = |&c: &RawClef| StaffLook {
                clef: Some(c),
                key: Some(key),
                ..StaffLook::default()
            };
            clefs.iter().map(staff).collect()
        };
        let (g, f) = (RawClef::Treble, RawClef::Bass);
        let parts = match_parts(&[
            staves(&[g, f, g, f, g, f], 0),
            staves(&[f, g, f, g, f, g], 3),
            staves(&[g, f], 3),
        ]);
        assert_eq!(parts[1], [0, 1, 2, 3, 4, 5]);
        assert!(parts.iter().flatten().all(|&p| p < 6));
    }

    #[test]
    fn players_can_take_up_another_instrument() {
        let parts = matched(&[
            &["Clarinet", "Alto Sax", "Trumpet", "Piano", "Bass"],
            &["Cl.", "Cl.", "Tpt.", "Pno.", "Bass"],
            &["Tpt.", "Bass"],
        ]);
        assert_eq!(parts[1..], [vec![0, 1, 2, 3, 4], vec![2, 4]]);
        let staff = |label: &str, clef| StaffLook {
            clef: Some(clef),
            ..look(label, false, false)
        };
        let (g, f) = (RawClef::Treble, RawClef::Bass);
        let parts = match_parts(&[
            vec![staff("S.", g), staff("A.", g), staff("T.", g)],
            vec![staff("S.", g), staff("A.", g), staff("B.", f)],
        ]);
        assert_eq!(parts, [vec![0, 1, 2], vec![0, 1, 3]]);
    }
}

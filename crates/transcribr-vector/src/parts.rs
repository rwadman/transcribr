//! Which part each staff belongs to. A score leaves out the staves of
//! parts that rest for a whole system, and a part can show a cue staff
//! above its own on some systems only, so the n-th staff of a system
//! isn't always the n-th part. Each system's staves are matched, in
//! order, to those of the system with the most, by the instrument name
//! printed beside them, their clef and key, and what they hold.

use transcribr_omr::PageLayout;

use crate::read::StaffLook;

/// A page read, with how the staves of each of its systems look.
pub type Looked = (PageLayout, Vec<Vec<StaffLook>>);

/// Sets [`transcribr_omr::SystemLayout::parts`] and the part count on
/// every page.
pub fn assign(pages: &mut [Option<Looked>]) {
    let template: Vec<StaffLook> = pages
        .iter()
        .flatten()
        .flat_map(|(_, looks)| looks.iter())
        .max_by_key(|looks| looks.len())
        .cloned()
        .unwrap_or_default();
    if template.is_empty() {
        return;
    }
    for (layout, looks) in pages.iter_mut().flatten() {
        layout.part_count = Some(template.len());
        for (system, staves) in layout.systems.iter_mut().zip(looks.iter()) {
            system.parts = align(staves, &template);
        }
    }
}

/// The order-preserving matching of `staves` to `slots` with the least
/// [`cost`].
fn align(staves: &[StaffLook], slots: &[StaffLook]) -> Vec<usize> {
    let (n, m) = (staves.len(), slots.len());
    if n >= m {
        return (0..n).collect();
    }
    // best[i][j]: the least cost of placing the first i staves in the
    // first j slots.
    let mut best = vec![vec![f64::INFINITY; m + 1]; n + 1];
    for row in best.iter_mut().take(1) {
        row.fill(0.0);
    }
    for i in 1..=n {
        for j in i..=m {
            let skip = best[i][j - 1];
            let take = best[i - 1][j - 1] + cost(&staves[i - 1], &slots[j - 1]);
            best[i][j] = skip.min(take);
        }
    }
    let mut parts = vec![0; n];
    let (mut i, mut j) = (n, m);
    while i > 0 {
        if j > i && best[i][j] == best[i][j - 1] {
            j -= 1;
        } else {
            parts[i - 1] = j - 1;
            i -= 1;
            j -= 1;
        }
    }
    parts
}

fn cost(staff: &StaffLook, slot: &StaffLook) -> f64 {
    let mut cost = 0.0;
    if !staff.label.is_empty()
        && !slot.label.is_empty()
        && !same_instrument(&staff.label, &slot.label)
    {
        cost += 4.0;
    }
    if let (Some(a), Some(b)) = (staff.clef, slot.clef) {
        cost += (a != b) as u8 as f64;
    }
    if let (Some(a), Some(b)) = (staff.key, slot.key) {
        cost += (a != b) as u8 as f64;
    }
    cost += (staff.slashes != slot.slashes) as u8 as f64;
    cost += (staff.cue_only != slot.cue_only) as u8 as f64;
    cost
}

/// Whether two instrument labels name the same instrument: equal, or one
/// abbreviates the other ("T. Sx. 1" and "Tenor Saxophone 1"): each of
/// its words is the start of the other's word in the same place, letters
/// in order, and numbers equal.
pub fn same_instrument(a: &str, b: &str) -> bool {
    // Words, split at anything not a letter or digit and between letters
    // and digits ("Piano2" is "piano", "2").
    let words = |s: &str| -> Vec<String> {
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
            words.last_mut().unwrap().extend(c.to_lowercase());
            last = Some(digit);
        }
        words
    };
    let (a, b) = (words(a), words(b));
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

fn abbreviates(short: &str, long: &str) -> bool {
    if short.chars().all(|c| c.is_ascii_digit()) || long.chars().all(|c| c.is_ascii_digit()) {
        return short == long;
    }
    let mut letters = long.chars();
    short.chars().next() == long.chars().next() && short.chars().all(|c| letters.any(|l| l == c))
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

    #[test]
    fn abbreviations_name_the_same_instrument() {
        assert!(same_instrument("T. Sx. 1", "Tenor Saxophone 1"));
        assert!(same_instrument("Tpt. 2", "Trumpet in B♭ 2"));
        assert!(!same_instrument("Tpt. 1", "Trumpet in B♭ 2"));
        assert!(!same_instrument("A. Sx.", "Tenor Saxophone"));
        assert!(same_instrument("Piano2", "Pno. 2"));
    }

    #[test]
    fn a_missing_staff_is_skipped_by_its_name() {
        let slots = [
            look("Trumpet", false, false),
            look("Trombone", false, false),
            look("Bass", false, false),
        ];
        assert_eq!(
            align(
                &[look("Tpt.", false, false), look("Bass", false, false)],
                &slots
            ),
            [0, 2]
        );
    }

    #[test]
    fn a_comping_staff_without_its_cue_staff_keeps_its_part() {
        let slots = [look("", false, true), look("", true, false)];
        assert_eq!(align(&[look("", true, false)], &slots), [1]);
    }
}

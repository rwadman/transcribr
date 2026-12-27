//! Compares a predicted score with the ground truth.
//!
//! Staves are paired by order. Within a staff pair, measures are aligned with a
//! sequence alignment (so one missed barline costs one measure, not every measure
//! after it), and within an aligned measure pair, events are matched with a longest
//! common subsequence on note pitch / rest (so one wrong duration doesn't make every
//! later onset wrong). Counts are summed, not averaged, so they add up across units.

use super::parse::{Doc, Ev, Kind, Measure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub truth_staves: usize,
    pub pred_staves: usize,
    pub truth_measures: usize,
    pub pred_measures: usize,
    /// Measure pairs found by the alignment.
    pub aligned_measures: usize,
    /// Aligned measures whose events match exactly (pitch, onset and duration).
    pub exact_measures: usize,
    pub truth_notes: usize,
    pub pred_notes: usize,
    pub matched_notes: usize,
    pub truth_rests: usize,
    pub pred_rests: usize,
    pub matched_rests: usize,
    /// Matched notes and rests, and how many of those also have the right duration.
    pub matched_events: usize,
    pub matched_same_duration: usize,
    pub truth_accidentals: usize,
    pub matched_accidentals: usize,
    pub truth_tuplet_events: usize,
    /// Tuplet notes/rests matched with the right (tuplet-scaled) duration
    /// and ratio.
    pub matched_tuplet_events: usize,
    #[serde(default)]
    pub pred_tuplet_events: usize,
    /// Aligned measures with a tuplet where the truth has none.
    #[serde(default)]
    pub invented_tuplet_measures: usize,
    /// Aligned measures written on a finer grid than the truth's: 16ths
    /// where it has only eighths, say, or triplets where it has none.
    #[serde(default)]
    pub finer_measures: usize,
    pub truth_multi_rests: usize,
    pub matched_multi_rests: usize,
    /// Aligned measures whose clef / key / time in force agree with the truth.
    #[serde(default)]
    pub matched_clef: usize,
    #[serde(default)]
    pub matched_key: usize,
    #[serde(default)]
    pub matched_time: usize,
    /// Notes tied to the next, and matched notes tied in both.
    #[serde(default)]
    pub truth_ties: usize,
    #[serde(default)]
    pub pred_ties: usize,
    #[serde(default)]
    pub matched_ties: usize,
    /// Staves paired with a truth staff, and of those, how many have the
    /// truth's transposition.
    #[serde(default)]
    pub paired_staves: usize,
    #[serde(default)]
    pub matched_transpose: usize,
    /// Why truth notes went unmatched, one reason each (see [`Missed`]).
    #[serde(default)]
    pub missed: Missed,
    /// Predicted notes that match nothing in the truth, nor explain a
    /// missed note.
    #[serde(default)]
    pub extra_notes: usize,
    /// Chord symbols, and matched ones: by place, root, bass and kind;
    /// and by place, root and bass only.
    #[serde(default)]
    pub truth_chords: usize,
    #[serde(default)]
    pub pred_chords: usize,
    #[serde(default)]
    pub matched_chords: usize,
    #[serde(default)]
    pub matched_chord_roots: usize,
    /// Repeats, endings, special barlines and jumps (see
    /// [`super::parse::Measure::structure`]).
    #[serde(default)]
    pub truth_structure: usize,
    #[serde(default)]
    pub pred_structure: usize,
    #[serde(default)]
    pub matched_structure: usize,
    /// Dynamics and hairpins; rehearsal and tempo marks; other text.
    #[serde(default)]
    pub markings: [Tally; 3],
    /// Syllables of lyrics, matched if they say the same on the same note;
    /// those with any syllable of their verse there; and of the matched
    /// ones, those followed by a hyphen where there is one.
    #[serde(default)]
    pub lyrics: Tally,
    #[serde(default)]
    pub placed_lyrics: usize,
    #[serde(default)]
    pub joined_lyrics: usize,
    /// Articulations, ornaments, slides and the like, by name: matched if
    /// they're at the same place in the measure.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub marks: BTreeMap<String, Tally>,
}

/// Truth, predicted and matched counts of one kind of item.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tally {
    pub truth: usize,
    pub pred: usize,
    pub matched: usize,
}

/// Which of [`Counts::markings`] an item counts in.
fn marking_class(item: &str) -> usize {
    match item.split(':').next() {
        Some("dyn" | "wedge") => 0,
        Some("reh" | "tempo") => 1,
        _ => 2,
    }
}

/// Unmatched truth notes by the likeliest reason, checked in this order.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Missed {
    /// The bar wasn't matched with any predicted bar.
    pub unaligned_bar: usize,
    /// The predicted bar has no notes at all (usually rhythm that didn't
    /// add up, written as a measure rest).
    pub empty_bar: usize,
    /// A predicted note at the same time, same step and octave: the
    /// accidental is wrong.
    pub accidental: usize,
    /// A predicted note at the same time with another pitch.
    pub other_pitch: usize,
    /// The same pitch, at another time in the bar.
    pub onset: usize,
    /// Nothing in the predicted bar explains it.
    pub not_found: usize,
}

impl Missed {
    fn add(&mut self, o: &Missed) {
        self.unaligned_bar += o.unaligned_bar;
        self.empty_bar += o.empty_bar;
        self.accidental += o.accidental;
        self.other_pitch += o.other_pitch;
        self.onset += o.onset;
        self.not_found += o.not_found;
    }
}

impl Counts {
    pub fn add(&mut self, o: &Counts) {
        self.truth_staves += o.truth_staves;
        self.pred_staves += o.pred_staves;
        self.truth_measures += o.truth_measures;
        self.pred_measures += o.pred_measures;
        self.aligned_measures += o.aligned_measures;
        self.exact_measures += o.exact_measures;
        self.truth_notes += o.truth_notes;
        self.pred_notes += o.pred_notes;
        self.matched_notes += o.matched_notes;
        self.truth_rests += o.truth_rests;
        self.pred_rests += o.pred_rests;
        self.matched_rests += o.matched_rests;
        self.matched_events += o.matched_events;
        self.matched_same_duration += o.matched_same_duration;
        self.truth_accidentals += o.truth_accidentals;
        self.matched_accidentals += o.matched_accidentals;
        self.truth_tuplet_events += o.truth_tuplet_events;
        self.matched_tuplet_events += o.matched_tuplet_events;
        self.pred_tuplet_events += o.pred_tuplet_events;
        self.invented_tuplet_measures += o.invented_tuplet_measures;
        self.finer_measures += o.finer_measures;
        self.truth_multi_rests += o.truth_multi_rests;
        self.matched_multi_rests += o.matched_multi_rests;
        self.matched_clef += o.matched_clef;
        self.matched_key += o.matched_key;
        self.truth_ties += o.truth_ties;
        self.pred_ties += o.pred_ties;
        self.matched_ties += o.matched_ties;
        self.paired_staves += o.paired_staves;
        self.matched_transpose += o.matched_transpose;
        self.missed.add(&o.missed);
        self.extra_notes += o.extra_notes;
        self.truth_chords += o.truth_chords;
        self.pred_chords += o.pred_chords;
        self.matched_chords += o.matched_chords;
        self.matched_chord_roots += o.matched_chord_roots;
        self.truth_structure += o.truth_structure;
        self.pred_structure += o.pred_structure;
        self.matched_structure += o.matched_structure;
        self.lyrics.truth += o.lyrics.truth;
        self.lyrics.pred += o.lyrics.pred;
        self.lyrics.matched += o.lyrics.matched;
        self.placed_lyrics += o.placed_lyrics;
        self.joined_lyrics += o.joined_lyrics;
        for (a, b) in self.markings.iter_mut().zip(o.markings) {
            a.truth += b.truth;
            a.pred += b.pred;
            a.matched += b.matched;
        }
        for (name, b) in &o.marks {
            let a = self.marks.entry(name.clone()).or_default();
            a.truth += b.truth;
            a.pred += b.pred;
            a.matched += b.matched;
        }
        self.matched_time += o.matched_time;
    }
}

/// Measure count of a document: the longest staff (staves of one score normally agree).
pub fn measure_count(doc: &Doc) -> usize {
    doc.staves
        .iter()
        .map(|s| s.measures.len())
        .max()
        .unwrap_or(0)
}

pub fn compare(truth: &Doc, pred: &Doc) -> Counts {
    let mut c = Counts {
        truth_staves: truth.staves.len(),
        pred_staves: pred.staves.len(),
        ..Default::default()
    };
    let empty = Vec::new();
    for (ti, pi) in pair_staves(truth, pred) {
        if let (Some(t), Some(p)) = (ti, pi) {
            c.paired_staves += 1;
            c.matched_transpose += (truth.staves[t].transpose == pred.staves[p].transpose) as usize;
        }
        let t = ti.map_or(&empty, |i| &truth.staves[i].measures);
        let p = pi.map_or(&empty, |i| &pred.staves[i].measures);
        compare_staff(t, p, &mut c);
    }
    c
}

/// Which predicted staff to compare with which truth staff: the
/// order-preserving pairing that makes the most measures agree in clef
/// and key. A staff missing on one side (an empty staff the engraver
/// hid) then costs only that staff instead of shifting every staff below
/// it, even when another staff makes the counts equal again. Unpaired
/// staves are compared with nothing.
fn pair_staves(truth: &Doc, pred: &Doc) -> Vec<(Option<usize>, Option<usize>)> {
    let (n, m) = (truth.staves.len(), pred.staves.len());
    let agree = |i: usize, j: usize| -> f64 {
        let (t, p) = (&truth.staves[i].measures, &pred.staves[j].measures);
        align_measures(t, p)
            .into_iter()
            .filter(|&(a, b)| {
                let (ts, ps) = (&t[a].signature, &p[b].signature);
                ts.clef == ps.clef && ts.key.unwrap_or(0) == ps.key.unwrap_or(0)
            })
            .count() as f64
    };
    let mut best = vec![vec![0.0f64; m + 1]; n + 1];
    for i in 1..=n {
        for j in 1..=m {
            best[i][j] = best[i - 1][j]
                .max(best[i][j - 1])
                .max(best[i - 1][j - 1] + agree(i - 1, j - 1));
        }
    }
    let mut pairs = Vec::new();
    let (mut i, mut j) = (n, m);
    while i > 0 || j > 0 {
        if i > 0 && j > 0 && best[i][j] == best[i - 1][j - 1] + agree(i - 1, j - 1) {
            pairs.push((Some(i - 1), Some(j - 1)));
            i -= 1;
            j -= 1;
        } else if i > 0 && (j == 0 || best[i][j] == best[i - 1][j]) {
            pairs.push((Some(i - 1), None));
            i -= 1;
        } else {
            pairs.push((None, Some(j - 1)));
            j -= 1;
        }
    }
    pairs.reverse();
    pairs
}

fn compare_staff(truth: &[Measure], pred: &[Measure], c: &mut Counts) {
    c.truth_measures += truth.len();
    c.pred_measures += pred.len();
    for m in truth {
        count_truth(m, c);
        c.lyrics.truth += m.lyrics.len();
        c.truth_chords += m.chords.len();
        c.truth_structure += m.structure.len();
        for item in &m.markings {
            c.markings[marking_class(item)].truth += 1;
        }
        for (_, name) in &m.marks {
            c.marks.entry(name.to_string()).or_default().truth += 1;
        }
    }
    for m in pred {
        c.lyrics.pred += m.lyrics.len();
        c.pred_chords += m.chords.len();
        c.pred_structure += m.structure.len();
        for item in &m.markings {
            c.markings[marking_class(item)].pred += 1;
        }
        for (_, name) in &m.marks {
            c.marks.entry(name.to_string()).or_default().pred += 1;
        }
        for e in &m.events {
            match e.kind {
                Kind::Rest => c.pred_rests += 1,
                Kind::Note { .. } | Kind::Slash => c.pred_notes += 1,
            }
            c.pred_ties += e.tie as usize;
            c.pred_tuplet_events += e.tuplet.is_some() as usize;
        }
    }
    let alignment = align_measures(truth, pred);
    let mut aligned_truth = vec![false; truth.len()];
    let mut aligned_pred = vec![false; pred.len()];
    for &(ti, pi) in &alignment {
        aligned_truth[ti] = true;
        aligned_pred[pi] = true;
    }
    let notes = |m: &Measure| m.events.iter().filter(|e| e.kind != Kind::Rest).count();
    for (m, _) in truth.iter().zip(&aligned_truth).filter(|(_, a)| !**a) {
        c.missed.unaligned_bar += notes(m);
    }
    for (m, _) in pred.iter().zip(&aligned_pred).filter(|(_, a)| !**a) {
        c.extra_notes += notes(m);
    }
    for (ti, pi) in alignment {
        c.aligned_measures += 1;
        let (t, p) = (&truth[ti], &pred[pi]);
        if t.multi_rest.is_some() && t.multi_rest == p.multi_rest {
            c.matched_multi_rests += 1;
        }
        let (ts, ps) = (&t.signature, &p.signature);
        c.matched_clef += (ts.clef == ps.clef) as usize;
        c.matched_key += (ts.key.unwrap_or(0) == ps.key.unwrap_or(0)) as usize;
        c.matched_time += (ts.time == ps.time) as usize;
        let tuplets = |m: &Measure| m.events.iter().any(|e| e.tuplet.is_some());
        c.invented_tuplet_measures += (tuplets(p) && !tuplets(t)) as usize;
        c.finer_measures += (grid(p) > grid(t)) as usize;
        let pairs = lcs_pairs(&t.events, &p.events);
        for &(a, b) in &pairs {
            let (te, pe) = (&t.events[a], &p.events[b]);
            let same_duration = te.duration == pe.duration;
            c.matched_events += 1;
            c.matched_same_duration += same_duration as usize;
            match te.kind {
                Kind::Rest => c.matched_rests += 1,
                Kind::Note { .. } | Kind::Slash => c.matched_notes += 1,
            }
            c.matched_accidentals += te.accidental as usize;
            c.matched_ties += (te.tie && pe.tie) as usize;
            c.matched_tuplet_events +=
                (te.tuplet.is_some() && te.tuplet == pe.tuplet && same_duration) as usize;
        }
        explain_misses(t, p, &pairs, c);
        c.matched_chords += matched_chords(&t.chords, &p.chords, true);
        c.matched_chord_roots += matched_chords(&t.chords, &p.chords, false);
        for sung in &t.lyrics {
            let same = |l: &&super::parse::Lyric| (l.onset, &l.verse) == (sung.onset, &sung.verse);
            if let Some(read) = p.lyrics.iter().find(same) {
                c.placed_lyrics += 1;
                if read.text == sung.text {
                    c.lyrics.matched += 1;
                    c.joined_lyrics += (read.goes_on == sung.goes_on) as usize;
                }
            }
        }
        let mut free: Vec<&String> = p.markings.iter().collect();
        for item in &t.markings {
            if let Some(i) = free.iter().position(|p| *p == item) {
                free.remove(i);
                c.markings[marking_class(item)].matched += 1;
            }
        }
        for mark in t.marks.iter().filter(|m| p.marks.contains(m)) {
            c.marks.entry(mark.1.to_string()).or_default().matched += 1;
        }
        let mut free: Vec<&String> = p.structure.iter().collect();
        for item in &t.structure {
            if let Some(i) = free.iter().position(|p| *p == item) {
                free.remove(i);
                c.matched_structure += 1;
            }
        }
        let exact = t.events.len() == p.events.len()
            && pairs.len() == t.events.len()
            && pairs.iter().all(|&(a, b)| {
                t.events[a].onset == p.events[b].onset
                    && t.events[a].duration == p.events[b].duration
            });
        c.exact_measures += exact as usize;
    }
}

/// How fine a measure's rhythm is: the largest denominator among its
/// onsets and durations.
fn grid(m: &Measure) -> i64 {
    m.events
        .iter()
        .flat_map(|e| [e.onset.den(), e.duration.den()])
        .max()
        .unwrap_or(1)
}

/// How many chord symbols of `truth` have one in `pred` at the same
/// place with the same root and bass (and kind, if `kind`).
fn matched_chords(
    truth: &[super::parse::Chord],
    pred: &[super::parse::Chord],
    kind: bool,
) -> usize {
    let mut free = vec![true; pred.len()];
    truth
        .iter()
        .filter(|t| {
            let found = pred.iter().enumerate().position(|(i, p)| {
                free[i]
                    && p.onset == t.onset
                    && p.root == t.root
                    // MuseScore writes "/G" (the chord goes on over G) as
                    // no chord, without the bass.
                    && (p.bass == t.bass || t.root.is_none())
                    && (!kind || p.kind == t.kind)
            });
            if let Some(i) = found {
                free[i] = false;
            }
            found.is_some()
        })
        .count()
}

/// Sorts an aligned bar's unmatched truth notes into [`Missed`]
/// reasons, each using up the predicted note that explains it, and
/// counts the predicted notes left over as extra.
fn explain_misses(t: &Measure, p: &Measure, pairs: &[(usize, usize)], c: &mut Counts) {
    let is_note = |e: &Ev| e.kind != Kind::Rest;
    let mut free: Vec<bool> = p.events.iter().map(is_note).collect();
    for &(_, b) in pairs {
        free[b] = false;
    }
    let mut missed: Vec<usize> = (0..t.events.len())
        .filter(|&a| is_note(&t.events[a]) && !pairs.iter().any(|&(x, _)| x == a))
        .collect();
    if !p.events.iter().any(is_note) {
        c.missed.empty_bar += missed.len();
        return;
    }
    let pitch = |e: &Ev| match e.kind {
        Kind::Note {
            step,
            alter,
            octave,
        } => Some((step, octave, alter)),
        // Apart from every pitch: drawn as a note, it's "another pitch".
        Kind::Slash => Some((u8::MAX, 0, 0)),
        Kind::Rest => None,
    };
    // Most specific explanation first, so a near miss isn't used up by a
    // looser one.
    type Test = fn((u8, i8, i8), (u8, i8, i8), bool) -> bool;
    type Slot = fn(&mut Missed) -> &mut usize;
    let tests: [(Test, Slot); 3] = [
        (
            |a, b, same_time| same_time && a.0 == b.0 && a.1 == b.1,
            |m| &mut m.accidental,
        ),
        (|_, _, same_time| same_time, |m| &mut m.other_pitch),
        (|a, b, _| a == b, |m| &mut m.onset),
    ];
    for (test, slot) in tests {
        missed.retain(|&a| {
            let te = &t.events[a];
            let tp = pitch(te).expect("only notes are missed");
            let found = (0..p.events.len()).find(|&b| {
                free[b]
                    && test(
                        tp,
                        pitch(&p.events[b]).unwrap(),
                        te.onset == p.events[b].onset,
                    )
            });
            match found {
                Some(b) => {
                    free[b] = false;
                    *slot(&mut c.missed) += 1;
                    false
                }
                None => true,
            }
        });
    }
    c.missed.not_found += missed.len();
    c.extra_notes += free.iter().filter(|f| **f).count();
}

fn count_truth(m: &Measure, c: &mut Counts) {
    c.truth_multi_rests += m.multi_rest.is_some() as usize;
    for e in &m.events {
        match e.kind {
            Kind::Rest => c.truth_rests += 1,
            Kind::Note { .. } | Kind::Slash => c.truth_notes += 1,
        }
        c.truth_accidentals += e.accidental as usize;
        c.truth_ties += e.tie as usize;
        c.truth_tuplet_events += e.tuplet.is_some() as usize;
    }
}

/// Index pairs of a longest common subsequence of `a` and `b`, comparing kinds only.
fn lcs_pairs(a: &[Ev], b: &[Ev]) -> Vec<(usize, usize)> {
    let (n, m) = (a.len(), b.len());
    let mut len = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            len[i][j] = if a[i].kind == b[j].kind {
                len[i + 1][j + 1] + 1
            } else {
                len[i + 1][j].max(len[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut pairs) = (0, 0, Vec::new());
    while i < n && j < m {
        if a[i].kind == b[j].kind {
            pairs.push((i, j));
            i += 1;
            j += 1;
        } else if len[i + 1][j] >= len[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

/// How alike two measures are, from 0 to 1.
fn similarity(t: &Measure, p: &Measure) -> f64 {
    let total = t.events.len() + p.events.len();
    if total == 0 {
        return 1.0;
    }
    2.0 * lcs_pairs(&t.events, &p.events).len() as f64 / total as f64
}

/// Aligns two measure sequences, maximizing total similarity. Pairing two measures
/// earns a small bonus on top, so with equal counts and no evidence otherwise the
/// alignment is one-to-one rather than leaving measures unpaired.
fn align_measures(truth: &[Measure], pred: &[Measure]) -> Vec<(usize, usize)> {
    const PAIR_BONUS: f64 = 0.01;
    let (n, m) = (truth.len(), pred.len());
    let mut score = vec![vec![0.0f64; m + 1]; n + 1];
    for i in 1..=n {
        for j in 1..=m {
            let pair = score[i - 1][j - 1] + similarity(&truth[i - 1], &pred[j - 1]) + PAIR_BONUS;
            score[i][j] = pair.max(score[i - 1][j]).max(score[i][j - 1]);
        }
    }
    let (mut i, mut j, mut pairs) = (n, m, Vec::new());
    while i > 0 && j > 0 {
        if score[i][j] == score[i - 1][j] {
            i -= 1;
        } else if score[i][j] == score[i][j - 1] {
            j -= 1;
        } else {
            pairs.push((i - 1, j - 1));
            i -= 1;
            j -= 1;
        }
    }
    pairs.reverse();
    pairs
}

#[cfg(test)]
mod tests {
    use super::super::parse::Staff;
    use super::*;
    use transcribr_ir::Rational;

    fn note(onset: i64, dur: i64, step: u8) -> Ev {
        Ev {
            onset: Rational::whole(onset),
            duration: Rational::whole(dur),
            kind: Kind::Note {
                step,
                alter: 0,
                octave: 4,
            },
            tuplet: None,
            accidental: false,
            tie: false,
        }
    }

    fn rest(onset: i64, dur: i64) -> Ev {
        Ev {
            onset: Rational::whole(onset),
            duration: Rational::whole(dur),
            kind: Kind::Rest,
            tuplet: None,
            accidental: false,
            tie: false,
        }
    }

    fn measure(events: Vec<Ev>) -> Measure {
        Measure {
            events,
            multi_rest: None,
            signature: Default::default(),
            chords: Vec::new(),
            structure: Vec::new(),
            markings: Vec::new(),
            marks: Vec::new(),
            lyrics: Vec::new(),
        }
    }

    fn doc(measures: Vec<Measure>) -> Doc {
        Doc {
            staves: vec![Staff {
                measures,
                transpose: 0,
            }],
        }
    }

    fn sample() -> Vec<Measure> {
        vec![
            measure(vec![note(0, 2, 0), note(2, 2, 1)]),
            measure(vec![rest(0, 4)]),
            measure(vec![note(0, 1, 2), note(1, 1, 3), note(2, 2, 4)]),
            measure(vec![note(0, 4, 5)]),
        ]
    }

    #[test]
    fn identical_scores_match_fully() {
        let c = compare(&doc(sample()), &doc(sample()));
        assert_eq!(c.aligned_measures, 4);
        assert_eq!(c.exact_measures, 4);
        assert_eq!(c.matched_notes, c.truth_notes);
        assert_eq!(c.matched_rests, 1);
        assert_eq!(c.matched_same_duration, c.matched_events);
    }

    #[test]
    fn a_hidden_staff_does_not_shift_the_staves_below_it() {
        let staff = |clef: &str, line: i8| Staff {
            transpose: 0,
            measures: (0..4)
                .map(|_| Measure {
                    signature: super::super::parse::Signature {
                        clef: Some((clef.to_string(), line, 0)),
                        key: Some(0),
                        time: Some((4, 4)),
                    },
                    ..measure(vec![rest(0, 4)])
                })
                .collect(),
        };
        let truth = Doc {
            staves: vec![staff("G", 2), staff("F", 4), staff("percussion", 0)],
        };
        let pred = Doc {
            staves: vec![staff("G", 2), staff("percussion", 0)],
        };
        let c = compare(&truth, &pred);
        assert_eq!(c.aligned_measures, 8);
        assert_eq!(c.matched_clef, 8);
    }

    #[test]
    fn a_missing_measure_does_not_shift_the_rest() {
        let mut pred = sample();
        pred.remove(1);
        let c = compare(&doc(sample()), &doc(pred));
        assert_eq!(c.aligned_measures, 3);
        assert_eq!(c.exact_measures, 3);
        assert_eq!(c.matched_notes, c.truth_notes);
        assert_eq!(c.matched_rests, 0);
    }

    #[test]
    fn a_wrong_duration_costs_only_that_note() {
        let mut pred = sample();
        pred[2] = measure(vec![note(0, 2, 2), note(2, 1, 3), note(3, 1, 4)]);
        let c = compare(&doc(sample()), &doc(pred));
        assert_eq!(c.matched_notes, c.truth_notes);
        assert_eq!(c.matched_events - c.matched_same_duration, 2);
        assert_eq!(c.exact_measures, 3);
    }

    #[test]
    fn empty_prediction_scores_zero() {
        let c = compare(&doc(sample()), &Doc::default());
        assert_eq!(c.truth_staves, 1);
        assert_eq!(c.pred_staves, 0);
        assert_eq!(c.aligned_measures, 0);
        assert_eq!(c.matched_events, 0);
        assert_eq!(c.truth_notes, 6);
    }

    #[test]
    fn multi_rest_matches_on_count() {
        let mut t = vec![measure(vec![rest(0, 4)]); 3];
        t[0].multi_rest = Some(3);
        let mut p = t.clone();
        let c = compare(&doc(t.clone()), &doc(p.clone()));
        assert_eq!((c.truth_multi_rests, c.matched_multi_rests), (1, 1));
        p[0].multi_rest = Some(2);
        let c = compare(&doc(t), &doc(p));
        assert_eq!(c.matched_multi_rests, 0);
    }

    #[test]
    fn missed_notes_get_a_reason() {
        let sharp = |onset, step| Ev {
            kind: Kind::Note {
                step,
                alter: 1,
                octave: 4,
            },
            ..note(onset, 1, step)
        };
        // C D E F against C D# A F: the D# has the wrong accidental, the
        // A is another pitch where the E was.
        let truth = doc(vec![
            measure(vec![
                note(0, 1, 0),
                note(1, 1, 1),
                note(2, 1, 2),
                note(3, 1, 3),
            ]),
            measure(vec![note(0, 1, 0), note(1, 1, 1)]),
            measure(vec![note(0, 4, 4)]),
        ]);
        let pred = doc(vec![
            measure(vec![
                note(0, 1, 0),
                sharp(1, 1),
                note(2, 1, 5),
                note(3, 1, 3),
            ]),
            // C D sung as D C: one is matched, the other is off in time.
            measure(vec![note(0, 1, 1), note(1, 1, 0)]),
            measure(vec![rest(0, 4)]),
        ]);
        let c = compare(&truth, &pred);
        assert_eq!(c.matched_notes, 3);
        assert_eq!(
            c.missed,
            Missed {
                accidental: 1,
                other_pitch: 1,
                onset: 1,
                empty_bar: 1,
                ..Missed::default()
            }
        );
        assert_eq!(c.extra_notes, 0);
    }
}

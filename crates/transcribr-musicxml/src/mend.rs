//! Mending parts that are right by themselves but don't fit together: one
//! has a repeat where another has the music written out, or a key signature
//! where another writes the accidentals. What they play stays the same.
//!
//! It is done to the files before they are merged ([`crate::files`]).

use std::collections::{BTreeMap, BTreeSet};

use transcribr_ir::Rational;

use crate::merge::{mark, Cursor, Mark};
use crate::tree::Element;

/// The order the schema wants in `<attributes>`.
const ATTRIBUTES: &[&str] = &[
    "footnote",
    "level",
    "divisions",
    "key",
    "time",
    "staves",
    "part-symbol",
    "instruments",
    "clef",
    "staff-details",
    "transpose",
    "for-part",
    "directive",
    "measure-style",
];

/// The times a repeat can be played; more is a misreading.
const MOST_TIMES: usize = 16;

// ---- Repeats ----

/// Bars played more than once.
#[derive(Clone, Debug, PartialEq)]
struct Repeat {
    start: usize,
    /// After the last bar with a repeat sign: a last ending isn't in it.
    end: usize,
    /// The bars of each time through, in order.
    passes: Vec<Vec<usize>>,
    /// The bars of the last ending.
    last_ending: std::ops::Range<usize>,
}

/// A part's bars and which of them are repeated.
#[derive(Clone, Debug)]
pub(crate) struct Form {
    repeats: Vec<Repeat>,
    bars: usize,
}

fn repeats(measure: &Element, direction: &str) -> bool {
    measure
        .all("barline")
        .flat_map(|b| b.all("repeat"))
        .any(|r| r.get("direction") == Some(direction))
}

/// The numbers of the ending that starts in `measure`, if one does.
fn ending_start(measure: &Element) -> Option<Vec<usize>> {
    let ending = measure
        .all("barline")
        .flat_map(|b| b.all("ending"))
        .find(|e| e.get("type") == Some("start"))?;
    let numbers = ending.get("number").unwrap_or_default();
    Some(
        numbers
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|n| n.parse().ok())
            .collect(),
    )
}

fn ending_stops(measure: &Element) -> bool {
    measure
        .all("barline")
        .flat_map(|b| b.all("ending"))
        .any(|e| matches!(e.get("type"), Some("stop" | "discontinue")))
}

/// "4x", "x4" or "4 times" printed over a repeat.
fn times_printed(direction: &Element) -> Option<usize> {
    let words = direction
        .all("direction-type")
        .flat_map(|t| t.all("words"))
        .next()?;
    let text = words.text.trim().trim_matches(['(', ')', '.']);
    let text = text.to_lowercase().replace('×', "x").replace(' ', "");
    let number = ["times", "ggr", "x"]
        .iter()
        .find_map(|w| text.strip_suffix(w).or_else(|| text.strip_prefix(w)))?;
    number.parse().ok().filter(|n| (2..=MOST_TIMES).contains(n))
}

impl Form {
    pub(crate) fn of(measures: &[Element]) -> Form {
        let bars = measures.len();
        let mut found = Vec::new();
        let (mut start, mut at) = (0, 0);
        while at < bars {
            if repeats(&measures[at], "forward") {
                start = at;
            }
            if !repeats(&measures[at], "backward") {
                at += 1;
                continue;
            }
            let first = (start + 1..=at)
                .rev()
                .find(|&i| ending_start(&measures[i]).is_some());
            let repeat = match first {
                // An ending that has stopped has nothing to do with it.
                Some(first) if !measures[first..at].iter().any(ending_stops) => {
                    with_endings(measures, start, first)
                }
                _ => {
                    let times = times(&measures[start..=at]);
                    Repeat {
                        start,
                        end: at + 1,
                        passes: vec![(start..=at).collect(); times],
                        last_ending: at + 1..at + 1,
                    }
                }
            };
            at = repeat.end;
            start = repeat.end;
            found.push(repeat);
        }
        Form {
            repeats: found,
            bars,
        }
    }

    /// The bars as they are played if the repeats `written_out` says are,
    /// each with its time through and how many there are.
    fn sequence(&self, written_out: &[bool]) -> Vec<(usize, usize, usize)> {
        let mut all = Vec::new();
        let mut at = 0;
        for (repeat, _) in self.repeats.iter().zip(written_out).filter(|(_, &w)| w) {
            all.extend((at..repeat.start).map(|b| (b, 0, 1)));
            for (pass, bars) in repeat.passes.iter().enumerate() {
                all.extend(bars.iter().map(|&b| (b, pass, repeat.passes.len())));
            }
            at = repeat.end;
        }
        all.extend((at..self.bars).map(|b| (b, 0, 1)));
        all
    }

    /// How many bars it is with every repeat written out.
    fn played(&self) -> usize {
        self.sequence(&vec![true; self.repeats.len()]).len()
    }

    /// Each repeat as another part that has it too would: where it starts,
    /// counting the bars played, and how long each time through is.
    fn signatures(&self) -> Vec<(usize, Vec<usize>)> {
        let (mut played, mut at) = (0, 0);
        self.repeats
            .iter()
            .map(|r| {
                played += r.start - at;
                let own = (played, r.passes.iter().map(Vec::len).collect::<Vec<_>>());
                played += own.1.iter().sum::<usize>();
                at = r.end;
                own
            })
            .collect()
    }
}

fn times(measures: &[Element]) -> usize {
    let sign = measures
        .iter()
        .flat_map(|m| m.all("barline"))
        .flat_map(|b| b.all("repeat"))
        .find_map(|r| r.get("times")?.parse().ok())
        .filter(|n| (2..=MOST_TIMES).contains(n));
    sign.or_else(|| {
        measures
            .iter()
            .flat_map(|m| m.all("direction"))
            .find_map(times_printed)
    })
    .unwrap_or(2)
}

/// The repeat from `start` whose first ending starts at `first`.
fn with_endings(measures: &[Element], start: usize, first: usize) -> Repeat {
    let bars = measures.len();
    // Each that goes back: its bars, and its numbers.
    let mut endings: Vec<(std::ops::Range<usize>, Vec<usize>)> = Vec::new();
    let mut at = first;
    let mut last_ending = None;
    while let Some(numbers) = measures.get(at).and_then(ending_start) {
        let next = (at + 1..bars).find(|&i| ending_start(&measures[i]).is_some());
        let limit = next.unwrap_or(bars);
        let stop = (at..limit).find(|&i| ending_stops(&measures[i]));
        // One that has stopped doesn't go back at a later sign.
        let back = (at..limit)
            .find(|&i| repeats(&measures[i], "backward"))
            .filter(|&b| stop.is_none_or(|s| b <= s));
        let Some(back) = back else {
            last_ending = Some(at..stop.unwrap_or(at) + 1);
            break;
        };
        endings.push((at..back + 1, numbers));
        at = back + 1;
    }
    let body: Vec<usize> = (start..first).collect();
    let mut passes: Vec<(usize, Vec<usize>)> = Vec::new();
    for (index, (range, numbers)) in endings.iter().enumerate() {
        let mut numbers: Vec<usize> = numbers
            .iter()
            .copied()
            .filter(|n| (1..=MOST_TIMES).contains(n))
            .collect();
        if numbers.is_empty() {
            numbers.push(index + 1);
        }
        for number in numbers {
            let bars = body.iter().copied().chain(range.clone()).collect();
            passes.push((number, bars));
        }
    }
    passes.sort_by_key(|p| p.0);
    let mut passes: Vec<Vec<usize>> = passes.into_iter().map(|p| p.1).collect();
    // The last time goes on after the endings, or into the last of them;
    // but with a sign after the second too, that was the last.
    if last_ending.is_some() || endings.len() < 2 {
        passes.push(body);
    }
    let end = endings.last().map_or(first, |e| e.0.end);
    Repeat {
        start,
        end,
        passes,
        last_ending: last_ending.unwrap_or(end..end),
    }
}

/// For each form, which of its repeats to write out so that as many as
/// possible get as long as each other. Repeats they all have stay, and so
/// does everything if they are as long already.
pub(crate) fn to_write_out(forms: &[Form]) -> Vec<Vec<bool>> {
    let mut plan: Vec<Vec<bool>> = forms.iter().map(|f| vec![false; f.repeats.len()]).collect();
    if forms.windows(2).all(|w| w[0].bars == w[1].bars) {
        return plan;
    }
    let played: Vec<usize> = forms.iter().map(Form::played).collect();
    // The length most have, of those that parts of other lengths get to.
    let members = |length: usize| -> Vec<usize> {
        (0..forms.len()).filter(|&i| played[i] == length).collect()
    };
    let lengths: BTreeSet<usize> = played.iter().copied().collect();
    let target = lengths
        .into_iter()
        .filter(|&l| {
            let same = members(l);
            same.iter().any(|&i| forms[i].bars != forms[same[0]].bars)
        })
        .max_by_key(|&l| members(l).len());
    let Some(target) = target else {
        return plan;
    };
    let same = members(target);
    let signatures: Vec<_> = forms.iter().map(Form::signatures).collect();
    for &i in &same {
        for (k, own) in signatures[i].iter().enumerate() {
            plan[i][k] = !same.iter().all(|&j| signatures[j].contains(own));
        }
    }
    plan
}

/// The bars of the repeats written out, as in "bars 1–8 and 17–20".
pub(crate) fn bars_written_out(form: &Form, plan: &[bool]) -> String {
    let bars: Vec<String> = form
        .repeats
        .iter()
        .zip(plan)
        .filter(|(_, &w)| w)
        .map(|(r, _)| match (r.start + 1, r.end) {
            (a, b) if a == b => format!("{a}"),
            (a, b) => format!("{a}–{b}"),
        })
        .collect();
    match bars.as_slice() {
        [one] if !one.contains('–') => format!("bar {one}"),
        [one] => format!("bars {one}"),
        [first @ .., last] => format!("bars {} and {last}", first.join(", ")),
        [] => String::new(),
    }
}

/// What is in force, by what it is and of which staff.
type State = BTreeMap<String, Element>;

fn slot(e: &Element) -> Option<String> {
    let kept = ["divisions", "key", "time", "clef", "transpose"];
    kept.contains(&e.name.as_str())
        .then(|| format!("{} {}", e.name, e.get("number").unwrap_or_default()))
}

fn follow(state: &mut State, measure: &Element) {
    for e in measure.all("attributes").flat_map(|a| &a.children) {
        if let Some(slot) = slot(e) {
            // A key for all staves is no longer that of one.
            if e.is("key") {
                let plain = e.get("number").is_none();
                state.retain(|s, _| !s.starts_with("key ") || (!plain && s != "key "));
            }
            state.insert(slot, e.clone());
        }
    }
}

/// The `<attributes>` a measure opens with, made if there are none.
fn opening(measure: &mut Element) -> &mut Element {
    let at = measure
        .children
        .iter()
        .take_while(|c| !matches!(c.name.as_str(), "note" | "backup" | "forward"))
        .position(|c| c.is("attributes"));
    let at = at.unwrap_or_else(|| {
        measure.children.insert(0, Element::new("attributes"));
        0
    });
    &mut measure.children[at]
}

fn in_order(attributes: &mut Element) {
    let place = |e: &Element| ATTRIBUTES.iter().position(|n| e.is(n));
    attributes
        .children
        .sort_by_key(|e| place(e).unwrap_or(ATTRIBUTES.len()));
}

fn drop_empty_attributes(measure: &mut Element) {
    measure
        .children
        .retain(|c| !c.is("attributes") || !c.children.is_empty());
}

/// Writes out the repeats of a part that `plan` says to.
pub(crate) fn write_out(part: &mut Element, form: &Form, plan: &[bool]) {
    let measures: Vec<Element> = part.all("measure").cloned().collect();
    if measures.len() != form.bars || !plan.contains(&true) {
        return;
    }
    let mut before: Vec<State> = vec![State::new()];
    for measure in &measures {
        let mut state = before[before.len() - 1].clone();
        follow(&mut state, measure);
        before.push(state);
    }
    let number: i64 = measures[0]
        .get("number")
        .and_then(|n| n.parse().ok())
        .unwrap_or(1);
    let done = || form.repeats.iter().zip(plan).filter(|(_, &w)| w);
    let mut state = State::new();
    let mut previous: Option<usize> = None;
    let mut seams = BTreeSet::new();
    let mut out = Vec::new();
    for (bar, pass, passes) in form.sequence(plan) {
        let mut measure = measures[bar].clone();
        if done().any(|(r, _)| (r.start..r.end).contains(&bar) || r.last_ending.contains(&bar)) {
            unmark(&mut measure);
        }
        if passes > 1 {
            leave_marks(&mut measure, pass, passes);
        }
        if previous.is_some_and(|p| p + 1 != bar) {
            seams.insert(out.len());
        }
        if !seams.is_empty() {
            restate(&mut measure, &state, &before[bar]);
        }
        follow(&mut state, &measure);
        measure.set("number", &(number + out.len() as i64).to_string());
        previous = Some(bar);
        out.push(measure);
    }
    close_lines(&mut out);
    part.children = out;
}

/// Takes the repeat signs and endings off a measure.
fn unmark(measure: &mut Element) {
    for barline in measure.children.iter_mut().filter(|c| c.is("barline")) {
        let sign = barline.find("repeat").is_some();
        barline.children.retain(|c| {
            let style = c.is("bar-style") && sign;
            !(c.is("repeat") || c.is("ending") || style)
        });
    }
    measure
        .children
        .retain(|c| !c.is("barline") || !c.children.is_empty());
}

/// Leaves the marks that are for this time through: what names a place the
/// first, and what goes elsewhere the last.
fn leave_marks(measure: &mut Element, pass: usize, passes: usize) {
    let goes = |e: &Element| {
        e.any(&|s| {
            s.is("sound")
                && ["tocoda", "dalsegno", "dacapo", "fine"]
                    .iter()
                    .any(|a| s.get(a).is_some())
        })
    };
    measure.children.retain(|c| match mark(c) {
        Some(Mark::Jump) if goes(c) => pass + 1 == passes,
        Some(Mark::Jump | Mark::Rehearsal | Mark::Tempo) => pass == 0,
        _ => !c.is("direction") || times_printed(c).is_none(),
    });
}

/// Has a measure that came after another before state what is `now` in force
/// otherwise than it was there (`then`), and nothing that is already.
fn restate(measure: &mut Element, now: &State, then: &State) {
    let attributes = opening(measure);
    let own: BTreeSet<String> = attributes.children.iter().filter_map(slot).collect();
    attributes
        .children
        .retain(|e| slot(e).is_none_or(|s| now.get(&s) != Some(e)));
    for (slot, e) in then {
        if !own.contains(slot) && now.get(slot) != Some(e) {
            attributes.children.push(e.clone());
        }
    }
    in_order(attributes);
    drop_empty_attributes(measure);
}

/// One end of a line in a note or direction: (measure, child).
type At = (usize, usize);

/// Takes away the ends of ties, slurs, glissandos and hairpins whose other
/// end is no longer there.
fn close_lines(measures: &mut [Element]) {
    let mut lost: Vec<(At, &'static str, String, &'static str)> = Vec::new();
    let mut ties: Vec<(At, String)> = Vec::new();
    let mut lines: BTreeMap<(&'static str, String), At> = BTreeMap::new();
    for (m, measure) in measures.iter().enumerate() {
        for (c, child) in measure.children.iter().enumerate() {
            let at = (m, c);
            if child.is("note") {
                let pitch = child.find("pitch").or(child.find("unpitched"));
                let pitch = pitch.map_or(String::new(), |p| {
                    p.children.iter().map(|c| format!("{} ", c.text)).collect()
                });
                let has = |kind| child.all("tie").any(|t| t.get("type") == Some(kind));
                if has("stop") {
                    match ties.iter().position(|(_, p)| *p == pitch) {
                        Some(i) => {
                            ties.remove(i);
                        }
                        None => lost.push((at, "tie", String::new(), "stop")),
                    }
                }
                if has("start") {
                    ties.push((at, pitch));
                }
            }
            let ends = child
                .all("notations")
                .chain(child.all("direction-type"))
                .flat_map(|n| &n.children);
            // One stops before another starts at the same note.
            let mut ends: Vec<_> = ends
                .filter_map(|e| {
                    let name = ["slur", "glissando", "slide", "wedge"]
                        .into_iter()
                        .find(|n| e.is(n))?;
                    let number = e.get("number").unwrap_or("1").to_string();
                    let kind = match e.get("type")? {
                        "stop" => "stop",
                        "start" | "crescendo" | "diminuendo" => "start",
                        _ => return None,
                    };
                    Some((name, number, kind))
                })
                .collect();
            ends.sort_by_key(|e| e.2 == "start");
            for (name, number, kind) in ends {
                let open = lines.remove(&(name, number.clone()));
                match (kind, open) {
                    ("stop", None) => lost.push((at, name, number, "stop")),
                    ("stop", Some(_)) => {}
                    (_, open) => {
                        if let Some(old) = open {
                            lost.push((old, name, number.clone(), "start"));
                        }
                        lines.insert((name, number), at);
                    }
                }
            }
        }
        // A tie goes no further than into the next bar.
        ties.retain(|(from, _)| {
            let goes_on = from.0 == m;
            if !goes_on {
                lost.push((*from, "tie", String::new(), "start"));
            }
            goes_on
        });
    }
    lost.extend(
        ties.into_iter()
            .map(|(at, _)| (at, "tie", String::new(), "start")),
    );
    lost.extend(
        lines
            .into_iter()
            .map(|((name, number), at)| (at, name, number, "start")),
    );
    for ((m, c), name, number, kind) in lost {
        let child = &mut measures[m].children[c];
        let is_it = |e: &Element| {
            let same_kind = match e.get("type") {
                Some("crescendo" | "diminuendo") => kind == "start",
                own => own == Some(kind),
            };
            same_kind
                && if name == "tie" {
                    e.is("tie") || e.is("tied")
                } else {
                    e.is(name) && e.get("number").unwrap_or("1") == number
                }
        };
        child.children.retain(|e| !is_it(e));
        for holder in &mut child.children {
            if holder.is("notations") || holder.is("direction-type") {
                holder.children.retain(|e| !is_it(e));
            }
        }
        child
            .children
            .retain(|e| !(e.is("notations") || e.is("direction-type")) || !e.children.is_empty());
    }
    for measure in measures {
        measure
            .children
            .retain(|c| !c.is("direction") || c.find("direction-type").is_some());
    }
}

// ---- Key signatures ----

/// A staff of a part, by its key signatures.
struct Staff {
    part: usize,
    /// Counting from 1.
    number: i64,
    /// By bar, in sharps or flats as written; `None` for percussion and
    /// where there is none.
    keys: Vec<Option<i64>>,
    /// Where the key it sounds in is from the one written, on the line of
    /// fifths.
    shift: i64,
    /// It is known what it's played on.
    known: bool,
}

impl Staff {
    fn sounding(&self, bar: usize) -> Option<i64> {
        self.keys[bar].map(|k| k + self.shift)
    }

    /// The key that sounds as `key`, written for this staff.
    fn written(&self, key: i64) -> i64 {
        let mut fifths = key - self.shift;
        while fifths > 7 {
            fifths -= 12;
        }
        while fifths < -7 {
            fifths += 12;
        }
        fifths
    }
}

/// A part's entry in the part list, the part, and whether its score is
/// printed at concert pitch ([`at_concert_pitch`]).
pub(crate) type Parts<'a> = Vec<(&'a Element, &'a mut Element, bool)>;

/// Whether the parts of a score are more alike in the key signatures as
/// printed than in the keys they would sound in: it is printed at concert
/// pitch then, whatever its instruments usually do.
pub(crate) fn at_concert_pitch(score: &Element) -> bool {
    let none = Element::default();
    let staves: Vec<Staff> = score
        .all("part")
        .flat_map(|p| read_staves(0, &none, p, false))
        .collect();
    let bars = staves.iter().map(|s| s.keys.len()).min().unwrap_or(0);
    let alike = |key: &dyn Fn(&Staff, usize) -> Option<i64>| -> usize {
        (0..bars)
            .map(|bar| {
                let keys: Vec<i64> = staves
                    .iter()
                    .filter_map(|s| key(s, bar))
                    .map(|k| k.rem_euclid(12))
                    .collect();
                let count = |k| keys.iter().filter(|&other| other == k).count();
                keys.iter().map(count).max().unwrap_or(0)
            })
            .sum()
    };
    alike(&|s, bar| s.keys[bar]) > alike(&|s, bar| s.sounding(bar))
}

fn read_staves(index: usize, entry: &Element, part: &Element, concert: bool) -> Vec<Staff> {
    let first = part.all("measure").flat_map(|m| m.all("attributes"));
    let count = first.filter_map(|a| a.number_of("staves")).max();
    (1..=count.unwrap_or(1).max(1))
        .map(|number| {
            let own = |e: &&Element| {
                let of = e.get("number").and_then(|n| n.parse::<i64>().ok());
                of.is_none_or(|n| n == number)
            };
            let (mut key, mut shift, mut percussion) = (None, 0, false);
            let keys = part
                .all("measure")
                .map(|m| {
                    for a in m.all("attributes") {
                        if let Some(k) = a.all("key").find(own) {
                            key = k.number_of("fifths");
                        }
                        if let Some(t) = a.find("transpose").filter(|_| !concert) {
                            let number = |name| t.number_of(name).unwrap_or(0);
                            shift = 7 * number("chromatic") - 12 * number("diatonic");
                        }
                        // One without a number is the first staff's.
                        let clef = a
                            .all("clef")
                            .find(|c| c.get("number").unwrap_or("1").parse::<i64>() == Ok(number));
                        if let Some(clef) = clef {
                            percussion = clef.text_of("sign") == Some("percussion");
                        }
                    }
                    key.filter(|_| !percussion)
                })
                .collect();
            Staff {
                part: index,
                number,
                keys,
                shift,
                known: entry.find("score-instrument").is_some(),
            }
        })
        .collect()
}

/// How a key signature changes the notes called `step`.
fn in_key(step: &str, fifths: i64) -> i64 {
    let at = "FCGDAEB".find(step).unwrap_or(0) as i64;
    if at < fifths {
        1
    } else if 6 - at < -fifths {
        -1
    } else {
        0
    }
}

/// How many notes of a bar on a staff aren't in `key`.
fn outside(measure: &Element, staff: i64, key: i64) -> usize {
    measure
        .all("note")
        .filter(|n| n.number_of("staff").unwrap_or(1) == staff)
        .filter_map(|n| n.find("pitch"))
        .filter(|p| {
            let alter = p.number_of("alter").unwrap_or(0);
            alter != in_key(p.text_of("step").unwrap_or("C"), key)
        })
        .count()
}

/// The key each bar sounds in: the one most staves are in, or if as many are
/// in one as the other, the one that needs fewer accidentals from there to
/// where any of them changes key.
fn score_keys(staves: &[Staff], parts: &Parts, bars: usize) -> Vec<Option<i64>> {
    // One whose instrument isn't known may sound in another.
    let any_known = staves.iter().any(|s| s.known);
    let voters: Vec<&Staff> = staves.iter().filter(|s| s.known || !any_known).collect();
    let votes =
        |bar: usize| -> Vec<Option<i64>> { voters.iter().map(|s| s.sounding(bar)).collect() };
    let mut keys = Vec::new();
    while keys.len() < bars {
        let from = keys.len();
        let here = votes(from);
        let to = (from..bars).find(|&b| votes(b) != here).unwrap_or(bars);
        let mut counts: Vec<(i64, usize)> = Vec::new();
        for key in here.iter().flatten() {
            match counts.iter_mut().find(|(k, _)| (k - key) % 12 == 0) {
                Some((_, n)) => *n += 1,
                None => counts.push((*key, 1)),
            }
        }
        let most = counts.iter().map(|c| c.1).max();
        let mut best: Vec<i64> = counts
            .iter()
            .filter(|c| Some(c.1) == most)
            .map(|c| c.0)
            .collect();
        if best.len() > 1 {
            best.sort_by_cached_key(|&key| -> usize {
                voters
                    .iter()
                    .filter(|s| s.keys[from].is_some())
                    .map(|s| {
                        let measures = parts[s.part].1.all("measure");
                        measures
                            .skip(from)
                            .take(to - from)
                            .map(|m| outside(m, s.number, s.written(key)))
                            .sum::<usize>()
                    })
                    .sum()
            });
        }
        keys.resize(to, best.first().copied());
    }
    keys
}

fn signature(fifths: i64) -> String {
    let sign = if fifths > 0 { "sharp" } else { "flat" };
    match fifths.abs() {
        0 => "no sharps or flats".to_string(),
        1 => format!("1 {sign}"),
        n => format!("{n} {sign}s"),
    }
}

/// Gives the parts, all as long, the key signatures most have: the notes
/// stay as they are, with the accidentals that takes. Returns what was
/// changed: (part, what). A part that is in another key from start to end
/// because its transposition isn't right is left as it is.
pub(crate) fn same_keys(parts: &mut Parts) -> Vec<(usize, String)> {
    let bars = parts
        .first()
        .map_or(0, |(_, p, _)| p.all("measure").count());
    let staves: Vec<Staff> = parts
        .iter()
        .enumerate()
        .flat_map(|(i, (entry, part, concert))| read_staves(i, entry, part, *concert))
        .collect();
    if bars == 0 || staves.iter().any(|s| s.keys.len() != bars) {
        return Vec::new();
    }
    let keys = score_keys(&staves, parts, bars);
    let wanted = |s: &Staff| -> Vec<Option<i64>> {
        let off = |bar: usize| Some((keys[bar]? - s.sounding(bar)?).rem_euclid(12));
        let keep = s.keys.clone();
        let offs: Vec<i64> = (0..bars).filter_map(off).collect();
        let always = offs
            .first()
            .is_some_and(|f| *f != 0 && offs.iter().all(|o| o == f));
        let concert = s.shift % 12 != 0
            && (0..bars).all(|b| match (keys[b], s.keys[b]) {
                (Some(key), Some(own)) => (key - own) % 12 == 0,
                _ => true,
            });
        if always && (!s.known || concert) {
            return keep;
        }
        (0..bars)
            .map(|b| match off(b) {
                Some(0) | None => keep[b],
                Some(_) => keys[b].map(|k| s.written(k)),
            })
            .collect()
    };
    let new: Vec<Vec<Option<i64>>> = staves.iter().map(wanted).collect();
    let mut changed = Vec::new();
    for (index, (_, part, _)) in parts.iter_mut().enumerate() {
        let own: Vec<(&Staff, &Vec<Option<i64>>)> = staves
            .iter()
            .zip(&new)
            .filter(|(s, _)| s.part == index)
            .collect();
        let first = own.iter().find_map(|(s, new)| {
            let bar = (0..bars).find(|&b| s.keys[b] != new[b])?;
            Some((bar, s.keys[bar]?, new[bar]?))
        });
        let Some((bar, was, is)) = first else {
            continue;
        };
        let what = format!(
            "from bar {} it has a key signature of {} instead of {}",
            bar + 1,
            signature(is),
            signature(was)
        );
        changed.push((index, what));
        let mut measures: Vec<&mut Element> = part
            .children
            .iter_mut()
            .filter(|c| c.is("measure"))
            .collect();
        for (bar, measure) in measures.iter_mut().enumerate() {
            set_key(measure, bar, &own);
            for (staff, new) in &own {
                if let (true, Some(key)) = (staff.keys[bar] != new[bar], new[bar]) {
                    write_accidentals(measure, staff.number, key);
                }
            }
        }
    }
    changed
}

/// States the keys of a part's staves in a bar, where they change.
fn set_key(measure: &mut Element, bar: usize, staves: &[(&Staff, &Vec<Option<i64>>)]) {
    for a in measure.children.iter_mut().filter(|c| c.is("attributes")) {
        a.children.retain(|c| !c.is("key"));
    }
    let key =
        |fifths: i64| Element::new("key").child(Element::with_text("fifths", fifths.to_string()));
    let now: Vec<Option<i64>> = staves.iter().map(|(_, new)| new[bar]).collect();
    let changes = bar == 0 || staves.iter().any(|(_, new)| new[bar] != new[bar - 1]);
    if changes {
        let attributes = opening(measure);
        if now.iter().all(|k| *k == now[0]) {
            attributes.children.extend(now[0].map(key));
        } else {
            for ((staff, _), fifths) in staves.iter().zip(&now) {
                let own = fifths.map(|f| key(f).attribute("number", &staff.number.to_string()));
                attributes.children.extend(own);
            }
        }
        in_order(attributes);
    }
    drop_empty_attributes(measure);
}

/// Gives the notes on a staff in a bar the accidentals they need in `key`.
fn write_accidentals(measure: &mut Element, staff: i64, key: i64) {
    const BEFORE: &[&str] = &[
        "grace",
        "cue",
        "chord",
        "pitch",
        "duration",
        "tie",
        "instrument",
        "footnote",
        "level",
        "voice",
        "type",
        "dot",
    ];
    let mut cursor = Cursor::new(1 << 10);
    let mut onset = Rational::ZERO;
    // In the order they sound.
    let mut notes: Vec<(Rational, usize)> = Vec::new();
    for (index, child) in measure.children.iter().enumerate() {
        if child.is("attributes") {
            continue;
        }
        if child.is("note") && child.find("chord").is_none() {
            onset = cursor.at;
        }
        cursor.pass(child);
        if child.find("pitch").is_some() && child.number_of("staff").unwrap_or(1) == staff {
            notes.push((onset, index));
        }
    }
    notes.sort_by_key(|n| n.0);
    let mut lines: BTreeMap<(String, i64), i64> = BTreeMap::new();
    for (_, index) in notes {
        let note = &mut measure.children[index];
        note.children.retain(|c| !c.is("accidental"));
        let tied = note.all("tie").any(|t| t.get("type") == Some("stop"));
        let drawn = note.text_of("notehead").is_none_or(|h| h == "normal");
        let Some(pitch) = note.find("pitch").filter(|_| !tied && drawn) else {
            continue;
        };
        let step = pitch.text_of("step").unwrap_or("C").to_string();
        let alter = pitch.number_of("alter").unwrap_or(0);
        let line = (step, pitch.number_of("octave").unwrap_or(4));
        let given = lines.get(&line).copied();
        if alter == given.unwrap_or_else(|| in_key(&line.0, key)) {
            continue;
        }
        let sign = match alter {
            -2 => "flat-flat",
            -1 => "flat",
            1 => "sharp",
            2 => "double-sharp",
            _ => "natural",
        };
        lines.insert(line, alter);
        let at = note
            .children
            .iter()
            .rposition(|c| BEFORE.contains(&c.name.as_str()))
            .map_or(0, |i| i + 1);
        note.children
            .insert(at, Element::with_text("accidental", sign));
    }
}

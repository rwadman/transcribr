//! Notes and rests within a measure: pitches from staff positions, and
//! durations chosen so the measure adds up (PLAN.md §3, "Rhythm: solve
//! it, don't count it").

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use transcribr_ir::{
    Clef, ClefSign, Event, Key, Mark, NoteHead, Pitch, Rational, Step, Tuplet, Voice,
};

/// One thing in a measure's voice, as recognized: what it is, and the
/// durations it could have, each with a cost (lower is likelier).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RawEvent {
    pub kind: RawEventKind,
    #[serde(with = "durations")]
    pub durations: Vec<(Rational, f64)>,
    /// The tuplet (actual, normal) of a printed number this event sits
    /// under (5:4 under a "5"). Its durations that aren't plain note
    /// values are in that ratio; without a number, they are triplets.
    /// In 2:3, 4:3 and the like, a tuplet's values are as long as dotted
    /// ones, so `durations` has only the plain readings and the solver
    /// adds the tuplet ones ([`lengths_like_plain`]).
    pub tuplet: Option<(u8, u8)>,
    /// The voice it seems to belong to where the staff has two at once
    /// (1 stems up or a rest raised, 2 stems down or a rest lowered);
    /// `None` when there's no telling, or only one voice.
    pub voice: Option<u8>,
    /// Where it is across the page, in pixels: what decides which bar it
    /// belongs to when the bars are corrected ([`crate::Structure`]).
    pub x: u32,
    /// Articulations, ornaments, slides and the like printed at it.
    #[serde(with = "marks", default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
}

/// Marks in a saved file, by name. One this version doesn't know is left
/// out.
pub(crate) mod marks {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use transcribr_ir::Mark;

    pub fn serialize<S: Serializer>(marks: &[Mark], s: S) -> Result<S::Ok, S::Error> {
        let names: Vec<&str> = marks.iter().map(|m| m.name()).collect();
        names.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Mark>, D::Error> {
        let names = Vec::<String>::deserialize(d)?;
        Ok(names.iter().filter_map(|n| Mark::from_name(n)).collect())
    }
}

/// [`RawEvent::durations`] in a saved file: each a numerator, a
/// denominator and a cost.
mod durations {
    use serde::{de::Error, Deserialize, Deserializer, Serialize, Serializer};
    use transcribr_ir::Rational;

    pub fn serialize<S: Serializer>(d: &[(Rational, f64)], s: S) -> Result<S::Ok, S::Error> {
        let plain: Vec<(i64, i64, f64)> = d.iter().map(|(r, c)| (r.num(), r.den(), *c)).collect();
        plain.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<(Rational, f64)>, D::Error> {
        Vec::<(i64, i64, f64)>::deserialize(d)?
            .into_iter()
            .map(|(num, den, cost)| match den > 0 {
                true => Ok((Rational::new(num, den), cost)),
                false => Err(D::Error::custom("a duration's denominator isn't positive")),
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RawEventKind {
    /// Noteheads sounding together.
    Notes(Vec<RawHead>),
    Rest,
    /// A whole rest: the whole measure, whatever its length.
    MeasureRest,
}

/// A notehead: its staff position (half staff spaces above the bottom
/// line) and the accidental drawn before it, if any (-1 flat, 0
/// natural, 1 sharp, ±2 double).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawHead {
    pub position: i32,
    pub accidental: Option<i8>,
    /// Tied to the next note at this position.
    pub tied: bool,
    /// A slash (rhythm only) rather than a notehead.
    pub slash: bool,
    /// An x rather than a round notehead.
    pub cross: bool,
}

impl RawHead {
    pub fn plain(position: i32) -> RawHead {
        RawHead {
            position,
            accidental: None,
            tied: false,
            slash: false,
            cross: false,
        }
    }
}

/// Picks one duration per event so that they add up to exactly
/// `length`, at the lowest total cost. `None` if no combination does.
///
/// A duration that isn't a plain note value (a power-of-two denominator)
/// is a tuplet value: in the ratio of the number the event sits under, or
/// else a triplet (two thirds of a written note value). Under the number
/// of a duplet or quadruplet, each duration can also be read as a value
/// in it ([`choices`]). Tuplets must come
/// in complete groups — `n` written values of one note value for an
/// `n`-tuplet (3/8 for three triplet eighths) — so the search tracks the
/// ratio and written length of an open group and only finishes with none
/// open.
pub fn solve(events: &[RawEvent], length: Rational) -> Option<Vec<Rational>> {
    let (chosen, _) = solve_best(events, length, 1, true).into_iter().next()?;
    Some(chosen.into_iter().map(|c| c.0).collect())
}

/// [`solve`], keeping the `k` cheapest distinct solutions, cheapest
/// first, each with its total cost. Two may have the same durations, in a
/// tuplet in one and dotted in the other. Empty if nothing adds up.
pub fn solve_k(events: &[RawEvent], length: Rational, k: usize) -> Vec<(Vec<Rational>, f64)> {
    solve_best(events, length, k, true)
        .into_iter()
        .map(|(chosen, cost)| (chosen.into_iter().map(|c| c.0).collect(), cost))
        .collect()
}

/// A duration, and the ratio of the tuplet it is in, if any.
type Choice = (Rational, Option<(u8, u8)>);

/// How much likelier a value in the tuplet is than a plain one, under a
/// printed number whose tuplet values the solver adds.
const IN_PRINTED_TUPLET: f64 = 1.8;

/// Whether values in a tuplet of `ratio` are as long as plain or dotted
/// ones, as in a duplet (2:3) or a quadruplet (4:3): `actual` is a power
/// of two.
pub fn lengths_like_plain((actual, _): (u8, u8)) -> bool {
    actual.is_power_of_two()
}

/// What `event` can be, each once, at its lowest cost.
fn choices(event: &RawEvent) -> Vec<(Choice, f64)> {
    if event.kind == RawEventKind::MeasureRest {
        return vec![((Rational::WHOLE, None), 0.0)];
    }
    let mut all: Vec<(Choice, f64)> = Vec::new();
    // The same choice twice would make the same solution twice.
    let mut add = |choice: Choice, cost: f64| match all.iter_mut().find(|(c, _)| *c == choice) {
        Some(option) => option.1 = option.1.min(cost),
        None => all.push((choice, cost)),
    };
    let printed = event.tuplet.filter(|&(n, m)| n > 0 && m > 0);
    for &(duration, cost) in &event.durations {
        let ratio = (!is_plain(duration)).then(|| printed.unwrap_or((3, 2)));
        add((duration, ratio), cost);
    }
    if let Some((n, m)) = printed.filter(|&r| lengths_like_plain(r)) {
        for &(duration, cost) in event.durations.iter().filter(|(d, _)| is_plain(*d)) {
            let sounding = duration.scaled(m as i64, n as i64);
            let cost = (cost - IN_PRINTED_TUPLET).max(0.0);
            add((sounding, Some((n, m))), cost);
        }
    }
    all
}

/// The longest total of at most `length` the events can add up to (no
/// triplet group left open), for a voice that is only partly written.
fn longest_fill(events: &[RawEvent], length: Rational) -> Option<Rational> {
    let (chosen, _) = solve_best(events, length, 1, false).into_iter().next()?;
    Some(chosen.into_iter().fold(Rational::ZERO, |a, c| a + c.0))
}

/// A way to reach a state: its cost, what was chosen for the latest
/// event, and which way into the previous state it extends.
#[derive(Clone, Copy)]
struct Way {
    cost: f64,
    choice: Choice,
    previous: (State, usize),
}

/// The total so far and the open tuplet group.
type State = (Rational, Open);

/// The `k` cheapest of [`solve`]'s solutions, or with `exact` false, of
/// the longest totals up to `length`. Every state keeps its `k` cheapest
/// ways in (ties in the order found), so the solutions are distinct and
/// the first is what a plain cheapest-path search finds.
fn solve_best(
    events: &[RawEvent],
    length: Rational,
    k: usize,
    exact: bool,
) -> Vec<(Vec<Choice>, f64)> {
    if events.len() == 1 && events[0].kind == RawEventKind::MeasureRest {
        return vec![(vec![(length, None)], 0.0)];
    }
    if k == 0 {
        return Vec::new();
    }
    // For each event, reachable states -> their cheapest ways in. Ordered
    // maps, so equal costs are broken the same way on every run.
    let mut layers: Vec<BTreeMap<State, Vec<Way>>> = Vec::new();
    let start: State = (Rational::ZERO, CLOSED);
    let mut reachable: BTreeMap<State, Vec<f64>> = BTreeMap::from([(start, vec![0.0])]);
    for event in events {
        let options = choices(event);
        let mut next: BTreeMap<State, Vec<Way>> = BTreeMap::new();
        // Rank by rank, so the cheapest ways are found in the order a
        // search keeping only one per state finds them.
        for rank in 0..k {
            for (&previous, costs) in &reachable {
                let Some(&cost) = costs.get(rank) else {
                    continue;
                };
                let (total, open) = previous;
                for &(choice, extra) in &options {
                    let (duration, ratio) = choice;
                    let sum = total + duration;
                    let Some(open_after) = advance_group(open, ratio, duration) else {
                        continue;
                    };
                    if sum > length {
                        continue;
                    }
                    let extra = extra + awkwardness(event, total, open, choice, open_after);
                    let ways = next.entry((sum, open_after)).or_default();
                    let step = Way {
                        cost: cost + extra,
                        choice,
                        previous: (previous, rank),
                    };
                    let at = ways.partition_point(|w| w.cost <= step.cost);
                    if at < k {
                        ways.insert(at, step);
                        ways.truncate(k);
                    }
                }
            }
        }
        reachable = next
            .iter()
            .map(|(&state, ways)| (state, ways.iter().map(|w| w.cost).collect()))
            .collect();
        layers.push(next);
    }
    let finish: Vec<(State, usize)> = if exact {
        let ways = reachable.get(&(length, CLOSED)).map_or(0, |c| c.len());
        (0..ways).map(|rank| ((length, CLOSED), rank)).collect()
    } else {
        // The longest closed total; among its ways, the cheapest.
        let longest = reachable
            .keys()
            .filter(|(_, open)| *open == CLOSED)
            .max_by_key(|(total, _)| *total);
        longest
            .map(|&state| (0..reachable[&state].len()).map(|r| (state, r)).collect())
            .unwrap_or_default()
    };
    finish
        .into_iter()
        .filter_map(|mut at| {
            let cost = reachable.get(&at.0)?.get(at.1).copied()?;
            let mut chosen = Vec::with_capacity(events.len());
            for layer in layers.iter().rev() {
                let step = layer.get(&at.0)?.get(at.1)?;
                chosen.push(step.choice);
                at = step.previous;
            }
            chosen.reverse();
            Some((chosen, cost))
        })
        .collect()
}

/// Cost of a tuplet with no number printed at it, whatever is in it: a
/// misread note is likelier.
const UNPRINTED_TUPLET: f64 = 3.0;
/// Cost of a value starting where notation seldom puts it, half of its
/// length off its usual places (a syncopation) and further off them.
const SYNCOPATED: f64 = 0.3;
const OFF_BEAT: f64 = 1.2;

/// What `duration` costs for starting at `start` in its measure. Rhythms
/// are written so the beats can be seen: a value starts at a multiple of
/// itself, or in a syncopation, of half itself. A misread value pushes the
/// ones after it off those places, so of the ways to make a measure add
/// up, the one that keeps to them is likelier.
fn awkwardness(
    event: &RawEvent,
    start: Rational,
    open: Open,
    (duration, ratio): Choice,
    open_after: Open,
) -> f64 {
    let on = |start: Rational, unit: Rational| is_multiple(start, unit);
    let Some((n, m)) = ratio else {
        // A dotted value (3 parts) starts where its undotted one can, or
        // after others like it: dotted quarters are beats in 6/8.
        let unit = match duration.num() {
            3 => duration.scaled(2, 3),
            _ => duration,
        };
        return if on(start, unit) || (duration.den() <= 8 && on(start, duration)) {
            0.0
        } else if on(start, unit.scaled(1, 2)) {
            SYNCOPATED
        } else {
            OFF_BEAT
        };
    };
    let mut cost = 0.0;
    if open == CLOSED && event.tuplet.is_none() {
        cost += UNPRINTED_TUPLET;
    }
    if open_after == CLOSED {
        // The whole group, as one value.
        let whole = (open.2 + duration.scaled(n as i64, m as i64)).scaled(m as i64, n as i64);
        let from = start + duration - whole;
        if !on(from, whole) {
            cost += if on(from, whole.scaled(1, 2)) {
                SYNCOPATED
            } else {
                OFF_BEAT
            };
        }
    }
    cost
}

/// Whether `value` is a whole number of `unit`s.
fn is_multiple(value: Rational, unit: Rational) -> bool {
    let (a, b) = (value.num() * unit.den(), value.den() * unit.num());
    b != 0 && a % b == 0
}

/// An open tuplet group: its ratio (actual, normal), written length so
/// far, and shortest written value.
type Open = (u8, u8, Rational, Rational);
const CLOSED: Open = (0, 0, Rational::ZERO, Rational::ZERO);

/// A plain note value: a power of two, or dotted ones (their
/// denominators are powers of two too).
fn is_plain(duration: Rational) -> bool {
    let den = duration.den();
    den > 0 && den & (den - 1) == 0
}

/// The written value of a sounding `duration` in `ratio`.
fn written(ratio: Option<(u8, u8)>, duration: Rational) -> Rational {
    match ratio {
        Some((n, m)) => duration.scaled(n as i64, m as i64),
        None => duration,
    }
}

/// The open group after `duration` (in `ratio`): `None` if this breaks a
/// group (a plain value or another ratio while one is open, or a group
/// that can no longer close).
fn advance_group(open: Open, ratio: Option<(u8, u8)>, duration: Rational) -> Option<Open> {
    let Some((n, m)) = ratio else {
        return (open == CLOSED).then_some(CLOSED);
    };
    if open != CLOSED && (open.0, open.1) != (n, m) {
        return None;
    }
    let value = written(ratio, duration);
    let total = open.2 + value;
    let shortest = if open == CLOSED {
        value
    } else {
        open.3.min(value)
    };
    if closes(total, n, shortest) {
        Some(CLOSED)
    } else if total < Rational::new(n as i64, 2) {
        Some((n, m, total, shortest))
    } else {
        None
    }
}

/// Whether `written` is `n` of one note value, a half down to a 32nd, and
/// none shorter than the group's `shortest` (three sixteenths are half a
/// sextuplet of sixteenths, not a whole one of 32nds).
fn closes(written: Rational, n: u8, shortest: Rational) -> bool {
    (1..=5).any(|k| {
        let unit = Rational::new(1, 1 << k);
        unit >= shortest && written == unit.scaled(n as i64, 1)
    })
}

/// The pitch at staff `position` under `clef` and `key`: the step and
/// octave from where it sits, the alteration from the key signature.
pub fn pitch_at(position: i32, clef: Clef, key: Key) -> Option<Pitch> {
    // Diatonic step number (C0 = 0) of the bottom line.
    let bottom = match (clef.sign(), clef.line()) {
        (ClefSign::F, _) => 4 + 7 * 2,
        (ClefSign::C, line) => 7 * 4 - 2 * (line as i32 - 1),
        _ => 2 + 7 * 4,
    } + 7 * clef.octave_change() as i32;
    let diatonic = bottom + position;
    let steps = [
        Step::C,
        Step::D,
        Step::E,
        Step::F,
        Step::G,
        Step::A,
        Step::B,
    ];
    let step = steps[diatonic.rem_euclid(7) as usize];
    let octave = diatonic.div_euclid(7);
    let alter = key_alter(step, key.fifths());
    Pitch::new(step, alter, i8::try_from(octave).ok()?).ok()
}

/// A duration one note or rest can show: a whole note down to a 64th,
/// plain, dotted or double-dotted.
fn writable(duration: Rational) -> bool {
    (0..=6).any(|k| {
        let base = Rational::new(1, 1 << k);
        duration == base || duration == base.scaled(3, 2) || duration == base.scaled(7, 4)
    })
}

/// What the key signature makes of a step: 1 sharp, -1 flat, 0 natural.
pub(crate) fn key_alter(step: Step, fifths: i8) -> i8 {
    const SHARPS: [Step; 7] = [
        Step::F,
        Step::C,
        Step::G,
        Step::D,
        Step::A,
        Step::E,
        Step::B,
    ];
    const FLATS: [Step; 7] = [
        Step::B,
        Step::E,
        Step::A,
        Step::D,
        Step::G,
        Step::C,
        Step::F,
    ];
    let n = fifths.unsigned_abs() as usize;
    if fifths > 0 && SHARPS[..n.min(7)].contains(&step) {
        1
    } else if fifths < 0 && FLATS[..n.min(7)].contains(&step) {
        -1
    } else {
        0
    }
}

/// The voice for a measure's events, or `None` if they can't be made to
/// fill `length` (the caller then falls back to a measure rest).
#[cfg(test)]
pub fn voice_events(events: &[RawEvent], length: Rational, clef: Clef, key: Key) -> Option<Voice> {
    tied_voice(events, length, clef, key).map(|(voice, ..)| voice)
}

/// Pitches tied on to the next note, per event of a voice.
pub type Ties = Vec<Vec<Pitch>>;

/// [`voice_events`], with the pitches each event ties on to the next and
/// whether it has tuplets inferred from the rhythm ([`build_voice`]).
fn tied_voice(
    events: &[RawEvent],
    length: Rational,
    clef: Clef,
    key: Key,
) -> Option<(Voice, Ties, bool)> {
    let (chosen, _) = solve_best(events, length, 1, true).into_iter().next()?;
    build_voice(events, &chosen, length, clef, key)
}

/// A voice built from one of the solver's solutions ([`build_voice`]),
/// and its cost.
type Built = (Voice, Ties, bool, f64);

/// The voices for the `k` cheapest solutions, cheapest first: `None`
/// where a solution can't be written. Empty if nothing adds up.
fn tied_voices(
    events: &[RawEvent],
    length: Rational,
    clef: Clef,
    key: Key,
    k: usize,
) -> Vec<Option<Built>> {
    solve_best(events, length, k, true)
        .into_iter()
        .map(|(chosen, cost)| {
            build_voice(events, &chosen, length, clef, key).map(|(v, t, i)| (v, t, i, cost))
        })
        .collect()
}

/// The voice for `events` as `chosen`, if every one can
/// be written; and whether any of its tuplets is inferred from the rhythm
/// alone, not all of its events under a printed number.
fn build_voice(
    events: &[RawEvent],
    chosen: &[Choice],
    length: Rational,
    clef: Clef,
    key: Key,
) -> Option<(Voice, Ties, bool)> {
    let (durations, ratios): (Vec<Rational>, Vec<_>) = chosen.iter().copied().unzip();
    // Each duration must be one written note value (a full-measure rest
    // is written as such, whatever its length).
    let single_measure_rest = events.len() == 1
        && matches!(
            events[0].kind,
            RawEventKind::Rest | RawEventKind::MeasureRest
        )
        && durations[0] == length;
    if !single_measure_rest
        && !ratios
            .iter()
            .zip(&durations)
            .all(|(&r, &d)| writable(written(r, d)))
    {
        return None;
    }
    let inferred = events
        .iter()
        .zip(&ratios)
        .any(|(e, ratio)| ratio.is_some() && e.tuplet.is_none());
    // The tuplet groups, closed where the solver closed them.
    let mut tuplets = Vec::new();
    let mut open = CLOSED;
    let mut first = 0;
    for (i, (&ratio, &d)) in ratios.iter().zip(&durations).enumerate() {
        let Some((n, m)) = ratio else {
            continue;
        };
        if open == CLOSED {
            first = i;
        }
        open = advance_group(open, ratio, d)?;
        if open == CLOSED {
            tuplets.push(Tuplet {
                first,
                last: i,
                actual: n,
                normal: m,
            });
        }
    }
    // An accidental holds for the rest of the measure at its staff
    // position; elsewhere the key signature decides.
    let mut held: HashMap<i32, i8> = HashMap::new();
    let mut ties: Ties = vec![Vec::new(); events.len()];
    let events = events
        .iter()
        .zip(durations)
        .zip(&mut ties)
        .map(|((event, duration), tied)| match &event.kind {
            RawEventKind::Rest | RawEventKind::MeasureRest => {
                Some(Event::rest(duration).with_marks(event.marks.clone()))
            }
            RawEventKind::Notes(raw_heads) => {
                let mut heads: Vec<NoteHead> = Vec::new();
                for head in raw_heads {
                    if let Some(alter) = head.accidental {
                        held.insert(head.position, alter);
                    }
                    let in_key = pitch_at(head.position, clef, key)?;
                    let pitch = match held.get(&head.position) {
                        Some(&alter) => Pitch::new(in_key.step(), alter, in_key.octave()).ok()?,
                        None => in_key,
                    };
                    if !heads.iter().any(|h| h.pitch == pitch) {
                        heads.push(NoteHead {
                            slash: head.slash,
                            cross: head.cross,
                            ..NoteHead::new(pitch)
                        });
                    }
                    if head.tied && !tied.contains(&pitch) {
                        tied.push(pitch);
                    }
                }
                (!heads.is_empty())
                    .then(|| Event::chord(heads, duration).with_marks(event.marks.clone()))
            }
        })
        .collect::<Option<Vec<Event>>>()?;
    let voice = Voice::with_tuplets(events, length, tuplets).ok()?;
    Some((voice, ties, inferred))
}

/// A measure's voices, as [`measure_voices`] reads them.
#[derive(Clone, Debug)]
pub struct MeasureVoices {
    pub voices: Vec<Voice>,
    /// Per voice, the pitches each event ties on to the next note.
    pub ties: Vec<Ties>,
    /// A voice was only partly written and has been filled out.
    pub uncertain: bool,
    /// Nothing read added up, so the durations were guessed to fit
    /// (see [`guessable`]); `uncertain` too.
    pub guessed: bool,
    /// It has tuplets with no number printed at them, inferred from the
    /// rhythm alone.
    pub inferred_tuplets: bool,
    /// The solver's total cost for the durations (lower is likelier).
    pub cost: f64,
    /// Which of the events weren't read, but put in for the rhythm, in
    /// order (see [`with_missed_rest`], [`with_missed_slashes`]);
    /// `uncertain` too.
    pub missed: Vec<usize>,
}

impl MeasureVoices {
    fn of(voices: &[&Built], uncertain: bool) -> MeasureVoices {
        MeasureVoices {
            voices: voices.iter().map(|b| b.0.clone()).collect(),
            ties: voices.iter().map(|b| b.1.clone()).collect(),
            uncertain,
            guessed: false,
            inferred_tuplets: voices.iter().any(|b| b.2),
            cost: voices.iter().map(|b| b.3).sum(),
            missed: Vec::new(),
        }
    }
}

/// The cost of a rest that wasn't read: more than a misread flag or dot,
/// less than two of them, or an invented tuplet, or a guess.
const MISSED_REST: f64 = 3.5;
/// More for a rest between notes no further apart than the others, where
/// there's no room for one; and for one first or last, where the room
/// isn't known.
const NO_ROOM: f64 = 1.5;
const ROOM_UNKNOWN: f64 = 0.3;

/// The likeliest way to fill the measure as one voice with one more rest
/// than was read, if it costs less than `limit`, and where that rest is.
/// Rests are easily missed on a worn or handwritten page, and without one
/// the notes around it would have to be read longer than they are.
fn with_missed_rest(
    events: &[RawEvent],
    length: Rational,
    clef: Clef,
    key: Key,
    limit: f64,
) -> Option<(Built, Vec<usize>)> {
    if events.iter().any(|e| e.kind == RawEventKind::MeasureRest) {
        return None;
    }
    let gaps: Vec<u32> = events
        .windows(2)
        .map(|w| w[1].x.saturating_sub(w[0].x))
        .collect();
    let mut sorted = gaps.clone();
    sorted.sort_unstable();
    let usual = sorted.get(gaps.len().saturating_sub(1) / 2).copied();
    let usual = usual.unwrap_or(0) as f64;
    let mut best: Option<(Vec<RawEvent>, Vec<Choice>, f64, usize)> = None;
    for at in 0..=events.len() {
        let room = match at.checked_sub(1).and_then(|i| gaps.get(i)) {
            None => ROOM_UNKNOWN,
            _ if gaps.len() < 2 => ROOM_UNKNOWN,
            Some(&gap) if gap as f64 > 1.2 * usual => 0.0,
            Some(_) => NO_ROOM,
        };
        for (value, extra) in [
            (Rational::QUARTER, 0.0),
            (Rational::EIGHTH, 0.3),
            (Rational::new(1, 2), 0.5),
        ] {
            let cost = MISSED_REST + room + extra;
            let limit = best.as_ref().map_or(limit, |b| b.2);
            if cost >= limit {
                continue;
            }
            let mut events = events.to_vec();
            events.insert(at, rest(value, cost));
            if let Some((chosen, cost)) = solve_best(&events, length, 1, true).pop() {
                if cost < limit {
                    best = Some((events, chosen, cost, at));
                }
            }
        }
    }
    let (events, chosen, cost, at) = best?;
    let (voice, ties, inferred) = build_voice(&events, &chosen, length, clef, key)?;
    Some(((voice, ties, inferred, cost), vec![at]))
}

/// The slashes of a measure that has only those, with the ones that
/// weren't read put in, and which they are: slashes stand for the beats,
/// one for each.
fn with_missed_slashes(
    events: &[RawEvent],
    length: Rational,
    clef: Clef,
    key: Key,
) -> Option<(Built, Vec<usize>)> {
    let is_beat = |e: &RawEvent| {
        let likeliest = e.durations.iter().min_by(|a, b| a.1.total_cmp(&b.1));
        matches!(&e.kind, RawEventKind::Notes(heads) if heads.iter().all(|h| h.slash))
            && likeliest.is_some_and(|d| d.0 == Rational::QUARTER)
    };
    let beats = length.num() * 4 / length.den();
    if length != Rational::new(beats, 4)
        || events.len() as i64 >= beats
        || events.is_empty()
        || !events.iter().all(is_beat)
    {
        return None;
    }
    let mut all: Vec<RawEvent> = events.to_vec();
    let mut missed = Vec::new();
    let nearest = events
        .windows(2)
        .map(|w| w[1].x.saturating_sub(w[0].x))
        .min();
    while (all.len() as i64) < beats {
        // In the widest gap if it has room for one, else at the end.
        let gap = |i: usize| all[i].x.saturating_sub(all[i - 1].x);
        let widest = (1..all.len()).max_by_key(|&i| gap(i));
        let room = |&i: &usize| nearest.is_some_and(|n| 2 * gap(i) > 3 * n);
        let at = widest.filter(room).unwrap_or(all.len());
        let mut slash = all[at - 1].clone();
        slash.marks.clear();
        if at < all.len() {
            slash.x += gap(at) / 2;
        }
        for i in &mut missed {
            *i += (*i >= at) as usize;
        }
        missed.push(at);
        all.insert(at, slash);
    }
    missed.sort_unstable();
    let beats = vec![(Rational::QUARTER, None); all.len()];
    let (voice, ties, inferred) = build_voice(&all, &beats, length, clef, key)?;
    let cost = MISSED_REST * missed.len() as f64;
    Some(((voice, ties, inferred, cost), missed))
}

/// The cost of reading a note or rest as another plain value than any it
/// was read as, plus one per halving or doubling away from its likeliest
/// reading.
const GUESSED: f64 = 4.0;

/// `events` with every note and rest also allowed any plain value from a
/// whole down to a 32nd, at a cost growing with its distance from what
/// was read; a whole rest becomes a rest like the others. For a measure
/// whose rhythm doesn't add up any other way: its notes are kept, and
/// only their durations guessed.
fn guessable(events: &[RawEvent]) -> Vec<RawEvent> {
    events
        .iter()
        .map(|e| {
            let (kind, mut durations) = match e.kind {
                RawEventKind::MeasureRest => (RawEventKind::Rest, vec![(Rational::WHOLE, 0.0)]),
                _ => (e.kind.clone(), e.durations.clone()),
            };
            let read = durations
                .iter()
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map_or(Rational::QUARTER, |d| d.0);
            for k in 0..=5 {
                let value = Rational::new(1, 1 << k);
                let ratio = (value.num() * read.den()) as f64 / (value.den() * read.num()) as f64;
                let distance = ratio.log2().abs();
                durations.push((value, GUESSED + distance));
            }
            RawEvent {
                kind,
                durations,
                ..e.clone()
            }
        })
        .collect()
}

/// The voices for a measure's events: one if they fill it as one, else
/// two split on their voice hints (unhinted events go with voice 1).
/// When one of the two voices is only partly written, it is filled out
/// with rests at the end and the result marked uncertain.
pub fn measure_voices(
    events: &[RawEvent],
    length: Rational,
    clef: Clef,
    key: Key,
) -> Option<MeasureVoices> {
    measure_readings(events, length, clef, key, 1).0
}

/// [`measure_voices`] — the reading taken by default — and up to `k - 1`
/// other readings, cheapest first: the other two-voice and one-voice
/// solutions among the `k` cheapest of each, and, where nothing fills the
/// measure, the events as one voice filled out with rests.
pub fn measure_readings(
    events: &[RawEvent],
    length: Rational,
    clef: Clef,
    key: Key,
    k: usize,
) -> (Option<MeasureVoices>, Vec<MeasureVoices>) {
    let solve = |events: &[RawEvent]| tied_voices(events, length, clef, key, k.max(1));
    let cheapest = |built: &[Option<Built>]| built.first().cloned().flatten();
    let (upper, lower): (Vec<RawEvent>, Vec<RawEvent>) =
        events.iter().cloned().partition(|e| e.voice != Some(2));
    let split = !lower.is_empty() && !upper.is_empty();
    let (uppers, lowers) = if split {
        (solve(&upper), solve(&lower))
    } else {
        (Vec::new(), Vec::new())
    };
    let singles = solve(events);
    let padded = |events: &[RawEvent]| {
        let filled = longest_fill(events, length)?;
        let mut events = events.to_vec();
        events.extend(rests_for(length - filled));
        tied_voice(&events, length, clef, key).map(|(v, t, i)| (v, t, i, 0.0))
    };

    // Every reading, keyed by where it came from: two voices (their
    // ranks), one voice (its rank), with a missed rest, or filled out.
    #[derive(Clone, Copy, PartialEq)]
    enum From {
        Two(usize, usize),
        One(usize),
        Missed,
        Filled,
    }
    let mut all: Vec<(From, MeasureVoices)> = Vec::new();
    for (i, a) in uppers.iter().enumerate() {
        for (j, b) in lowers.iter().enumerate() {
            if let (Some(a), Some(b)) = (a, b) {
                all.push((From::Two(i, j), MeasureVoices::of(&[a, b], false)));
            }
        }
    }
    for (i, one) in singles.iter().enumerate() {
        if let Some(one) = one {
            all.push((From::One(i), MeasureVoices::of(&[one], false)));
        }
    }

    // What fills the measure only by misreading much of it, or not at all,
    // may lack a rest.
    let limit = cheapest(&singles).map_or(f64::INFINITY, |b| b.3);
    let missed = if split {
        None
    } else {
        with_missed_slashes(events, length, clef, key)
            .or_else(|| with_missed_rest(events, length, clef, key, limit))
    };
    let chosen = if split && cheapest(&uppers).is_some() && cheapest(&lowers).is_some() {
        Some(From::Two(0, 0))
    } else if let Some((built, missed)) = missed {
        let voices = MeasureVoices {
            missed,
            ..MeasureVoices::of(&[&built], true)
        };
        all.push((From::Missed, voices));
        Some(From::Missed)
    } else if cheapest(&singles).is_some() {
        Some(From::One(0))
    } else if !split {
        None
    } else {
        let filled = match (cheapest(&uppers), cheapest(&lowers)) {
            (Some(a), None) => padded(&lower).map(|b| [a, b]),
            (None, Some(b)) => padded(&upper).map(|a| [a, b]),
            _ => None,
        };
        filled.map(|[a, b]| {
            all.push((From::Filled, MeasureVoices::of(&[&a, &b], true)));
            From::Filled
        })
    };
    // Nothing adds up: guess the durations, keeping every note, rather
    // than lose the measure (each voice on its own if there are two).
    let guessed = || -> Option<MeasureVoices> {
        let voices: Vec<Built> = if split {
            vec![padded(&guessable(&upper))?, padded(&guessable(&lower))?]
        } else {
            vec![padded(&guessable(events))?]
        };
        let refs: Vec<&Built> = voices.iter().collect();
        Some(MeasureVoices {
            guessed: true,
            ..MeasureVoices::of(&refs, true)
        })
    };
    let guess = if chosen.is_none() { guessed() } else { None };
    if chosen.is_none() {
        if let Some(one) = padded(events) {
            all.push((From::Filled, MeasureVoices::of(&[&one], true)));
        }
    }
    if let Some(guess) = guess {
        let mut others: Vec<MeasureVoices> = all.into_iter().map(|(_, m)| m).collect();
        others.sort_by(|a, b| a.cost.total_cmp(&b.cost));
        others.truncate(k.saturating_sub(1));
        return (Some(guess), others);
    }

    let default = chosen.and_then(|c| {
        let at = all.iter().position(|(from, _)| *from == c)?;
        Some(all.remove(at).1)
    });
    let mut others: Vec<MeasureVoices> = all.into_iter().map(|(_, m)| m).collect();
    others.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    others.truncate(k.saturating_sub(1));
    (default, others)
}

/// Rests adding up to `left`, longest first.
fn rests_for(mut left: Rational) -> Vec<RawEvent> {
    let mut rests = Vec::new();
    for k in 0..=6 {
        let value = Rational::new(1, 1 << k);
        while value <= left {
            rests.push(rest(value, 0.0));
            left = left - value;
        }
    }
    rests
}

/// A rest that wasn't read.
fn rest(value: Rational, cost: f64) -> RawEvent {
    RawEvent {
        marks: Vec::new(),
        kind: RawEventKind::Rest,
        durations: vec![(value, cost)],
        voice: None,
        tuplet: None,
        x: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes(position: i32, durations: &[(i64, i64, f64)]) -> RawEvent {
        RawEvent {
            marks: Vec::new(),
            kind: RawEventKind::Notes(vec![RawHead::plain(position)]),
            durations: durations
                .iter()
                .map(|&(n, d, c)| (Rational::new(n, d), c))
                .collect(),
            voice: None,
            tuplet: None,
            x: 0,
        }
    }

    #[test]
    fn solver_uses_a_costlier_reading_to_make_the_measure_add_up() {
        // Four eighths read as quarters for one note: 4/4 needs the
        // cheap reading everywhere except the cheapest alternative.
        let events = vec![
            notes(0, &[(1, 4, 0.0)]),
            notes(0, &[(1, 4, 0.0)]),
            notes(0, &[(1, 4, 0.0), (1, 8, 1.0)]),
            notes(0, &[(1, 4, 0.0), (1, 8, 1.5)]),
            notes(0, &[(1, 8, 0.0)]),
        ];
        let chosen = solve(&events, Rational::WHOLE).unwrap();
        assert_eq!(chosen[2], Rational::new(1, 8));
        assert_eq!(chosen[3], Rational::new(1, 4));
    }

    #[test]
    fn three_eighths_too_many_become_a_triplet() {
        let eighth_or_triplet = || notes(0, &[(1, 8, 0.0), (1, 12, 2.0)]);
        let events = vec![
            notes(0, &[(1, 4, 0.0)]),
            notes(0, &[(1, 4, 0.0)]),
            eighth_or_triplet(),
            eighth_or_triplet(),
            eighth_or_triplet(),
            notes(0, &[(1, 4, 0.0)]),
        ];
        let voice = voice_events(&events, Rational::WHOLE, Clef::treble(), Key::c_major()).unwrap();
        assert_eq!(
            voice.tuplets(),
            &[Tuplet {
                first: 2,
                last: 4,
                actual: 3,
                normal: 2
            }]
        );
    }

    #[test]
    fn a_correction_that_keeps_to_the_beats_wins() {
        // The second of two beamed eighths read as a 16th. A dot on a
        // later note would make up for it at the same cost, but leave
        // everything in between off the beat.
        let eighth = || notes(0, &[(1, 8, 0.0), (3, 16, 2.0)]);
        let events = vec![
            notes(0, &[(1, 8, 0.0)]),
            notes(0, &[(1, 16, 0.0), (1, 8, 2.0)]),
            eighth(),
            eighth(),
            eighth(),
            eighth(),
            notes(0, &[(1, 4, 0.0)]),
        ];
        let chosen = solve(&events, Rational::WHOLE).unwrap();
        assert!(chosen[..6].iter().all(|&d| d == Rational::EIGHTH));
    }

    #[test]
    fn a_missed_rest_is_put_where_there_is_room_for_it() {
        // Quarters with eighths and dots possible, and the third beat's
        // rest not read.
        let quarter = |x| RawEvent {
            x,
            ..notes(0, &[(1, 4, 0.0), (3, 8, 3.0), (1, 8, 2.0)])
        };
        let read = [quarter(100), quarter(200), quarter(400)];
        let voices =
            measure_voices(&read, Rational::WHOLE, Clef::treble(), Key::c_major()).unwrap();
        assert_eq!(voices.missed, [2]);
        assert!(voices.uncertain && !voices.guessed);
        let events = voices.voices[0].events();
        assert!(events.iter().all(|e| e.duration() == Rational::QUARTER));
        assert!(matches!(events[2], Event::Rest { .. }));
        // One misread dot is likelier than a missed rest.
        let read = [
            quarter(100),
            quarter(200),
            notes(0, &[(3, 8, 0.0), (1, 4, 1.0)]),
            quarter(400),
        ];
        let voices =
            measure_voices(&read, Rational::WHOLE, Clef::treble(), Key::c_major()).unwrap();
        assert!(voices.missed.is_empty());
    }

    #[test]
    fn slashes_missed_among_others_are_put_in() {
        let slash = |x| RawEvent {
            x,
            kind: RawEventKind::Notes(vec![RawHead {
                slash: true,
                ..RawHead::plain(4)
            }]),
            ..notes(4, &[(1, 4, 0.0), (1, 8, 2.0)])
        };
        let missed = |xs: &[u32]| {
            let read: Vec<RawEvent> = xs.iter().map(|&x| slash(x)).collect();
            let voices =
                measure_voices(&read, Rational::WHOLE, Clef::treble(), Key::c_major()).unwrap();
            let events = voices.voices[0].events();
            assert_eq!(events.len(), 4);
            assert!(events.iter().all(|e| !matches!(e, Event::Rest { .. })));
            voices.missed
        };
        // Written two and two: `// //`.
        assert_eq!(missed(&[100, 120, 200, 220]), [0; 0]);
        assert_eq!(missed(&[100, 120, 220]), [2]);
        assert_eq!(missed(&[100, 200]), [2, 3]);
        assert_eq!(missed(&[100]), [1, 2, 3]);
    }

    #[test]
    fn solver_gives_up_when_nothing_fits() {
        let events = vec![
            notes(0, &[(1, 2, 0.0)]),
            notes(0, &[(1, 2, 0.0)]),
            notes(0, &[(1, 2, 0.0)]),
        ];
        assert!(solve(&events, Rational::WHOLE).is_none());
    }

    #[test]
    fn an_accidental_holds_until_the_end_of_the_measure() {
        let head = |position, accidental| RawEvent {
            marks: Vec::new(),
            kind: RawEventKind::Notes(vec![RawHead {
                position,
                accidental,
                tied: false,
                slash: false,
                cross: false,
            }]),
            durations: vec![(Rational::QUARTER, 0.0)],
            voice: None,
            tuplet: None,
            x: 0,
        };
        // F5 in G major is F#; a natural cancels it for later F5s in the
        // measure but not for F4.
        let events = [
            head(8, None),
            head(8, Some(0)),
            head(8, None),
            head(1, None),
        ];
        let voice = voice_events(
            &events,
            Rational::WHOLE,
            Clef::treble(),
            Key::new(1).unwrap(),
        )
        .unwrap();
        let alters: Vec<i8> = voice
            .events()
            .iter()
            .map(|e| match e {
                Event::Chord { notes, .. } => notes[0].pitch.alter(),
                _ => panic!("expected notes"),
            })
            .collect();
        assert_eq!(alters, vec![1, 0, 0, 1]);
    }

    #[test]
    fn pitches_follow_clef_and_key() {
        let treble = Clef::treble();
        let e4 = pitch_at(0, treble, Key::c_major()).unwrap();
        assert_eq!((e4.step(), e4.octave()), (Step::E, 4));
        let f5 = pitch_at(8, treble, Key::new(1).unwrap()).unwrap();
        assert_eq!((f5.step(), f5.alter(), f5.octave()), (Step::F, 1, 5));
        let g2 = pitch_at(0, Clef::bass(), Key::c_major()).unwrap();
        assert_eq!((g2.step(), g2.octave()), (Step::G, 2));
        let b_flat = pitch_at(4, treble, Key::new(-1).unwrap()).unwrap();
        assert_eq!((b_flat.step(), b_flat.alter()), (Step::B, -1));
        let e3 = pitch_at(0, Clef::new(ClefSign::G, 2, -1).unwrap(), Key::c_major()).unwrap();
        assert_eq!(e3.octave(), 3);
    }

    fn in_voice(mut event: RawEvent, voice: u8) -> RawEvent {
        event.voice = Some(voice);
        event
    }

    #[test]
    fn two_voices_that_each_fill_the_measure_are_kept_apart() {
        let events = vec![
            in_voice(notes(6, &[(1, 2, 0.0)]), 1),
            in_voice(notes(0, &[(1, 4, 0.0)]), 2),
            in_voice(notes(1, &[(1, 4, 0.0)]), 2),
            in_voice(notes(7, &[(1, 2, 0.0)]), 1),
            in_voice(notes(2, &[(1, 2, 0.0)]), 2),
        ];
        let MeasureVoices {
            voices, uncertain, ..
        } = measure_voices(&events, Rational::WHOLE, Clef::treble(), Key::c_major()).unwrap();
        assert!(!uncertain);
        assert_eq!(voices.len(), 2);
        assert_eq!(voices[0].events().len(), 2);
        assert_eq!(voices[1].events().len(), 3);
    }

    #[test]
    fn a_partly_written_second_voice_is_filled_with_rests() {
        let events = vec![
            in_voice(notes(6, &[(1, 2, 0.0)]), 1),
            in_voice(notes(0, &[(1, 4, 0.0)]), 2),
            in_voice(notes(7, &[(1, 2, 0.0)]), 1),
        ];
        let MeasureVoices {
            voices, uncertain, ..
        } = measure_voices(&events, Rational::WHOLE, Clef::treble(), Key::c_major()).unwrap();
        assert!(uncertain);
        assert_eq!(voices.len(), 2);
        assert!(matches!(voices[1].events()[1], Event::Rest { .. }));
    }

    #[test]
    fn hints_are_ignored_when_one_voice_fills_the_measure() {
        // Stems flip with pitch in a single melody: a "voice 2" that
        // can't stand alone means the hints were wrong.
        let events = vec![
            in_voice(notes(0, &[(1, 4, 0.0)]), 1),
            in_voice(notes(8, &[(1, 4, 0.0)]), 2),
            in_voice(notes(1, &[(1, 4, 0.0)]), 1),
            in_voice(notes(9, &[(1, 4, 0.0)]), 2),
        ];
        let MeasureVoices {
            voices, uncertain, ..
        } = measure_voices(&events, Rational::WHOLE, Clef::treble(), Key::c_major()).unwrap();
        assert!(!uncertain);
        assert_eq!(voices.len(), 1);
    }

    #[test]
    fn a_printed_five_makes_a_quintuplet() {
        // Five sixteenths under a "5" in the time of a quarter, then a
        // dotted half.
        let fifth = || RawEvent {
            tuplet: Some((5, 4)),
            ..notes(0, &[(1, 16, 2.0), (1, 20, 0.2)])
        };
        let mut events: Vec<RawEvent> = (0..5).map(|_| fifth()).collect();
        events.push(notes(0, &[(3, 4, 0.0)]));
        let voice = voice_events(&events, Rational::WHOLE, Clef::treble(), Key::c_major()).unwrap();
        assert_eq!(
            voice.tuplets(),
            &[Tuplet {
                first: 0,
                last: 4,
                actual: 5,
                normal: 4
            }]
        );
    }

    #[test]
    fn a_printed_six_is_one_sextuplet_not_two_triplets() {
        let sixth = || RawEvent {
            tuplet: Some((6, 4)),
            ..notes(0, &[(1, 16, 2.0), (1, 24, 0.2)])
        };
        let mut events: Vec<RawEvent> = (0..6).map(|_| sixth()).collect();
        events.push(notes(0, &[(3, 4, 0.0)]));
        let voice = voice_events(&events, Rational::WHOLE, Clef::treble(), Key::c_major()).unwrap();
        assert_eq!(voice.tuplets().len(), 1);
        assert_eq!((voice.tuplets()[0].actual, voice.tuplets()[0].last), (6, 5));
    }

    /// `count` notes of 1/`value` under a printed `ratio`.
    fn under_a_number(count: usize, value: i64, ratio: (u8, u8)) -> Vec<RawEvent> {
        let note = || RawEvent {
            tuplet: Some(ratio),
            ..notes(0, &[(1, value, 2.0), (3, 2 * value, 5.0)])
        };
        (0..count).map(|_| note()).collect()
    }

    fn whole_group(length: Rational, events: &[RawEvent]) -> Vec<Tuplet> {
        let voice = voice_events(events, length, Clef::treble(), Key::c_major()).unwrap();
        voice.tuplets().to_vec()
    }

    #[test]
    fn duplets_and_quadruplets_are_not_dotted_notes() {
        let group = |first, last, actual, normal| Tuplet {
            first,
            last,
            actual,
            normal,
        };
        // Four quarters in the time of three fill a 3/4 bar.
        assert_eq!(
            whole_group(Rational::new(3, 4), &under_a_number(4, 4, (4, 3))),
            [group(0, 3, 4, 3)]
        );
        // Two eighths in the time of three, and a dotted quarter, in 6/8.
        let mut duplet = under_a_number(2, 8, (2, 3));
        duplet.push(notes(0, &[(3, 8, 0.0)]));
        assert_eq!(
            whole_group(Rational::new(3, 4), &duplet),
            [group(0, 1, 2, 3)]
        );
        // Four eighths in the time of seven.
        assert_eq!(
            whole_group(Rational::new(7, 8), &under_a_number(4, 8, (4, 7))),
            [group(0, 3, 4, 7)]
        );
    }

    #[test]
    fn a_number_that_makes_no_tuplet_leaves_dotted_notes_alone() {
        // What looks like a "2" over plain notes that fill the bar as they are.
        let plain = under_a_number(2, 2, (2, 3));
        assert_eq!(whole_group(Rational::WHOLE, &plain), []);
        // A dotted quarter next to a duplet, taken to be under its number.
        let mut events = under_a_number(2, 8, (2, 3));
        events.push(RawEvent {
            tuplet: Some((2, 3)),
            ..notes(0, &[(3, 8, 2.0), (1, 4, 4.0)])
        });
        let groups = whole_group(Rational::new(3, 4), &events);
        assert_eq!((groups.len(), groups[0].last), (1, 1));
    }

    /// Every way to pick a duration per event that adds up to `length`
    /// with no tuplet group left open, and its cost.
    fn every_solution(events: &[RawEvent], length: Rational) -> Vec<(Vec<Choice>, f64)> {
        let mut found = Vec::new();
        let mut stack = vec![(Vec::new(), 0.0, Rational::ZERO, CLOSED)];
        while let Some((chosen, cost, total, open)) = stack.pop() {
            let Some(event) = events.get(chosen.len()) else {
                if total == length && open == CLOSED {
                    found.push((chosen, cost));
                }
                continue;
            };
            for (choice, extra) in choices(event) {
                let (duration, ratio) = choice;
                let Some(after) = advance_group(open, ratio, duration) else {
                    continue;
                };
                let extra = extra + awkwardness(event, total, open, choice, after);
                if total + duration <= length {
                    let mut chosen = chosen.clone();
                    chosen.push(choice);
                    stack.push((chosen, cost + extra, total + duration, after));
                }
            }
        }
        found
    }

    proptest::proptest! {
        /// The k cheapest are the k cheapest of every solution, distinct,
        /// and the first is what [`solve`] picks.
        #[test]
        fn k_best_matches_brute_force(
            picks in proptest::collection::vec(
                (
                    proptest::collection::vec((0usize..6, 0u8..4), 1..4),
                    proptest::option::of(proptest::sample::select(vec![(3u8, 2u8), (5, 4), (4, 3), (2, 3)])),
                ),
                1..7,
            ),
            k in 1usize..5,
        ) {
            let values = [
                Rational::new(1, 4),
                Rational::new(1, 8),
                Rational::new(1, 2),
                Rational::new(1, 12),
                Rational::new(3, 8),
                Rational::new(1, 20),
            ];
            let events: Vec<RawEvent> = picks
                .iter()
                .map(|(options, tuplet)| RawEvent {
                    durations: options
                        .iter()
                        .map(|&(v, c)| (values[v], c as f64 * 0.5))
                        .collect(),
                    tuplet: *tuplet,
                    ..notes(0, &[])
                })
                .collect();
            for length in [Rational::new(1, 2), Rational::new(3, 4), Rational::WHOLE] {
                let best = solve_best(&events, length, k, true);
                let mut every = every_solution(&events, length);
                every.sort_by(|a, b| a.1.total_cmp(&b.1));
                proptest::prop_assert_eq!(best.len(), every.len().min(k));
                for (i, (chosen, cost)) in best.iter().enumerate() {
                    proptest::prop_assert!((cost - every[i].1).abs() < 1e-9);
                    let total = chosen.iter().fold(Rational::ZERO, |a, c| a + c.0);
                    proptest::prop_assert_eq!(total, length);
                    proptest::prop_assert!(best[..i].iter().all(|(other, _)| other != chosen));
                    let listed = every.iter().find(|(c, _)| c == chosen);
                    proptest::prop_assert!(listed.is_some_and(|(_, c)| (c - cost).abs() < 1e-9));
                }
                let first = best.first().map(|b| b.0.iter().map(|c| c.0).collect::<Vec<_>>());
                proptest::prop_assert_eq!(first, solve(&events, length));
            }
        }
    }

    #[test]
    fn slashes_stay_slashes() {
        let slash = || RawEvent {
            kind: RawEventKind::Notes(vec![RawHead {
                slash: true,
                ..RawHead::plain(4)
            }]),
            ..notes(4, &[(1, 4, 0.0)])
        };
        let events: Vec<RawEvent> = (0..4).map(|_| slash()).collect();
        let voice = voice_events(&events, Rational::WHOLE, Clef::treble(), Key::c_major()).unwrap();
        assert!(voice.events().iter().all(|e| match e {
            Event::Chord { notes, .. } => notes.iter().all(|n| n.slash),
            Event::Rest { .. } => false,
        }));
    }
}

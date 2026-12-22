//! Writes deterministic, varied sample scores for the CI gates that check our output
//! with outside tools (the MusicXML XSD, MuseScore).
//!
//! `cargo run -p transcribr-musicxml --example samples -- <out-dir> [count] [seed]`
//!
//! Each score uses as much of the writer as possible: several parts, time signatures
//! (including compound and changing ones), keys, clefs, dotted notes, chords, a second
//! voice, ties within and across barlines, multi-bar rests, system breaks, "?" flags,
//! articulations, ornaments, slides and glissandos.

use transcribr_ir::{
    Clef, ClefSign, Event, Key, Mark, Measure, MeasureAttributes, NoteHead, PartBuilder, Pitch,
    Rational, Score, SpanId, Step, Time, Voice,
};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, p: f64) -> bool {
        (self.next() % 10_000) as f64 / 10_000.0 < p
    }
}

/// Durations that write as a single note: whole to sixteenth, dotted down to the
/// eighth. (A dotted sixteenth could leave a 1/32 gap, shorter than anything here.)
fn writable_durations() -> Vec<Rational> {
    let mut all = vec![Rational::SIXTEENTH];
    for d in [
        Rational::WHOLE,
        Rational::HALF,
        Rational::QUARTER,
        Rational::EIGHTH,
    ] {
        all.push(d);
        all.push(d.dotted());
    }
    all
}

fn random_time(rng: &mut Rng) -> Time {
    match rng.below(7) {
        0 => Time::common(),
        1 => Time::cut(),
        2 => Time::new(3, 4).unwrap(),
        3 => Time::new(6, 8).unwrap(),
        4 => Time::new(5, 4).unwrap(),
        5 => Time::new(12, 8).unwrap(),
        _ => Time::new(4, 4).unwrap(),
    }
}

fn random_clef(rng: &mut Rng) -> Clef {
    match rng.below(4) {
        0 => Clef::bass(),
        1 => Clef::alto(),
        2 => Clef::new(ClefSign::G, 2, -1).unwrap(),
        _ => Clef::treble(),
    }
}

/// Up to two marks; a rest gets only what it can have.
fn random_marks(rng: &mut Rng, rest: bool) -> Vec<Mark> {
    let can: Vec<Mark> = Mark::NAMES
        .iter()
        .map(|&(m, _)| m)
        .filter(|m| !rest || m.at_rest())
        .collect();
    let mut marks: Vec<Mark> = Vec::new();
    while marks.len() < 2 && rng.chance(0.3) {
        let mark = can[rng.below(can.len())];
        if !marks.contains(&mark) {
            marks.push(mark);
        }
    }
    marks
}

fn random_pitch(rng: &mut Rng) -> Pitch {
    let steps = [
        Step::C,
        Step::D,
        Step::E,
        Step::F,
        Step::G,
        Step::A,
        Step::B,
    ];
    Pitch::new(
        steps[rng.below(7)],
        rng.below(3) as i8 - 1,
        3 + rng.below(3) as i8,
    )
    .unwrap()
}

/// Fills `length` with events. A pending tie from the previous event forces the
/// first event to be the tied note; returns any tie left open at the end.
fn fill_voice(
    rng: &mut Rng,
    builder: &mut PartBuilder,
    length: Rational,
    mut pending_tie: Option<(SpanId, Pitch)>,
    may_tie_out: bool,
) -> (Vec<Event>, Option<(SpanId, Pitch)>) {
    let durations = writable_durations();
    let mut remaining = length;
    let mut events = Vec::new();
    while !remaining.is_zero() {
        let fitting: Vec<Rational> = durations
            .iter()
            .copied()
            .filter(|&d| d <= remaining)
            .collect();
        let duration = fitting[rng.below(fitting.len())];
        remaining = remaining - duration;
        let last = remaining.is_zero();

        if let Some((id, pitch)) = pending_tie.take() {
            builder.ties.close(id).unwrap();
            let mut head = NoteHead::new(pitch);
            head.tie_stop = Some(id);
            if (!last || may_tie_out) && rng.chance(0.2) {
                let next = builder.ties.open();
                head.tie_start = Some(next);
                pending_tie = Some((next, pitch));
            }
            events.push(Event::chord(vec![head], duration).with_marks(random_marks(rng, false)));
            continue;
        }
        if rng.chance(0.25) {
            events.push(Event::rest(duration).with_marks(random_marks(rng, true)));
            continue;
        }
        let mut heads: Vec<NoteHead> = Vec::new();
        for _ in 0..1 + rng.below(3) {
            let pitch = random_pitch(rng);
            if heads.iter().all(|h| h.pitch != pitch) {
                heads.push(NoteHead::new(pitch));
            }
        }
        if (!last || may_tie_out) && rng.chance(0.2) {
            let id = builder.ties.open();
            heads[0].tie_start = Some(id);
            pending_tie = Some((id, heads[0].pitch));
        }
        events.push(Event::chord(heads, duration).with_marks(random_marks(rng, false)));
    }
    (events, pending_tie)
}

fn sample(rng: &mut Rng) -> Score {
    let part_count = 1 + rng.below(3);
    let measure_count = 4 + rng.below(20);
    // Decided once per score so every part has the same measure lengths.
    let mut times = Vec::with_capacity(measure_count);
    let mut time = random_time(rng);
    for i in 0..measure_count {
        if i > 0 && rng.chance(0.08) {
            time = random_time(rng);
        }
        times.push(time);
    }

    let parts = (0..part_count)
        .map(|p| {
            let mut builder = PartBuilder::new();
            let mut measures = Vec::with_capacity(measure_count);
            let mut pending_tie = None;
            let mut i = 0;
            while i < measure_count {
                let mut attrs = MeasureAttributes::default();
                if i == 0 || times[i] != times[i - 1] {
                    attrs.time = Some(times[i]);
                }
                if i == 0 || rng.chance(0.05) {
                    attrs.key = Some(Key::new(rng.below(15) as i8 - 7).unwrap());
                }
                if i == 0 || rng.chance(0.05) {
                    attrs.clef = Some(random_clef(rng));
                }
                let length = times[i].measure_length();

                // A multi-bar rest needs equal-length measures and no tie running into it.
                let run = (i..measure_count)
                    .take_while(|&j| times[j] == times[i])
                    .count();
                if pending_tie.is_none() && run >= 2 && rng.chance(0.12) {
                    let count = 2 + rng.below(run.min(5) - 1);
                    for k in 0..count {
                        let attrs = if k == 0 {
                            attrs.clone()
                        } else {
                            MeasureAttributes::default()
                        };
                        let mut m = Measure::rest(length, attrs);
                        if k == 0 {
                            m = m.with_multi_rest(count as u32);
                        }
                        measures.push(m);
                    }
                    i += count;
                    continue;
                }

                let may_tie_out = i + 1 < measure_count && times[i + 1] == times[i];
                let (events, tie) = fill_voice(rng, &mut builder, length, pending_tie, may_tie_out);
                pending_tie = tie;
                let mut voices = vec![Voice::new(events, length).unwrap()];
                if rng.chance(0.2) {
                    let (second, open) = fill_voice(rng, &mut builder, length, None, false);
                    debug_assert!(open.is_none());
                    voices.push(Voice::new(second, length).unwrap());
                }
                let mut m = Measure::new(attrs, voices).unwrap();
                if i > 0 && i % 4 == 0 {
                    m = m.with_new_system();
                }
                if rng.chance(0.1) {
                    m = m.with_flag();
                }
                measures.push(m);
                i += 1;
            }
            builder
                .finish(format!("Part {} & <friends>", p + 1), measures)
                .unwrap()
        })
        .collect();
    Score::new(parts).unwrap()
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = std::path::PathBuf::from(
        args.next()
            .expect("usage: samples <out-dir> [count] [seed]"),
    );
    let count: usize = args.next().map_or(50, |s| s.parse().expect("count"));
    let seed: u64 = args
        .next()
        .map_or(0x5eed_1234_abcd_ef01, |s| s.parse().expect("seed"));
    std::fs::create_dir_all(&out).unwrap();
    let mut rng = Rng(seed.max(1));
    for n in 0..count {
        let score = sample(&mut rng);
        let verified = transcribr_musicxml::write_verified(&score);
        assert!(
            !verified.fell_back_to_skeleton,
            "sample {n} failed our own checker and fell back to a skeleton"
        );
        std::fs::write(
            out.join(format!("sample-{n:03}.musicxml")),
            verified.musicxml,
        )
        .unwrap();
    }
    println!("wrote {count} samples to {}", out.display());
}

//! `cargo xtask signature-templates`: regenerates the templates for
//! clefs, key-signature accidentals and time-signature digits
//! (crates/transcribr-omr/src/signature_templates.txt).
//!
//! Writes one small score per clef and key, each with two time
//! signatures, renders them with MuseScore to PNG and SVG, and crops
//! every clef, accidental and digit the SVG marks. One system per score
//! means no courtesy signatures and no cancelling naturals, so every
//! glyph's label is known. Crops go through transcribr's own pipeline
//! (binarize, remove staff lines, connected shapes) so the templates match
//! what recognition sees.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{bail, Context, Result};
use image::GrayImage;
use regex::Regex;
use transcribr_ir::{
    Clef, Event, Key, Measure, MeasureAttributes, PartBuilder, Pitch, Rational, Score, Step, Time,
    Tuplet, Voice,
};
use transcribr_omr::{
    read_header, shapes_in, time_halves, with_attachments, Sample, Shape, SignatureTemplates,
    Staff, Symbol,
};
use transcribr_sanitize::RawClef;

use crate::musescore::{JobEntry, MuseScore};

const OUTPUT: &str = "crates/transcribr-omr/src/signature_templates.txt";

/// MuseScore's music fonts, with their matching text fonts.
const FONTS: &[(&str, &str)] = &[
    ("Leland", "Leland Text"),
    ("Bravura", "Bravura Text"),
    ("Emmentaler", "MScore Text"),
    ("Gonville", "Gootville Text"),
    ("MuseJazz", "MuseJazz Text"),
    ("Petaluma", "Petaluma Text"),
];

const CLEFS: [RawClef; 5] = [
    RawClef::Treble,
    RawClef::Treble8vb,
    RawClef::Bass,
    RawClef::Bass8vb,
    RawClef::Percussion,
];

/// Covers every digit, in both numerator and denominator, and two-digit
/// numerators.
const TIMES: [(u8, u8); 20] = [
    (4, 4),
    (3, 4),
    (2, 4),
    (5, 4),
    (6, 8),
    (12, 8),
    (7, 4),
    (9, 8),
    (6, 4),
    (3, 8),
    (2, 2),
    (11, 8),
    (5, 8),
    (7, 8),
    (10, 4),
    (15, 16),
    (1, 4),
    (17, 16),
    (13, 8),
    (4, 2),
];

#[derive(clap::Args)]
pub struct Args {
    /// Path to the MuseScore binary (default: the usual install locations).
    #[arg(long)]
    musescore: Option<String>,
}

struct Case {
    stem: String,
    clef: RawClef,
    key: i8,
    /// The key the second measure changes to (the same: no change).
    key2: i8,
    times: [(u8, u8); 2],
    /// Time drawn as the common- or cut-time symbol instead of digits.
    symbols: [Option<Symbol>; 2],
}

pub fn run(args: Args) -> Result<()> {
    let musescore = MuseScore::locate(args.musescore.as_deref())?;
    let work = std::env::temp_dir().join(format!(
        "transcribr-signature-templates-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&work)?;

    let mut cases = Vec::new();
    for (c, &clef) in CLEFS.iter().enumerate() {
        for key in -7i8..=7 {
            let i = c * 15 + (key + 7) as usize;
            let times = [TIMES[i % TIMES.len()], TIMES[(i * 7 + 3) % TIMES.len()]];
            let times = if times[0] == times[1] {
                [times[0], TIMES[(i + 1) % TIMES.len()]]
            } else {
                times
            };
            let mut times = times;
            let mut symbols = [None, None];
            if i % 9 == 4 {
                times[0] = (4, 4);
                symbols[0] = Some(Symbol::CommonTime);
            }
            if i % 9 == 7 {
                times[1] = (2, 2);
                symbols[1] = Some(Symbol::CutTime);
            }
            cases.push(Case {
                stem: format!("case-{i:03}"),
                clef,
                key,
                key2: if clef == RawClef::Percussion {
                    key
                } else {
                    // Every key change, to fewer, more or the other kind
                    // of accidentals, so cancelling naturals appear.
                    let k = ((key + 7) as usize * 4 + 5 + c * 3) % 15;
                    let k = k as i8 - 7;
                    if k == key {
                        -key.signum() * 2
                    } else {
                        k
                    }
                },
                times,
                symbols,
            });
        }
    }

    for case in &cases {
        let verified = transcribr_musicxml::write_verified(&case_score(case)?);
        if verified.fell_back_to_skeleton {
            bail!("{}: score failed verification", case.stem);
        }
        std::fs::write(
            work.join(format!("{}.musicxml", case.stem)),
            verified.musicxml,
        )?;
    }

    // One score per tuplet number, so each number's glyphs are labelled
    // by the score they came from.
    let tuplets: Vec<(String, Symbol)> = (2..=9u8)
        .map(|n| (format!("tuplets-{n}"), Symbol::Tuplet(n)))
        .collect();
    for (stem, symbol) in &tuplets {
        let score = match symbol {
            Symbol::Tuplet(3) => tuplet_score()?,
            Symbol::Tuplet(n) => n_tuplet_score(*n)?,
            _ => unreachable!(),
        };
        let verified = transcribr_musicxml::write_verified(&score);
        if verified.fell_back_to_skeleton {
            bail!("{stem} score failed verification");
        }
        std::fs::write(work.join(format!("{stem}.musicxml")), verified.musicxml)?;
    }

    let mut samples: Vec<Sample> = Vec::new();
    let mut seen = HashSet::new();
    let mut pages = Vec::new();
    for &(font, text_font) in FONTS {
        let style = work.join(format!("{font}.mss"));
        std::fs::write(
            &style,
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<museScore version=\"4.70\">\n<Style>\n\
                 <musicalSymbolFont>{font}</musicalSymbolFont>\n<musicalTextFont>{text_font}</musicalTextFont>\n\
                 </Style>\n</museScore>\n"
            ),
        )?;
        let jobs: Vec<JobEntry> = cases
            .iter()
            .map(|case| {
                let out = |ext: &str| {
                    work.join(format!("{font}-{}.{ext}", case.stem))
                        .display()
                        .to_string()
                };
                JobEntry {
                    input: work
                        .join(format!("{}.musicxml", case.stem))
                        .display()
                        .to_string(),
                    out: vec![out("png"), out("svg")],
                }
            })
            .chain(tuplets.iter().map(|(stem, _)| JobEntry {
                input: work.join(format!("{stem}.musicxml")).display().to_string(),
                out: vec![
                    work.join(format!("{font}-{stem}.png"))
                        .display()
                        .to_string(),
                    work.join(format!("{font}-{stem}.svg"))
                        .display()
                        .to_string(),
                ],
            }))
            .collect();
        println!(
            "rendering {} scores in {font} with {}",
            jobs.len(),
            musescore.version()
        );
        musescore.run_jobs(
            &jobs,
            Some(&style),
            300,
            4,
            &work,
            &format!("signatures-{font}"),
        )?;

        let mut loaded = Vec::new();
        let mut known = Known::default();
        for case in &cases {
            let png = work.join(format!("{font}-{}-1.png", case.stem));
            let svg = work.join(format!("{font}-{}-1.svg", case.stem));
            if !png.exists() || !svg.exists() {
                eprintln!("  {font} {}: MuseScore wrote no page, skipped", case.stem);
                continue;
            }
            let page = Page::load(&png)?;
            let svg = std::fs::read_to_string(&svg)?;
            page.known_signs(&svg, case, &mut known)?;
            loaded.push((case, page, svg));
        }
        for (case, page, svg) in loaded {
            for sample in page.samples(&svg, case, &known)? {
                if seen.insert((sample.symbol.name(), sample.glyph.to_rows())) {
                    samples.push(sample);
                }
            }
            pages.push((font, case, page));
        }

        // The tuplet numbers: SVG paths of class Tuplet (the brackets are
        // short polylines).
        for (stem, symbol) in &tuplets {
            let png = work.join(format!("{font}-{stem}-1.png"));
            let svg = work.join(format!("{font}-{stem}-1.svg"));
            if png.exists() && svg.exists() {
                let page = Page::load(&png)?;
                let svg = std::fs::read_to_string(&svg)?;
                let scale = page.width as f64 / svg_width(&svg)?;
                for (class, bbox, shape) in svg_elements(&svg, scale) {
                    if class != "Tuplet" || shape.len() <= 20 {
                        continue;
                    }
                    if let Some(glyph) = page.union_in(bbox) {
                        let sample = sample(*symbol, &glyph, page.staff.staff_space);
                        if seen.insert((sample.symbol.name(), sample.glyph.to_rows())) {
                            samples.push(sample);
                        }
                    }
                }
            } else {
                eprintln!("  {font} {stem}: MuseScore wrote no page, skipped");
            }
        }
    }
    samples.sort_by_key(|s| s.symbol.name());

    let mut text = String::new();
    text.push_str("// Templates for clefs, key-signature accidentals and time-signature digits.\n");
    text.push_str("// Generated by `cargo xtask signature-templates`; do not edit by hand.\n");
    text.push_str(&format!(
        "// Source: {} at 300 dpi, fonts: Leland, Bravura, Emmentaler, Gonville, MuseJazz, Petaluma.\n",
        musescore.version()
    ));
    text.push_str(&SignatureTemplates::write(&samples));
    std::fs::write(OUTPUT, &text).with_context(|| format!("writing {OUTPUT}"))?;

    let symbols: HashSet<String> = samples.iter().map(|s| s.symbol.name()).collect();
    println!(
        "wrote {OUTPUT}: {} templates for {} symbols",
        samples.len(),
        symbols.len()
    );

    // Read every page back with the new templates: not an accuracy
    // measure (it's the training data), but it catches pipeline bugs.
    let templates = SignatureTemplates::parse(&text);
    let mut right = 0;
    for (font, case, page) in &pages {
        let (start, second) = page.read(&templates);
        let expected_key = if case.clef == RawClef::Percussion {
            start.key
        } else {
            Some(case.key)
        };
        let second = second.unwrap_or_default();
        // Key changes after a barline are stepped over, not reported
        // (see `read_header`); the time after them must still be read.
        let expected_key2 = None;
        let ok = start.clef == Some(case.clef)
            && start.key == expected_key
            && start.time == Some(widen(case.times[0]))
            && second.time == Some(widen(case.times[1]))
            && second.key == expected_key2;
        if ok {
            right += 1;
        } else {
            println!(
                "  {font} {}: expected {:?} {} {:?} | {} {:?}, read {:?} {:?} {:?} | {:?} {:?}",
                case.stem,
                case.clef,
                case.key,
                case.times[0],
                case.key2,
                case.times[1],
                start.clef,
                start.key,
                start.time,
                second.key,
                second.time
            );
        }
    }
    println!("read back: {right}/{} pages fully right", pages.len());
    let _ = std::fs::remove_dir_all(&work);
    Ok(())
}

fn widen((b, t): (u8, u8)) -> (u32, u32) {
    (b as u32, t as u32)
}

fn case_time(case: &Case, k: usize) -> Result<Time> {
    Ok(match case.symbols[k] {
        Some(Symbol::CommonTime) => Time::common(),
        Some(Symbol::CutTime) => Time::cut(),
        _ => Time::new(case.times[k].0, case.times[k].1)?,
    })
}

fn case_score(case: &Case) -> Result<Score> {
    let first = case_time(case, 0)?;
    let second = case_time(case, 1)?;
    let measures = vec![
        Measure::rest(
            first.measure_length(),
            MeasureAttributes {
                clef: Some(case.clef.to_clef()),
                key: Some(Key::new(case.key)?),
                time: Some(first),
            },
        ),
        Measure::rest(
            second.measure_length(),
            MeasureAttributes {
                clef: None,
                key: (case.key2 != case.key)
                    .then(|| Key::new(case.key2))
                    .transpose()?,
                time: Some(second),
            },
        ),
    ];
    let mut measures = measures;
    let length = second.measure_length();
    let rests: Vec<Event> = rest_sequence(length).into_iter().map(Event::rest).collect();
    measures.push(Measure::new(
        MeasureAttributes::default(),
        vec![Voice::new(rests, length)?],
    )?);
    let part = PartBuilder::new().finish("Signatures", measures)?;
    Ok(Score::new(vec![part])?)
}

/// Triplets of every common kind, with stems up and down so the number
/// appears above and below: eighths, quarters (bracketed), and a triplet
/// starting with a rest.
fn tuplet_score() -> Result<Score> {
    let time = Time::new(4, 4)?;
    let note = |step, octave, d: Rational| -> Result<Event> {
        Ok(Event::note(Pitch::new(step, 0, octave)?, d))
    };
    let eighth = Rational::new(1, 12);
    let quarter = Rational::new(1, 6);
    let triplet = |first| Tuplet {
        first,
        last: first + 2,
        actual: 3,
        normal: 2,
    };
    let first = vec![
        note(Step::G, 4, eighth)?,
        note(Step::A, 4, eighth)?,
        note(Step::B, 4, eighth)?,
        note(Step::E, 5, quarter)?,
        note(Step::F, 5, quarter)?,
        note(Step::G, 5, quarter)?,
        note(Step::D, 4, eighth)?,
        note(Step::E, 4, eighth)?,
        note(Step::F, 4, eighth)?,
    ];
    let second = vec![
        Event::rest(eighth),
        note(Step::A, 5, eighth)?,
        note(Step::G, 5, eighth)?,
        note(Step::C, 4, quarter)?,
        note(Step::D, 4, quarter)?,
        note(Step::E, 4, quarter)?,
        Event::rest(Rational::QUARTER),
    ];
    let measures = vec![
        Measure::new(
            MeasureAttributes {
                clef: Some(Clef::treble()),
                key: Some(Key::c_major()),
                time: Some(time),
            },
            vec![Voice::with_tuplets(
                first,
                Rational::WHOLE,
                vec![triplet(0), triplet(3), triplet(6)],
            )?],
        )?,
        Measure::new(
            MeasureAttributes::default(),
            vec![Voice::with_tuplets(
                second,
                Rational::WHOLE,
                vec![triplet(0), triplet(3)],
            )?],
        )?,
    ];
    let part = PartBuilder::new().finish("Tuplets", measures)?;
    Ok(Score::new(vec![part])?)
}

/// `n`-tuplets in their usual ratio: eighths and sixteenths, stems up
/// and down, one group starting with a rest, each group in a 4/4 measure
/// of its own filled out with rests.
fn n_tuplet_score(n: u8) -> Result<Score> {
    let m = Tuplet::usual_normal(n);
    let steps = [
        Step::C,
        Step::D,
        Step::E,
        Step::F,
        Step::G,
        Step::A,
        Step::B,
    ];
    let mut measures = Vec::new();
    for (k, (value, octave, rest_first)) in [
        (Rational::EIGHTH, 4, false),
        (Rational::EIGHTH, 5, false),
        (Rational::SIXTEENTH, 4, true),
        (Rational::SIXTEENTH, 5, false),
    ]
    .into_iter()
    .enumerate()
    {
        let sounding = value.scaled(m as i64, n as i64);
        let mut events = Vec::new();
        for i in 0..n as usize {
            events.push(if rest_first && i == 0 {
                Event::rest(sounding)
            } else {
                Event::note(Pitch::new(steps[i % 7], 0, octave)?, sounding)
            });
        }
        let mut left = Rational::WHOLE - value.scaled(m as i64, 1);
        for d in [
            Rational::HALF,
            Rational::QUARTER,
            Rational::EIGHTH,
            Rational::SIXTEENTH,
        ] {
            while d <= left {
                events.push(Event::rest(d));
                left = left - d;
            }
        }
        let group = Tuplet {
            first: 0,
            last: n as usize - 1,
            actual: n,
            normal: m,
        };
        let attributes = if k == 0 {
            MeasureAttributes {
                clef: Some(Clef::treble()),
                key: Some(Key::c_major()),
                time: Some(Time::new(4, 4)?),
            }
        } else {
            MeasureAttributes::default()
        };
        measures.push(Measure::new(
            attributes,
            vec![Voice::with_tuplets(events, Rational::WHOLE, vec![group])?],
        )?);
    }
    let part = PartBuilder::new().finish(format!("{n}-tuplets"), measures)?;
    Ok(Score::new(vec![part])?)
}

/// The rests of a case's third measure: every kind in turn, as many as
/// fit its length.
fn rest_sequence(length: Rational) -> Vec<Rational> {
    const PATTERN: [(i64, i64); 6] = [(1, 4), (1, 8), (1, 16), (1, 32), (1, 32), (1, 2)];
    let mut left = length;
    let mut rests = Vec::new();
    while left.is_positive() {
        let before = rests.len();
        for (n, d) in PATTERN {
            let r = Rational::new(n, d);
            if r <= left {
                rests.push(r);
                left = left - r;
            }
        }
        if rests.len() == before {
            break;
        }
    }
    // A single rest filling the measure is written (and drawn) as a
    // measure rest, not as its own kind.
    if rests.len() == 1 {
        let half = rests[0].scaled(1, 2);
        rests = vec![half, half];
    }
    rests
}

/// The rest symbol for a rest of this length.
fn rest_symbol(length: Rational) -> Symbol {
    match (length.num(), length.den()) {
        (1, 4) => Symbol::RestQuarter,
        (1, 8) => Symbol::RestEighth,
        (1, 16) => Symbol::Rest16th,
        (1, 32) => Symbol::Rest32nd,
        _ => Symbol::RestBlock,
    }
}

/// Sharp and flat glyph outlines seen in first measures.
#[derive(Default)]
struct Known {
    shapes: Vec<(Vec<f64>, Symbol)>,
}

impl Known {
    fn add(&mut self, shape: Vec<f64>, symbol: Symbol) {
        if self.find(&shape).is_none() {
            self.shapes.push((shape, symbol));
        }
    }

    fn find(&self, shape: &[f64]) -> Option<Symbol> {
        self.shapes
            .iter()
            .find(|(s, _)| {
                s.len() == shape.len() && s.iter().zip(shape).all(|(a, b)| (a - b).abs() < 0.5)
            })
            .map(|(_, symbol)| *symbol)
    }
}

/// A rendered page, as recognition sees it.
struct Page {
    clean: GrayImage,
    staff: Staff,
    left: u32,
    second_measure_x: Option<(u32, u32)>,
    width: u32,
}

impl Page {
    fn load(png: &Path) -> Result<Page> {
        let image = transcribr_input::load_pages(png)
            .with_context(|| format!("loading {}", png.display()))?
            .remove(0);
        let binary = transcribr_input::preprocess::binarize_sauvola(&image.gray, 25, 0.2);
        let binary = transcribr_input::preprocess::denoise(&binary);
        let layout = transcribr_omr::analyze_page(&binary);
        let Some(staff) = layout.staves.first() else {
            bail!("{}: no staff found", png.display());
        };
        let second_measure_x = layout
            .systems
            .first()
            .and_then(|s| s.measures.get(1))
            .map(|m| (m.x0, m.x1));
        let clean = transcribr_omr::remove_staff_lines(&binary, std::slice::from_ref(&staff.staff));
        Ok(Page {
            width: clean.width(),
            clean,
            staff: staff.staff.clone(),
            left: staff.left,
            second_measure_x,
        })
    }

    fn read(
        &self,
        templates: &SignatureTemplates,
    ) -> (
        transcribr_omr::HeaderReading,
        Option<transcribr_omr::HeaderReading>,
    ) {
        let sp = self.staff.staff_space;
        let to = self.left + (25.0 * sp) as u32;
        let start = read_header(&self.clean, &self.staff, self.left, to, true, templates);
        let second = self.second_measure_x.map(|(x0, x1)| {
            read_header(
                &self.clean,
                &self.staff,
                x0,
                x1.min(x0 + (25.0 * sp) as u32),
                false,
                templates,
            )
        });
        let second = second.or(Some(Default::default()));
        (start, second)
    }

    /// Crops every clef, accidental and time digit the SVG marks.
    fn samples(&self, svg: &str, case: &Case, known: &Known) -> Result<Vec<Sample>> {
        let scale = self.width as f64 / svg_width(svg)?;
        let sp = self.staff.staff_space;
        let middle = self.staff.line_ys[2];
        // Only the first staff: a long third measure can wrap onto a
        // second system, where x no longer tells the measures apart.
        let band = (self.staff.top() - 4.0 * sp, self.staff.bottom() + 4.0 * sp);
        let elements: Vec<_> = svg_elements(svg, scale)
            .into_iter()
            .filter(|(_, b, _)| (b.y0 + b.y1) / 2.0 >= band.0 && (b.y0 + b.y1) / 2.0 <= band.1)
            .collect();
        let mut samples = Vec::new();

        let (second_x, third_x) = measure_starts(&elements);
        // The third measure's rests, left to right, are the case's rest
        // sequence; the first two measures hold a measure rest each.
        let mut third_rests: Vec<f64> = elements
            .iter()
            .filter(|(c, b, _)| c == "Rest" && b.x0 >= third_x)
            .map(|(_, b, _)| b.x0)
            .collect();
        third_rests.sort_by(f64::total_cmp);
        let rest_lengths = rest_sequence(case_time(case, 1)?.measure_length());
        for (class, bbox, shape) in &elements {
            let symbol = match class.as_str() {
                "Rest" if bbox.x0 < third_x => Symbol::RestBlock,
                "Rest" => {
                    let rank = third_rests.iter().position(|&x| x == bbox.x0);
                    match rank.and_then(|r| rest_lengths.get(r)) {
                        Some(&length) if third_rests.len() == rest_lengths.len() => {
                            rest_symbol(length)
                        }
                        _ => continue,
                    }
                }
                "Clef" => Symbol::Clef(case.clef),
                "KeySig" if bbox.x0 < second_x && case.key > 0 => Symbol::Sharp,
                "KeySig" if bbox.x0 < second_x && case.key < 0 => Symbol::Flat,
                // A key change: the new key's sharps or flats look like
                // ones seen in first measures; anything else is a
                // cancelling natural.
                "KeySig" if bbox.x0 >= second_x => known.find(shape).unwrap_or(Symbol::Natural),
                _ => continue,
            };
            // A clef is classified both as its biggest piece plus an
            // octave "8" below and as all its pieces together (staff-line
            // removal can split it either way); an accidental as all its
            // pieces (recognition rejoins a flat cut in two).
            let shapes = match symbol {
                Symbol::Clef(_) => vec![self.largest_shape_in(*bbox), self.union_in(*bbox)],
                _ => vec![self.union_in(*bbox)],
            };
            for shape in shapes.into_iter().flatten() {
                // A measure rest is a whole-rest block, except in 4/2 (a
                // breve rest, taller).
                let breve = symbol == Symbol::RestBlock && shape.height() as f64 > 0.9 * sp;
                if !breve {
                    samples.push(sample(symbol, &shape, sp));
                }
            }
        }

        let mut digits: Vec<BBox> = elements
            .iter()
            .filter(|(c, _, _)| c == "TimeSig")
            .map(|(_, b, _)| *b)
            .collect();
        digits.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let mut groups: Vec<Vec<BBox>> = Vec::new();
        for d in digits {
            match groups.last_mut() {
                Some(g) if d.x0 - g.iter().map(|b| b.x1).fold(f64::MIN, f64::max) < 2.0 * sp => {
                    g.push(d)
                }
                _ => groups.push(vec![d]),
            }
        }
        if groups.len() != 2 {
            eprintln!(
                "  {}: expected 2 time signatures, found {}",
                case.stem,
                groups.len()
            );
            return Ok(samples);
        }
        for (k, (group, &(beats, beat_type))) in groups.iter().zip(&case.times).enumerate() {
            if let Some(symbol) = case.symbols[k] {
                let pixels: Vec<(u32, u32)> = group
                    .iter()
                    .filter_map(|b| self.union_in(*b))
                    .flat_map(|s| s.pixels)
                    .collect();
                if let Some(shape) = Shape::from_pixels(pixels) {
                    samples.push(sample(symbol, &shape, sp));
                }
                continue;
            }
            for (upper, number) in [(true, beats), (false, beat_type)] {
                let mut half: Vec<BBox> = group
                    .iter()
                    .copied()
                    .filter(|b| ((b.y0 + b.y1) / 2.0 < middle) == upper)
                    .collect();
                half.sort_by(|a, b| a.x0.total_cmp(&b.x0));
                let expected: Vec<u8> = number.to_string().bytes().map(|b| b - b'0').collect();
                if half.len() != expected.len() {
                    eprintln!("  {}: {number} drawn with {} glyphs", case.stem, half.len());
                    continue;
                }
                for (bbox, digit) in half.iter().zip(expected) {
                    let (above, below) = time_halves(&self.ink_in(*bbox), &self.staff);
                    let pixels = if upper { above } else { below };
                    if let Some(shape) = Shape::from_pixels(pixels) {
                        samples.push(sample(Symbol::Digit(digit), &shape, sp));
                    }
                }
            }
        }
        Ok(samples)
    }

    /// First-measure key-signature glyphs, by shape: what a sharp and a
    /// flat look like in this font.
    fn known_signs(&self, svg: &str, case: &Case, known: &mut Known) -> Result<()> {
        let scale = self.width as f64 / svg_width(svg)?;
        let elements = svg_elements(svg, scale);
        let (second_x, _) = measure_starts(&elements);
        for (class, bbox, shape) in elements {
            if class == "KeySig" && bbox.x0 < second_x && case.key != 0 {
                known.add(
                    shape,
                    if case.key > 0 {
                        Symbol::Sharp
                    } else {
                        Symbol::Flat
                    },
                );
            }
        }
        Ok(())
    }

    fn ink_in(&self, b: BBox) -> Vec<(u32, u32)> {
        let (x0, y0, x1, y1) = b.pixels(self.clean.width(), self.clean.height());
        let mut pixels = Vec::new();
        for y in y0..=y1 {
            for x in x0..=x1 {
                if self.clean.get_pixel(x, y)[0] == 0 {
                    pixels.push((x, y));
                }
            }
        }
        pixels
    }

    /// Every shape centered inside the box, as one.
    fn union_in(&self, b: BBox) -> Option<Shape> {
        let (x0, y0, x1, y1) = b.pixels(self.clean.width(), self.clean.height());
        let pixels: Vec<(u32, u32)> = shapes_in(&self.clean, x0, y0, x1, y1)
            .into_iter()
            .filter(|s| {
                let cx = (s.x0 + s.x1) as f64 / 2.0;
                let cy = (s.y0 + s.y1) as f64 / 2.0;
                cx >= b.x0 && cx <= b.x1 && cy >= b.y0 && cy <= b.y1
            })
            .flat_map(|s| s.pixels)
            .collect();
        Shape::from_pixels(pixels)
    }

    /// The biggest shape centered inside the box (a bass clef's
    /// dots are separate shapes; recognition classifies the body).
    fn largest_shape_in(&self, b: BBox) -> Option<Shape> {
        let (x0, y0, x1, y1) = b.pixels(self.clean.width(), self.clean.height());
        let pad = (self.staff.staff_space / 2.0) as u32;
        let shapes = shapes_in(
            &self.clean,
            x0.saturating_sub(pad),
            y0.saturating_sub(pad),
            x1 + pad,
            y1 + pad,
        );
        let sp = self.staff.staff_space;
        let largest = shapes
            .iter()
            .filter(|s| {
                let cx = (s.x0 + s.x1) as f64 / 2.0;
                let cy = (s.y0 + s.y1) as f64 / 2.0;
                cx >= b.x0 && cx <= b.x1 && cy >= b.y0 && cy <= b.y1
            })
            .max_by_key(|s| s.pixels.len())?;
        // As recognition does for a clef: with the small shapes above or
        // below it (an octave clef's "8").
        let small: Vec<Shape> = shapes
            .iter()
            .filter(|s| s.height() as f64 >= 0.5 * sp || s.width() as f64 >= 0.5 * sp)
            .cloned()
            .collect();
        Some(with_attachments(largest, &small, sp))
    }
}

fn sample(symbol: Symbol, shape: &Shape, sp: f64) -> Sample {
    Sample {
        symbol,
        glyph: shape.glyph(),
        height_sp: shape.height() as f64 / sp,
        width_sp: shape.width() as f64 / sp,
    }
}

#[derive(Clone, Copy, Debug)]
struct BBox {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl BBox {
    fn pixels(&self, width: u32, height: u32) -> (u32, u32, u32, u32) {
        let clamp = |v: f64, max: u32| (v.max(0.0) as u32).min(max.saturating_sub(1));
        (
            clamp(self.x0.floor() - 1.0, width),
            clamp(self.y0.floor() - 1.0, height),
            clamp(self.x1.ceil() + 1.0, width),
            clamp(self.y1.ceil() + 1.0, height),
        )
    }
}

/// Where the second and third measures start, from the SVG's barlines
/// (exact, unlike our own layout of the page).
fn measure_starts(elements: &[(String, BBox, Vec<f64>)]) -> (f64, f64) {
    let mut barlines: Vec<BBox> = elements
        .iter()
        .filter(|(c, _, _)| c == "BarLine")
        .map(|(_, b, _)| *b)
        .collect();
    barlines.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    // A double barline (a key change) is drawn as two close lines.
    let mut starts: Vec<f64> = Vec::new();
    let mut last_x1 = f64::MIN;
    for b in barlines {
        if b.x0 - last_x1 < 15.0 {
            if let Some(end) = starts.last_mut() {
                *end = b.x1;
            }
        } else {
            starts.push(b.x1);
        }
        last_x1 = b.x1;
    }
    (
        starts.first().copied().unwrap_or(f64::MAX),
        starts.get(1).copied().unwrap_or(f64::MAX),
    )
}

fn svg_width(svg: &str) -> Result<f64> {
    let view_box = Regex::new(r#"viewBox="[-\d.]+ [-\d.]+ ([\d.]+) [\d.]+""#)?;
    let width = view_box
        .captures(svg)
        .and_then(|c| c[1].parse::<f64>().ok())
        .context("SVG without a viewBox")?;
    Ok(width)
}

/// `(class, bounding box in PNG pixels)` for every path with a class.
/// The box is that of the path's points, control points included, which
/// is at most slightly larger than the glyph.
/// Also returns the path's points relative to its first point, so the
/// same glyph anywhere on the page gives (up to the SVG's rounding) the
/// same numbers.
fn svg_elements(svg: &str, scale: f64) -> Vec<(String, BBox, Vec<f64>)> {
    let path = Regex::new(r#"<(?:path|polyline) class="(\w+)"[^>]*\s(?:d|points)="([^"]+)""#)
        .expect("valid regex");
    let number = Regex::new(r"-?\d+(?:\.\d+)?").expect("valid regex");
    path.captures_iter(svg)
        .filter_map(|c| {
            let values: Vec<f64> = number
                .find_iter(&c[2])
                .filter_map(|m| m.as_str().parse().ok())
                .collect();
            let xs = values.iter().step_by(2);
            let ys = values.iter().skip(1).step_by(2);
            let bbox = BBox {
                x0: xs.clone().copied().fold(f64::MAX, f64::min) * scale,
                x1: xs.copied().fold(f64::MIN, f64::max) * scale,
                y0: ys.clone().copied().fold(f64::MAX, f64::min) * scale,
                y1: ys.copied().fold(f64::MIN, f64::max) * scale,
            };
            let shape: Vec<f64> = values
                .iter()
                .enumerate()
                .map(|(i, v)| v - values[i % 2])
                .collect();
            (values.len() >= 2).then(|| (c[1].to_string(), bbox, shape))
        })
        .collect()
}

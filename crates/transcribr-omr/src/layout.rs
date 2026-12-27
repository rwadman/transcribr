//! Page layout (PLAN.md §3 stages 4–5): staff-line removal, barlines,
//! systems, and the measure grid. Every threshold is in staff spaces, so
//! the same rules hold at any resolution.

use image::{GrayImage, Luma};
use transcribr_ir::{BarStyle, Heading};
use transcribr_sanitize::{
    past, Bounds, RawChord, RawEventKind, RawMarking, RawMarkingKind, RawMeasure, RawPage,
    RawStaff, RawStructure, RawSystem,
};

use crate::accidentals::attach_accidentals;
use crate::digits::DigitTemplates;
use crate::events::{staff_events_at, PrintedMark, TupletNumber};
use crate::form;
use crate::learned::{self, Found};
use crate::lyrics::{self, Syllable};
use crate::markings;
use crate::multirest::{count_glyphs, find_bar, read_count, MultiRest};
use crate::notes::{detect_heads, Head};
use crate::parts::StaffLook;
use crate::rests::{detect_rests, Rest};
use crate::signatures::{read_header, shapes_in, HeaderReading, SignatureTemplates, Symbol};
use crate::staff::{detect_staves, fit_staff, Staff};
use crate::text;
use crate::ties::attach_ties;

/// A barline, or a group of lines read as one (double or final barline).
/// Columns `x0..=x1`, inclusive.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Barline {
    pub x0: u32,
    pub x1: u32,
    /// Has repeat dots on its right (a start-repeat barline).
    pub repeat_start: bool,
    /// Has repeat dots on its left (an end-repeat barline).
    pub repeat_end: bool,
    /// Its lines, leaving the dots aside: two thin ones are a double
    /// barline, a thin and then a thick one a final barline.
    pub style: BarStyle,
}

impl Barline {
    pub fn center(&self) -> f64 {
        (self.x0 + self.x1) as f64 / 2.0
    }
}

#[derive(Debug, Clone)]
pub struct StaffLayout {
    pub staff: Staff,
    /// Horizontal extent of the staff lines.
    pub left: u32,
    pub right: u32,
    /// Measure barlines on this staff, left to right. The line at the very
    /// start of a system is not a measure boundary and is not included.
    pub barlines: Vec<Barline>,
}

/// One measure of a system, spanning columns `x0..=x1` on every staff.
#[derive(Debug, Clone, PartialEq)]
pub struct MeasureBox {
    pub x0: u32,
    pub x1: u32,
    /// The barlines bounding this measure weren't found on every staff,
    /// or the measure has no closing barline.
    pub uncertain: bool,
    /// A multi-bar rest's bar was found on only some staves, or its count
    /// couldn't be read confidently.
    pub count_uncertain: bool,
    pub multi_rest: Option<MultiRest>,
    /// Clef, key and time read at the start of this measure, one per
    /// staff of the system (in the system's staff order).
    pub signatures: Vec<HeaderReading>,
    /// Noteheads found in this measure, one list per staff of the system.
    pub heads: Vec<Vec<Head>>,
    /// Rests found in this measure, one list per staff of the system.
    pub rests: Vec<Vec<Rest>>,
    /// The tuplet numbers printed in this measure, one list per staff of
    /// the system.
    pub tuplet_marks: Vec<Vec<TupletNumber>>,
    /// Articulations, ornaments, slides and the like, one list per staff
    /// of the system.
    pub note_marks: Vec<Vec<PrintedMark>>,
    /// Per staff, how many measures before this one a repeat sign
    /// (simile) here says to play again; 0 for none.
    pub repeats: Vec<u8>,
    /// Per staff, the chord symbols printed over it: left edge and text.
    pub chords: Vec<Vec<(f64, String)>>,
    /// Repeats, ending, barline and jumps (the same for every staff).
    pub structure: RawStructure,
    /// Per staff: dynamics, hairpin ends, rehearsal and tempo marks, text,
    /// with their left edge and whether they're under the staff.
    pub markings: Vec<Vec<(f64, RawMarkingKind, bool)>>,
}

impl MeasureBox {
    /// A measure nothing has been read in yet.
    fn empty(x0: u32, x1: u32, uncertain: bool) -> MeasureBox {
        MeasureBox {
            x0,
            x1,
            uncertain,
            count_uncertain: false,
            multi_rest: None,
            signatures: Vec::new(),
            heads: Vec::new(),
            rests: Vec::new(),
            tuplet_marks: Vec::new(),
            note_marks: Vec::new(),
            repeats: Vec::new(),
            chords: Vec::new(),
            structure: RawStructure::default(),
            markings: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SystemLayout {
    /// Indices into [`PageLayout::staves`], top to bottom.
    pub staves: Vec<usize>,
    pub measures: Vec<MeasureBox>,
    /// The part each staff belongs to, where that's known
    /// ([`crate::parts::assign`]): a system can leave out the staves of
    /// parts that rest (and the first system of a part can show fewer
    /// staves than the rest). Empty: the staves are parts 0, 1, … in order.
    pub parts: Vec<usize>,
    /// What tells each staff's part from another's, if more is known than
    /// what was read on it (the name beside it). Else empty.
    pub looks: Vec<StaffLook>,
    /// The lyrics under each staff, from left to right by verse. Empty if
    /// there are none in the system.
    pub lyrics: Vec<Vec<Syllable>>,
}

#[derive(Debug, Clone, Default)]
pub struct PageLayout {
    pub staves: Vec<StaffLayout>,
    pub systems: Vec<SystemLayout>,
    /// The lines of text over its first staff, where they're known from
    /// the PDF.
    pub header: Vec<text::HeaderLine>,
    /// What they, or those read on the scan, say: the titles, credits and
    /// part name.
    pub heading: Heading,
}

/// How close to the end of a bar the middle of a rehearsal mark is, in
/// staff spaces, when it is printed over the barline there.
pub const OVER_BARLINE: f64 = 1.5;

impl MeasureBox {
    /// Whether a rehearsal mark with its middle at column `x` is past this
    /// measure: beyond its end, or over its closing barline. Such a mark
    /// marks the start of the next measure.
    pub fn is_before_mark(&self, x: f64, sp: f64) -> bool {
        let (x0, x1) = (self.x0 as f64, self.x1 as f64);
        x > x1 - (OVER_BARLINE * sp).min((x1 - x0) / 2.0)
    }
}

impl PageLayout {
    /// Moves the rehearsal marks printed over the last barline of a line
    /// to the start of the next one, unless they're printed there too. On
    /// the page's last line they stay where they are.
    pub fn carry_marks_to_next_line(&mut self) {
        for i in 1..self.systems.len() {
            let (before, rest) = self.systems.split_at_mut(i);
            let (Some(system), Some(next)) = (before.last_mut(), rest.first_mut()) else {
                continue;
            };
            let count = next.staves.len();
            let (Some(last), Some(first)) = (system.measures.last_mut(), next.measures.first_mut())
            else {
                continue;
            };
            if count == 0 {
                continue;
            }
            first.markings.resize(count, Vec::new());
            let end = MeasureBox::empty(last.x0, last.x1, false);
            for (k, (markings, &staff)) in last.markings.iter_mut().zip(&system.staves).enumerate()
            {
                let sp = self.staves[staff].staff.staff_space;
                let (over, stay): (Vec<_>, Vec<_>) =
                    std::mem::take(markings).into_iter().partition(|(x, m, _)| {
                        matches!(m, RawMarkingKind::Rehearsal(_)) && end.is_before_mark(*x, sp)
                    });
                *markings = stay;
                let to = &mut first.markings[k.min(count - 1)];
                for (_, mark, below) in over {
                    if !to.iter().any(|(_, m, _)| *m == mark) {
                        to.push((first.x0 as f64, mark, below));
                    }
                }
            }
        }
    }

    /// What the sanitizer needs: per system, per staff, the measures.
    pub fn to_raw_page(&self) -> RawPage {
        let systems = self
            .systems
            .iter()
            .map(|system| {
                let staves: Vec<RawStaff> = (0..system.staves.len())
                    .map(|k| (k, &self.staves[system.staves[k]].staff))
                    .map(|(k, staff)| {
                        // Where the notes are that can be sung on: their
                        // column, measure, and how many events are before
                        // them there (all, and those not in voice 2). And the
                        // same for a verse of voice 2: its notes, where it
                        // has any.
                        let mut notes: Vec<(f64, usize, usize, usize)> = Vec::new();
                        let mut lower = Vec::new();
                        let mut measures: Vec<RawMeasure> = system
                            .measures
                            .iter()
                            .enumerate()
                            .map(|(index, m)| {
                                let signature = m.signatures.get(k).cloned().unwrap_or_default();
                                let events = match (m.heads.get(k), m.rests.get(k)) {
                                    (Some(heads), Some(rests)) => {
                                        let marks =
                                            m.tuplet_marks.get(k).map_or(&[][..], |v| v.as_slice());
                                        staff_events_at(
                                            heads,
                                            rests,
                                            marks,
                                            m.note_marks.get(k).map_or(&[][..], |v| v.as_slice()),
                                            staff.staff_space,
                                            staff.line_ys[2],
                                        )
                                    }
                                    _ => Vec::new(),
                                };
                                let mut upper = 0;
                                let from = notes.len();
                                let sung_below = lower.len();
                                for (before, (x, e)) in events.iter().enumerate() {
                                    let is_note = matches!(e.kind, RawEventKind::Notes(_));
                                    if e.voice == Some(2) {
                                        if is_note {
                                            lower.push((*x, index, before, upper));
                                        }
                                        continue;
                                    }
                                    if is_note {
                                        notes.push((*x, index, before, upper));
                                    }
                                    upper += 1;
                                }
                                if lower.len() == sung_below {
                                    lower.extend_from_slice(&notes[from..]);
                                }
                                RawMeasure {
                                    multi_rest: m.multi_rest.as_ref().and_then(|r| r.count),
                                    uncertain: m.uncertain,
                                    count_uncertain: m.count_uncertain,
                                    bounds: Some(Bounds {
                                        x0: m.x0,
                                        y0: staff.top().floor().max(0.0) as u32,
                                        x1: m.x1,
                                        y1: staff.bottom().ceil().max(0.0) as u32,
                                    }),
                                    clef: signature.clef,
                                    key: signature.key,
                                    time: signature.time,
                                    repeat: m.repeats.get(k).copied().filter(|&n| n > 0),
                                    structure: m.structure.clone(),
                                    markings: m
                                        .markings
                                        .get(k)
                                        .map_or(&[][..], |v| v.as_slice())
                                        .iter()
                                        .map(|(x, kind, below)| {
                                            let (before, before_upper, at) =
                                                position(*x, &events, staff.staff_space, m);
                                            RawMarking {
                                                past: past_events(
                                                    *x + kind.gap() * staff.staff_space,
                                                    before_upper,
                                                    &events,
                                                    staff.staff_space,
                                                    m,
                                                ),
                                                kind: kind.clone(),
                                                before,
                                                before_upper,
                                                at,
                                                offset: None,
                                                below: *below,
                                                lower: false,
                                            }
                                        })
                                        .collect(),
                                    chords: chords_at(
                                        m.chords.get(k).map_or(&[][..], |v| v.as_slice()),
                                        &events,
                                        staff.staff_space,
                                        m,
                                    ),
                                    events: events.into_iter().map(|(_, e)| e).collect(),
                                    unread: false,
                                }
                            })
                            .collect();
                        let columns = |notes: &[(f64, usize, usize, usize)]| -> Vec<f64> {
                            notes.iter().map(|n| n.0).collect()
                        };
                        let voices = [columns(&notes), columns(&lower)];
                        let sung = system.lyrics.get(k).map_or(&[][..], |v| v.as_slice());
                        let sp = staff.staff_space;
                        for sung in lyrics::on_notes(sung, &voices, sp) {
                            let from = if sung.lower { &lower } else { &notes };
                            let (x, index, before, before_upper) = from[sung.note];
                            let m = &system.measures[index];
                            // A little before the note, so that it is still
                            // the one after it if it is placed again.
                            let left = x - 0.6 * sp - m.x0 as f64;
                            measures[index].markings.push(RawMarking {
                                kind: RawMarkingKind::Lyric {
                                    verse: sung.verse,
                                    text: sung.text,
                                    then: sung.then,
                                },
                                before,
                                before_upper,
                                at: left / (m.x1 as f64 - m.x0 as f64).max(1.0),
                                past: 1.0,
                                offset: None,
                                below: true,
                                lower: sung.lower,
                            });
                        }
                        RawStaff { measures }
                    })
                    .collect();
                RawSystem {
                    staves,
                    parts: system.parts.clone(),
                }
            })
            .collect();
        RawPage {
            systems,
            heading: self.heading.clone(),
        }
    }
}

/// Chord symbols (left edge, text) over a measure, placed among its
/// events (x, event): a chord stands over the first event whose head
/// starts at or after it.
fn chords_at(
    chords: &[(f64, String)],
    events: &[(f64, transcribr_sanitize::RawEvent)],
    sp: f64,
    m: &MeasureBox,
) -> Vec<RawChord> {
    chords
        .iter()
        .map(|(x, text)| {
            let (before, before_upper, at) = position(*x, events, sp, m);
            RawChord {
                text: text.clone(),
                before,
                before_upper,
                at,
                offset: None,
            }
        })
        .collect()
}

/// Where something printed at column `x` over a measure stands: how
/// many of its events (all, and those not in voice 2) start before it,
/// and how far across the measure it is.
fn position(
    x: f64,
    events: &[(f64, transcribr_sanitize::RawEvent)],
    sp: f64,
    m: &MeasureBox,
) -> (usize, usize, f64) {
    let before = |e: &&(f64, transcribr_sanitize::RawEvent)| e.0 < x + 0.3 * sp;
    (
        events.iter().filter(before).count(),
        events
            .iter()
            .filter(before)
            .filter(|e| e.1.voice != Some(2))
            .count(),
        (x - m.x0 as f64) / (m.x1 as f64 - m.x0 as f64).max(1.0),
    )
}

/// How far column `x`, after `before` events not in voice 2, is from the
/// last of them to the next ([`past`]).
fn past_events(
    x: f64,
    before: usize,
    events: &[(f64, transcribr_sanitize::RawEvent)],
    sp: f64,
    m: &MeasureBox,
) -> f64 {
    let upper: Vec<f64> = events
        .iter()
        .filter(|e| e.1.voice != Some(2))
        .map(|e| e.0)
        .collect();
    past(
        x,
        before.checked_sub(1).and_then(|i| upper.get(i)).copied(),
        upper.get(before).copied(),
        m.x1 as f64,
        sp,
    )
}

/// Finds staves, barlines, systems and measures on a binarized page
/// (ink `0`, background `255`).
pub fn analyze_page(binary: &GrayImage) -> PageLayout {
    analyze_page_with(binary, None)
}

/// [`analyze_page`], taking the noteheads, rests and what hangs on them
/// from the learned detector's symbols (in `binary`'s pixels) when given.
pub fn analyze_page_with(binary: &GrayImage, found: Option<&[Found]>) -> PageLayout {
    let staves = detect_staves(binary);
    let without_lines = remove_staff_lines(binary, &staves);

    // Where the lines on the page mostly start and end: first as far as
    // they are unbroken, then as far as they can be followed from there.
    let usual_of = |extent: &dyn Fn(&Staff) -> (u32, u32)| {
        let (mut starts, mut ends): (Vec<u32>, Vec<u32>) = staves.iter().map(extent).unzip();
        let whole = (0, binary.width().saturating_sub(1));
        (
            middle(&mut starts).unwrap_or(whole.0),
            middle(&mut ends).unwrap_or(whole.1),
        )
    };
    let unbroken = usual_of(&|s| staff_extent(binary, s));
    let usual = usual_of(&|s| {
        let layout = on_staff(binary, s.clone(), unbroken);
        (layout.left, layout.right)
    });
    let staves: Vec<StaffLayout> = staves
        .into_iter()
        .map(|staff| {
            let StaffLayout {
                staff,
                left,
                mut right,
                ..
            } = on_staff(binary, staff, usual);
            if let Some(found) = found {
                right = learned::end_of_staff(&staff, found, right, usual.1);
            }
            let mut barlines = find_barlines(&without_lines, &staff, left, right);
            if let Some(found) = found {
                barlines = learned::with_barlines(barlines, &staff, found, left, right);
            }
            let dots = found.map_or(Vec::new(), |found| learned::repeat_dots(&staff, found));
            let barlines = read_types(&without_lines, &staff, barlines, &dots);
            StaffLayout {
                staff,
                left,
                right,
                barlines,
            }
        })
        .collect();

    let templates = DigitTemplates::builtin();
    let signature_templates = SignatureTemplates::builtin();
    // Over the whole page at once: what is under one system's last staff
    // isn't also over the next one's first.
    let markings = found.map(|found| markings_around(&without_lines, &staves, found));
    let sung = found.map(|found| lyrics::scan_lyrics(&without_lines, &staves, found));
    let mut systems: Vec<SystemLayout> = group_systems(binary, &staves)
        .into_iter()
        .map(|members| {
            let mut system = build_system(&staves, members, found);
            detect_multi_rests(binary, &without_lines, &staves, &mut system, &templates);
            read_signatures(&without_lines, &staves, &mut system, &signature_templates);
            if let Some(markings) = &markings {
                place_markings(&mut system, &staves, markings);
            }
            if let Some(sung) = &sung {
                system.lyrics = system.staves.iter().map(|&k| sung[k].clone()).collect();
            }
            match found {
                Some(found) => read_music_learned(&without_lines, &staves, &mut system, found),
                None => read_music(&without_lines, &staves, &mut system, &signature_templates),
            }
            system
        })
        .collect();
    if let Some(found) = found {
        form::place(&without_lines, &staves, &mut systems, found);
    }

    let mut page = PageLayout {
        staves,
        systems,
        header: Vec::new(),
        heading: Heading::default(),
    };
    page.carry_marks_to_next_line();
    page
}

/// A bar whose place is given rather than found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GivenBar {
    pub x0: u32,
    pub x1: u32,
    /// It is a multi-bar rest: there is nothing to read in it.
    pub rest: bool,
}

/// The staff someone says goes from line `top` to line `bottom` between
/// columns `x0` and `x1`: fitted to the ink there ([`fit_staff`]), or
/// spaced evenly between the two if no staff lines are seen.
pub fn given_staff(binary: &GrayImage, (top, bottom): (u32, u32), x0: u32, x1: u32) -> StaffLayout {
    let (top, bottom) = (top as f64, bottom as f64);
    let fitted = fit_staff(binary, top, bottom, x0, x1);
    let (left, right) = match &fitted {
        Some(staff) => {
            let layout = on_staff(binary, staff.clone(), (x0, x1));
            (layout.left, layout.right)
        }
        None => (x0, x1),
    };
    let staff = fitted.unwrap_or_else(|| {
        let space = ((bottom - top) / 4.0).max(1.0);
        Staff {
            line_ys: [0.0, 1.0, 2.0, 3.0, 4.0].map(|i| top + i * space),
            staff_space: space,
            line_thickness: (0.12 * space).max(1.0),
        }
    });
    StaffLayout {
        staff,
        left,
        right,
        barlines: Vec::new(),
    }
}

/// `staff`, found on the page, with where its lines start and end. A line
/// is seldom shorter than the others, so between the columns `usual` faint
/// or broken staff lines are enough to go on.
pub fn on_staff(binary: &GrayImage, staff: Staff, usual: (u32, u32)) -> StaffLayout {
    let (left, right) = staff_extent(binary, &staff);
    let left = follow_lines(binary, &staff, left, -1, usual);
    let right = follow_lines(binary, &staff, right, 1, usual);
    StaffLayout {
        staff,
        left,
        right,
        barlines: Vec::new(),
    }
}

/// Reads one system whose bars are given, left to right: the first
/// `count` of `staves`, the rest being the other staves of the page, whose
/// symbols aren't this system's. `binary` and `found` are as for
/// [`analyze_page_with`]; only the ink around the system matters.
pub fn read_given(
    binary: &GrayImage,
    staves: Vec<StaffLayout>,
    count: usize,
    bars: &[GivenBar],
    found: Option<&[Found]>,
) -> RawSystem {
    let mut staves = staves;
    let count = count.min(staves.len());
    if let Some(first) = bars.first() {
        // Its header is read from the staff's edge into the first bar.
        for staff in &mut staves[..count] {
            staff.left = staff.left.min(first.x1);
        }
    }
    let lines: Vec<Staff> = staves.iter().map(|s| s.staff.clone()).collect();
    let clean = remove_staff_lines(binary, &lines);
    let templates = SignatureTemplates::builtin();
    let mut system = SystemLayout {
        staves: (0..count).collect(),
        measures: bars
            .iter()
            .map(|bar| MeasureBox {
                multi_rest: bar.rest.then(|| MultiRest {
                    count: None,
                    confident: false,
                    digits: Vec::new(),
                }),
                ..MeasureBox::empty(bar.x0, bar.x1, false)
            })
            .collect(),
        parts: Vec::new(),
        looks: Vec::new(),
        lyrics: Vec::new(),
    };
    read_signatures(&clean, &staves, &mut system, &templates);
    match found {
        Some(found) => {
            let markings = markings_around(&clean, &staves, found);
            place_markings(&mut system, &staves, &markings);
            system.lyrics = lyrics::scan_lyrics(&clean, &staves, found);
            system.lyrics.truncate(count);
            read_music_learned(&clean, &staves, &mut system, found);
        }
        None => read_music(&clean, &staves, &mut system, &templates),
    }
    let page = PageLayout {
        staves,
        systems: vec![system],
        header: Vec::new(),
        heading: Heading::default(),
    };
    page.to_raw_page().systems.remove(0)
}

/// Finds the bars of one system whose staves are given (the first `count`
/// of `staves`, the rest being the other staves of the page), and reads
/// what they start with, their barlines, endings and multi-bar rests, and
/// their music. `binary` and `found` are as for [`read_given`]. It has no
/// measures if none were found.
pub fn find_bars(
    binary: &GrayImage,
    staves: Vec<StaffLayout>,
    count: usize,
    found: Option<&[Found]>,
) -> RawSystem {
    let mut staves = staves;
    let count = count.min(staves.len());
    if count == 0 {
        return RawSystem::default();
    }
    let lines: Vec<Staff> = staves.iter().map(|s| s.staff.clone()).collect();
    let clean = remove_staff_lines(binary, &lines);
    // What is nearer to another line is that line's.
    let own: Option<Vec<Found>> = found.map(|found| {
        let nearest = learned::by_staff(found, &lines.iter().collect::<Vec<_>>());
        nearest.into_iter().take(count).flatten().cloned().collect()
    });
    for layout in &mut staves[..count] {
        let (staff, left, right) = (&layout.staff, layout.left, layout.right);
        let mut barlines = find_barlines(&clean, staff, left, right);
        if let Some(own) = &own {
            barlines = learned::with_barlines(barlines, staff, own, left, right);
        }
        let dots = own
            .as_ref()
            .map_or(Vec::new(), |own| learned::repeat_dots(staff, own));
        layout.barlines = read_types(&clean, staff, barlines, &dots);
    }
    let templates = SignatureTemplates::builtin();
    let mut system = build_system(&staves, (0..count).collect(), own.as_deref());
    if let Some(own) = &own {
        close_last_bar(&mut system, &staves, own);
    }
    detect_multi_rests(
        binary,
        &clean,
        &staves,
        &mut system,
        &DigitTemplates::builtin(),
    );
    read_signatures(&clean, &staves, &mut system, &templates);
    let mut systems = vec![system];
    match (found, &own) {
        (Some(found), Some(_)) => {
            let markings = markings_around(&clean, &staves, found);
            place_markings(&mut systems[0], &staves, &markings);
            systems[0].lyrics = lyrics::scan_lyrics(&clean, &staves, found);
            systems[0].lyrics.truncate(count);
            read_music_learned(&clean, &staves, &mut systems[0], found);
            // Endings and signs stand high over the staff, but under the
            // line above.
            let top = staves[0].staff.top();
            let above = staves[count..]
                .iter()
                .map(|s| s.staff.bottom())
                .filter(|&y| y < top)
                .fold(f64::NEG_INFINITY, f64::max);
            let under: Vec<Found> = found.iter().filter(|f| f.y() > above).cloned().collect();
            form::place(&clean, &staves, &mut systems, &under);
        }
        _ => read_music(&clean, &staves, &mut systems[0], &templates),
    }
    let page = PageLayout {
        staves,
        systems,
        header: Vec::new(),
        heading: Heading::default(),
    };
    page.to_raw_page().systems.remove(0)
}

/// Adds the bar after the last barline found, if there are notes or rests
/// among `symbols` in it: a courtesy signature has none, so the barline at
/// the end of the line was missed.
fn close_last_bar(system: &mut SystemLayout, staves: &[StaffLayout], symbols: &[Found]) {
    let own = || system.staves.iter().map(|&i| &staves[i]);
    let Some(last) = system.measures.last() else {
        return;
    };
    let barlines = own().flat_map(|s| &s.barlines);
    let closing: Vec<&Barline> = barlines.filter(|b| b.x1 >= last.x1).collect();
    let start = closing.iter().map(|b| b.x1).max().unwrap_or(last.x1);
    let right = own().map(|s| s.right).min().unwrap_or(0);
    let music = symbols.iter().any(|f| {
        (f.class.starts_with("notehead") || f.class.starts_with("rest"))
            && f.x() > start as f64
            && f.x() < right as f64
            && own().any(|s| {
                let sp = s.staff.staff_space;
                f.y() > s.staff.top() - sp && f.y() < s.staff.bottom() + sp
            })
    });
    if music {
        let mut bar = MeasureBox::empty(start, right, true);
        bar.structure.repeat_start = closing.iter().any(|b| b.repeat_start);
        system.measures.push(bar);
    }
}

/// The dynamics, hairpins and text among `found` around each of `staves`,
/// which are all those of the page.
fn markings_around(clean: &GrayImage, staves: &[StaffLayout], found: &[Found]) -> Vec<Vec<Placed>> {
    let dynamics = markings::markings(clean, staves, found);
    let text = text::scan_text(staves, found, clean.height() as f64);
    dynamics
        .into_iter()
        .zip(text)
        .map(|(dynamics, (chords, marks, jumps))| {
            let jumps = jumps.into_iter().map(|(x, text)| Placed::Jump(x, text));
            let chords = chords
                .into_iter()
                .map(|(x, root, text)| Placed::Chord(x, root, text));
            dynamics
                .into_iter()
                .chain(marks)
                .map(Placed::Marking)
                .chain(chords)
                .chain(jumps)
                .collect()
        })
        .collect()
}

/// Reads clef, key and time at the start of each measure on each staff:
/// the whole header at the start of the system (from the staff's left
/// edge, which may be before a start-repeat), and a time signature after
/// each barline.
fn read_signatures(
    clean: &GrayImage,
    staves: &[StaffLayout],
    system: &mut SystemLayout,
    templates: &SignatureTemplates,
) {
    for (index, measure) in system.measures.iter_mut().enumerate() {
        measure.signatures = system
            .staves
            .iter()
            .map(|&i| {
                let staff = &staves[i];
                let sp = staff.staff.staff_space;
                let from = if index == 0 { staff.left } else { measure.x0 };
                let to = measure.x1.min(from + (25.0 * sp) as u32);
                read_header(clean, &staff.staff, from, to, index == 0, templates)
            })
            .collect();
    }
}

/// Finds the noteheads and rests of each measure on each staff, after
/// the clef, key and time read at its start. A multi-bar rest has none.
fn read_music(
    clean: &GrayImage,
    staves: &[StaffLayout],
    system: &mut SystemLayout,
    templates: &SignatureTemplates,
) {
    for measure in &mut system.measures {
        let count = system.staves.len();
        if measure.multi_rest.is_some() {
            measure.heads = vec![Vec::new(); count];
            measure.rests = vec![Vec::new(); count];
            measure.tuplet_marks = vec![Vec::new(); count];
            continue;
        }
        let ranges: Vec<(usize, u32)> = system
            .staves
            .iter()
            .enumerate()
            .map(|(k, &i)| {
                let from = measure
                    .signatures
                    .get(k)
                    .map_or(measure.x0, |s| s.content_start.max(measure.x0));
                (i, from)
            })
            .collect();
        measure.heads = ranges
            .iter()
            .map(|&(i, from)| {
                let staff = &staves[i].staff;
                let mut heads = detect_heads(clean, staff, from, measure.x1);
                attach_accidentals(clean, staff, &mut heads, from, measure.x1, templates);
                attach_ties(clean, staff, &mut heads, from, measure.x1);
                heads
            })
            .collect();
        measure.rests = ranges
            .iter()
            .map(|&(i, from)| detect_rests(clean, &staves[i].staff, from, measure.x1, templates))
            .collect();
        measure.tuplet_marks = ranges
            .iter()
            .map(|&(i, from)| tuplet_marks(clean, &staves[i].staff, from, measure.x1, templates))
            .collect();
    }
}

/// The `markings` of each of the page's staves, in the measures of this
/// system they stand in.
fn place_markings(system: &mut SystemLayout, staves: &[StaffLayout], markings: &[Vec<Placed>]) {
    let last = system.measures.len().saturating_sub(1);
    // A rehearsal mark marks the start of a measure, and is often printed
    // a little before its barline: it goes with the nearest start. One
    // over the line's last barline is left there
    // ([`PageLayout::carry_marks_to_next_line`]).
    let starts: Vec<f64> = system.measures.iter().map(|m| m.x0 as f64).collect();
    let sp = system
        .staves
        .first()
        .map_or(0.0, |&i| staves[i].staff.staff_space);
    let end = system.measures.last().cloned();
    let at = |m: &(f64, RawMarkingKind, bool)| match m.1 {
        RawMarkingKind::Rehearsal(_) if end.as_ref().is_some_and(|e| e.is_before_mark(m.0, sp)) => {
            m.0
        }
        RawMarkingKind::Rehearsal(_) => starts
            .iter()
            .copied()
            .min_by(|a, b| (a - m.0).abs().total_cmp(&(b - m.0).abs()))
            .unwrap_or(m.0),
        _ => m.0,
    };
    for (i, measure) in system.measures.iter_mut().enumerate() {
        // Some stand a little outside the system's first and last bars.
        let from = if i == 0 { 0.0 } else { measure.x0 as f64 };
        let to = if i == last {
            f64::INFINITY
        } else {
            measure.x1 as f64
        };
        let here = |x: f64| x >= from && x < to;
        // Said once for the whole system, though a score can print it over
        // several staves.
        for p in system.staves.iter().flat_map(|&k| &markings[k]) {
            if let Placed::Jump(x, text) = p {
                let jumps = &mut measure.structure.jumps;
                if here(*x) && !jumps.contains(text) {
                    jumps.push(text.clone());
                }
            }
        }
        measure.markings = system
            .staves
            .iter()
            .map(|&k| {
                markings[k]
                    .iter()
                    .filter_map(|p| match p {
                        Placed::Marking(m) if here(at(m)) => Some((at(m), m.1.clone(), m.2)),
                        _ => None,
                    })
                    .collect()
            })
            .collect();
        // A chord's measure is the one its root is over: it can start
        // just before the barline.
        measure.chords = system
            .staves
            .iter()
            .map(|&k| {
                markings[k]
                    .iter()
                    .filter_map(|p| match p {
                        Placed::Chord(x, root, text) if here(*root) => Some((*x, text.clone())),
                        _ => None,
                    })
                    .collect()
            })
            .collect();
    }
}

/// What a scan says around a staff, before it is placed in its measures.
#[derive(Clone, Debug)]
pub(crate) enum Placed {
    Marking((f64, RawMarkingKind, bool)),
    /// Left edge, the middle of the root, text.
    Chord(f64, f64, String),
    /// "D.S. al Coda" and the like: a column of its measure, and text.
    Jump(f64, String),
}

/// [`read_music`] with the noteheads, rests and tuplet numbers from the
/// learned detector.
fn read_music_learned(
    clean: &GrayImage,
    staves: &[StaffLayout],
    system: &mut SystemLayout,
    found: &[Found],
) {
    let members: Vec<&Staff> = system.staves.iter().map(|&i| &staves[i].staff).collect();
    // Among all the page's staves: what is nearer to another system's staff
    // is that one's.
    let lines: Vec<&Staff> = staves.iter().map(|s| &s.staff).collect();
    let mut nearest = learned::by_staff(found, &lines);
    let per_staff: Vec<Vec<&Found>> = system
        .staves
        .iter()
        .map(|&i| std::mem::take(&mut nearest[i]))
        .collect();
    for (index, measure) in system.measures.iter_mut().enumerate() {
        let count = system.staves.len();
        if measure.multi_rest.is_some() {
            measure.heads = vec![Vec::new(); count];
            measure.rests = vec![Vec::new(); count];
            measure.tuplet_marks = vec![Vec::new(); count];
            continue;
        }
        let ranges: Vec<(&Staff, u32)> = members
            .iter()
            .enumerate()
            .map(|(k, &staff)| {
                let from = match measure.signatures.get(k) {
                    // What was passed over without making out a time
                    // signature is the music: a quarter rest, say.
                    Some(s) if index > 0 && s.time.is_none() => measure.x0,
                    Some(s) => s.content_start.max(measure.x0),
                    None => measure.x0,
                };
                (staff, from)
            })
            .collect();
        measure.heads = ranges
            .iter()
            .zip(&per_staff)
            .map(|(&(staff, from), found)| learned::heads(clean, staff, found, from, measure.x1))
            .collect();
        measure.rests = ranges
            .iter()
            .zip(&per_staff)
            .map(|(&(staff, from), found)| learned::rests(staff, found, from, measure.x1))
            .collect();
        measure.tuplet_marks = ranges
            .iter()
            .zip(&per_staff)
            .map(|(&(staff, from), found)| learned::tuplet_numbers(staff, found, from, measure.x1))
            .collect();
        measure.note_marks = ranges
            .iter()
            .zip(&per_staff)
            .zip(&measure.heads)
            .map(|((&(staff, from), found), heads)| {
                learned::note_marks(staff, found, heads, from, measure.x1)
            })
            .collect();
        measure.repeats = vec![0; count];
    }
    // A sign repeating one bar fills its bar; one repeating n bars sits
    // on the middle barline of the n bars it fills, each repeating the
    // bar n before it.
    for (k, found) in per_staff.iter().enumerate() {
        for sign in found.iter() {
            let n: u8 = match sign.class.as_str() {
                "repeat1Bar" => 1,
                "repeat2Bars" => 2,
                "repeat4Bars" => 4,
                _ => continue,
            };
            let x = sign.x();
            let Some(i) = (if n == 1 {
                system
                    .measures
                    .iter()
                    .position(|m| m.x0 as f64 <= x && x <= m.x1 as f64)
            } else {
                system
                    .measures
                    .iter()
                    .enumerate()
                    .min_by(|a, b| {
                        (a.1.x1 as f64 - x)
                            .abs()
                            .total_cmp(&(b.1.x1 as f64 - x).abs())
                    })
                    .map(|(i, _)| i)
            }) else {
                continue;
            };
            let first = (i + 1).saturating_sub(n as usize / 2);
            let first = if n == 1 { i } else { first };
            for m in system.measures.iter_mut().skip(first).take(n as usize) {
                m.repeats[k] = n;
                // What the detector took for notes in the sign is the sign.
                let sp = members[k].staff_space;
                let near = |px: f64, py: f64| {
                    px >= sign.x0 - 0.3 * sp
                        && px <= sign.x1 + 0.3 * sp
                        && py >= sign.y0 - 0.3 * sp
                        && py <= sign.y1 + 0.3 * sp
                };
                m.heads[k].retain(|h| !near(h.x, h.y));
                m.rests[k].retain(|r| !near(r.x, r.y));
            }
        }
    }
}

/// The tuplet numbers printed above or below the staff,
/// without their brackets.
fn tuplet_marks(
    clean: &GrayImage,
    staff: &Staff,
    x0: u32,
    x1: u32,
    templates: &SignatureTemplates,
) -> Vec<TupletNumber> {
    let sp = staff.staff_space;
    let y0 = (staff.top() - 5.0 * sp).max(0.0) as u32;
    let y1 = (staff.bottom() + 5.0 * sp) as u32;
    shapes_in(clean, x0, y0, x1, y1)
        .iter()
        .filter_map(|s| {
            match templates.classify(s, sp, |sym| matches!(sym, Symbol::Tuplet(_)))? {
                Symbol::Tuplet(n) => Some(TupletNumber::lone(
                    (s.x0 + s.x1) as f64 / 2.0,
                    (s.y0 + s.y1) as f64 / 2.0,
                    n,
                )),
                _ => None,
            }
        })
        .collect()
}

/// A measure is a multi-bar rest when every staff of its system shows the
/// bar (in a score, a multi-bar rest only appears when all parts rest).
/// The count is read from the first staff where it reads confidently;
/// failing that, the first readable one is kept but the measure flagged.
fn detect_multi_rests(
    binary: &GrayImage,
    clean: &GrayImage,
    staves: &[StaffLayout],
    system: &mut SystemLayout,
    templates: &DigitTemplates,
) {
    for measure in &mut system.measures {
        let bars: Vec<Option<(u32, u32)>> = system
            .staves
            .iter()
            .map(|&i| find_bar(clean, &staves[i].staff, measure.x0, measure.x1))
            .collect();
        let found = bars.iter().filter(|b| b.is_some()).count();
        if found == 0 {
            continue;
        }
        if found < bars.len() {
            measure.count_uncertain = true;
            continue;
        }

        let readings: Vec<MultiRest> = system
            .staves
            .iter()
            .zip(&bars)
            .filter_map(|(&i, bar)| {
                let glyphs = count_glyphs(binary, &staves[i].staff, (*bar)?);
                Some(read_count(templates, glyphs))
            })
            .collect();
        let chosen = readings
            .iter()
            .find(|r| r.confident)
            .or_else(|| readings.iter().find(|r| r.count.is_some()))
            .or_else(|| readings.first())
            .cloned();
        if let Some(reading) = chosen {
            measure.count_uncertain |= !reading.confident;
            measure.multi_rest = Some(reading);
        }
    }
}

fn is_ink(image: &GrayImage, x: i64, y: i64) -> bool {
    x >= 0
        && y >= 0
        && (x as u32) < image.width()
        && (y as u32) < image.height()
        && image.get_pixel(x as u32, y as u32)[0] == 0
}

/// Rows covered by staff line `line`, padded by one pixel on each side.
fn line_band(staff: &Staff, line: usize) -> (i64, i64) {
    let half = (staff.line_thickness - 1.0).max(0.0) / 2.0;
    let y0 = (staff.line_ys[line] - half).floor() as i64 - 1;
    let y1 = (staff.line_ys[line] + half).ceil() as i64 + 1;
    (y0, y1)
}

/// Erases staff-line pixels in every column where nothing crosses the
/// line (no ink directly above and below it), so symbols that sit on or
/// cross a line stay intact.
pub fn remove_staff_lines(binary: &GrayImage, staves: &[Staff]) -> GrayImage {
    let mut out = binary.clone();
    let (width, height) = binary.dimensions();
    for staff in staves {
        for line in 0..5 {
            let (y0, y1) = line_band(staff, line);
            for x in 0..width as i64 {
                if is_ink(binary, x, y0 - 1) || is_ink(binary, x, y1 + 1) {
                    continue;
                }
                for y in y0.max(0)..=y1.min(height as i64 - 1) {
                    out.put_pixel(x as u32, y as u32, Luma([255]));
                }
            }
        }
    }
    out
}

/// Left and right end of the staff lines: the longest run of columns
/// where at least four of the five lines have ink, allowing short gaps
/// (a symbol crossing a line can leave one after binarization).
fn staff_extent(binary: &GrayImage, staff: &Staff) -> (u32, u32) {
    let bands: Vec<(i64, i64)> = (0..5).map(|line| line_band(staff, line)).collect();
    let is_staff_column = |x: i64| {
        bands
            .iter()
            .filter(|&&(y0, y1)| (y0..=y1).any(|y| is_ink(binary, x, y)))
            .count()
            >= 4
    };
    let max_gap = (staff.staff_space / 2.0).max(1.0) as u32;

    let mut best: Option<(u32, u32)> = None;
    let mut run: Option<(u32, u32)> = None;
    let close = |run: (u32, u32), best: &mut Option<(u32, u32)>| {
        if best.is_none_or(|(a, b)| run.1 - run.0 > b - a) {
            *best = Some(run);
        }
    };
    for x in 0..binary.width() {
        if !is_staff_column(x as i64) {
            continue;
        }
        run = match run {
            Some((start, last)) if x - last <= max_gap + 1 => Some((start, x)),
            Some(previous) => {
                close(previous, &mut best);
                Some((x, x))
            }
            None => Some((x, x)),
        };
    }
    if let Some(run) = run {
        close(run, &mut best);
    }
    best.unwrap_or((0, binary.width().saturating_sub(1)))
}

/// The middle one of `of` in order, if there are any.
pub fn middle(of: &mut [u32]) -> Option<u32> {
    of.sort_unstable();
    of.get(of.len() / 2).copied()
}

/// Where the lines of `staff` end, going on from column `from` to the left
/// (`dir` -1) or right (1): they are followed up or down where the staff
/// slopes, and over gaps of up to two spaces. Between the columns `usual`,
/// less ink will do, and gaps can be up to four spaces (something whited
/// out): a coda is set further apart.
fn follow_lines(binary: &GrayImage, staff: &Staff, from: u32, dir: i64, usual: (u32, u32)) -> u32 {
    /// How far the lines may drift from one step to the next, in pixels.
    const DRIFT: i64 = 2;
    let step = staff.staff_space.round().max(2.0) as i64;
    let bands: Vec<(i64, i64)> = (0..5).map(|line| line_band(staff, line)).collect();
    let on_line = |x: i64, (y0, y1): (i64, i64), shift: i64| {
        // A line by itself, not something across it: a brace or a name
        // before the staff is no part of it.
        (y0 + shift..=y1 + shift).any(|y| is_ink(binary, x, y))
            && !is_ink(binary, x, y0 + shift - 1)
            && !is_ink(binary, x, y1 + shift + 1)
    };
    let width = binary.width() as i64;
    let (mut end, mut shift) = (from as i64, 0);
    let mut x = end + dir;
    while (0..width).contains(&x) {
        let expected = (usual.0 as i64..=usual.1 as i64).contains(&x);
        let (lines, share, gap) = if expected { (3, 0.3, 4) } else { (4, 0.6, 2) };
        if (x - end).abs() > gap * step {
            break;
        }
        let columns: Vec<i64> = (0..step)
            .map(|i| x + dir * i)
            .filter(|x| (0..width).contains(x))
            .collect();
        let enough = (share * step as f64).ceil() as usize;
        // Ink between the lines as well is no staff: the dark edge of a scan.
        let between = columns.iter().flat_map(|&x| {
            let ys = staff.line_ys.windows(2);
            ys.map(move |y| (x, ((y[0] + y[1]) / 2.0) as i64 + shift))
        });
        let dark = between.filter(|&(x, y)| is_ink(binary, x, y)).count();
        if dark > 2 * columns.len() {
            x += dir * step;
            continue;
        }
        // The most ink on the lines, moved as little as possible.
        let best = (-DRIFT..=DRIFT)
            .map(|drift| {
                let inked = bands.iter().map(|&band| {
                    let on = |x: &&i64| on_line(**x, band, shift + drift);
                    columns.iter().filter(on).count()
                });
                let inked: Vec<usize> = inked.collect();
                let seen = inked.iter().filter(|&&n| n >= enough).count();
                (seen, inked.iter().sum::<usize>(), -drift.abs(), drift)
            })
            .max();
        if let Some((seen, _, _, drift)) = best {
            if seen >= lines {
                shift += drift;
                // Where all but the longest few of them stop.
                let mut ends: Vec<usize> = bands
                    .iter()
                    .filter_map(|&band| columns.iter().rposition(|&x| on_line(x, band, shift)))
                    .collect();
                ends.sort_unstable_by(|a, b| b.cmp(a));
                end = ends.get(lines - 1).map_or(end, |&i| columns[i]);
            }
        }
        x += dir * step;
    }
    end as u32
}

/// Barlines are vertical strokes covering the whole staff height, thin
/// (well under a staff space), with nothing attached at their sides: a
/// stem has a notehead attached, a clef or brace is a wide shape.
fn find_barlines(clean: &GrayImage, staff: &Staff, left: u32, right: u32) -> Vec<Barline> {
    let sp = staff.staff_space;
    // Skip half a space at each end: line removal may have erased the
    // barline's pixels where it ends exactly on the top/bottom line.
    let y0 = (staff.top() + sp / 2.0).round() as i64;
    let y1 = (staff.bottom() - sp / 2.0).round() as i64;
    let rows = (y1 - y0 + 1).max(1) as f64;

    let x_from = left.saturating_sub(sp as u32);
    let x_to = (right + sp as u32).min(clean.width().saturating_sub(1));
    let mut strokes: Vec<Barline> = Vec::new();
    for x in x_from..=x_to {
        let covered = (y0..=y1).filter(|&y| is_ink(clean, x as i64, y)).count() as f64;
        if covered / rows < 0.95 {
            continue;
        }
        match strokes.last_mut() {
            Some(stroke) if stroke.x1 + 1 == x => stroke.x1 = x,
            _ => strokes.push(Barline {
                x0: x,
                x1: x,
                ..Barline::default()
            }),
        }
    }
    strokes.retain(|s| (s.x1 - s.x0 + 1) as f64 <= 0.8 * sp);

    let mut groups: Vec<Barline> = Vec::new();
    for stroke in strokes {
        match groups.last_mut() {
            Some(group) if (stroke.x0 - group.x1) as f64 <= sp => group.x1 = stroke.x1,
            _ => groups.push(stroke),
        }
    }

    // A barline runs from the top line to the bottom line; a shorter
    // stroke that covers most of the staff is part of a symbol (the
    // stroke through a cut-time sign).
    groups.retain(|g| {
        let (top, bottom) = stroke_ends(clean, staff, g);
        top as f64 <= staff.top() + 0.3 * sp && bottom as f64 >= staff.bottom() - 0.3 * sp
    });
    groups.retain(|g| !has_attached_shape(clean, staff, g));
    groups.retain(|g| g.x1 as f64 > left as f64 + sp);
    groups
}

/// Whether a shape touches the stroke group on either side near one of
/// its ends: a stem has its notehead or beam at an end, while a barline's
/// ends meet nothing. Shapes touching it partway along (a glissando or
/// slur crossing a barline) don't count, and neither does anything that
/// only comes near it (an accidental or dot just after a barline).
fn has_attached_shape(clean: &GrayImage, staff: &Staff, group: &Barline) -> bool {
    let sp = staff.staff_space;
    let min_run = (0.4 * sp).max(2.0) as usize;
    let (stroke_top, stroke_bottom) = stroke_ends(clean, staff, group);
    let windows = [
        (
            stroke_top - (0.3 * sp) as i64,
            stroke_top + (1.2 * sp) as i64,
        ),
        (
            stroke_bottom - (1.2 * sp) as i64,
            stroke_bottom + (0.3 * sp) as i64,
        ),
    ];
    // Skip the column right next to the stroke: it can be the line's own
    // partly-inked edge (a 3.4-pixel line covers 4 columns, one only in
    // places).
    let reach = (0.8 * sp).max(3.0) as i64;
    let sides = [(group.x0 as i64 - 2, -1i64), (group.x1 as i64 + 2, 1i64)];
    sides.iter().any(|&(start, dir)| {
        let columns = [start, start + dir];
        windows.iter().any(|&(from, to)| {
            let mut run = 0;
            for y in from..=to {
                if !columns.iter().any(|&x| is_ink(clean, x, y)) {
                    run = 0;
                    continue;
                }
                run += 1;
                if run >= min_run && solid_beside(clean, start, dir, reach, y + 1 - run as i64, y) {
                    return true;
                }
            }
            false
        })
    })
}

/// Whether the box from column `start` outwards (`dir` = -1 left, +1
/// right) for `reach` columns, rows `y0..=y1`, is mostly ink: a notehead
/// or beam, not a thin line such as a glissando or slur ending there.
fn solid_beside(clean: &GrayImage, start: i64, dir: i64, reach: i64, y0: i64, y1: i64) -> bool {
    let mut ink = 0;
    let mut total = 0;
    for y in y0..=y1 {
        for step in 0..reach {
            total += 1;
            ink += is_ink(clean, start + dir * step, y) as usize;
        }
    }
    ink * 10 >= total * 3
}

/// Top and bottom row of the vertical stroke, followed from the middle of
/// the staff along its longest column (bridging gaps of up to three
/// pixels).
fn stroke_ends(clean: &GrayImage, staff: &Staff, group: &Barline) -> (i64, i64) {
    let middle = staff.line_ys[2].round() as i64;
    let follow = |x: i64, step: i64| {
        let mut end = middle;
        let mut y = middle;
        loop {
            y += step;
            if is_ink(clean, x, y) {
                end = y;
            } else if (y - end).abs() > 3 || y < 0 || y >= clean.height() as i64 {
                return end;
            }
        }
    };
    // The longest column: a double or final barline's middle column is
    // the gap between its lines.
    (group.x0 as i64..=group.x1 as i64)
        .map(|x| (follow(x, -1), follow(x, 1)))
        .max_by_key(|&(top, bottom)| bottom - top)
        .unwrap_or((middle, middle))
}

/// `barlines` (left to right) with what kind each is: its lines, looked
/// for again around it since a broken or faint one may not have counted as
/// a barline by itself, and the repeat dots beside them, seen in the
/// pixels or among `dots`, the centres of those the detector found.
fn read_types(
    clean: &GrayImage,
    staff: &Staff,
    barlines: Vec<Barline>,
    dots: &[f64],
) -> Vec<Barline> {
    let sp = staff.staff_space;
    let mut out: Vec<Barline> = Vec::new();
    for bar in barlines {
        let taken = out.last().map(|b| b.x1);
        if taken.is_some_and(|x| bar.x1 <= x) {
            continue; // A line of the barline before.
        }
        let strokes = strokes_of(clean, staff, &bar, taken.map_or(0, |x| x + 1));
        let x0 = strokes.first().map_or(bar.x0, |s| s.0.min(bar.x0));
        let x1 = strokes.last().map_or(bar.x1, |s| s.1.max(bar.x1));
        let thick = |s: &(u32, u32)| (s.1 - s.0 + 1) as f64 >= 0.33 * sp;
        let style = match strokes.as_slice() {
            [.., before, last] if thick(last) && !thick(before) => BarStyle::Final,
            [a, b] if !thick(a) && !thick(b) => BarStyle::Double,
            _ => BarStyle::Regular,
        };
        // Dots stand beside a thick line with a thin one: next to a
        // single line, two blobs of ink are more likely something else.
        let several = strokes.len() >= 2 && strokes.iter().any(thick);
        let found = |from: f64, to: f64| dots.iter().any(|&x| x > from && x < to);
        let (left, right) = (x0 as f64, x1 as f64);
        out.push(Barline {
            x0,
            x1,
            repeat_start: found(right, right + 1.5 * sp)
                || (several && has_repeat_dots(clean, staff, x1, 1)),
            repeat_end: found(left - 1.5 * sp, left)
                || (several && has_repeat_dots(clean, staff, x0, -1)),
            style,
        });
    }
    out
}

/// The lines (first and last column) making up `bar`, each running
/// through the staff and close to the next, none left of column `from`.
fn strokes_of(clean: &GrayImage, staff: &Staff, bar: &Barline, from: u32) -> Vec<(u32, u32)> {
    let sp = staff.staff_space;
    let gap = 0.8 * sp;
    let y0 = (staff.top() + sp / 2.0).round() as i64;
    let y1 = (staff.bottom() - sp / 2.0).round() as i64;
    let rows = (y1 - y0 + 1).max(1) as f64;
    // Room for two more lines on either side.
    let reach = (2.5 * sp) as u32;
    let to = (bar.x1 + reach).min(clean.width().saturating_sub(1));
    let mut strokes: Vec<(u32, u32)> = Vec::new();
    for x in bar.x0.saturating_sub(reach).max(from)..=to {
        let covered = (y0..=y1).filter(|&y| is_ink(clean, x as i64, y)).count() as f64;
        if covered / rows < 0.85 {
            continue;
        }
        match strokes.last_mut() {
            Some(s) if s.1 + 1 == x => s.1 = x,
            _ => strokes.push((x, x)),
        }
    }
    // A line beside the barline can also be a stem, or that of a flat,
    // which stops short of the staff's top or bottom line.
    let half = (sp / 2.0).round() as i64;
    let reaches_ends = |s: &(u32, u32)| {
        [(y0, y0 + half), (y1 - half, y1)].iter().all(|&(a, b)| {
            let inked = |y: &i64| (s.0..=s.1).any(|x| is_ink(clean, x as i64, *y));
            2 * (a..=b).filter(inked).count() as i64 > b - a + 1
        })
    };
    let on_bar = |s: &(u32, u32)| s.0 <= bar.x1 && s.1 >= bar.x0;
    strokes.retain(|s| {
        let line = Barline {
            x0: s.0,
            x1: s.1,
            ..Barline::default()
        };
        on_bar(s)
            || ((s.1 - s.0 + 1) as f64 <= 0.8 * sp
                && reaches_ends(s)
                && !has_attached_shape(clean, staff, &line))
    });
    let Some(first) = strokes.iter().position(on_bar) else {
        return Vec::new();
    };
    let last = strokes.iter().rposition(on_bar).unwrap_or(first);
    let near = |a: (u32, u32), b: (u32, u32)| (b.0 - a.1) as f64 <= gap;
    let start = (1..=first)
        .rev()
        .find(|&i| !near(strokes[i - 1], strokes[i]))
        .unwrap_or(0);
    let end = (last + 1..strokes.len())
        .find(|&i| !near(strokes[i - 1], strokes[i]))
        .unwrap_or(strokes.len());
    strokes[start..end].to_vec()
}

/// Repeat dots beside column `x`, to its right (`dir` = 1) or left (-1):
/// a dot in each of the two middle spaces, and nothing on the middle line
/// between them.
fn has_repeat_dots(clean: &GrayImage, staff: &Staff, x: u32, dir: i64) -> bool {
    let sp = staff.staff_space;
    let columns = || (2..=(1.5 * sp) as i64).map(move |step| x as i64 + dir * step);
    let half = (0.2 * sp).max(1.0) as i64;
    let ink_in = |y_center: f64| {
        let yc = y_center.round() as i64;
        (yc - half..=yc + half)
            .flat_map(|y| columns().map(move |x| (x, y)))
            .filter(|&(x, y)| is_ink(clean, x, y))
            .count()
    };
    let dot_area = ((0.3 * sp) * (0.3 * sp)) as usize;
    let upper = ink_in((staff.line_ys[1] + staff.line_ys[2]) / 2.0);
    let lower = ink_in((staff.line_ys[2] + staff.line_ys[3]) / 2.0);
    let middle = columns()
        .filter(|&xx| is_ink(clean, xx, staff.line_ys[2].round() as i64))
        .count();
    upper >= dot_area && lower >= dot_area && middle == 0
}

/// Consecutive staves belong to one system when a vertical line joins
/// them: the system-start line at their left edge, or a barline that
/// continues through the gap between them.
fn group_systems(binary: &GrayImage, staves: &[StaffLayout]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for index in 0..staves.len() {
        let joined = index > 0 && staves_joined(binary, &staves[index - 1], &staves[index]);
        match groups.last_mut() {
            Some(group) if joined => group.push(index),
            _ => groups.push(vec![index]),
        }
    }
    groups
}

/// Those of `staves` (top to bottom) that are one system with the staff
/// nearest row `y`, if that is no further from it than half its height.
pub fn system_at(binary: &GrayImage, mut staves: Vec<StaffLayout>, y: f64) -> Vec<Staff> {
    let off = |s: &Staff| (s.top() - y).max(y - s.bottom()).max(0.0);
    let nearest = (0..staves.len())
        .min_by(|&a, &b| off(&staves[a].staff).total_cmp(&off(&staves[b].staff)))
        .filter(|&i| off(&staves[i].staff) <= 2.0 * staves[i].staff.staff_space);
    let Some(nearest) = nearest else {
        return Vec::new();
    };
    let lines: Vec<Staff> = staves.iter().map(|s| s.staff.clone()).collect();
    let clean = remove_staff_lines(binary, &lines);
    for layout in &mut staves {
        layout.barlines = find_barlines(&clean, &layout.staff, layout.left, layout.right);
    }
    let groups = group_systems(binary, &staves);
    let group = groups.into_iter().find(|g| g.contains(&nearest));
    let group = group.into_iter().flatten();
    group.map(|i| lines[i].clone()).collect()
}

fn staves_joined(binary: &GrayImage, upper: &StaffLayout, lower: &StaffLayout) -> bool {
    let sp = upper.staff.staff_space;
    let gap_top = (upper.staff.bottom() + sp / 2.0).round() as i64;
    let gap_bottom = (lower.staff.top() - sp / 2.0).round() as i64;
    if gap_bottom <= gap_top {
        return false;
    }
    let rows = (gap_bottom - gap_top + 1) as f64;

    let edge_from = upper.left.min(lower.left) as i64 - sp as i64;
    let edge_to = upper.left.max(lower.left) as i64 + sp as i64;
    let barline_columns = upper
        .barlines
        .iter()
        .flat_map(|b| b.x0 as i64..=b.x1 as i64);

    // Allow the line to wander a pixel either way across a tall gap: a
    // residual skew of a fraction of a degree is enough to break a
    // one-pixel-wide column.
    (edge_from..=edge_to).chain(barline_columns).any(|x| {
        let covered = (gap_top..=gap_bottom)
            .filter(|&y| (x - 1..=x + 1).any(|xx| is_ink(binary, xx, y)))
            .count() as f64;
        covered / rows >= 0.9
    })
}

/// Barlines found at the same position on at least two of the system's
/// staves (or on its only staff) become measure boundaries for all of
/// them. Stems were already rejected per staff, and two of them never
/// line up across staves, so two staves are enough evidence; requiring
/// more would lose barlines hidden by symbols drawn across them (a
/// two-bar repeat sign in every horn part). A barline missing on some
/// staves still counts, but the measures on either side are uncertain.
///
/// The detector's `symbols` tell a short first bar from a clef and key.
fn build_system(
    staves: &[StaffLayout],
    members: Vec<usize>,
    symbols: Option<&[Found]>,
) -> SystemLayout {
    let sp = members
        .iter()
        .map(|&i| staves[i].staff.staff_space)
        .sum::<f64>()
        / members.len() as f64;
    let left = members.iter().map(|&i| staves[i].left).max().unwrap_or(0);
    let right = members.iter().map(|&i| staves[i].right).min().unwrap_or(0);

    let mut found: Vec<(Barline, usize)> = members
        .iter()
        .flat_map(|&i| staves[i].barlines.iter().map(move |&b| (b, i)))
        .collect();
    found.sort_by(|a, b| a.0.center().total_cmp(&b.0.center()));

    struct Cluster {
        bar: Barline,
        /// The barline as each staff shows it.
        seen: Vec<Barline>,
        last_center: f64,
        staves: Vec<usize>,
    }
    let mut clusters: Vec<Cluster> = Vec::new();
    for (bar, staff) in found {
        match clusters.last_mut() {
            Some(c) if bar.center() - c.last_center <= sp / 2.0 => {
                c.bar.x0 = c.bar.x0.min(bar.x0);
                c.bar.x1 = c.bar.x1.max(bar.x1);
                c.seen.push(bar);
                c.last_center = bar.center();
                if !c.staves.contains(&staff) {
                    c.staves.push(staff);
                }
            }
            _ => clusters.push(Cluster {
                bar,
                seen: vec![bar],
                last_center: bar.center(),
                staves: vec![staff],
            }),
        }
    }
    let needed = members.len().min(2);
    let boundaries: Vec<(Barline, bool)> = clusters
        .into_iter()
        .filter(|c| c.staves.len() >= needed)
        .map(|c| (agreed(c.bar, &c.seen), c.staves.len() < members.len()))
        .collect();

    let mut measures = Vec::new();
    let mut start = left;
    let mut start_uncertain = false;
    let mut starts_repeat = false;
    // A start-repeat at the beginning of a system is drawn after the
    // clef and key signature, not at the staff's left edge; what lies
    // before it is not a measure. Clef, a seven-accidental key and a
    // time signature take up to about 14 spaces. (Unless there is music
    // there, or a repeat to end: then it is a short bar.)
    let music_before = |x: u32| {
        symbols.unwrap_or_default().iter().any(|f| {
            (f.class.starts_with("notehead") || f.class.starts_with("rest"))
                && f.x() > left as f64
                && f.x() < x as f64
                && members.iter().any(|&i| {
                    let staff = &staves[i].staff;
                    f.y() > staff.top() - sp && f.y() < staff.bottom() + sp
                })
        })
    };
    let mut boundaries = boundaries.as_slice();
    if let Some((first, _)) = boundaries.first() {
        if first.repeat_start
            && !first.repeat_end
            && (first.x0 as f64 - left as f64) < 15.0 * sp
            && !music_before(first.x0)
        {
            start = first.x1;
            starts_repeat = true;
            boundaries = &boundaries[1..];
        }
    }
    for (bar, uncertain) in boundaries {
        if bar.x0 as f64 - start as f64 >= sp {
            measures.push(MeasureBox {
                structure: RawStructure {
                    repeat_start: starts_repeat,
                    repeat_end: bar.repeat_end,
                    // A repeat's own lines say nothing more.
                    double_bar: !bar.repeat_end
                        && !bar.repeat_start
                        && bar.style == BarStyle::Double,
                    final_bar: !bar.repeat_end && !bar.repeat_start && bar.style == BarStyle::Final,
                    ..RawStructure::default()
                },
                ..MeasureBox::empty(start, bar.x0, start_uncertain || *uncertain)
            });
            starts_repeat = false;
        }
        starts_repeat |= bar.repeat_start;
        start = bar.x1;
        start_uncertain = *uncertain;
    }
    // Staff lines continuing past the last barline usually carry only a
    // courtesy key or time signature for the next system; a real measure
    // left without a closing barline would be much wider than that.
    let tail = right as f64 - start as f64;
    if tail >= 10.0 * sp || (measures.is_empty() && tail >= sp) {
        measures.push(MeasureBox {
            structure: RawStructure {
                repeat_start: starts_repeat,
                ..RawStructure::default()
            },
            ..MeasureBox::empty(start, right, true)
        });
    }

    SystemLayout {
        staves: members,
        measures,
        parts: Vec::new(),
        looks: Vec::new(),
        lyrics: Vec::new(),
    }
}

/// `bar`, the barline a system's staves share, of the kind at least half
/// of those that show it (`seen`) say: they have the same one, but on some
/// a line can be broken or a dot hidden.
fn agreed(bar: Barline, seen: &[Barline]) -> Barline {
    let most = |is: &dyn Fn(&Barline) -> bool| {
        let count = seen.iter().filter(|b| is(b)).count();
        count > 0 && 2 * count >= seen.len()
    };
    Barline {
        repeat_start: most(&|b| b.repeat_start),
        repeat_end: most(&|b| b.repeat_end),
        style: [BarStyle::Final, BarStyle::Double]
            .into_iter()
            .find(|&style| most(&|b| b.style == style))
            .unwrap_or_default(),
        ..bar
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPACE: u32 = 12;

    struct Page {
        image: GrayImage,
    }

    impl Page {
        fn new(width: u32, height: u32) -> Self {
            Page {
                image: GrayImage::from_pixel(width, height, Luma([255])),
            }
        }

        fn fill(&mut self, x0: u32, y0: u32, x1: u32, y1: u32) {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    self.image.put_pixel(x, y, Luma([0]));
                }
            }
        }

        /// A staff from x 20 to 420 with its top line at `top`; returns
        /// the y of its bottom line.
        fn staff(&mut self, top: u32) -> u32 {
            for line in 0..5 {
                let y = top + line * SPACE;
                self.fill(20, y, 420, y + 1);
            }
            top + 4 * SPACE + 1
        }

        fn barline(&mut self, x: u32, top: u32, bottom: u32) {
            self.fill(x, top, x + 1, bottom);
        }
    }

    #[test]
    fn single_staff_measures_between_barlines() {
        let mut page = Page::new(440, 100);
        let bottom = page.staff(20);
        for x in [120, 220, 320, 419] {
            page.barline(x, 20, bottom);
        }
        let layout = analyze_page(&page.image);
        assert_eq!(layout.systems.len(), 1);
        let measures = &layout.systems[0].measures;
        assert_eq!(measures.len(), 4);
        assert!(measures.iter().all(|m| !m.uncertain));
    }

    #[test]
    fn stem_with_notehead_is_not_a_barline() {
        let mut page = Page::new(440, 100);
        let bottom = page.staff(20);
        page.barline(220, 20, bottom);
        page.barline(419, 20, bottom);
        // A chord stem spanning the staff, with a notehead attached.
        page.barline(150, 14, bottom + 6);
        page.fill(136, bottom, 149, bottom + 10);
        let layout = analyze_page(&page.image);
        assert_eq!(layout.systems[0].measures.len(), 2);
    }

    #[test]
    fn accidental_next_to_a_barline_does_not_hide_it() {
        let mut page = Page::new(440, 100);
        let bottom = page.staff(20);
        for x in [220, 419] {
            page.barline(x, 20, bottom);
        }
        // A sharp's vertical strokes, a few pixels right of the barline.
        page.fill(227, 28, 228, 52);
        page.fill(233, 26, 234, 50);
        page.fill(225, 34, 236, 36);
        page.fill(225, 42, 236, 44);
        assert_eq!(analyze_page(&page.image).systems[0].measures.len(), 2);
    }

    #[test]
    fn staves_joined_at_the_left_edge_form_one_system() {
        let mut page = Page::new(440, 300);
        let bottom_a = page.staff(20);
        page.staff(120);
        let bottom_c = page.staff(220);
        page.barline(20, 20, bottom_a + 100);
        for x in [220, 419] {
            for top in [20, 120] {
                page.barline(x, top, top + 4 * SPACE + 1);
            }
            page.barline(x, 220, bottom_c);
        }
        let layout = analyze_page(&page.image);
        assert_eq!(layout.staves.len(), 3);
        assert_eq!(layout.systems.len(), 2);
        assert_eq!(layout.systems[0].staves, vec![0, 1]);
        assert_eq!(layout.systems[0].measures.len(), 2);
        assert_eq!(layout.systems[1].staves, vec![2]);
    }

    #[test]
    fn barline_on_only_some_staves_is_flagged() {
        let mut page = Page::new(440, 300);
        for top in [20, 120, 220] {
            page.staff(top);
            page.barline(419, top, top + 4 * SPACE + 1);
        }
        page.barline(20, 20, 220 + 4 * SPACE + 1);
        // On two of three staves: kept, but uncertain.
        for top in [20, 120] {
            page.barline(220, top, top + 4 * SPACE + 1);
        }
        // On one staff only: not a measure boundary.
        page.barline(120, 220, 220 + 4 * SPACE + 1);
        let layout = analyze_page(&page.image);
        let measures = &layout.systems[0].measures;
        assert_eq!(measures.len(), 2);
        assert!(measures[0].uncertain && measures[1].uncertain);
    }

    #[test]
    fn start_repeat_after_the_clef_is_not_a_measure_boundary() {
        let mut page = Page::new(440, 100);
        let bottom = page.staff(20);
        // Thick + thin start-repeat 60 px (5 spaces) in, dots in the two
        // middle spaces to its right.
        page.fill(80, 20, 84, bottom);
        page.barline(88, 20, bottom);
        page.fill(95, 36, 99, 40);
        page.fill(95, 48, 99, 52);
        for x in [250, 419] {
            page.barline(x, 20, bottom);
        }
        let measures = &analyze_page(&page.image).systems[0].measures;
        assert_eq!(measures.len(), 2);
        assert!(measures[0].x0 >= 88);
    }

    /// The structure of each measure of a line whose barlines `draw` puts
    /// at x 220 (up to 20 px either side); it ends with a plain one.
    fn structures(draw: impl Fn(&mut Page, u32)) -> Vec<RawStructure> {
        let mut page = Page::new(440, 100);
        let bottom = page.staff(20);
        draw(&mut page, bottom);
        page.barline(419, 20, bottom);
        let system = analyze_page(&page.image).systems.remove(0);
        system.measures.into_iter().map(|m| m.structure).collect()
    }

    fn dots(page: &mut Page, x: u32) {
        page.fill(x, 36, x + 4, 40);
        page.fill(x, 48, x + 4, 52);
    }

    #[test]
    fn two_thin_lines_are_a_double_barline() {
        let read = structures(|page, bottom| {
            page.barline(220, 20, bottom);
            page.barline(226, 20, bottom);
        });
        let double = RawStructure {
            double_bar: true,
            ..RawStructure::default()
        };
        assert_eq!(read, [double, RawStructure::default()]);
    }

    #[test]
    fn a_thin_and_a_thick_line_are_a_final_barline() {
        let read = structures(|page, bottom| {
            page.barline(220, 20, bottom);
            page.fill(226, 20, 231, bottom);
        });
        let last = RawStructure {
            final_bar: true,
            ..RawStructure::default()
        };
        assert_eq!(read, [last, RawStructure::default()]);
    }

    #[test]
    fn dots_on_either_side_are_repeats() {
        let end = RawStructure {
            repeat_end: true,
            ..RawStructure::default()
        };
        let start = RawStructure {
            repeat_start: true,
            ..RawStructure::default()
        };
        let read = structures(|page, bottom| {
            dots(page, 211);
            page.barline(220, 20, bottom);
            page.fill(226, 20, 231, bottom);
        });
        assert_eq!(read, [end.clone(), RawStructure::default()]);
        let read = structures(|page, bottom| {
            page.fill(214, 20, 219, bottom);
            page.barline(224, 20, bottom);
            dots(page, 230);
        });
        assert_eq!(read, [RawStructure::default(), start.clone()]);
        let read = structures(|page, bottom| {
            dots(page, 205);
            page.barline(214, 20, bottom);
            page.fill(220, 20, 225, bottom);
            page.barline(230, 20, bottom);
            dots(page, 236);
        });
        assert_eq!(read, [end, start]);
    }

    #[test]
    fn a_stem_beside_a_barline_does_not_make_it_double() {
        let read = structures(|page, bottom| {
            page.barline(220, 20, bottom);
            // Too short for a barline by itself, but not by much.
            page.barline(228, 29, bottom + 8);
            page.fill(230, bottom - 2, 242, bottom + 8);
        });
        assert_eq!(read, [RawStructure::default(), RawStructure::default()]);
    }

    #[test]
    fn a_flat_beside_a_barline_does_not_make_it_double() {
        let read = structures(|page, bottom| {
            page.barline(220, 20, bottom);
            // Its stem starts over the staff and ends a space above the
            // bottom line.
            page.barline(228, 14, bottom - SPACE);
        });
        assert_eq!(read, [RawStructure::default(), RawStructure::default()]);
    }

    #[test]
    fn a_short_first_bar_before_a_start_repeat_is_kept() {
        let mut page = Page::new(440, 100);
        let bottom = page.staff(20);
        page.fill(150, 20, 154, bottom);
        page.barline(158, 20, bottom);
        dots(&mut page, 164);
        page.barline(419, 20, bottom);
        let bars = |found: &[Found]| {
            let page = analyze_page_with(&page.image, Some(found));
            page.systems[0].measures.len()
        };
        assert_eq!(bars(&[]), 1);
        assert_eq!(bars(&[head(100.0, 45.0)]), 2);
    }

    #[test]
    fn courtesy_signature_after_the_last_barline_is_not_a_measure() {
        let mut page = Page::new(440, 100);
        let bottom = page.staff(20);
        for x in [220, 395] {
            page.barline(x, 20, bottom);
        }
        let measures = &analyze_page(&page.image).systems[0].measures;
        assert_eq!(measures.len(), 2);
        assert!(measures.iter().all(|m| !m.uncertain));
    }

    fn head(x: f64, y: f64) -> Found {
        Found {
            class: "noteheadBlack".into(),
            score: 0.9,
            x0: x - 7.0,
            y0: y - 6.0,
            x1: x + 7.0,
            y1: y + 6.0,
            text: None,
        }
    }

    #[test]
    fn a_rehearsal_mark_goes_to_the_measure_after_its_barline() {
        // Two lines of two measures; marks over the barline in the middle
        // of the first, over the one at its end, and over the page's last.
        let mut page = Page::new(440, 400);
        for top in [100, 250] {
            let bottom = page.staff(top);
            for x in [20, 220, 419] {
                page.barline(x, top, bottom);
            }
        }
        let mark = |x: f64, y: f64, text: &str| Found {
            class: "rehearsalText".into(),
            score: 0.9,
            x0: x - 12.0,
            y0: y - 9.0,
            x1: x + 12.0,
            y1: y + 9.0,
            text: Some(text.into()),
        };
        let found = [
            mark(214.0, 70.0, "A"),
            mark(414.0, 70.0, "B"),
            mark(414.0, 220.0, "C"),
        ];
        let raw = analyze_page_with(&page.image, Some(&found)).to_raw_page();
        let marks: Vec<Vec<&RawMarkingKind>> = raw
            .systems
            .iter()
            .flat_map(|s| &s.staves[0].measures)
            .map(|m| m.markings.iter().map(|m| &m.kind).collect())
            .collect();
        let rehearsal = |t: &str| RawMarkingKind::Rehearsal(t.into());
        assert_eq!(
            marks,
            [
                vec![],
                vec![&rehearsal("A")],
                vec![&rehearsal("B")],
                vec![&rehearsal("C")]
            ]
        );
    }

    #[test]
    fn a_given_line_is_read_in_its_bars() {
        let mut page = Page::new(440, 300);
        page.staff(40);
        page.staff(180);
        // The first line's box drawn half a space low.
        let staves = vec![
            given_staff(&page.image, (46, 95), 20, 420),
            given_staff(&page.image, (180, 229), 20, 420),
        ];
        assert_eq!((staves[0].left, staves[0].right), (20, 420));
        let found = [
            // On the middle line, then on the third ledger line under the
            // staff, and one of the next line's.
            head(100.0, 64.5),
            head(200.0, 124.5),
            head(300.0, 145.0),
            // In a multi-bar rest.
            head(380.0, 64.5),
        ];
        let bar = |x0, x1, rest| GivenBar { x0, x1, rest };
        let bars = [
            bar(20, 150, false),
            bar(150, 350, false),
            bar(350, 420, true),
        ];
        let system = read_given(&page.image, staves, 1, &bars, Some(&found));
        assert_eq!(system.staves.len(), 1);
        let positions: Vec<Vec<i32>> = system.staves[0]
            .measures
            .iter()
            .map(|m| {
                let heads = m.events.iter().flat_map(|e| match &e.kind {
                    transcribr_sanitize::RawEventKind::Notes(heads) => heads.clone(),
                    _ => Vec::new(),
                });
                heads.map(|h| h.position).collect()
            })
            .collect();
        assert_eq!(positions, [vec![4], vec![-6], vec![]]);
    }

    #[test]
    fn any_given_line_can_be_read() {
        let mut page = Page::new(440, 100);
        page.staff(20);
        let bar = |x0, x1| GivenBar {
            x0,
            x1,
            rest: false,
        };
        for staff in [(20, 69), (0, 0), (50, 40), (90, 200), (500, 600)] {
            for bars in [
                vec![],
                vec![bar(0, 0)],
                vec![bar(300, 200), bar(5, 9000)],
                vec![bar(900, 1000)],
            ] {
                for found in [None, Some(&[head(100.0, 45.0)][..])] {
                    let staves = vec![given_staff(&page.image, staff, 0, 9000)];
                    let system = read_given(&page.image, staves, 1, &bars, found);
                    assert_eq!(system.staves[0].measures.len(), bars.len());
                }
            }
        }
    }

    #[test]
    fn a_sloping_or_faint_staff_is_followed_to_its_end() {
        // The top line of a staff from x 20 to 900, going up to the right.
        let top = |x: u32| 60 - x / 60;
        let draw = |gap: std::ops::Range<u32>, faint: std::ops::Range<u32>| {
            let mut page = Page::new(1000, 160);
            for x in (20..=900).filter(|x| !gap.contains(x)) {
                for line in 0..5 {
                    if !faint.contains(&x) || (x + 3 * line) % 5 < 2 {
                        let y = top(x) + line * SPACE;
                        page.fill(x, y, x, y + 1);
                    }
                }
            }
            page.image
        };
        let y = top(200) as f64 + 0.5;
        let staff = Staff {
            line_ys: [0.0, 1.0, 2.0, 3.0, 4.0].map(|i| y + i * SPACE as f64),
            staff_space: SPACE as f64,
            line_thickness: 2.0,
        };
        let ends = |image: &GrayImage, usual| {
            let layout = on_staff(image, staff.clone(), usual);
            (layout.left, layout.right)
        };
        let whole = draw(0..0, 0..0);
        assert!(staff_extent(&whole, &staff).1 < 600);
        for usual in [(20, 900), (0, 999), (300, 400)] {
            // Past where it is expected, a last bit under a space long
            // may be left out.
            let (left, right) = ends(&whole, usual);
            assert!((20..32).contains(&left), "{left}");
            assert!((889..=900).contains(&right), "{right}");
        }
        // A hole in it, and faint from there on.
        let (left, right) = ends(&draw(500..540, 600..901), (20, 900));
        assert!(left == 20 && (890..=900).contains(&right), "{right}");
        // Close to the dark edge of the scan.
        let mut edge = Page {
            image: draw(0..0, 0..0),
        };
        edge.fill(915, 0, 999, 159);
        let (_, right) = ends(&edge.image, (20, 999));
        assert!((889..=900).contains(&right), "{right}");
        // It ends early, with something else set apart on the same height.
        assert_eq!(ends(&draw(500..565, 0..0), (20, 900)), (20, 499));
    }

    #[test]
    fn notes_after_the_last_barline_are_a_bar() {
        let mut page = Page::new(440, 100);
        let bottom = page.staff(20);
        for x in [180, 330] {
            page.barline(x, 20, bottom);
        }
        let staff = detect_staves(&page.image).remove(0);
        let bars = |found: &[Found]| {
            let staves = vec![on_staff(&page.image, staff.clone(), (20, 420))];
            let system = find_bars(&page.image, staves, 1, Some(found));
            system.staves[0].measures.len()
        };
        assert_eq!(bars(&[head(100.0, 45.0)]), 2);
        assert_eq!(bars(&[head(100.0, 45.0), head(380.0, 45.0)]), 3);
    }

    #[test]
    fn missing_final_barline_gives_an_uncertain_last_measure() {
        let mut page = Page::new(440, 100);
        let bottom = page.staff(20);
        page.barline(220, 20, bottom);
        let measures = &analyze_page(&page.image).systems[0].measures;
        assert_eq!(measures.len(), 2);
        assert!(!measures[0].uncertain);
        assert!(measures[1].uncertain);
    }
}

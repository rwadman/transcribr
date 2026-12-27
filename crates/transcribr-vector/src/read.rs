//! A vector page's glyphs, lines and fills, read as music: staves,
//! barlines, systems and measures, and in each measure the clef, key and
//! time, noteheads (with stems, beams, flags, dots, accidentals and
//! ties), rests and tuplet numbers. Glyphs are SMuFL code points, so
//! what each one is is known; only where it belongs is worked out here.

use transcribr_ir::Mark;
use transcribr_omr::lyrics::{printed_rows, syllables, Piece, Row};
use transcribr_omr::{
    metronome_note, text_markings, Barline, Dynamic, Hairpin, HeadKind, HeaderLine, HeaderReading,
    MeasureBox, MultiRest, PageLayout, Rest, RestKind, Staff, StaffLayout, StaffLook, Stem,
    SystemLayout, TupletNumber, OVER_BARLINE,
};
use transcribr_sanitize::{AfterSyllable, RawClef, RawMarkingKind};

use crate::extract::{Fill, Glyph, Line, VectorPage};
use crate::marks::{note_marks, staff_of};

type Head = transcribr_omr::Head;

pub(crate) use transcribr_omr::is_music;

/// What a SMuFL glyph is, for the ones read here.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sym {
    /// A notehead: its kind, a slash, an x.
    Head(HeadKind, bool, bool),
    Rest(RestKind),
    Clef(RawClef),
    /// Flat (-1), natural (0), sharp (1), double sharp (2), double flat
    /// (-2).
    Accidental(i8),
    TimeDigit(u32),
    CommonTime,
    CutTime,
    Flag(u8),
    Dot,
    TupletDigit(u8),
    RepeatDot,
    MultiRestBar,
    /// A simile sign repeating this many measures.
    MeasureRepeat(u8),
}

fn sym(ch: char) -> Option<Sym> {
    use HeadKind::*;
    Some(match ch as u32 {
        // Whole and double whole (no stem: whole), half, black; the
        // same as x noteheads (drums).
        0xE0A0 | 0xE0A2 => Sym::Head(Hollow, false, false),
        0xE0A3 => Sym::Head(Hollow, false, false),
        0xE0A4 => Sym::Head(Filled, false, false),
        // x noteheads: whole, half, black; circled x.
        0xE0A6..=0xE0A8 => Sym::Head(Hollow, false, true),
        0xE0A9 | 0xE0B3 | 0xE0B4 => Sym::Head(Filled, false, true),
        // Slashes (rhythm only).
        0xE100 | 0xE101 => Sym::Head(Slash, true, false),
        0xE102 | 0xE103 => Sym::Head(Hollow, true, false),
        0xE4E2 | 0xE4E3 => Sym::Rest(RestKind::Whole),
        0xE4E4 => Sym::Rest(RestKind::Half),
        0xE4E5 => Sym::Rest(RestKind::Quarter),
        0xE4E6 => Sym::Rest(RestKind::Eighth),
        0xE4E7 => Sym::Rest(RestKind::Sixteenth),
        0xE4E8..=0xE4EA => Sym::Rest(RestKind::ThirtySecond),
        0xE4EE..=0xE4F1 => Sym::MultiRestBar,
        0xE050 => Sym::Clef(RawClef::Treble),
        0xE052 => Sym::Clef(RawClef::Treble8vb),
        0xE062 => Sym::Clef(RawClef::Bass),
        0xE064 => Sym::Clef(RawClef::Bass8vb),
        0xE069 | 0xE06A => Sym::Clef(RawClef::Percussion),
        0xE260 => Sym::Accidental(-1),
        0xE261 => Sym::Accidental(0),
        0xE262 => Sym::Accidental(1),
        0xE263 => Sym::Accidental(2),
        0xE264 => Sym::Accidental(-2),
        c @ 0xE080..=0xE089 => Sym::TimeDigit(c - 0xE080),
        0xE08A => Sym::CommonTime,
        0xE08B => Sym::CutTime,
        c @ 0xE240..=0xE249 => Sym::Flag(((c - 0xE240) / 2 + 1) as u8),
        0xE1E7 => Sym::Dot,
        c @ 0xE880..=0xE889 => Sym::TupletDigit((c - 0xE880) as u8),
        0xE044 => Sym::RepeatDot,
        0xE500 => Sym::MeasureRepeat(1),
        0xE501 => Sym::MeasureRepeat(2),
        0xE502 => Sym::MeasureRepeat(4),
        _ => return None,
    })
}

struct G<'a> {
    g: &'a Glyph,
    sym: Sym,
}

impl G<'_> {
    fn width(&self, sp: f64) -> f64 {
        self.g.width.filter(|w| *w > 0.0).unwrap_or(1.18 * sp)
    }

    fn center_x(&self, sp: f64) -> f64 {
        self.g.x + self.width(sp) / 2.0
    }
}

/// The page read as music, or `None` if it draws no SMuFL music glyphs
/// or no staves.
pub fn read_page(page: &VectorPage) -> Option<PageLayout> {
    let music: Vec<&Glyph> = page.glyphs.iter().filter(|g| is_music(g.ch)).collect();
    if music.is_empty() {
        return None;
    }
    // A SMuFL font's em is the height of the staff: four spaces. Small
    // (cue, grace) glyphs are set smaller, so take the commonest size.
    let em = commonest(music.iter().map(|g| g.size))?;
    let sp = em / 4.0;
    let glyphs: Vec<G> = music
        .iter()
        .filter_map(|g| sym(g.ch).map(|sym| G { g, sym }))
        .collect();

    let staves = find_staves(&page.lines, sp);
    if staves.is_empty() {
        return None;
    }
    let heads: Vec<&G> = glyphs
        .iter()
        .filter(|g| matches!(g.sym, Sym::Head(..)) && g.g.size > 0.55 * em)
        .collect();
    let verticals: Vec<&Line> = page.lines.iter().filter(|l| l.is_vertical()).collect();
    let is_stem_of_a_head = |l: &Line| {
        heads.iter().any(|h| {
            let (x0, x1) = (h.g.x, h.g.x + h.width(sp));
            let near_edge = (l.x0 - x0).abs() < 0.3 * sp || (l.x0 - x1).abs() < 0.3 * sp;
            near_edge && h.g.y >= l.top() - 0.6 * sp && h.g.y <= l.bottom() + 0.6 * sp
        })
    };

    let mut layouts: Vec<StaffLayout> = staves
        .into_iter()
        .map(|(staff, left, right)| {
            let (top, bottom) = (staff.top(), staff.bottom());
            let mut xs: Vec<(f64, f64)> = verticals
                .iter()
                .filter(|l| l.x0 >= left - 1.0 && l.x0 <= right + 1.0)
                .filter(|l| l.top() <= top + 0.25 * sp && l.bottom() >= bottom - 0.25 * sp)
                .filter(|l| !is_stem_of_a_head(l))
                .map(|l| (l.x0 - l.width / 2.0, l.x0 + l.width / 2.0))
                .collect();
            xs.sort_by(|a, b| a.0.total_cmp(&b.0));
            // Double, final and repeat barlines are two lines close
            // together: one barline.
            let mut merged: Vec<(f64, f64)> = Vec::new();
            for (a, b) in xs {
                match merged.last_mut() {
                    Some(last) if a - last.1 < 1.2 * sp => last.1 = last.1.max(b),
                    _ => merged.push((a, b)),
                }
            }
            let barlines = merged
                .into_iter()
                // The line that starts a system isn't a measure boundary.
                .filter(|&(a, _)| a > left + 0.5 * sp)
                .map(|(a, b)| Barline {
                    x0: a.floor().max(0.0) as u32,
                    x1: b.ceil() as u32,
                    repeat_start: glyphs.iter().any(|g| {
                        g.sym == Sym::RepeatDot
                            && g.g.x > b
                            && g.g.x < b + 1.5 * sp
                            && g.g.y > top
                            && g.g.y < bottom
                    }),
                    // The rest is read with the measures' structure.
                    ..Barline::default()
                })
                .collect();
            StaffLayout {
                staff,
                left: left.max(0.0) as u32,
                right: right as u32,
                barlines,
            }
        })
        .collect();
    layouts.sort_by(|a, b| a.staff.top().total_cmp(&b.staff.top()));

    // Staves joined by a line running from one to the next (the
    // system's start line, barlines through the gap) are one system.
    let mut systems: Vec<Vec<usize>> = Vec::new();
    for i in 0..layouts.len() {
        let joined = i > 0 && {
            let (a, b) = (&layouts[i - 1].staff, &layouts[i].staff);
            verticals
                .iter()
                .any(|l| l.top() <= a.bottom() + 0.5 && l.bottom() >= b.top() - 0.5)
        };
        match (joined, systems.last_mut()) {
            (true, Some(system)) => system.push(i),
            _ => systems.push(vec![i]),
        }
    }

    let sung = lyric_rows(page, &layouts, &heads, sp);
    // Lyrics are no other text, nor their numbers tuplets.
    let spoken = without_lyrics(page, &sung);
    let mut systems: Vec<SystemLayout> = systems
        .into_iter()
        .map(|staves| {
            let measures = measures(&layouts, &staves, &glyphs, &spoken, sp, em);
            let lyrics = staves
                .iter()
                .map(|&k| {
                    let right = layouts[k].right as f64;
                    let between = |from: f64, to: f64, row: &Row| line_after(page, from, to, row);
                    syllables(&sung[k], right, &between)
                })
                .collect();
            SystemLayout {
                staves,
                measures,
                parts: Vec::new(),
                looks: Vec::new(),
                lyrics,
            }
        })
        .collect();
    let looks: Vec<Vec<StaffLook>> = systems
        .iter()
        .map(|system| {
            system
                .staves
                .iter()
                .enumerate()
                .map(|(k, &i)| {
                    let staff = &layouts[i];
                    let (top, bottom) = (staff.staff.top(), staff.staff.bottom());
                    // The name beside the staff; for staves under one
                    // brace (a piano's), the name beside the brace,
                    // between them.
                    let middle = staff.staff.line_ys[2];
                    let (from, to) = page
                        .glyphs
                        .iter()
                        .filter(|g| g.ch == '\u{E000}')
                        .map(|g| (g.y - g.size, g.y))
                        .find(|&(a, b)| middle > a - 0.5 * sp && middle < b + 0.5 * sp)
                        .map_or((top - 1.5 * sp, bottom + 1.5 * sp), |(a, b)| {
                            (a - sp, b + sp)
                        });
                    let mut label: Vec<&Glyph> = page
                        .glyphs
                        .iter()
                        .filter(|g| !is_music(g.ch))
                        .filter(|g| g.x < staff.left as f64 - 0.3 * sp)
                        .filter(|g| g.y > from && g.y < to)
                        .collect();
                    label.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
                    let first = system.measures.first().and_then(|m| m.signatures.get(k));
                    let heads = || {
                        system
                            .measures
                            .iter()
                            .flat_map(|m| m.heads.get(k))
                            .flatten()
                    };
                    let staff_em = 4.0 * staff.staff.staff_space;
                    let small = glyphs.iter().any(|g| {
                        matches!(g.sym, Sym::Head(..))
                            && g.g.size <= 0.85 * staff_em
                            && g.g.y > top - 4.0 * sp
                            && g.g.y < bottom + 4.0 * sp
                            && g.g.x >= staff.left as f64
                            && g.g.x <= staff.right as f64
                    });
                    StaffLook {
                        label: label_text(&label),
                        clef: first.and_then(|s| s.clef),
                        key: first.and_then(|s| s.key),
                        slashes: heads().any(|h| h.kind == HeadKind::Slash),
                        cue_only: small && heads().next().is_none(),
                    }
                })
                .collect()
        })
        .collect();
    for (system, looks) in systems.iter_mut().zip(looks) {
        system.looks = looks;
    }
    let top = layouts
        .iter()
        .map(|l| l.staff.top())
        .fold(f64::INFINITY, f64::min);
    let mut layout = PageLayout {
        staves: layouts,
        systems,
        header: header(page, top),
        heading: Default::default(),
    };
    layout.carry_marks_to_next_line();
    Some(layout)
}

/// The rows of lyrics under each staff.
fn lyric_rows(page: &VectorPage, layouts: &[StaffLayout], heads: &[&G], sp: f64) -> Vec<Vec<Row>> {
    // Rehearsal marks can be in line with the lyrics.
    let framed = frames(page, sp);
    let in_frame = |g: &Glyph| {
        let boxed = |b: &(f64, f64, f64, f64)| b.0 < g.x && g.x < b.1 && b.2 < g.y && g.y < b.3;
        framed.iter().any(boxed)
    };
    // Syllables can be so near each other that only what is drawn right
    // after the last letter, in both place and time, goes on with it.
    let mut pieces: Vec<Piece> = Vec::new();
    let mut last = None;
    for (at, g) in page.glyphs.iter().enumerate() {
        let elision = is_elision(g.ch);
        if (is_music(g.ch) && !elision) || g.size <= 0.8 * sp || in_frame(g) {
            continue;
        }
        let end = g.x + g.width.unwrap_or(0.5 * g.size);
        let space = elision || g.ch.is_whitespace();
        let ch = if space { ' ' } else { g.ch };
        let follows = last.is_some_and(|l| l + 1 == at);
        last = Some(at);
        let goes_on = |p: &&mut Piece| {
            let gap = g.x - p.x1;
            (p.y - g.y).abs() < 0.05 * g.size
                && gap < 0.06 * g.size
                && gap > -0.25 * g.size
                && (elision || (p.size - g.size).abs() < 0.05 * g.size)
        };
        match pieces.last_mut().filter(|_| follows).filter(goes_on) {
            Some(p) => {
                p.x1 = p.x1.max(end);
                p.text.push(ch);
            }
            None if !space => pieces.push(Piece {
                x0: g.x,
                x1: end,
                y: g.y,
                size: g.size,
                text: ch.to_string(),
            }),
            None => {}
        }
    }
    for p in &mut pieces {
        for (joined, letters) in [
            ("ﬁ", "fi"),
            ("ﬂ", "fl"),
            ("ﬀ", "ff"),
            ("ﬃ", "ffi"),
            ("ﬄ", "ffl"),
        ] {
            p.text = p.text.replace(joined, letters);
        }
    }
    let mut columns: Vec<Vec<f64>> = vec![Vec::new(); layouts.len()];
    for h in heads {
        let away = |s: &StaffLayout| {
            let (top, bottom) = (s.staff.top(), s.staff.bottom());
            (top - h.g.y).max(h.g.y - bottom).max(0.0)
        };
        let nearest =
            (0..layouts.len()).min_by(|&a, &b| away(&layouts[a]).total_cmp(&away(&layouts[b])));
        if let Some(k) = nearest {
            columns[k].push(h.center_x(sp));
        }
    }
    printed_rows(layouts, pieces, &columns)
}

/// The sign that joins two words sung on one note.
fn is_elision(ch: char) -> bool {
    matches!(ch, '\u{E550}'..='\u{E552}' | '\u{203F}')
}

/// The page without the letters of the lyrics in `rows`.
fn without_lyrics(page: &VectorPage, rows: &[Vec<Row>]) -> VectorPage {
    let mut page = page.clone();
    let pieces: Vec<&Piece> = rows.iter().flatten().flat_map(|r| &r.pieces).collect();
    page.glyphs.retain(|g| {
        is_music(g.ch)
            || !pieces
                .iter()
                .any(|p| (p.y - g.y).abs() < 0.05 * p.size && g.x >= p.x0 - 0.01 && g.x < p.x1)
    });
    page
}

/// The hyphen or line drawn in the columns `from..to` at a row of lyrics.
fn line_after(page: &VectorPage, from: f64, to: f64, row: &Row) -> AfterSyllable {
    let size = row.pieces.first().map_or(0.0, |p| p.size);
    let here = page.lines.iter().filter(|l| {
        l.is_horizontal()
            && l.left() > from - 0.2 * size
            && l.left() < to
            && l.y0 > row.y - 0.5 * size
            && l.y0 < row.y + 0.2 * size
    });
    // A hyphen is as high as the middle of a letter, a line under them.
    match here.min_by(|a, b| a.left().total_cmp(&b.left())) {
        Some(l) if l.y0 < row.y - 0.1 * size => AfterSyllable::Hyphen,
        Some(_) => AfterSyllable::Extender,
        None => AfterSyllable::Space,
    }
}

/// The name that `glyphs` spell, in order: its lines and words with a
/// space between them, also where none is drawn.
fn label_text(glyphs: &[&Glyph]) -> String {
    let mut text = String::new();
    let mut last: Option<&Glyph> = None;
    for g in glyphs {
        let apart = last.is_some_and(|l| {
            let end = l.x + l.width.unwrap_or(0.5 * l.size);
            (g.y - l.y).abs() > 0.3 * g.size || g.x - end > 0.15 * g.size
        });
        if (apart || g.ch.is_whitespace()) && !text.is_empty() && !text.ends_with(' ') {
            text.push(' ');
        }
        if !g.ch.is_whitespace() {
            text.push(g.ch);
        }
        last = Some(g);
    }
    text.trim_end().to_string()
}

/// The lines of text on the page above `top`, the first staff's.
fn header(page: &VectorPage, top: f64) -> Vec<HeaderLine> {
    let mut glyphs: Vec<&Glyph> = page.glyphs.iter().filter(|g| g.y < top).collect();
    glyphs.sort_by(|a, b| a.x.total_cmp(&b.x));
    // Each line with its baseline and size.
    let mut lines: Vec<(HeaderLine, f64, f64)> = Vec::new();
    for g in glyphs {
        let right = g.x + g.width.unwrap_or(0.5 * g.size);
        let line = lines.iter_mut().rev().find(|(l, y, size)| {
            (y - g.y).abs() < 0.1 * size
                && (g.size / size - 1.0).abs() < 0.1
                && g.x - l.x1 < 0.8 * size
        });
        match line {
            Some((line, _, size)) => {
                // A space that isn't drawn.
                if g.x - line.x1 > 0.2 * *size && !line.text.ends_with(' ') {
                    line.text.push(' ');
                }
                line.text.push(g.ch);
                line.x1 = line.x1.max(right);
            }
            None if g.ch.is_whitespace() => {}
            None => lines.push((
                HeaderLine {
                    text: g.ch.to_string(),
                    x0: g.x,
                    y0: g.y - 0.8 * g.size,
                    x1: right,
                    y1: g.y + 0.25 * g.size,
                },
                g.y,
                g.size,
            )),
        }
    }
    lines.into_iter().map(|(line, ..)| line).collect()
}

fn commonest(values: impl Iterator<Item = f64>) -> Option<f64> {
    let mut counts: Vec<(i64, usize)> = Vec::new();
    for v in values {
        let key = (v * 10.0).round() as i64;
        match counts.iter_mut().find(|(k, _)| *k == key) {
            Some(c) => c.1 += 1,
            None => counts.push((key, 1)),
        }
    }
    counts
        .into_iter()
        .max_by_key(|&(k, n)| (n, k))
        .map(|(k, _)| k as f64 / 10.0)
}

/// Five long, thin horizontal lines a staff space apart: a staff, with
/// its left and right ends.
fn find_staves(lines: &[Line], sp: f64) -> Vec<(Staff, f64, f64)> {
    // Rows: horizontal lines at one height, joined where they meet.
    // Ledger lines are short (and a run of them must not join into a
    // row).
    let mut rows: Vec<(f64, f64, f64, f64)> = Vec::new(); // y, x0, x1, width
    let mut horizontal: Vec<&Line> = lines
        .iter()
        .filter(|l| l.is_horizontal() && l.width < 0.3 * sp && l.right() - l.left() >= 3.0 * sp)
        .collect();
    horizontal.sort_by(|a, b| a.y0.total_cmp(&b.y0).then(a.left().total_cmp(&b.left())));
    for l in horizontal {
        match rows.iter_mut().find(|r| {
            (r.0 - l.y0).abs() < 0.3 && l.left() <= r.2 + 0.5 * sp && l.right() >= r.1 - 0.5 * sp
        }) {
            Some(r) if (r.3 - l.width).abs() < 0.1 * r.3.max(l.width) => {
                r.1 = r.1.min(l.left());
                r.2 = r.2.max(l.right());
            }
            Some(_) => {}
            None => rows.push((l.y0, l.left(), l.right(), l.width)),
        }
    }
    rows.retain(|r| r.2 - r.1 >= 4.0 * sp);
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut used = vec![false; rows.len()];
    let mut staves = Vec::new();
    for start in 0..rows.len() {
        if used[start] {
            continue;
        }
        let mut chain = vec![start];
        // A staff may be smaller than the page's usual one (a cue
        // part), but its lines are evenly spaced.
        let mut gap: Option<f64> = None;
        while chain.len() < 5 {
            let last = rows[*chain.last().unwrap()];
            let next = (0..rows.len()).find(|&j| {
                let r = rows[j];
                let d = r.0 - last.0;
                let spaced = match gap {
                    Some(g) => (d - g).abs() < 0.1 * g,
                    None => d > 0.5 * sp && d < 1.3 * sp,
                };
                !used[j]
                    && (r.3 - last.3).abs() < 0.1 * r.3.max(last.3)
                    && spaced
                    && r.1.max(last.1) < r.2.min(last.2)
            });
            match next {
                Some(j) => {
                    gap.get_or_insert(rows[j].0 - last.0);
                    chain.push(j);
                }
                None => break,
            }
        }
        if chain.len() < 5 {
            continue;
        }
        for &j in &chain {
            used[j] = true;
        }
        let ys: Vec<f64> = chain.iter().map(|&j| rows[j].0).collect();
        let left = chain
            .iter()
            .map(|&j| rows[j].1)
            .fold(f64::INFINITY, f64::min);
        let right = chain
            .iter()
            .map(|&j| rows[j].2)
            .fold(f64::NEG_INFINITY, f64::max);
        staves.push((
            Staff {
                line_ys: [ys[0], ys[1], ys[2], ys[3], ys[4]],
                staff_space: (ys[4] - ys[0]) / 4.0,
                line_thickness: rows[chain[0]].3,
            },
            left,
            right,
        ));
    }
    staves
}

/// The measures of a system: between its first staff's barlines.
fn measures(
    layouts: &[StaffLayout],
    staves: &[usize],
    glyphs: &[G],
    page: &VectorPage,
    sp: f64,
    _em: f64,
) -> Vec<MeasureBox> {
    let first = &layouts[staves[0]];
    let mut bounds: Vec<(u32, u32, bool)> = Vec::new();
    let mut start = first.left;
    for bar in &first.barlines {
        if bar.x0 as f64 - start as f64 >= sp {
            let on_all = staves.iter().all(|&s| {
                layouts[s]
                    .barlines
                    .iter()
                    .any(|b| (b.center() - bar.center()).abs() < sp)
            });
            bounds.push((start, bar.x0, !on_all));
        }
        start = bar.x1;
    }
    // A system can start with clef and key, then a start-repeat barline:
    // that's no measure, but the start of the next one.
    let top = layouts[staves[0]].staff.top() - 6.0 * sp;
    let bottom = layouts[*staves.last().unwrap()].staff.bottom() + 6.0 * sp;
    let has_music = |a: f64, b: f64| {
        glyphs.iter().any(|g| {
            matches!(g.sym, Sym::Head(..) | Sym::Rest(_) | Sym::MultiRestBar)
                && g.g.x >= a
                && g.g.x < b
                && g.g.y > top
                && g.g.y < bottom
        }) || page.lines.iter().any(|l| {
            l.is_horizontal()
                && l.width >= 0.4 * sp
                && l.left() >= a
                && l.right() <= b
                && l.y0 > top
                && l.y0 < bottom
        })
    };
    if bounds.len() > 1 && !has_music(bounds[0].0 as f64, bounds[0].1 as f64) {
        let first = bounds.remove(0);
        bounds[0].0 = first.0;
    }
    // Music after the last barline, with no closing barline.
    if (first.right as f64) - (start as f64) > 4.0 * sp {
        let tail_has_music = glyphs.iter().any(|g| {
            matches!(g.sym, Sym::Head(..) | Sym::Rest(_))
                && g.g.x > start as f64
                && g.g.x < first.right as f64
                && g.g.y > first.staff.top() - 4.0 * sp
                && g.g.y < first.staff.bottom() + 4.0 * sp
        });
        if tail_has_music {
            bounds.push((start, first.right, true));
        }
    }

    // Each staff's band: halfway to its neighbours, or six spaces out.
    let band = |k: usize| {
        let staff = &layouts[staves[k]].staff;
        let above = k
            .checked_sub(1)
            .map(|j| (layouts[staves[j]].staff.bottom() + staff.top()) / 2.0)
            .unwrap_or(staff.top() - 6.0 * sp);
        let below = staves
            .get(k + 1)
            .map(|&j| (staff.bottom() + layouts[j].staff.top()) / 2.0)
            .unwrap_or(staff.bottom() + 6.0 * sp);
        (above, below)
    };

    // Every notehead's left edge and height: where glissandos go.
    let all_heads: Vec<(f64, f64)> = glyphs
        .iter()
        .filter(|g| matches!(g.sym, Sym::Head(..)))
        .map(|g| (g.g.x, g.g.y))
        .collect();
    // Dynamics, hairpins, rehearsal and tempo marks and text around each
    // staff, read across the whole system.
    let markings: Vec<Vec<(f64, transcribr_sanitize::RawMarkingKind, bool)>> = (0..staves.len())
        .map(|k| {
            let layout = &layouts[staves[k]];
            let (above, below) = band(k);
            // Over a system, tempo marks and titles of sections sit high.
            let above = if k == 0 {
                layout.staff.top() - MARK_REACH * sp
            } else {
                above
            };
            // Text over the staff, but not in the third of the gap next
            // to the staff above (the previous system's lyrics, say).
            let top = layout.staff.top();
            let previous = layouts
                .iter()
                .map(|l| l.staff.bottom())
                .filter(|&b| b < top)
                .fold(f64::NEG_INFINITY, f64::max);
            // A framed rehearsal mark over a system is that system's
            // however near the one above it is.
            let frames_above = if k == 0 { above.max(previous) } else { above };
            let above = if previous.is_finite() {
                above.max(previous + (top - previous) * 0.35)
            } else {
                above
            };
            // Under it, only the part of the gap next to it: what's
            // nearer the staff below belongs to that one.
            let bottom = layout.staff.bottom();
            let next = layouts
                .iter()
                .map(|l| l.staff.top())
                .filter(|&t| t > bottom)
                .fold(f64::INFINITY, f64::min);
            let text_below = if next.is_finite() {
                below.min(bottom + (next - bottom) * 0.35)
            } else {
                below
            };
            // And frames under a system's last staff are the next one's, as
            // far up as that one looks for them.
            let frames_below = if k + 1 == staves.len() {
                next - MARK_REACH * sp
            } else {
                f64::INFINITY
            };
            let text = TextBand {
                above,
                below: text_below,
                frames_above,
                frames_below,
            };
            staff_markings(page, layout, above, below, &text)
        })
        .collect();
    // Chord symbols over each staff, read across the whole system.
    let words: Vec<Vec<(f64, f64, String)>> = (0..staves.len())
        .map(|k| {
            let layout = &layouts[staves[k]];
            chord_words(
                page,
                &layout.staff,
                band(k).0,
                layout.left as f64,
                layout.right as f64 + 1.0,
            )
        })
        .collect();
    // A rehearsal mark is for the start of one measure: placed below.
    let is_rehearsal = |kind: &transcribr_sanitize::RawMarkingKind| {
        matches!(kind, transcribr_sanitize::RawMarkingKind::Rehearsal(_))
    };
    let mut measures: Vec<MeasureBox> = bounds
        .into_iter()
        .map(|(x0, x1, uncertain)| {
            let mut m = MeasureBox {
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
                structure: Default::default(),
                markings: Vec::new(),
            };
            m.markings = markings
                .iter()
                .map(|staff| {
                    staff
                        .iter()
                        .filter(|(x, kind, _)| {
                            !is_rehearsal(kind) && *x >= x0 as f64 - 1.0 && *x < x1 as f64 + 1.0
                        })
                        .cloned()
                        .collect()
                })
                .collect();
            for k in 0..staves.len() {
                let staff = &layouts[staves[k]].staff;
                let (above, below) = band(k);
                let inside =
                    |x: f64, y: f64| x >= x0 as f64 && x < x1 as f64 && y >= above && y < below;
                let here: Vec<&G> = glyphs
                    .iter()
                    .filter(|g| inside(g.g.x + 0.1 * sp, g.g.y))
                    .collect();
                // A staff can be set smaller than the rest (a cue part):
                // its glyphs are measured against its own size.
                let staff_measure = StaffMeasure {
                    staff,
                    sp: staff.staff_space,
                    em: 4.0 * staff.staff_space,
                    x0: x0 as f64,
                    x1: x1 as f64,
                    above,
                    below,
                    glyphs: here,
                    page,
                };
                let (signature, heads, rests, marks, multi) = staff_measure.read();
                m.signatures.push(signature);
                m.heads.push(heads);
                m.rests.push(rests);
                m.tuplet_marks.push(marks);
                m.repeats.push(staff_measure.repeat());
                m.chords.push(
                    words[k]
                        .iter()
                        .filter(|w| w.1 >= x0 as f64 && w.1 < x1 as f64)
                        .map(|w| (w.0, w.2.clone()))
                        .collect(),
                );
                if k == 0 {
                    m.multi_rest = multi;
                }
            }
            for (k, &staff) in staves.iter().enumerate() {
                let mine = |mark: Mark, x: f64, y: f64| {
                    if x < x0 as f64 || x >= x1 as f64 {
                        return false;
                    }
                    let inside = |k: &usize| {
                        let (above, below) = band(*k);
                        y >= above && y < below
                    };
                    let banded = (0..staves.len()).find(inside);
                    let of =
                        banded.map(|b| staff_of(mark, x, y, &m.heads, &m.rests, sp).unwrap_or(b));
                    of == Some(k)
                };
                let read = note_marks(
                    page,
                    &m.heads[k],
                    &all_heads,
                    &mine,
                    layouts[staff].right as f64,
                    layouts[staff].staff.staff_space,
                );
                m.note_marks.push(read);
            }
            if m.multi_rest.is_some() {
                m.heads.iter_mut().for_each(Vec::clear);
                m.rests.iter_mut().for_each(Vec::clear);
            }
            m
        })
        .collect();
    // "gliss." over a glissando's line says no more than the line does. The
    // line can come from the measure before.
    for k in 0..staves.len() {
        let mut from_before = false;
        for m in &mut measures {
            let here = m.note_marks[k].iter().any(|n| n.mark.is_glissando());
            if here || from_before {
                m.markings[k].retain(|(_, kind, _)| {
                    !matches!(kind, RawMarkingKind::Words(w) if w.trim().trim_end_matches('.').eq_ignore_ascii_case("gliss"))
                });
            }
            from_before = here;
        }
    }
    // A rehearsal mark printed over a barline marks the measure after it;
    // over the line's last one, it is left there for the next line
    // ([`PageLayout::carry_marks_to_next_line`]).
    for (k, staff) in markings.iter().enumerate() {
        for (x, kind, under) in staff.iter().filter(|(_, kind, _)| is_rehearsal(kind)) {
            let marked = measures
                .iter()
                .position(|m| !m.is_before_mark(*x, sp))
                .unwrap_or(measures.len().saturating_sub(1));
            if let Some(m) = measures.get_mut(marked) {
                m.markings[k].push((x.max(m.x0 as f64), kind.clone(), *under));
            }
        }
    }
    read_structure(&mut measures, &first.staff, glyphs, page, sp);

    // A sign repeating n > 1 bars sits on the middle barline of the n
    // bars it fills (the right barline of the bar it was found in): each
    // of them repeats the bar n before it.
    for k in 0..staves.len() {
        let signs: Vec<(usize, u8)> = measures
            .iter()
            .enumerate()
            .filter_map(|(i, m)| m.repeats.get(k).filter(|&&n| n > 1).map(|&n| (i, n)))
            .collect();
        for (i, n) in signs {
            let first = (i + 1).saturating_sub(n as usize / 2);
            for m in measures.iter_mut().skip(first).take(n as usize) {
                if let Some(r) = m.repeats.get_mut(k) {
                    *r = n;
                }
            }
        }
    }
    measures
}

struct StaffMeasure<'a, 'g> {
    staff: &'a Staff,
    sp: f64,
    em: f64,
    x0: f64,
    x1: f64,
    above: f64,
    below: f64,
    glyphs: Vec<&'a G<'g>>,
    page: &'a VectorPage,
}

type Read = (
    HeaderReading,
    Vec<Head>,
    Vec<Rest>,
    Vec<TupletNumber>,
    Option<MultiRest>,
);

impl StaffMeasure<'_, '_> {
    fn position(&self, y: f64) -> i32 {
        ((self.staff.line_ys[4] - y) / (self.sp / 2.0)).round() as i32
    }

    fn read(&self) -> Read {
        let sp = self.sp;
        let normal = |g: &G| g.g.size > 0.85 * self.em;
        let first_event = self
            .glyphs
            .iter()
            .filter(|g| normal(g))
            .filter(|g| matches!(g.sym, Sym::Head(..) | Sym::Rest(_)))
            .map(|g| g.g.x)
            .fold(self.x1, f64::min);

        // Small notes are cues (another part's rhythm, as a voice of
        // their own), unless one comes just before a normal note with
        // nothing at its own beat: a grace note, which takes no time.
        let small = |g: &G| !normal(g) && g.g.size > 0.5 * self.em;
        let events: Vec<f64> = self
            .glyphs
            .iter()
            .filter(|g| normal(g) && matches!(g.sym, Sym::Head(..) | Sym::Rest(_)))
            .map(|g| g.center_x(sp))
            .collect();
        let grace = |g: &G| {
            let x = g.center_x(sp);
            !events.iter().any(|&e| (e - x).abs() < 0.8 * sp)
                && events.iter().any(|&e| e > x && e - x < 2.5 * sp)
        };
        // A small note in parentheses is an ornament's auxiliary note (a
        // trill's), not one played in its own time.
        let parenthesized = |g: &G| {
            let (left, right, y) = (g.g.x, g.g.x + g.width(sp), g.g.y);
            let bracket = |side: f64| {
                self.page.fills.iter().any(|f| {
                    let b = f.bounds;
                    f.curved
                        && b.width() < 0.3 * sp
                        && b.height() > 0.6 * sp
                        && b.height() < 2.5 * sp
                        && b.y0 < y
                        && b.y1 > y
                        && (b.center().x - side).abs() < 0.6 * sp
                })
            };
            bracket(left) && bracket(right)
        };
        let kept = |g: &G| normal(g) || (small(g) && !grace(g) && !parenthesized(g));

        // The heads, before the header, so an accidental in front of the
        // first note isn't read as a key signature.
        let mut heads: Vec<Head> = Vec::new();
        for g in self.glyphs.iter().filter(|g| kept(g)) {
            let Sym::Head(kind, slash, cross) = g.sym else {
                continue;
            };
            let (left, right) = (g.g.x, g.g.x + g.width(sp));
            let stem = self.stem(left, right, g.g.y);
            let kind = match (kind, slash, stem.is_some()) {
                (HeadKind::Slash, _, _) => HeadKind::Slash,
                (HeadKind::Hollow, _, _) => HeadKind::Hollow,
                (k, _, _) => k,
            };
            let beams = stem.map_or(0, |s| self.beams(s, g.g.y));
            heads.push(Head {
                x: (left + right) / 2.0,
                y: g.g.y,
                position: self.position(g.g.y),
                kind,
                stem,
                beams,
                maybe_beams: None,
                dotted: self.dotted(right, g.g.y),
                accidental: None,
                tied: false,
                small: !normal(g),
                cross,
            });
            let last = heads.last_mut().unwrap();
            last.tied = self.tied(last, right);
        }

        // Accidentals: each to the nearest head at its position to its
        // right.
        let mut used = vec![false; self.glyphs.len()];
        for (i, g) in self.glyphs.iter().enumerate() {
            let Sym::Accidental(alter) = g.sym else {
                continue;
            };
            let position = self.position(g.g.y);
            let target = heads
                .iter_mut()
                .filter(|h| h.position == position && h.accidental.is_none())
                .filter(|h| h.x > g.g.x && h.x - g.g.x < 4.0 * sp)
                .min_by(|a, b| a.x.total_cmp(&b.x));
            if let Some(h) = target {
                h.accidental = Some(alter);
                used[i] = true;
            }
        }

        // Header: clef, key and time before the first note or rest.
        let mut header = HeaderReading {
            clef: None,
            key: None,
            time: None,
            content_start: self.x0 as u32,
        };
        let mut sharps = 0i8;
        let mut flats = 0i8;
        let mut naturals = 0;
        let mut top_digits: Vec<(f64, u32)> = Vec::new();
        let mut bottom_digits: Vec<(f64, u32)> = Vec::new();
        let mut end = self.x0;
        for (i, g) in self.glyphs.iter().enumerate() {
            if g.g.x >= first_event || !normal(g) {
                continue;
            }
            let inside_staff = g.g.y > self.staff.top() - sp && g.g.y < self.staff.bottom() + sp;
            match g.sym {
                Sym::Clef(c) => header.clef = Some(c),
                Sym::Accidental(a) if !used[i] && inside_staff => match a {
                    1 => sharps += 1,
                    -1 => flats += 1,
                    _ => naturals += 1,
                },
                Sym::TimeDigit(d) if inside_staff => {
                    if g.g.y < self.staff.line_ys[2] {
                        top_digits.push((g.g.x, d));
                    } else {
                        bottom_digits.push((g.g.x, d));
                    }
                }
                Sym::CommonTime if inside_staff => header.time = Some((4, 4)),
                Sym::CutTime if inside_staff => header.time = Some((2, 2)),
                _ => continue,
            }
            end = end.max(g.g.x + g.width(sp));
        }
        if sharps > 0 || flats > 0 {
            header.key = Some(if sharps > 0 { sharps } else { -flats });
        } else if header.clef.is_some() || naturals > 0 {
            header.key = Some(0);
        }
        let number = |digits: &mut Vec<(f64, u32)>| {
            digits.sort_by(|a, b| a.0.total_cmp(&b.0));
            (!digits.is_empty()).then(|| digits.iter().fold(0, |n, d| n * 10 + d.1))
        };
        if let (Some(beats), Some(unit)) = (number(&mut top_digits), number(&mut bottom_digits)) {
            header.time = Some((beats, unit));
        }
        header.content_start = end.ceil() as u32;

        // Rests.
        let rests: Vec<Rest> = self
            .glyphs
            .iter()
            .filter(|g| kept(g))
            .filter_map(|g| {
                let Sym::Rest(kind) = g.sym else {
                    return None;
                };
                // Where the image pipeline would find the rest's middle:
                // a whole rest hangs below its line, a half rest sits on
                // it.
                let y = match kind {
                    RestKind::Whole => g.g.y + 0.25 * sp,
                    RestKind::Half => g.g.y - 0.25 * sp,
                    _ => g.g.y,
                };
                let right = g.g.x + g.width(sp);
                Some(Rest {
                    x: g.center_x(sp),
                    y,
                    kind,
                    dotted: self.dotted(right, g.g.y),
                    small: !normal(g),
                })
            })
            .collect();

        let marks = self.tuplet_marks();
        let multi = self.multi_rest();
        (header, heads, rests, marks, multi)
    }

    /// The stem of a head between `left` and `right` at `y`: a thin
    /// vertical line at either edge that reaches it.
    fn stem(&self, left: f64, right: f64, y: f64) -> Option<Stem> {
        let sp = self.sp;
        self.page
            .lines
            .iter()
            .filter(|l| l.is_vertical() && l.width < 0.3 * sp)
            .filter(|l| (l.x0 - left).abs() < 0.3 * sp || (l.x0 - right).abs() < 0.3 * sp)
            .filter(|l| y >= l.top() - 0.6 * sp && y <= l.bottom() + 0.6 * sp)
            .filter(|l| l.bottom() - l.top() >= 1.5 * sp && l.bottom() - l.top() < 12.0 * sp)
            .max_by(|a, b| (a.bottom() - a.top()).total_cmp(&(b.bottom() - b.top())))
            .map(|l| {
                let up = y - l.top() > l.bottom() - y;
                Stem {
                    x: l.x0.round().max(0.0) as u32,
                    end_y: (if up { l.top() } else { l.bottom() }).round().max(0.0) as u32,
                    up,
                }
            })
    }

    /// Beams across the stem, plus flags at its end.
    fn beams(&self, stem: Stem, head_y: f64) -> u8 {
        let sp = self.sp;
        let x = stem.x as f64;
        let (lo, hi) = if stem.up {
            (stem.end_y as f64 - 0.2 * sp, head_y)
        } else {
            (head_y, stem.end_y as f64 + 0.2 * sp)
        };
        let beams = self
            .page
            .fills
            .iter()
            .filter(|f| is_beam(f, sp))
            .filter(|f| x >= f.bounds.x0 - 0.5 && x <= f.bounds.x1 + 0.5)
            .filter(|f| {
                let (top, bottom) = beam_span_at(f, x);
                top <= hi && bottom >= lo
            })
            .count();
        let flags = self
            .glyphs
            .iter()
            .filter_map(|g| match g.sym {
                Sym::Flag(n)
                    if (g.g.x - x).abs() < 0.5 * sp
                        && (g.g.y - stem.end_y as f64).abs() < 1.0 * sp =>
                {
                    Some(n)
                }
                _ => None,
            })
            .max()
            .unwrap_or(0);
        (beams as u8).max(flags)
    }

    /// An augmentation dot just right of `right`, at `y` or the space
    /// above it.
    fn dotted(&self, right: f64, y: f64) -> bool {
        let sp = self.sp;
        self.glyphs.iter().any(|g| {
            g.sym == Sym::Dot
                && g.g.x > right - 0.1 * sp
                && g.g.x < right + 2.0 * sp
                && (g.g.y - y).abs() < 0.75 * sp
        })
    }

    /// A tie leaves the head: a curved, flat shape starting just right of
    /// it that lands on a head at the same height or runs on past the
    /// measure.
    fn tied(&self, head: &Head, right: f64) -> bool {
        let sp = self.sp;
        let drawn = |f: &&Fill| f.curved && !f.stroked;
        self.page.fills.iter().filter(drawn).any(|f| {
            let b = f.bounds;
            if b.height() > 1.5 * sp || b.width() < 0.8 * sp {
                return false;
            }
            let starts_here = b.x0 > head.x && b.x0 < right + 1.0 * sp;
            let (ly, ry) = end_heights(f);
            if !starts_here || (ly - head.y).abs() > 1.4 * sp {
                return false;
            }
            let lands_level = (ry - ly).abs() < 0.5 * sp;
            let runs_on = b.x1 > self.x1 - 0.5 * sp;
            lands_level || runs_on
        })
    }

    /// Lone digits above or below the staff: tuplet numbers (centre and
    /// number). A digit with a letter or another digit next to it is part
    /// of some text (a chord symbol, a measure number).
    fn tuplet_marks(&self) -> Vec<TupletNumber> {
        let sp = self.sp;
        let mut marks: Vec<TupletNumber> = self
            .glyphs
            .iter()
            .filter_map(|g| match g.sym {
                Sym::TupletDigit(n) if n >= 2 => Some(TupletNumber::lone(g.center_x(sp), g.g.y, n)),
                _ => None,
            })
            .collect();
        let text = &self.page.glyphs;
        for (i, g) in text.iter().enumerate() {
            let Some(n) = g.ch.to_digit(10) else {
                continue;
            };
            if n < 2 || is_music(g.ch) {
                continue;
            }
            let (x, y) = (g.x, g.y);
            if x < self.x0 || x >= self.x1 || y < self.above || y >= self.below {
                continue;
            }
            let lone = !text.iter().enumerate().any(|(j, o)| {
                j != i
                    && !is_music(o.ch)
                    && !o.ch.is_whitespace()
                    && (o.y - y).abs() < 0.3 * g.size
                    && (o.x - x).abs() < 0.9 * g.size
            });
            if lone {
                let w = g.width.unwrap_or(0.5 * g.size);
                marks.push(TupletNumber::lone(x + w / 2.0, y - 0.35 * g.size, n as u8));
            }
        }
        marks
    }

    /// How many measures a simile sign in the staff says to repeat (0
    /// for none).
    fn repeat(&self) -> u8 {
        self.glyphs
            .iter()
            .filter(|g| g.g.y > self.staff.top() - self.sp && g.g.y < self.staff.bottom() + self.sp)
            .find_map(|g| match g.sym {
                Sym::MeasureRepeat(n) => Some(n),
                _ => None,
            })
            .unwrap_or(0)
    }

    /// A multi-bar rest: its thick bar across the middle line, and the
    /// count above the staff.
    fn multi_rest(&self) -> Option<MultiRest> {
        let sp = self.sp;
        let middle = self.staff.line_ys[2];
        let bar_line = self.page.lines.iter().any(|l| {
            l.is_horizontal()
                && l.width >= 0.4 * sp
                && (l.y0 - middle).abs() < 0.6 * sp
                && l.left() >= self.x0 - 1.0
                && l.right() <= self.x1 + 1.0
                && l.right() - l.left() >= 2.0 * sp
        });
        let bar_glyph = self.glyphs.iter().any(|g| g.sym == Sym::MultiRestBar);
        if !bar_line && !bar_glyph {
            return None;
        }
        let mut digits: Vec<(f64, u32)> = self
            .glyphs
            .iter()
            .filter_map(|g| match g.sym {
                Sym::TimeDigit(d) if g.g.y < self.staff.top() => Some((g.g.x, d)),
                _ => None,
            })
            .collect();
        digits.sort_by(|a, b| a.0.total_cmp(&b.0));
        let count = (!digits.is_empty()).then(|| digits.iter().fold(0, |n, d| n * 10 + d.1));
        Some(MultiRest {
            count,
            confident: count.is_some(),
            digits: Vec::new(),
        })
    }
}

/// The measure among `measures` that column `x` falls in.
fn measure_at(measures: &mut [MeasureBox], x: f64) -> Option<&mut MeasureBox> {
    measures
        .iter_mut()
        .find(|m| x >= m.x0 as f64 - 1.0 && x < m.x1 as f64 + 1.0)
}

/// The measure a segno or coda sign marks: the one its middle is over,
/// or the system's first if it hangs off the left of the staff.
fn sign_measure<'m>(measures: &'m mut [MeasureBox], g: &Glyph) -> Option<&'m mut MeasureBox> {
    let middle = g.x + g.width.unwrap_or(0.0) / 2.0;
    let first = measures.first().map_or(0.0, |m| m.x0 as f64);
    if middle < first {
        return measures.first_mut();
    }
    measure_at(measures, middle)
}

/// Repeats, endings, final and double barlines, segno, coda and jumps,
/// read for a system's `measures` from its first staff (`first`) and the
/// space above it.
fn read_structure(
    measures: &mut [MeasureBox],
    first: &Staff,
    glyphs: &[G],
    page: &VectorPage,
    sp: f64,
) {
    let (top, bottom) = (first.top(), first.bottom());
    let spanning = |l: &&Line| {
        l.is_vertical() && l.top() <= top + 0.25 * sp && l.bottom() >= bottom - 0.25 * sp
    };
    let bars: Vec<&Line> = page.lines.iter().filter(spanning).collect();

    // Repeat dots: just right of a barline, a repeat starts in the
    // measure they're in; just left of one, it ends there.
    for g in glyphs
        .iter()
        .filter(|g| g.sym == Sym::RepeatDot && g.g.y > top && g.g.y < bottom)
    {
        let x = g.g.x;
        let right_of = bars.iter().any(|l| x > l.x0 && x - l.x0 < 1.5 * sp);
        let left_of = bars.iter().any(|l| x < l.x0 && l.x0 - x < 1.5 * sp);
        if let Some(m) = measure_at(measures, x) {
            if right_of && (!left_of || x - m.x0 as f64 <= m.x1 as f64 - x) {
                m.structure.repeat_start = true;
            } else if left_of {
                m.structure.repeat_end = true;
            }
        }
    }
    // A thick line at the end: a final barline (or the end of a repeat);
    // two thin ones: a double barline.
    // (A thick line before the next measure's start-repeat dots is that
    // repeat's.)
    let starts_repeat: Vec<bool> = measures.iter().map(|m| m.structure.repeat_start).collect();
    for (i, m) in measures.iter_mut().enumerate() {
        if starts_repeat.get(i + 1) == Some(&true) {
            continue;
        }
        let group: Vec<&&Line> = bars
            .iter()
            .filter(|l| l.x0 >= m.x1 as f64 - 0.5 * sp && l.x0 <= m.x1 as f64 + 1.5 * sp)
            .collect();
        let thick = group.iter().any(|l| l.width >= 0.3 * sp);
        if !m.structure.repeat_end {
            if thick {
                m.structure.final_bar = true;
            } else if group.len() >= 2 {
                m.structure.double_bar = true;
            }
        }
    }

    // Endings: a bracket above the staff, hooked down at its start, with
    // its number ("1.", "2.") just after the hook.
    let hook_at = |x: f64, y: f64| {
        page.lines.iter().any(|l| {
            l.is_vertical()
                && (l.x0 - x).abs() < 0.3 * sp
                && (l.top() - y).abs() < 0.3 * sp
                && l.bottom() - l.top() > 0.8 * sp
                && l.bottom() - l.top() < 4.0 * sp
        })
    };
    for l in page.lines.iter().filter(|l| {
        l.is_horizontal()
            && l.y0 < top - 1.0 * sp
            && l.y0 > top - 10.0 * sp
            && l.right() - l.left() >= 2.0 * sp
            && l.width < 0.3 * sp
    }) {
        let (left, right, y) = (l.left(), l.right(), l.y0);
        let starts = hook_at(left, y);
        let mut label: Vec<&Glyph> = page
            .glyphs
            .iter()
            .filter(|g| !is_music(g.ch) && !g.ch.is_whitespace())
            .filter(|g| g.x > left && g.x < left + 3.0 * sp && g.y > y && g.y < y + 3.0 * sp)
            .collect();
        label.sort_by(|a, b| a.x.total_cmp(&b.x));
        let text: String = label.iter().map(|g| g.ch).collect();
        // "1.", "2.", "1, 2." (a boxed measure number has no period).
        let numbered = text.chars().next().is_some_and(|c| c.is_ascii_digit())
            && text.contains(['.', ','])
            && text
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | ' '));
        if !numbered && starts {
            continue;
        }
        let numbers: String = text.trim_end_matches(['.', ' ']).to_string();
        if starts {
            if let Some(m) = measure_at(measures, left + 0.5 * sp) {
                m.structure.ending_start = Some(numbers.clone());
            }
        } else if !hook_at(right, y) {
            // Neither hook: not an ending (a line of some other kind).
            continue;
        }
        // Its end: the last measure starting before it (an open ending
        // can run on a little past its last barline).
        if let Some(m) = measures
            .iter_mut()
            .rev()
            .find(|m| (m.x0 as f64) < right - 0.5 * sp)
        {
            m.structure.ending_stop = Some((numbers, hook_at(right, y)));
        }
    }

    // Segno and coda signs (a coda sign right after text is part of a
    // "To Coda").
    for g in page
        .glyphs
        .iter()
        .filter(|g| g.y < top && g.y > top - 10.0 * sp)
    {
        let after_text = page.glyphs.iter().any(|t| {
            !is_music(t.ch)
                && t.ch.is_alphabetic()
                && t.x < g.x
                && g.x - t.x < 2.0 * sp
                && (t.y - g.y).abs() < 2.0 * sp
        });
        match g.ch as u32 {
            0xE047 | 0xE04A => {
                if let Some(m) = sign_measure(measures, g) {
                    m.structure.segno = true;
                }
            }
            0xE048 | 0xE049 if !after_text => {
                if let Some(m) = sign_measure(measures, g) {
                    m.structure.coda = true;
                }
            }
            _ => {}
        }
    }

    // Jumps: lines of text over the system that say D.S., D.C.,
    // To Coda or Fine, given to the measure their end is in.
    // (A coda sign in a line of text stands for the word: "To ⊕".)
    let mut text: Vec<&Glyph> = page
        .glyphs
        .iter()
        .filter(|g| !is_music(g.ch) || matches!(g.ch as u32, 0xE048 | 0xE049))
        .filter(|g| g.y < top && g.y > top - 6.0 * sp)
        .collect();
    text.sort_by(|a, b| a.x.total_cmp(&b.x));
    let mut lines: Vec<(f64, f64, f64, String)> = Vec::new(); // x0, x1, y, text
    for g in text {
        let width = g.width.unwrap_or(0.5 * g.size);
        let ch = if g.ch.is_whitespace() { ' ' } else { g.ch };
        // Spaces are drawn too, so a word's letters and the words of a
        // phrase follow each other closely; a wider gap starts other text.
        // (A note name right after a lower-case letter, with no space,
        // is a chord symbol starting: "To Coda" then "A♭6".)
        let chord_after = |l: &(f64, f64, f64, String)| {
            matches!(ch, 'A'..='G') && l.3.chars().last().is_some_and(|c| c.is_lowercase())
        };
        match lines.iter_mut().rev().find(|l| {
            (l.2 - g.y).abs() < 0.3 * g.size
                && g.x - l.1 < 0.25 * g.size
                && g.x >= l.0
                && !chord_after(l)
        }) {
            Some(l) => {
                l.1 = l.1.max(g.x + width);
                if is_music(ch) {
                    l.3.push_str(" Coda");
                } else {
                    l.3.push(ch);
                }
            }
            None if !ch.is_whitespace() && !is_music(ch) => {
                lines.push((g.x, g.x + width, g.y, ch.to_string()))
            }
            None => {}
        }
    }
    let lines: Vec<(f64, f64, f64, String)> = lines
        .into_iter()
        .map(|(a, b, y, t)| (a, b, y, t.split_whitespace().collect::<Vec<_>>().join(" ")))
        .collect();
    for (x0, x1, _, line) in lines {
        let lower = line.to_lowercase();
        // "To Coda" can run on past the end of its measure; the others
        // end at it.
        let at = if lower.contains("to coda") {
            x0 + 0.5 * sp
        } else {
            x1 - sp
        };
        let jump = lower.contains("d.s.")
            || lower.contains("d.c.")
            || lower.contains("to coda")
            || lower
                .split(|c: char| !c.is_alphabetic())
                .any(|w| w == "fine");
        if jump {
            if let Some(m) = measure_at(measures, at) {
                m.structure.jumps.push(line.trim().to_string());
            }
        }
    }
}

/// SMuFL dynamics glyphs as the letters they stand for.
fn dynamic_letters(ch: char) -> Option<&'static str> {
    Some(match ch as u32 {
        0xE520 => "p",
        0xE521 => "m",
        0xE522 => "f",
        0xE523 => "r",
        0xE524 => "s",
        0xE525 => "z",
        0xE526 => "n",
        0xE527 => "pppppp",
        0xE528 => "ppppp",
        0xE529 => "pppp",
        0xE52A => "ppp",
        0xE52B => "pp",
        0xE52C => "mp",
        0xE52D => "mf",
        0xE52E => "pf",
        0xE52F => "ff",
        0xE530 => "fff",
        0xE531 => "ffff",
        0xE532 => "fffff",
        0xE533 => "ffffff",
        0xE534 => "fp",
        0xE535 => "fz",
        0xE536 => "sf",
        0xE537 => "sfp",
        0xE538 => "sfpp",
        0xE539 => "sfz",
        0xE53A => "sfzp",
        0xE53B => "sffz",
        0xE53C => "rf",
        0xE53D => "rfz",
        _ => return None,
    })
}

/// How far over a system its tempo and rehearsal marks can sit, in staff
/// spaces.
const MARK_REACH: f64 = 9.0;

/// Where the text around a staff is looked for.
struct TextBand {
    /// Text over the staff is below this.
    above: f64,
    /// Text under the staff is above this.
    below: f64,
    /// Framed text over the staff is below this: it can be higher up than
    /// other text.
    frames_above: f64,
    /// Framed text under the staff from here on is the next system's.
    frames_below: f64,
}

/// The closed frames on the page of the size of a rehearsal mark's: left,
/// right, top and bottom.
fn frames(page: &VectorPage, sp: f64) -> Vec<(f64, f64, f64, f64)> {
    let near = |a: f64, b: f64| (a - b).abs() < 1.0;
    let ends = |l: &Line| (l.x0.min(l.x1), l.x0.max(l.x1));
    let mut out = Vec::new();
    for a in page.lines.iter().filter(|l| l.is_horizontal()) {
        let (x0, x1) = ends(a);
        if !(0.8 * sp..8.0 * sp).contains(&(x1 - x0)) {
            continue;
        }
        for b in page.lines.iter().filter(|l| l.is_horizontal()) {
            let (y0, y1) = (a.top(), b.top());
            if !(0.8 * sp..4.0 * sp).contains(&(y1 - y0))
                || !near(ends(b).0, x0)
                || !near(ends(b).1, x1)
            {
                continue;
            }
            let side = |x: f64| {
                page.lines.iter().any(|l| {
                    l.is_vertical() && near(l.x0, x) && near(l.top(), y0) && near(l.bottom(), y1)
                })
            };
            if side(x0) && side(x1) {
                out.push((x0, x1, y0, y1));
            }
        }
    }
    out
}

/// The markings around a staff (its band runs from `above` to `below`;
/// its text is in `text`):
/// where each belongs (its left edge; a hairpin gives its start and its
/// end), what it is, and whether it's under the staff.
fn staff_markings(
    page: &VectorPage,
    layout: &StaffLayout,
    above: f64,
    below: f64,
    text: &TextBand,
) -> Vec<(f64, transcribr_sanitize::RawMarkingKind, bool)> {
    use transcribr_sanitize::RawMarkingKind as K;
    let staff = &layout.staff;
    let sp = staff.staff_space;
    let (left, right) = (layout.left as f64, layout.right as f64 + 1.0);
    let (top, bottom) = (staff.top(), staff.bottom());
    let inside = |x: f64, y: f64| x >= left && x < right && y >= above && y < below;
    let under = |y: f64| y > bottom;
    let mut out = Vec::new();

    // Dynamics: runs of dynamics glyphs.
    let mut dynamics: Vec<&Glyph> = page
        .glyphs
        .iter()
        .filter(|g| dynamic_letters(g.ch).is_some() && inside(g.x, g.y))
        .filter(|g| g.y < top - 0.5 * sp || g.y > bottom + 0.5 * sp)
        .collect();
    dynamics.sort_by(|a, b| a.x.total_cmp(&b.x));
    let mut runs: Vec<Dynamic> = Vec::new();
    for g in dynamics {
        let width = g.width.unwrap_or(0.4 * g.size);
        let letters = dynamic_letters(g.ch).unwrap_or("");
        match runs
            .iter_mut()
            .find(|r| (r.y - g.y).abs() < 0.3 * sp && g.x - r.x1 < 0.15 * g.size && g.x >= r.x0)
        {
            Some(r) => {
                r.x1 = r.x1.max(g.x + width);
                r.letters.push_str(letters);
            }
            None => runs.push(Dynamic {
                x0: g.x,
                x1: g.x + width,
                y: g.y,
                letters: letters.to_string(),
            }),
        }
    }
    for r in &runs {
        out.push((r.x0, K::Dynamic(r.letters.clone()), under(r.y)));
    }

    // Hairpins: two straight, nearly level lines meeting at a tip.
    let slanted: Vec<&Line> = page
        .lines
        .iter()
        .filter(|l| {
            let (dx, dy) = ((l.x1 - l.x0).abs(), (l.y1 - l.y0).abs());
            dx >= 1.5 * sp && dy > 0.05 * sp && dy < 0.3 * dx && l.width < 0.3 * sp
        })
        .filter(|l| inside(l.left(), (l.y0 + l.y1) / 2.0))
        .collect();
    let end = |l: &Line, leftmost: bool| {
        let first = (l.x0 < l.x1) == leftmost;
        if first {
            (l.x0, l.y0)
        } else {
            (l.x1, l.y1)
        }
    };
    let mut used = vec![false; slanted.len()];
    for i in 0..slanted.len() {
        for j in i + 1..slanted.len() {
            if used[i] || used[j] {
                continue;
            }
            let (a, b) = (slanted[i], slanted[j]);
            let meet =
                |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).abs() < 1.5 && (p.1 - q.1).abs() < 1.5;
            let crescendo = meet(end(a, true), end(b, true));
            let diminuendo = meet(end(a, false), end(b, false));
            if crescendo == diminuendo {
                continue;
            }
            used[i] = true;
            used[j] = true;
            let x0 = a.left().min(b.left());
            let x1 = a.right().max(b.right());
            let y = (a.y0 + a.y1 + b.y0 + b.y1) / 4.0;
            let hairpin = Hairpin {
                x0,
                x1,
                y,
                crescendo,
            };
            let (start, stop) = hairpin.ends(&runs, sp);
            out.push((start, K::WedgeStart { crescendo }, under(y)));
            out.push((stop, K::WedgeStop, under(y)));
        }
    }

    // Text above the staff, line by line: rehearsal marks (boxed), tempo
    // marks (note = number), and other words. Chord symbols, jumps,
    // ending labels and bare numbers are read elsewhere or are nothing.
    // (Over the first system's indent too: a tempo mark is printed over
    // the clef.)
    // A box centred over the staff's last barline sticks out past it.
    let past_right = right + 4.0 * sp;
    let framed = frames(page, sp);
    let holds = |b: &(f64, f64, f64, f64), g: &Glyph| {
        let middle = g.x + g.width.unwrap_or(0.5 * g.size) / 2.0;
        middle > b.0 && middle < b.1 && g.y > b.2 && g.y < b.3 + 0.2 * sp
    };
    let over: Vec<_> = framed
        .iter()
        .filter(|b| b.2 > text.frames_above && b.3 < top)
        .collect();
    let next: Vec<_> = framed
        .iter()
        .filter(|b| b.2 > bottom && b.2 > text.frames_below)
        .collect();
    let mut glyphs: Vec<&Glyph> = page
        .glyphs
        .iter()
        .filter(|g| !is_music(g.ch) || metronome_note(g.ch).is_some() || g.ch as u32 == 0xECB7)
        .filter(|g| g.x >= left - 8.0 * sp && g.x < past_right)
        .filter(|g| {
            let is_over =
                g.y < top - 0.5 * sp && (g.y >= text.above || over.iter().any(|b| holds(b, g)));
            let is_under =
                g.y > bottom + sp && g.y < text.below && !next.iter().any(|b| holds(b, g));
            is_over || is_under
        })
        .collect();
    glyphs.sort_by(|a, b| a.x.total_cmp(&b.x));

    // Rehearsal marks: the text inside a box (two upright sides of the
    // same height, a little apart).
    let uprights: Vec<&Line> = page
        .lines
        .iter()
        .filter(|l| {
            l.is_vertical() && l.bottom() - l.top() > 0.8 * sp && l.bottom() - l.top() < 4.0 * sp
        })
        .filter(|l| l.bottom() < top && l.x0 >= left - 8.0 * sp && l.x0 < past_right)
        .filter(|l| {
            l.bottom() > text.above
                || over.iter().any(|b| {
                    ((l.x0 - b.0).abs() < 1.0 || (l.x0 - b.1).abs() < 1.0)
                        && (l.top() - b.2).abs() < 1.0
                })
        })
        .collect();
    let mut boxes: Vec<(f64, f64, f64, f64)> = Vec::new();
    for a in &uprights {
        for b in &uprights {
            let width = b.x0 - a.x0;
            if width > 0.8 * sp
                && width < 8.0 * sp
                && (a.x0 + b.x0) / 2.0 < right + OVER_BARLINE * sp
                && (a.top() - b.top()).abs() < 1.0
                && (a.bottom() - b.bottom()).abs() < 1.0
                && !boxes
                    .iter()
                    .any(|q| (q.0 - a.x0).abs() < 1.0 && (q.2 - a.top()).abs() < 1.0)
            {
                boxes.push((a.x0, b.x0, a.top(), a.bottom()));
            }
        }
    }
    // The narrowest box around each spot: a box's own right side mustn't
    // pair with another's left.
    boxes.sort_by(|p, q| (p.1 - p.0).total_cmp(&(q.1 - q.0)));
    let mut in_box = vec![false; glyphs.len()];
    let mut taken: Vec<(f64, f64, f64, f64)> = Vec::new();
    for b in boxes {
        if taken
            .iter()
            .any(|t| t.0 < b.1 && b.0 < t.1 && t.2 < b.3 && b.2 < t.3)
        {
            continue;
        }
        let mut said = String::new();
        for (i, g) in glyphs.iter().enumerate() {
            if holds(&b, g) {
                in_box[i] = true;
                if !g.ch.is_whitespace() {
                    said.push(g.ch);
                }
            }
        }
        if !said.is_empty() && !is_music(said.chars().next().unwrap()) {
            taken.push(b);
            // It marks the barline its box is over (a box can start just
            // before it).
            out.push((((b.0 + b.1) / 2.0).max(left), K::Rehearsal(said), false));
        }
    }
    let glyphs: Vec<&Glyph> = glyphs
        .into_iter()
        .zip(in_box)
        .filter(|(g, boxed)| !boxed && g.x < right)
        .map(|(g, _)| g)
        .collect();
    let mut lines: Vec<(f64, f64, f64, f64, String)> = Vec::new(); // x0, x1, y, size, text
    for g in glyphs {
        let width = g.width.unwrap_or(0.5 * g.size);
        let ch = if g.ch.is_whitespace() { ' ' } else { g.ch };
        let chord_after = |l: &(f64, f64, f64, f64, String)| {
            matches!(ch, 'A'..='G') && l.4.chars().last().is_some_and(|c| c.is_lowercase())
        };
        match lines.iter_mut().rev().find(|l| {
            (l.2 - g.y).abs() < 0.35 * l.3.max(g.size)
                && g.x - l.1 < 0.25 * l.3.max(g.size)
                && g.x >= l.0
                && !chord_after(l)
        }) {
            Some(l) => {
                l.1 = l.1.max(g.x + width);
                l.4.push(ch);
            }
            None if !ch.is_whitespace() => {
                lines.push((g.x, g.x + width, g.y, g.size, ch.to_string()))
            }
            None => {}
        }
    }
    out.extend(text_markings(&lines, (left, right), (top, bottom), sp));
    out
}

/// Chord symbols printed above `staff` between `x0` and `x1` (with
/// `above` the top of its band): left edge, the middle of its root (what
/// decides its measure: a chord can start just before the barline, over
/// the measure's first note) and text. Text above the staff is grouped
/// into words (superscripts and music-font accidentals included); a word
/// that reads as a chord, and isn't boxed (a rehearsal letter), is one.
fn chord_words(
    page: &VectorPage,
    staff: &Staff,
    above: f64,
    x0: f64,
    x1: f64,
) -> Vec<(f64, f64, String)> {
    let sp = staff.staff_space;
    let chordish = |c: char| {
        !c.is_whitespace()
            && (!is_music(c)
                || matches!(c as u32, 0xE260..=0xE264 | 0xE870..=0xE87F | 0xED60..=0xED62))
    };
    let mut glyphs: Vec<&Glyph> = page
        .glyphs
        .iter()
        .filter(|g| chordish(g.ch))
        .filter(|g| g.x >= x0 && g.x < x1)
        .filter(|g| g.y >= above && g.y < staff.top() - 0.5 * sp)
        .collect();
    glyphs.sort_by(|a, b| a.x.total_cmp(&b.x));
    // x0, x1, baseline, size, middle of the first glyph, text
    let mut words: Vec<(f64, f64, f64, f64, f64, String)> = Vec::new();
    for g in glyphs {
        let width = g.width.unwrap_or(0.55 * g.size);
        // A word goes on with a glyph on its line, just after it; a
        // new root letter after a gap starts another chord.
        let joins = |w: &(f64, f64, f64, f64, f64, String)| {
            let gap = g.x - w.1;
            let new_root = matches!(g.ch, 'A'..='G') && gap > 0.05 * w.3;
            gap > -0.25 * w.3
                && gap <= 0.25 * w.3
                && !new_root
                && g.y <= w.2 + 0.3 * w.3
                && g.y >= w.2 - 0.9 * w.3
        };
        match words.iter_mut().rev().find(|w| joins(w)) {
            Some(w) => {
                w.1 = w.1.max(g.x + width);
                w.5.push(g.ch);
            }
            None => words.push((
                g.x,
                g.x + width,
                g.y,
                g.size,
                g.x + width / 2.0,
                g.ch.to_string(),
            )),
        }
    }
    words
        .into_iter()
        .filter(|w| transcribr_sanitize::parse_chord(&w.5).is_some())
        .filter(|w| !boxed(page, sp, w.0, w.1, w.2 - w.3 * 0.75, w.2))
        .map(|w| (w.0, w.4, w.5))
        .collect()
}

/// Whether lines box in the region (a rehearsal mark's frame).
fn boxed(page: &VectorPage, sp: f64, x0: f64, x1: f64, y0: f64, y1: f64) -> bool {
    let reach = 1.5 * sp;
    let lines = &page.lines;
    let left = lines.iter().any(|l| {
        l.is_vertical() && l.x0 < x0 && l.x0 > x0 - reach && l.top() < y0 && l.bottom() > y1
    });
    let right = lines.iter().any(|l| {
        l.is_vertical() && l.x0 > x1 && l.x0 < x1 + reach && l.top() < y0 && l.bottom() > y1
    });
    left && right
}

/// A beam: a filled shape with straight sides, wider than tall.
fn is_beam(f: &Fill, sp: f64) -> bool {
    !f.curved
        && f.points.len() >= 4
        && f.bounds.width() >= 0.5 * sp
        && f.bounds.height() <= 3.0 * sp
        && f.bounds.height() >= 0.2 * sp
}

/// The top and bottom of a beam at `x`, from its left and right ends.
fn beam_span_at(f: &Fill, x: f64) -> (f64, f64) {
    let (x0, x1) = (f.bounds.x0, f.bounds.x1);
    let at = |side: f64| {
        let ys: Vec<f64> = f
            .points
            .iter()
            .filter(|p| (p.x - side).abs() < 0.75)
            .map(|p| p.y)
            .collect();
        let lo = ys.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        if lo.is_finite() {
            (lo, hi)
        } else {
            (f.bounds.y0, f.bounds.y1)
        }
    };
    let (l, r) = (at(x0), at(x1));
    let t = if x1 > x0 {
        ((x - x0) / (x1 - x0)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (l.0 + t * (r.0 - l.0), l.1 + t * (r.1 - l.1))
}

/// The heights of a curved shape's two ends: its leftmost and rightmost
/// points.
fn end_heights(f: &Fill) -> (f64, f64) {
    let left = f
        .points
        .iter()
        .min_by(|a, b| a.x.total_cmp(&b.x))
        .map_or(f.bounds.y0, |p| p.y);
    let right = f
        .points
        .iter()
        .max_by(|a, b| a.x.total_cmp(&b.x))
        .map_or(f.bounds.y0, |p| p.y);
    (left, right)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::Line;

    const SP: f64 = 20.0;

    fn glyph(ch: u32, x: f64, y: f64) -> Glyph {
        Glyph {
            ch: char::from_u32(ch).unwrap(),
            x,
            y,
            size: 4.0 * SP,
            width: Some(1.18 * SP),
            bounds: None,
        }
    }

    fn line(x0: f64, y0: f64, x1: f64, y1: f64, width: f64) -> Line {
        Line {
            x0,
            y0,
            x1,
            y1,
            width,
        }
    }

    /// One staff (top line at y 100), treble clef, 4/4, then a measure
    /// of C5 (with a stem) and quarter rests, and a final barline.
    fn page() -> VectorPage {
        let mut lines: Vec<Line> = (0..5)
            .map(|i| {
                line(
                    50.0,
                    100.0 + i as f64 * SP,
                    650.0,
                    100.0 + i as f64 * SP,
                    2.0,
                )
            })
            .collect();
        let bottom = 100.0 + 4.0 * SP;
        lines.push(line(50.0, 100.0, 50.0, bottom, 3.0));
        lines.push(line(400.0, 100.0, 400.0, bottom, 3.0));
        lines.push(line(650.0, 100.0, 650.0, bottom, 3.0));
        // C5 sits in the third space from the bottom: y = bottom - 2.5 sp.
        let c5 = bottom - 2.5 * SP;
        lines.push(line(
            200.0 + 1.18 * SP,
            c5,
            200.0 + 1.18 * SP,
            c5 - 3.5 * SP,
            2.4,
        ));
        let mut glyphs = vec![
            glyph(0xE050, 60.0, bottom - SP),
            glyph(0xE084, 110.0, 100.0 + SP),
            glyph(0xE084, 110.0, 100.0 + 3.0 * SP),
            glyph(0xE0A4, 200.0, c5),
        ];
        for x in [250.0, 300.0, 350.0] {
            glyphs.push(glyph(0xE4E5, x, 100.0 + 2.0 * SP));
        }
        // Second measure: a whole note on the bottom line.
        glyphs.push(glyph(0xE0A2, 500.0, bottom));
        VectorPage {
            width: 700.0,
            height: 300.0,
            glyphs,
            lines,
            fills: Vec::new(),
        }
    }

    #[test]
    fn syllables_that_touch_are_told_apart_by_how_they_are_drawn() {
        let mut page = page();
        page.glyphs
            .retain(|g| !matches!(g.ch, '\u{E4E5}' | '\u{E0A2}'));
        let c5 = 100.0 + 1.5 * SP;
        for x in [250.0, 300.0, 350.0] {
            page.glyphs.push(glyph(0xE0A4, x, c5));
        }
        // "and" is right after "me", and the letters after an "f" are
        // drawn in under it.
        let mut write = |text: &str, x: f64, kern: f64| {
            for (i, ch) in text.chars().enumerate() {
                page.glyphs.push(Glyph {
                    ch,
                    x: x + 14.0 * i as f64 - if i > 0 { kern } else { 0.0 },
                    y: 100.0 + 9.0 * SP,
                    size: 2.0 * SP,
                    width: Some(14.0),
                    bounds: None,
                });
            }
        };
        write("and", 238.0, 0.0);
        write("me", 210.0, 0.0);
        write("fa", 300.0, 4.0);
        write("la", 350.0, 0.0);
        let layout = read_page(&page).unwrap();
        let sung = &layout.systems[0].lyrics[0];
        let texts: Vec<&str> = sung.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["me", "and", "fa", "la"]);
    }

    #[test]
    fn a_staff_its_measures_and_their_music_are_read() {
        let layout = read_page(&page()).unwrap();
        assert_eq!(layout.staves.len(), 1);
        assert_eq!(layout.systems.len(), 1);
        let measures = &layout.systems[0].measures;
        assert_eq!(measures.len(), 2);
        let first = &measures[0];
        assert_eq!(first.signatures[0].clef, Some(RawClef::Treble));
        assert_eq!(first.signatures[0].time, Some((4, 4)));
        assert_eq!(first.heads[0].len(), 1);
        let head = &first.heads[0][0];
        assert_eq!(head.position, 5);
        assert!(head.stem.is_some_and(|s| s.up));
        assert_eq!(first.rests[0].len(), 3);
        assert_eq!(measures[1].heads[0][0].position, 0);
        assert_eq!(measures[1].heads[0][0].kind, HeadKind::Hollow);
    }

    #[test]
    fn the_layout_becomes_the_right_notes() {
        let raw = read_page(&page()).unwrap().to_raw_page();
        let score = transcribr_sanitize::sanitize(&[raw]);
        let measures = score.parts()[0].measures();
        assert_eq!(measures.len(), 2);
        assert!(!measures[0].flagged() && !measures[1].flagged());
        let events = measures[0].voices()[0].events();
        assert_eq!(events.len(), 4);
        match &events[0] {
            transcribr_ir::Event::Chord { notes, .. } => {
                assert_eq!(notes[0].pitch.octave(), 5);
            }
            other => panic!("expected a note, got {other:?}"),
        }
    }

    #[test]
    fn a_page_without_music_glyphs_is_left_to_the_images() {
        let mut page = page();
        page.glyphs.retain(|g| !is_music(g.ch));
        assert!(read_page(&page).is_none());
    }

    #[test]
    fn a_four_bar_repeat_sign_fills_the_four_bars_around_it() {
        // Six measures; the sign is found in the third (on its right
        // barline), so bars 2 to 5 repeat.
        let mut page = page();
        let bottom = 100.0 + 4.0 * SP;
        page.lines.retain(|l| !(l.is_vertical() && l.x0 > 60.0));
        page.glyphs.retain(|g| g.ch == '\u{E050}');
        page.glyphs.push(glyph(0xE0A2, 100.0, bottom));
        page.glyphs.push(glyph(0xE0A2, 600.0, bottom));
        for i in 1..=6 {
            let x = 100.0 * i as f64 + 50.0;
            page.lines.push(line(x, 100.0, x, bottom, 3.0));
        }
        page.lines
            .iter_mut()
            .filter(|l| l.is_horizontal())
            .for_each(|l| l.x1 = 650.0);
        page.glyphs.push(glyph(0xE502, 330.0, 100.0 + 2.0 * SP));
        let layout = read_page(&page).unwrap();
        let repeats: Vec<u8> = layout.systems[0]
            .measures
            .iter()
            .map(|m| m.repeats[0])
            .collect();
        assert_eq!(repeats, [0, 4, 4, 4, 4, 0]);
    }

    #[test]
    fn repeat_dots_and_an_ending_are_read() {
        let mut page = page();
        // Dots just left of the middle barline (x 400): a repeat ends
        // in the first measure.
        for y in [100.0 + 1.5 * SP, 100.0 + 2.5 * SP] {
            page.glyphs.push(glyph(0xE044, 385.0, y));
        }
        // A first ending over the second measure: bracket, hook, "1.".
        let y = 100.0 - 3.0 * SP;
        page.lines.push(line(405.0, y, 640.0, y, 1.5));
        page.lines.push(line(405.0, y, 405.0, y + 2.0 * SP, 1.5));
        page.lines.push(line(640.0, y, 640.0, y + 2.0 * SP, 1.5));
        for (ch, x) in [('1', 412.0), ('.', 420.0)] {
            page.glyphs.push(Glyph {
                ch,
                x,
                y: y + SP,
                size: 1.5 * SP,
                width: Some(8.0),
                bounds: None,
            });
        }
        let layout = read_page(&page).unwrap();
        let measures = &layout.systems[0].measures;
        assert!(measures[0].structure.repeat_end);
        assert_eq!(measures[1].structure.ending_start.as_deref(), Some("1"));
        assert_eq!(
            measures[1].structure.ending_stop,
            Some(("1".to_string(), true))
        );
    }

    #[test]
    fn dynamics_a_hairpin_a_rehearsal_mark_and_a_tempo_are_read() {
        let mut page = page();
        let (top, bottom) = (100.0, 100.0 + 4.0 * SP);
        // "mf" under the first measure, as two letters.
        page.glyphs.push(glyph(0xE521, 200.0, bottom + 2.0 * SP));
        page.glyphs.push(glyph(0xE522, 214.0, bottom + 2.0 * SP));
        // A crescendo hairpin from x 230 to 380 under it.
        let y = bottom + 3.0 * SP;
        page.lines.push(line(230.0, y, 380.0, y - 0.4 * SP, 1.5));
        page.lines.push(line(230.0, y, 380.0, y + 0.4 * SP, 1.5));
        // A boxed "A" over the second measure, and "♩ = 92" over the first.
        let (bx0, bx1, by0, by1) = (410.0, 440.0, top - 3.0 * SP, top - 1.5 * SP);
        page.lines.push(line(bx0, by0, bx0, by1, 1.0));
        page.lines.push(line(bx1, by0, bx1, by1, 1.0));
        let text = |ch, x, y| Glyph {
            ch,
            x,
            y,
            size: 1.6 * SP,
            width: Some(0.8 * SP),
            bounds: None,
        };
        page.glyphs.push(text('A', 418.0, by1 - 2.0));
        page.glyphs.push(glyph(0xECA5, 120.0, top - 3.0 * SP));
        for (ch, x) in [('=', 150.0), ('9', 170.0), ('2', 186.0)] {
            page.glyphs.push(text(ch, x, top - 3.0 * SP));
        }
        let layout = read_page(&page).unwrap();
        let measures = &layout.systems[0].measures;
        let kinds = |m: usize| -> Vec<transcribr_sanitize::RawMarkingKind> {
            measures[m].markings[0]
                .iter()
                .map(|(_, k, _)| k.clone())
                .collect()
        };
        use transcribr_sanitize::RawMarkingKind as K;
        let first = kinds(0);
        assert!(first.contains(&K::Dynamic("mf".into())), "{first:?}");
        assert!(
            first.contains(&K::WedgeStart { crescendo: true }),
            "{first:?}"
        );
        assert!(first.contains(&K::WedgeStop), "{first:?}");
        // The hairpin starts where the "mf" before it is.
        let start = measures[0].markings[0]
            .iter()
            .find(|(_, k, _)| matches!(k, K::WedgeStart { .. }));
        assert_eq!(start.map(|(x, _, _)| *x), Some(200.0));
        assert!(first.contains(&K::Tempo {
            beat_den: 4,
            dotted: false,
            per_minute: 92
        }));
        assert!(
            kinds(1).contains(&K::Rehearsal("A".into())),
            "{:?}",
            kinds(1)
        );
    }

    /// A boxed "A" over the staff with its top line at `top`, its middle
    /// at column `x`.
    fn boxed_a(page: &mut VectorPage, x: f64, top: f64) {
        let (y0, y1) = (top - 3.0 * SP, top - 1.5 * SP);
        page.lines.push(line(x - 15.0, y0, x - 15.0, y1, 1.0));
        page.lines.push(line(x + 15.0, y0, x + 15.0, y1, 1.0));
        page.glyphs.push(Glyph {
            ch: 'A',
            x: x - 0.4 * SP,
            y: y1 - 2.0,
            size: 1.6 * SP,
            width: Some(0.8 * SP),
            bounds: None,
        });
    }

    /// Each measure's rehearsal marks and how far across it they are.
    fn rehearsals(page: &VectorPage) -> Vec<Vec<(String, f64)>> {
        let raw = read_page(page).unwrap().to_raw_page();
        raw.systems
            .iter()
            .flat_map(|s| &s.staves[0].measures)
            .map(|m| {
                m.markings
                    .iter()
                    .filter_map(|m| match &m.kind {
                        transcribr_sanitize::RawMarkingKind::Rehearsal(t) => {
                            Some((t.clone(), m.at))
                        }
                        _ => None,
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_rehearsal_mark_over_a_barline_marks_the_measure_after_it() {
        // The barline is at x 400; a box isn't always centred quite on it.
        for x in [390.0, 399.0, 400.0, 401.0, 410.0] {
            let mut page = page();
            boxed_a(&mut page, x, 100.0);
            let marks = rehearsals(&page);
            assert!(marks[0].is_empty(), "{x}: {marks:?}");
            assert_eq!(marks[1].len(), 1, "{x}: {marks:?}");
            assert!(marks[1][0].1 < 0.1, "{x}: {marks:?}");
        }
        // Well inside a measure, it's that one's.
        let mut page = page();
        boxed_a(&mut page, 340.0, 100.0);
        assert_eq!(rehearsals(&page)[0].len(), 1);
    }

    #[test]
    fn a_rehearsal_mark_over_a_line_s_last_barline_marks_the_next_line() {
        let one = page();
        let right = read_page(&one).unwrap().systems[0].measures[1].x1 as f64;
        let mut two = two_lines(300.0);
        boxed_a(&mut two, right - 5.0, 100.0);
        let marks = rehearsals(&two);
        assert_eq!(marks.len(), 4);
        assert_eq!(marks[2], [("A".to_string(), 0.0)], "{marks:?}");
        assert!(marks[1].is_empty());
        // Printed at the start of the next line too, it is one mark.
        boxed_a(&mut two, 60.0, 400.0);
        let marks = rehearsals(&two);
        assert_eq!(marks[2].len(), 1, "{marks:?}");
        // With no line after it, it stays in the last measure.
        let mut last = page();
        boxed_a(&mut last, right - 5.0, 100.0);
        assert_eq!(rehearsals(&last)[1].len(), 1);
    }

    /// Two lines of music, the second `down` below the first.
    fn two_lines(down: f64) -> VectorPage {
        let one = page();
        let mut two = page();
        for l in &one.lines {
            two.lines
                .push(line(l.x0, l.y0 + down, l.x1, l.y1 + down, l.width));
        }
        for g in &one.glyphs {
            two.glyphs.push(Glyph {
                y: g.y + down,
                ..g.clone()
            });
        }
        two
    }

    #[test]
    fn a_framed_mark_just_under_a_line_is_the_next_line_s() {
        // A frame from half a space under the first line.
        let (y0, y1) = (100.0 + 4.5 * SP, 100.0 + 6.0 * SP);
        let marked = |closed: bool| {
            let mut page = two_lines(12.0 * SP);
            boxed_a(&mut page, 200.0, y0 + 3.0 * SP);
            if closed {
                page.lines.push(line(185.0, y0, 215.0, y0, 1.0));
                page.lines.push(line(185.0, y1, 215.0, y1, 1.0));
            }
            let marks = rehearsals(&page);
            let words = read_page(&page).unwrap().to_raw_page().systems[0].staves[0]
                .measures
                .iter()
                .map(|m| m.markings.len())
                .sum::<usize>();
            (marks, words)
        };
        let (marks, others) = marked(true);
        assert!(marks[0].is_empty() && marks[1].is_empty(), "{marks:?}");
        assert_eq!(marks[2].len(), 1, "{marks:?}");
        assert_eq!(marks[2][0].0, "A");
        assert_eq!(others, 0, "nor is it words under the first line");
        // Two upright lines there (stems, say) are no frame.
        let (marks, _) = marked(false);
        assert!(marks.iter().all(Vec::is_empty), "{marks:?}");
    }
}

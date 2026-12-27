//! Lyrics: the rows of syllables under a staff, the same for a vector PDF's
//! text as for what is read on a scan, and which note each is sung on.
//!
//! A syllable is centred under its note, or starts under it where the word
//! goes on over more notes, but is moved aside where there is no room. So a
//! whole row is matched to the notes over it at once, in order.

use image::GrayImage;
use transcribr_sanitize::{parse_chord, AfterSyllable};

use crate::layout::StaffLayout;
use crate::learned::Found;

/// A syllable printed under a staff.
#[derive(Clone, Debug, PartialEq)]
pub struct Syllable {
    /// The row it's in under its staff, counting from 1.
    pub verse: u8,
    pub x0: f64,
    pub x1: f64,
    pub text: String,
    pub then: AfterSyllable,
    /// Printed as one text with the one before it, a space between them:
    /// two words can be sung on one note.
    pub with_last: bool,
}

/// A text without gaps: a syllable, or several with spaces or hyphens
/// between them.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub x0: f64,
    pub x1: f64,
    /// Its height on the page, the same for all of a row: its baseline or
    /// its middle.
    pub y: f64,
    /// The size of its font, or 0 if that isn't known.
    pub size: f64,
    pub text: String,
}

/// How far under a staff its first row of lyrics can be, and the next row
/// under that, in staff spaces: one of a word or two, or a sure one.
const FIRST_ROW: f64 = 11.0;
const NEXT_ROW: f64 = 5.0;
const NEXT_SURE_ROW: f64 = 10.0;

/// How many pieces a row has to have to be taken for lyrics by itself.
const SURE_ROW: usize = 4;

/// What there is between two neighbours in a row, from the end of one to
/// the start of the other, or to the end of the line.
pub type Between<'a> = dyn Fn(f64, f64, &Row) -> AfterSyllable + 'a;

/// Pieces on one line.
#[derive(Clone, Debug)]
pub struct Row {
    pub y: f64,
    pub pieces: Vec<Piece>,
}

/// `pieces` in rows, from the top, those within `near` of each other's
/// height in one.
fn rows(mut pieces: Vec<Piece>, near: f64) -> Vec<Row> {
    pieces.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut rows: Vec<Row> = Vec::new();
    for piece in pieces {
        match rows.last_mut() {
            Some(row) if piece.y - row.y < near => {
                row.pieces.push(piece);
                let count = row.pieces.len() as f64;
                row.y = row.pieces.iter().map(|p| p.y).sum::<f64>() / count;
            }
            _ => rows.push(Row {
                y: piece.y,
                pieces: vec![piece],
            }),
        }
    }
    for row in &mut rows {
        row.pieces.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    }
    rows
}

/// The staff each of the heights `y` is under: the last of `staves` (from
/// top to bottom) that ends over it.
fn staff_over(staves: &[StaffLayout], y: f64) -> Option<usize> {
    staves
        .iter()
        .enumerate()
        .filter(|(_, s)| s.staff.bottom() + 0.5 * s.staff.staff_space < y)
        .max_by(|a, b| a.1.staff.bottom().total_cmp(&b.1.staff.bottom()))
        .map(|(k, _)| k)
}

/// The rows of lyrics under each of a page's `staves` among the texts of a
/// PDF, `pieces` with their baselines. `heads` are where the notes of each
/// staff are, from left to right. A row of texts is lyrics if most of them
/// are at a note; one of few needs to be set like another that is sure.
pub fn printed_rows(
    staves: &[StaffLayout],
    pieces: Vec<Piece>,
    heads: &[Vec<f64>],
) -> Vec<Vec<Row>> {
    let mut under: Vec<Vec<Piece>> = vec![Vec::new(); staves.len()];
    for piece in pieces.into_iter().filter(|p| !only_a_chord(&p.text)) {
        if let Some(k) = staff_over(staves, piece.y) {
            under[k].push(piece);
        }
    }
    let rows: Vec<Vec<Row>> = under
        .into_iter()
        .zip(staves)
        .map(|(pieces, s)| rows(pieces, 0.4 * s.staff.staff_space))
        .collect();
    let sung = |k: usize, row: &Row| {
        let sp = staves[k].staff.staff_space;
        let words = row.pieces.iter().filter(|p| is_word(&p.text)).count();
        let chords = row.pieces.iter().filter(|p| parse_chord(&p.text).is_some());
        let at_note = |p: &&Piece| {
            let away = |x: &f64| {
                ((p.x0 + p.x1) / 2.0 - x)
                    .abs()
                    .min((p.x0 + 0.6 * sp - x).abs())
            };
            is_word(&p.text) && heads[k].iter().any(|x| away(x) < 1.2 * sp)
        };
        let placed = row.pieces.iter().filter(at_note).count();
        words > 0 && 2 * chords.count() <= words && 3 * placed >= 2 * words
    };
    let count = |row: &Row| row.pieces.iter().filter(|p| is_word(&p.text)).count();
    // The font sizes of the rows that are lyrics for sure.
    let sizes: Vec<f64> = rows
        .iter()
        .enumerate()
        .flat_map(|(k, rows)| {
            rows.iter()
                .filter(move |r| count(r) >= SURE_ROW && sung(k, r))
        })
        .map(|r| r.pieces[r.pieces.len() / 2].size)
        .collect();
    rows.into_iter()
        .enumerate()
        .map(|(k, rows)| {
            let staff = &staves[k].staff;
            let sp = staff.staff_space;
            let mut out: Vec<Row> = Vec::new();
            for row in rows {
                let sure = count(&row) >= SURE_ROW;
                let (from, reach) = match out.last() {
                    Some(last) if sure => (last.y, NEXT_SURE_ROW),
                    Some(last) => (last.y, NEXT_ROW),
                    None => (staff.bottom(), FIRST_ROW),
                };
                let like = |p: &Piece| sizes.iter().any(|s| (s - p.size).abs() < 0.03 * s);
                let known = sure || row.pieces.iter().all(like);
                if row.y - from < reach * sp && known && sung(k, &row) {
                    out.push(row);
                }
            }
            out
        })
        .collect()
}

/// Whether a text is a chord symbol, or what is left of one by its flat or
/// sharp ("maj7/A"), and can't be a word, as "A" and "Am" can.
fn only_a_chord(text: &str) -> bool {
    let sign = |c: char| c.is_ascii_digit() || matches!(c, '/' | '♭' | '♯');
    let chord = text.trim_end_matches('/');
    text.contains(sign)
        && is_word(text)
        && (parse_chord(chord).is_some() || parse_chord(&format!("C{chord}")).is_some())
}

fn is_word(text: &str) -> bool {
    text.chars().any(char::is_alphabetic)
}

/// The syllables of a staff's `rows`, the first of them its first verse.
/// `between` says what is printed between two pieces; `right` is where the
/// line ends.
pub fn syllables(rows: &[Row], right: f64, between: &Between) -> Vec<Syllable> {
    let mut out = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let verse = (index + 1).min(20) as u8;
        for (i, piece) in row.pieces.iter().enumerate() {
            let next = row.pieces.get(i + 1).map_or(right, |p| p.x0);
            let mut words = split(piece, verse);
            match words.last_mut() {
                Some(last) if last.then == AfterSyllable::Space => {
                    last.then = between(piece.x1, next, row);
                }
                Some(_) => {}
                // A hyphen or line by itself follows the one before it.
                None => {
                    let then = match piece.text.trim().chars().next() {
                        Some(c) if is_hyphen(c) => AfterSyllable::Hyphen,
                        Some('_') => AfterSyllable::Extender,
                        _ => continue,
                    };
                    let before = out.last_mut().filter(|s: &&mut Syllable| s.verse == verse);
                    if let Some(before) = before {
                        before.then = then;
                    }
                }
            }
            out.append(&mut words);
        }
    }
    out
}

fn is_hyphen(c: char) -> bool {
    matches!(c, '-' | '\u{AD}' | '\u{2010}'..='\u{2015}' | '\u{2212}')
}

/// The syllables of a piece, each where it is in it by how many characters
/// are before it.
fn split(piece: &Piece, verse: u8) -> Vec<Syllable> {
    let count = piece.text.chars().count().max(1) as f64;
    let x = |at: usize| piece.x0 + (piece.x1 - piece.x0) * at as f64 / count;
    let mut out: Vec<Syllable> = Vec::new();
    let mut open = false;
    let mut spaced = false;
    for (at, c) in piece.text.chars().enumerate() {
        if c.is_whitespace() {
            open = false;
            spaced = true;
        } else if is_hyphen(c) || c == '_' {
            open = false;
            spaced = false;
            if let Some(last) = out.last_mut() {
                last.then = if c == '_' {
                    AfterSyllable::Extender
                } else {
                    AfterSyllable::Hyphen
                };
            }
        } else if let (true, Some(last)) = (open, out.last_mut()) {
            last.x1 = x(at + 1);
            last.text.push(c);
        } else {
            out.push(Syllable {
                verse,
                x0: x(at),
                x1: x(at + 1),
                text: c.to_string(),
                then: AfterSyllable::Space,
                with_last: spaced && !out.is_empty(),
            });
            open = true;
        }
    }
    out
}

/// The lyrics under each of a scan's `staves`, all those of the page:
/// boxes of them among `found`, which the text reader has read. `clean` is
/// the page without its staff lines.
pub(crate) fn scan_lyrics(
    clean: &GrayImage,
    staves: &[StaffLayout],
    found: &[Found],
) -> Vec<Vec<Syllable>> {
    let area = |f: &Found| (f.x1 - f.x0) * (f.y1 - f.y0);
    let mut boxes: Vec<&Found> = found
        .iter()
        .filter(|f| f.class == LYRICS && f.text.as_ref().is_some_and(|t| !t.trim().is_empty()))
        .collect();
    boxes.sort_by(|a, b| area(b).total_cmp(&area(a)));
    // One mostly inside a larger one is the same text found twice.
    let mut kept: Vec<&Found> = Vec::new();
    for f in boxes {
        let inside = |o: &&Found| {
            let w = (f.x1.min(o.x1) - f.x0.max(o.x0)).max(0.0);
            let h = (f.y1.min(o.y1) - f.y0.max(o.y0)).max(0.0);
            w * h > 0.5 * area(f)
        };
        if !kept.iter().any(inside) {
            kept.push(f);
        }
    }
    let mut under: Vec<Vec<Piece>> = vec![Vec::new(); staves.len()];
    for f in kept {
        if let Some(k) = staff_over(staves, f.y()) {
            under[k].push(Piece {
                x0: f.x0,
                x1: f.x1,
                y: f.y(),
                size: 0.0,
                text: f.text.clone().unwrap_or_default(),
            });
        }
    }
    under
        .into_iter()
        .zip(staves)
        .map(|(pieces, layout)| {
            let sp = layout.staff.staff_space;
            let mut kept: Vec<Row> = Vec::new();
            for row in rows(pieces, 0.8 * sp) {
                let (from, reach) = match kept.last() {
                    Some(last) if row.pieces.len() >= SURE_ROW => (last.y, NEXT_SURE_ROW),
                    Some(last) => (last.y, NEXT_ROW),
                    None => (layout.staff.bottom(), FIRST_ROW),
                };
                if row.y - from < reach * sp {
                    kept.push(row);
                }
            }
            let line = |from: f64, to: f64, row: &Row| line_between(clean, (from, to), row.y, sp);
            let mut read = syllables(&kept, layout.right as f64, &line);
            // The start of a line is read as a full stop, much more often
            // than there is one before a line.
            for s in read
                .iter_mut()
                .filter(|s| s.then == AfterSyllable::Extender)
            {
                if let Some(word) = s.text.strip_suffix('.').filter(|w| is_word(w)) {
                    s.text = word.into();
                }
            }
            read
        })
        .collect()
}

/// The detector's class for lyrics.
pub const LYRICS: &str = "lyricsText";

/// The hyphen or line printed in the columns `from..to`, at a row of
/// lyrics whose boxes have their middle at `y`.
fn line_between(clean: &GrayImage, (from, to): (f64, f64), y: f64, sp: f64) -> AfterSyllable {
    let column = |x: f64| x.round().clamp(0.0, clean.width() as f64) as u32;
    let row = |y: f64| y.round().clamp(0.0, clean.height() as f64) as u32;
    let (left, right) = (column(from + 0.08 * sp), column(to - 0.08 * sp));
    let (top, bottom) = (row(y - 0.6 * sp), row(y + 0.9 * sp));
    // The ink of a column, if it is no higher than a line is thick.
    let thin = |x: u32| -> Option<f64> {
        let mut ink = (top..bottom).filter(|&y| clean.get_pixel(x, y).0[0] < 128);
        let first = ink.next()?;
        let last = ink.next_back().unwrap_or(first);
        ((last - first) as f64 <= 0.4 * sp).then_some((first + last) as f64 / 2.0)
    };
    // The first run of such columns that is long enough.
    let mut run: Vec<f64> = Vec::new();
    let mut runs: Vec<Vec<f64>> = Vec::new();
    for x in left..right {
        match thin(x) {
            Some(y) if run.last().is_none_or(|&last| (last - y).abs() < 0.3 * sp) => run.push(y),
            other => {
                runs.push(std::mem::take(&mut run));
                run.extend(other);
            }
        }
    }
    runs.push(run);
    let long = |run: &&Vec<f64>| run.len() as f64 >= 0.25 * sp;
    let Some(run) = runs.iter().find(long) else {
        return AfterSyllable::Space;
    };
    if run.len() as f64 > 1.6 * sp {
        AfterSyllable::Extender
    } else {
        AfterSyllable::Hyphen
    }
}

/// How much worse it is, in staff spaces from its note, to leave a syllable
/// out, to sing two on one note, and the same if they are one text.
const LEFT_OUT: f64 = 6.0;
const SHARED: f64 = 3.5;
const SHARED_TEXT: f64 = 1.0;

/// Which of the notes at the columns `notes` (from left to right) each of a
/// verse's `syllables` is sung on, in the same order; `None` for one that is
/// at no note. And how far they are from them, all in all.
pub fn sung_on(syllables: &[&Syllable], notes: &[f64], sp: f64) -> (Vec<Option<usize>>, f64) {
    // cost[i][n]: the least for the first i syllables if the notes from n on
    // are free (the last one taken is n - 1).
    let away = |s: &Syllable, x: f64| {
        let centred = ((s.x0 + s.x1) / 2.0 - x).abs();
        let starting = (s.x0 + 0.6 * sp - x).abs() + 0.3 * sp;
        centred.min(starting) / sp
    };
    #[derive(Clone, Copy)]
    enum Step {
        LeftOut,
        Shared,
        /// The one before it took the notes up to here.
        After(usize),
    }
    let count = notes.len();
    let mut cost = vec![f64::INFINITY; count + 1];
    cost[0] = 0.0;
    let mut steps: Vec<Vec<Step>> = Vec::new();
    for s in syllables {
        let mut next = vec![f64::INFINITY; count + 1];
        let mut how = vec![Step::LeftOut; count + 1];
        // The best so far of those that leave note n - 1 free.
        let mut best = (f64::INFINITY, 0);
        for n in 0..=count {
            next[n] = cost[n] + LEFT_OUT;
            if n == 0 {
                continue;
            }
            if cost[n - 1] < best.0 {
                best = (cost[n - 1], n - 1);
            }
            let away = away(s, notes[n - 1]);
            if best.0 + away < next[n] {
                next[n] = best.0 + away;
                how[n] = Step::After(best.1);
            }
            let shared = if s.with_last { SHARED_TEXT } else { SHARED };
            if cost[n] + away + shared < next[n] {
                next[n] = cost[n] + away + shared;
                how[n] = Step::Shared;
            }
        }
        cost = next;
        steps.push(how);
    }
    let mut at = (0..=count)
        .min_by(|&a, &b| cost[a].total_cmp(&cost[b]))
        .unwrap_or(0);
    let total = cost[at];
    let mut out = vec![None; syllables.len()];
    for (i, how) in steps.iter().enumerate().rev() {
        match how[at] {
            Step::LeftOut => {}
            Step::Shared => out[i] = at.checked_sub(1),
            Step::After(before) => {
                out[i] = Some(at - 1);
                at = before;
            }
        }
    }
    (out, total)
}

/// What is sung on a note.
#[derive(Debug, PartialEq)]
pub(crate) struct Sung {
    /// Which note, among those of its voice.
    pub note: usize,
    /// Whether that is voice 2.
    pub lower: bool,
    pub verse: u8,
    pub text: String,
    pub then: AfterSyllable,
}

/// How much nearer a verse has to be to the notes of voice 2 to be theirs,
/// in staff spaces all in all.
const LOWER: f64 = 5.0;

/// What is sung on each note: `syllables` of any verses put together by
/// note and verse. Each verse is that of the voice whose notes it fits
/// best, `voices` being the columns of voice 1's notes and of voice 2's.
pub(crate) fn on_notes(syllables: &[Syllable], voices: &[Vec<f64>; 2], sp: f64) -> Vec<Sung> {
    let mut out: Vec<Sung> = Vec::new();
    let verses = syllables.iter().map(|s| s.verse).max().unwrap_or(0);
    for verse in 1..=verses {
        let sung: Vec<&Syllable> = syllables.iter().filter(|s| s.verse == verse).collect();
        let (mut notes, away) = sung_on(&sung, &voices[0], sp);
        let mut lower = false;
        if voices[0] != voices[1] {
            let (theirs, nearer) = sung_on(&sung, &voices[1], sp);
            if nearer + LOWER < away {
                (notes, lower) = (theirs, true);
            }
        }
        for (s, note) in sung.iter().zip(notes) {
            let Some(note) = note else { continue };
            match out.last_mut() {
                Some(last) if (last.note, last.verse) == (note, verse) => {
                    let joint = if last.then == AfterSyllable::Hyphen {
                        "-"
                    } else {
                        " "
                    };
                    last.text = format!("{}{joint}{}", last.text, s.text);
                    last.then = s.then;
                }
                _ => out.push(Sung {
                    note,
                    lower,
                    verse,
                    text: s.text.clone(),
                    then: s.then,
                }),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::staff::Staff;
    use image::Luma;

    const SP: f64 = 10.0;

    fn staff(top: f64) -> StaffLayout {
        StaffLayout {
            staff: Staff {
                line_ys: [0.0, 1.0, 2.0, 3.0, 4.0].map(|i| top + i * SP),
                staff_space: SP,
                line_thickness: 1.0,
            },
            left: 0,
            right: 600,
            barlines: Vec::new(),
        }
    }

    fn piece(x: f64, y: f64, text: &str) -> Piece {
        let half = 3.0 * text.chars().count() as f64;
        Piece {
            x0: x - half,
            x1: x + half,
            y,
            size: 19.0,
            text: text.into(),
        }
    }

    fn sung(rows: &[Row], notes: &[f64]) -> Vec<(usize, u8, String)> {
        let nothing = |_: f64, _: f64, _: &Row| AfterSyllable::Space;
        let voices = [notes.to_vec(), notes.to_vec()];
        let notes = on_notes(&syllables(rows, 600.0, &nothing), &voices, SP);
        let sign = |then| match then {
            AfterSyllable::Space => "",
            AfterSyllable::Hyphen => "-",
            AfterSyllable::Extender => "_",
        };
        notes
            .into_iter()
            .map(|s| (s.note, s.verse, s.text + sign(s.then)))
            .collect()
    }

    #[test]
    fn syllables_go_to_their_notes_in_order() {
        let notes = [100.0, 140.0, 180.0, 260.0, 300.0];
        let row = Row {
            y: 0.0,
            pieces: vec![
                piece(100.0, 0.0, "Glo"),
                piece(120.0, 0.0, "-"),
                // Pushed to the right by the one before.
                piece(158.0, 0.0, "ri"),
                piece(184.0, 0.0, "a"),
                // Two words on one note.
                piece(300.0, 0.0, "I am"),
            ],
        };
        let says = |n, text: &str| (n, 1, text.to_string());
        assert_eq!(
            sung(&[row], &notes),
            [
                says(0, "Glo-"),
                says(1, "ri"),
                says(2, "a"),
                says(4, "I am")
            ]
        );
    }

    #[test]
    fn a_verse_goes_to_the_voice_it_is_printed_at() {
        let row = |y: f64, at: [f64; 3], texts: [&str; 3]| Row {
            y,
            pieces: at.iter().zip(texts).map(|(&x, t)| piece(x, y, t)).collect(),
        };
        let voices = [[100.0, 300.0, 340.0], [100.0, 180.0, 240.0]];
        let rows = [
            row(0.0, voices[0], ["oo", "la", "oo"]),
            row(20.0, voices[1], ["dom", "ba", "dom"]),
        ];
        let nothing = |_: f64, _: f64, _: &Row| AfterSyllable::Space;
        let sung = on_notes(
            &syllables(&rows, 600.0, &nothing),
            &voices.map(Vec::from),
            SP,
        );
        let sung: Vec<_> = sung.iter().map(|s| (s.note, s.lower, s.verse)).collect();
        assert_eq!(
            sung,
            [
                (0, false, 1),
                (1, false, 1),
                (2, false, 1),
                (0, true, 2),
                (1, true, 2),
                (2, true, 2)
            ]
        );
    }

    #[test]
    fn words_read_in_one_box_are_told_apart() {
        let row = Row {
            y: 0.0,
            pieces: vec![Piece {
                x0: 90.0,
                x1: 210.0,
                ..piece(0.0, 0.0, "lit-tle star")
            }],
        };
        let says = |n, text: &str| (n, 1, text.to_string());
        assert_eq!(
            sung(&[row], &[105.0, 145.0, 190.0]),
            [says(0, "lit-"), says(1, "tle"), says(2, "star")]
        );
    }

    #[test]
    fn rows_of_lyrics_are_told_from_other_text() {
        let staves = [staff(100.0), staff(300.0)];
        let notes: Vec<f64> = (0..5).map(|i| 100.0 + 80.0 * i as f64).collect();
        let row = |y: f64, texts: [&str; 5]| -> Vec<Piece> {
            let at = notes.iter().zip(texts);
            at.map(|(&x, text)| piece(x, y, text)).collect()
        };
        let mut pieces = row(170.0, ["Oh", "how", "I", "love", "you"]);
        pieces.extend(row(192.0, ["And", "how", "you", "love", "me"]));
        // The chords of the staff below, and its lyrics, one word of them.
        pieces.extend(row(280.0, ["Am", "D7", "G", "C", "F"]));
        pieces.push(piece(180.0, 370.0, "Yes"));
        // More of them, in line with the lyrics and in pieces.
        pieces.push(piece(260.0, 192.0, "G7"));
        pieces.push(piece(300.0, 192.0, "maj7/A"));
        // At no note.
        pieces.push(piece(230.0, 395.0, "Swing"));
        let rows = printed_rows(&staves, pieces, &[notes.clone(), notes.clone()]);
        let texts = |rows: &[Row]| -> Vec<Vec<String>> {
            rows.iter()
                .map(|r| r.pieces.iter().map(|p| p.text.clone()).collect())
                .collect()
        };
        assert_eq!(
            texts(&rows[0]),
            [
                ["Oh", "how", "I", "love", "you"],
                ["And", "how", "you", "love", "me"]
            ]
        );
        assert_eq!(texts(&rows[1]), [["Yes"]]);
    }

    #[test]
    fn hyphens_and_lines_are_seen_on_a_scan() {
        let mut page = GrayImage::from_pixel(600, 200, Luma([255]));
        let mut line = |x0: u32, x1: u32, y: u32| {
            for x in x0..x1 {
                page.put_pixel(x, y, Luma([0]));
                page.put_pixel(x, y + 1, Luma([0]));
            }
        };
        line(145, 150, 170);
        line(330, 480, 175);
        let found: Vec<Found> = [
            (100.0, "Ho"),
            (200.0, "ly"),
            (300.0, "night."),
            (500.0, "o"),
        ]
        .map(|(x, text)| Found {
            class: LYRICS.into(),
            score: 0.9,
            x0: x - 15.0,
            y0: 162.0,
            x1: x + 15.0,
            y1: 177.0,
            text: Some(text.into()),
        })
        .to_vec();
        let read = scan_lyrics(&page, &[staff(100.0)], &found).remove(0);
        let read: Vec<_> = read.iter().map(|s| (s.text.as_str(), s.then)).collect();
        use AfterSyllable::{Extender, Hyphen, Space};
        assert_eq!(
            read,
            [
                ("Ho", Hyphen),
                ("ly", Space),
                ("night", Extender),
                ("o", Space)
            ]
        );
    }
}

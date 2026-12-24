//! Text around a staff: what a line of it is (a tempo mark, words to
//! keep, or something read elsewhere or not at all), the same for a vector
//! PDF's glyphs as for what the text reader reads on a scan; and on a
//! scan, the chord symbols, rehearsal marks and lines of text in the
//! detector's boxes.

use transcribr_sanitize::RawMarkingKind as K;

use crate::layout::StaffLayout;
use crate::learned::Found;

/// A character of the music font (SMuFL's private use area).
pub fn is_music(ch: char) -> bool {
    ('\u{E000}'..='\u{F8FF}').contains(&ch)
}

/// A metronome mark's note, as the music font's glyph or as the text
/// reader reads it: the denominator of its value (4 for a quarter).
pub fn metronome_note(ch: char) -> Option<u32> {
    Some(match ch as u32 {
        0xECA2 | 0xE1D2 | 0x1D15D => 1,
        0xECA3 | 0xECA4 | 0xE1D3 | 0xE1D4 | 0x1D157 => 2,
        0xECA5 | 0xECA6 | 0xE1D5 | 0xE1D6 => 4,
        0xECA7 | 0xECA8 | 0xE1D7 | 0xE1D8 => 8,
        0xECA9 | 0xECAA | 0xE1D9 | 0xE1DA | 0x1D158 => 16,
        _ => match ch {
            '♩' => 4,
            '♪' => 8,
            _ => return None,
        },
    })
}

/// What a tuplet's number says: how many notes, and for a ratio ("4:7")
/// in the time of how many. `None` if `text` isn't a tuplet's number.
pub fn tuplet_ratio(text: &str) -> Option<(u8, Option<u8>)> {
    let number = |t: &str| {
        let plain = !t.starts_with('0') && t.chars().all(|c| c.is_ascii_digit());
        plain.then(|| t.parse::<u8>().ok()).flatten()
    };
    let (n, m) = match text.split_once(':') {
        Some((n, m)) => (number(n)?, Some(number(m)?)),
        None => (number(text)?, None),
    };
    ((2..=15).contains(&n) && m.is_none_or(|m| m <= 16 && m != n)).then_some((n, m))
}

/// Whether `text` is chord symbols run together ("A♭6/9E♭6sus2"): split
/// before each note name that follows something else, every piece reads
/// as a chord.
pub fn chord_sequence(text: &str) -> bool {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut pieces: Vec<String> = Vec::new();
    for c in compact.chars() {
        let starts = matches!(c, 'A'..='G') && pieces.last().is_some_and(|p| !p.ends_with('/'));
        if starts || pieces.is_empty() {
            pieces.push(String::new());
        }
        pieces.last_mut().unwrap().push(c);
    }
    !pieces.is_empty()
        && pieces
            .iter()
            .all(|p| transcribr_sanitize::parse_chord(p).is_some())
}

/// A line of text by a staff: its left and right edges, its baseline (or
/// its bottom), its size, and what it says.
pub type TextLine = (f64, f64, f64, f64, String);

/// A line of text over a page's first staff, and the box around it.
#[derive(Clone, Debug, PartialEq)]
pub struct HeaderLine {
    pub text: String,
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

/// The markings among `lines`, by a staff from `top` to `bottom` whose
/// lines run from `left` to `right`, with staff space `sp`: tempo marks
/// and words worth keeping, with their left edge and whether they're
/// under the staff. Lyrics, credits, jumps, chord symbols and numbers
/// are left out.
pub fn text_markings(
    lines: &[TextLine],
    (left, right): (f64, f64),
    (top, bottom): (f64, f64),
    sp: f64,
) -> Vec<(f64, K, bool)> {
    let mut out = Vec::new();
    // A row of four or more separate words on one baseline is lyrics.
    let lyric_rows: Vec<f64> = lines
        .iter()
        .map(|l| l.2)
        .filter(|&y| {
            lines
                .iter()
                .filter(|o| (o.2 - y).abs() < 0.25 * o.3)
                .count()
                >= 4
        })
        .collect();
    for (x0, x1, y, size, raw) in lines {
        let (x0, x1, y, size) = (*x0, *x1, *y, *size);
        let text: String = raw
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace('ﬁ', "fi")
            .replace('ﬂ', "fl");
        if text.is_empty() || lyric_rows.iter().any(|&r| (r - y).abs() < 0.25 * size) {
            continue;
        }
        // Credits ("Arr: …"), set high and flush with the right margin.
        if x1 > right - 1.5 * sp && y < top - 3.0 * sp {
            continue;
        }
        // A metronome mark: note glyph, "=", a number.
        if let Some(note) = text.chars().find_map(metronome_note) {
            let after_note = text
                .chars()
                .skip_while(|&c| metronome_note(c).is_none())
                .nth(1);
            let dotted = text.contains('\u{ECB7}') || after_note == Some('.');
            // The number after "=", or after the note where the "=" isn't
            // read.
            let digits: String = match text.split_once('=') {
                Some((_, after)) => after.chars().filter(|c| c.is_ascii_digit()).collect(),
                None => text
                    .chars()
                    .skip_while(|&c| metronome_note(c).is_none())
                    .skip_while(|c| !c.is_ascii_digit())
                    .take_while(|c| c.is_ascii_digit())
                    .collect(),
            };
            if let Ok(per_minute) = digits.parse::<u32>() {
                out.push((
                    x0.max(left),
                    K::Tempo {
                        beat_den: note,
                        dotted,
                        per_minute,
                    },
                    false,
                ));
            }
            continue;
        }
        let lower = text.to_lowercase();
        let jump = lower.contains("d.s.")
            || lower.contains("d.c.")
            || lower.contains("to coda")
            || lower
                .split(|c: char| !c.is_alphabetic())
                .any(|w| w == "fine");
        // "(4)": how many times through, worth keeping; bare numbers
        // (measure numbers) and ending labels are not text.
        let count = text.starts_with('(')
            && text.ends_with(')')
            && text[1..text.len() - 1].chars().all(|c| c.is_ascii_digit());
        if !count
            && (jump
                || chord_sequence(&text)
                || text.chars().any(is_music)
                || !text.chars().any(|c| c.is_alphabetic()))
        {
            continue;
        }
        out.push((x0.max(left), K::Words(text), y > bottom));
    }
    out
}

/// What the text boxes the detector found say, by staff: chord symbols
/// (left edge, the middle of the root, which decides the measure, and
/// text), the rehearsal marks, tempo marks and words among them, and the
/// jumps (a column in their measure, and text).
pub(crate) type StaffText = (
    Vec<(f64, f64, String)>,
    Vec<(f64, K, bool)>,
    Vec<(f64, String)>,
);

/// The "To" (a word among `found`) of the coda sign `sign`, if it is the
/// end of a "To ⊕": the place to jump from, not the coda.
pub(crate) fn to_before<'a>(sign: &Found, found: &'a [Found]) -> Option<&'a Found> {
    found
        .iter()
        .filter(|f| f.class != "coda" && f.y0 < sign.y1 && f.y1 > sign.y0)
        .find(|f| before_sign(sign, f, f.text.as_deref().unwrap_or_default()))
}

/// Whether `text`, in the box `f`, is the "To" of the coda sign `sign`
/// (its box can take in the sign, read as something else: "To 4").
fn before_sign(sign: &Found, f: &Found, text: &str) -> bool {
    let h = sign.y1 - sign.y0;
    let word = text.split_whitespace().next().unwrap_or_default();
    word.eq_ignore_ascii_case("to") && f.x0 < sign.x0 && f.x1 > sign.x0 - h && f.x1 < sign.x1 + h
}

/// Whether `text`, read on a scan, is a jump ("D.S. al Coda"): what so
/// little else looks like that it can be kept when not read as surely.
pub fn is_jump(text: &str) -> bool {
    jump(text).is_some()
}

/// The jump that a line of text on a scan is, if it is one, with the
/// letters that matter put right: "Ds. al coda" is "D.S. al Coda".
fn jump(text: &str) -> Option<String> {
    let letters = |w: &str| -> String {
        let only = w.chars().filter(|c| c.is_alphabetic());
        only.flat_map(char::to_lowercase).collect()
    };
    let mut words: Vec<String> = Vec::new();
    let mut is_jump = false;
    for word in text.split_whitespace() {
        let plain = letters(word);
        let before = words.last().map(|w| letters(w)).unwrap_or_default();
        // "D. S." read as two words.
        let halves = before == "d" && matches!(plain.as_str(), "s" | "c") && word.contains('.');
        let initials = if halves {
            format!("d{plain}")
        } else {
            plain.clone()
        };
        let abbreviated =
            halves || word.contains(['.', ',', '-']) || word.chars().all(|c| c.is_uppercase());
        // A chord symbol can follow without a space: "To CodaA♭6".
        let coda = plain.starts_with("coda");
        match initials.as_str() {
            // (Or with a letter read twice.)
            "ds" | "dc" | "dds" | "ddc" | "dss" | "dcc" if abbreviated => {
                if halves {
                    words.pop();
                }
                words.push(
                    if initials.ends_with('s') {
                        "D.S."
                    } else {
                        "D.C."
                    }
                    .into(),
                );
                is_jump = true;
            }
            "fine" => {
                words.push("Fine".into());
                is_jump = true;
            }
            _ if coda && before == "to" => {
                words.pop();
                words.extend(["To".to_string(), "Coda".to_string()]);
                return Some(words.join(" "));
            }
            _ if coda && is_jump => {
                // "a Coda", "al Coda".
                if before.starts_with('a') && before.len() <= 2 {
                    words.pop();
                    words.push("al".into());
                }
                words.push("Coda".into());
            }
            _ => words.push(word.to_string()),
        }
    }
    is_jump.then(|| words.join(" "))
}

/// The text in `found` (boxes the text reader has read) around each of a
/// page's `staves`.
pub(crate) fn scan_text(staves: &[StaffLayout], found: &[Found], height: f64) -> Vec<StaffText> {
    let mut near: Vec<Vec<(&Found, &str)>> = vec![Vec::new(); staves.len()];
    let mut read: Vec<(&Found, &str)> = found
        .iter()
        .filter(|f| {
            matches!(
                f.class.as_str(),
                "chordText" | "rehearsalText" | "text" | "metNote"
            )
        })
        .filter_map(|f| Some((f, f.text.as_deref().filter(|t| !t.is_empty())?)))
        .collect();
    // The largest first; a box mostly inside one kept already is the same
    // text found twice (or a line of words found in pieces, and read whole
    // from the first piece to where its ink ends).
    let area = |f: &Found| (f.x1 - f.x0) * (f.y1 - f.y0);
    read.sort_by(|a, b| area(b.0).total_cmp(&area(a.0)));
    let mut kept: Vec<(&Found, &str)> = Vec::new();
    for (f, text) in read {
        let area = ((f.x1 - f.x0) * (f.y1 - f.y0)).max(1.0);
        let inside = |o: &Found| {
            let w = (f.x1.min(o.x1) - f.x0.max(o.x0)).max(0.0);
            let h = (f.y1.min(o.y1) - f.y0.max(o.y0)).max(0.0);
            w * h / area
        };
        // But a chord symbol or a rehearsal mark is not part of words that
        // were found less surely, in a box too large.
        let own = |o: &Found| {
            o.class == "text"
                && matches!(f.class.as_str(), "chordText" | "rehearsalText")
                && f.score > o.score
        };
        if kept.iter().all(|(o, _)| inside(o) < 0.5 || own(o)) {
            kept.push((f, text));
        }
    }
    // A running title or page number, by the page's top or bottom edge
    // beyond its first or last staff, isn't the music's.
    let first = staves
        .iter()
        .map(|s| s.staff.top())
        .fold(f64::INFINITY, f64::min);
    let last = staves
        .iter()
        .map(|s| s.staff.bottom())
        .fold(f64::NEG_INFINITY, f64::max);
    let sp = staves.first().map_or(0.0, |s| s.staff.staff_space);
    let margin = |f: &Found| {
        (f.y0 > 0.9 * height && f.y0 > last + 3.5 * sp)
            || (f.y1 < 0.08 * height && f.y1 < first - 3.5 * sp)
    };
    for (f, text) in kept {
        if margin(f) && !is_jump(text) {
            continue;
        }
        let over = (f.class == "rehearsalText").then(|| staff_under(f, staves));
        if let Some(k) = over.flatten().or_else(|| staff_of(f, staves)) {
            near[k].push((f, text));
        }
    }
    staves
        .iter()
        .zip(near)
        .map(|(layout, mut near)| {
            let staff = &layout.staff;
            let sp = staff.staff_space;
            near.sort_by(|a, b| a.0.x0.total_cmp(&b.0.x0));
            let mut chords = Vec::new();
            let mut marks = Vec::new();
            let mut pieces: Vec<&(&Found, &str)> = Vec::new();
            for item in &near {
                let (f, text) = *item;
                match f.class.as_str() {
                    "chordText" => chords.extend(chord_symbols(f, text)),
                    "rehearsalText" if !text.chars().any(is_music) => {
                        let middle = (f.x0 + f.x1) / 2.0;
                        marks.push((
                            middle.max(layout.left as f64),
                            K::Rehearsal(text.into()),
                            false,
                        ));
                    }
                    "rehearsalText" => {}
                    _ => pieces.push(item),
                }
            }
            // Boxes on one line, close together, are one line of text (a
            // tempo mark's note and its "= 120").
            let mut lines: Vec<TextLine> = Vec::new();
            for (f, text) in pieces {
                let h = f.y1 - f.y0;
                let joined = lines.iter_mut().rev().find(|l| {
                    (l.2 - f.y1).abs() < 0.5 * l.3.max(h)
                        && f.x0 - l.1 < 1.2 * l.3.max(h)
                        && f.x0 >= l.0
                });
                match joined {
                    Some(l) => {
                        l.1 = l.1.max(f.x1);
                        l.4.push(' ');
                        l.4.push_str(text);
                    }
                    None => lines.push((f.x0, f.x1, f.y1, h, text.to_string())),
                }
            }
            // An instrument's name, left of the staff, isn't its text.
            lines.retain(|l| l.1 > layout.left as f64);
            let mut jumps = Vec::new();
            lines.retain(|(x0, x1, y, h, text)| {
                let Some(jump) = jump(text) else {
                    // The "To" of a coda sign is read with it, in `form`.
                    let line = Found {
                        class: "text".into(),
                        score: 1.0,
                        x0: *x0,
                        y0: y - h,
                        x1: *x1,
                        y1: *y,
                        text: None,
                    };
                    return !found
                        .iter()
                        .filter(|f| f.class == "coda" && line.y0 < f.y1 && line.y1 > f.y0)
                        .any(|f| before_sign(f, &line, text));
                };
                // "To Coda" can run on past the end of its measure; the
                // others end at it.
                let at = if jump.ends_with("To Coda") {
                    x0 + 0.5 * sp
                } else {
                    x1 - sp
                };
                jumps.push((at, jump));
                false
            });
            let edges = (layout.left as f64, layout.right as f64);
            marks.extend(text_markings(
                &lines,
                edges,
                (staff.top(), staff.bottom()),
                sp,
            ));
            (chords, marks, jumps)
        })
        .collect()
}

/// The chord symbols in a box: one, or several read together on a line.
fn chord_symbols(f: &Found, text: &str) -> Vec<(f64, f64, String)> {
    let h = f.y1 - f.y0;
    let root = |x: f64| x + 0.35 * h;
    if transcribr_sanitize::parse_chord(text).is_some() {
        return vec![(f.x0, root(f.x0), text.to_string())];
    }
    // Words placed by how far along the text they start.
    let count = text.chars().count().max(1) as f64;
    let mut out = Vec::new();
    let mut at = 0;
    for word in text.split(' ') {
        let x = f.x0 + (f.x1 - f.x0) * at as f64 / count;
        at += word.chars().count() + 1;
        if transcribr_sanitize::parse_chord(word).is_some() {
            out.push((x, root(x), word.to_string()));
        }
    }
    out
}

/// How far from a staff its text can be, in staff spaces.
const TEXT_REACH: f64 = 9.0;

/// The staff a rehearsal mark is over: the next one below it, even if it
/// is printed high, nearer the staff above.
fn staff_under(f: &Found, staves: &[StaffLayout]) -> Option<usize> {
    let y = f.y();
    let below = |s: &StaffLayout| s.staff.top() - y;
    staves
        .iter()
        .enumerate()
        .filter(|(_, s)| f.x1 > s.left as f64 - 8.0 * s.staff.staff_space && f.x0 < s.right as f64)
        .filter(|(_, s)| (0.0..TEXT_REACH * s.staff.staff_space).contains(&below(s)))
        .min_by(|a, b| below(a.1).total_cmp(&below(b.1)))
        .map(|(k, _)| k)
}

/// The staff a text box belongs to: the nearest within nine spaces, but
/// one just above a staff (chord symbols, tempo and rehearsal marks) is
/// that staff's, even if the one above it is about as near.
fn staff_of(f: &Found, staves: &[StaffLayout]) -> Option<usize> {
    let y = f.y();
    let away = |s: &StaffLayout| (s.staff.top() - y).max(y - s.staff.bottom()).max(0.0);
    let (k, d) = staves
        .iter()
        .enumerate()
        .filter(|(_, s)| f.x1 > s.left as f64 - 8.0 * s.staff.staff_space && f.x0 < s.right as f64)
        .map(|(k, s)| {
            let over = y < s.staff.top();
            (k, away(s) * if over { 0.75 } else { 1.0 })
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    (d < TEXT_REACH * staves[k].staff.staff_space).then_some(k)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tuplet_s_number_is_plain_or_a_ratio() {
        assert_eq!(tuplet_ratio("3"), Some((3, None)));
        assert_eq!(tuplet_ratio("11"), Some((11, None)));
        assert_eq!(tuplet_ratio("4:7"), Some((4, Some(7))));
        for not in [
            "", ":", "1", "4:", ":7", "4:4", "03", "40", "4:7:8", "A", "3a",
        ] {
            assert_eq!(tuplet_ratio(not), None, "{not}");
        }
    }
    use crate::staff::Staff;

    const SP: f64 = 10.0;

    fn staff(top: f64) -> StaffLayout {
        StaffLayout {
            staff: Staff {
                line_ys: [0.0, 1.0, 2.0, 3.0, 4.0].map(|i| top + i * SP),
                staff_space: SP,
                line_thickness: 1.0,
            },
            left: 50,
            right: 900,
            barlines: Vec::new(),
        }
    }

    fn read(class: &str, x: (f64, f64), y: (f64, f64), text: &str) -> Found {
        Found {
            class: class.into(),
            score: 0.9,
            x0: x.0,
            y0: y.0,
            x1: x.1,
            y1: y.1,
            text: Some(text.into()),
        }
    }

    #[test]
    fn jumps_are_told_from_other_words() {
        for (read, says) in [
            ("D.S. al Coda", Some("D.S. al Coda")),
            ("After solos Ds. a coda", Some("After solos D.S. al Coda")),
            ("D. C. al fine", Some("D.C. al Fine")),
            ("To CodaA♭6", Some("To Coda")),
            ("DS for solos", Some("D.S. for solos")),
            ("DDC. For solos", Some("D.C. For solos")),
            ("Fine", Some("Fine")),
            ("Coda", None),
            ("Ds", None),
            ("Open for solos", None),
            ("D", None),
        ] {
            assert_eq!(jump(read).as_deref(), says, "{read}");
        }
        let staves = [staff(100.0)];
        let sign = Found {
            text: None,
            ..read("coda", (300.0, 330.0), (50.0, 80.0), "")
        };
        let found = [
            read("text", (275.0, 295.0), (56.0, 74.0), "To"),
            sign,
            read("text", (700.0, 860.0), (60.0, 78.0), "D.S. al Coda"),
        ];
        let (_, marks, jumps) = scan_text(&staves, &found, 400.0).remove(0);
        assert!(marks.is_empty());
        assert_eq!(jumps, [(850.0, "D.S. al Coda".into())]);
    }

    #[test]
    fn words_in_too_large_a_box_leave_the_surer_marks_in_it() {
        let staves = [staff(100.0)];
        let mut words = read("text", (300.0, 480.0), (56.0, 84.0), "Solo pickup");
        let mark = read("rehearsalText", (300.0, 320.0), (58.0, 82.0), "A");
        let chord = read("chordText", (450.0, 478.0), (60.0, 80.0), "E7");
        let marks = |words: &Found| {
            let found = [words.clone(), mark.clone(), chord.clone()];
            let (chords, marks, _) = scan_text(&staves, &found, 400.0).remove(0);
            (chords.len(), marks.len())
        };
        words.score = mark.score - 0.3;
        assert_eq!(marks(&words), (1, 2));
        words.score = mark.score + 0.05;
        assert_eq!(marks(&words), (0, 1));
    }

    #[test]
    fn a_rehearsal_mark_goes_to_the_staff_below_it() {
        // Its middle is 3.5 spaces under the first staff and 7.5 over the
        // second.
        let staves = [staff(100.0), staff(250.0)];
        let found = [read("rehearsalText", (300.0, 330.0), (166.0, 184.0), "29")];
        let text = scan_text(&staves, &found, 400.0);
        assert!(text[0].1.is_empty());
        assert_eq!(text[1].1, [(315.0, K::Rehearsal("29".into()), false)]);
    }

    #[test]
    fn chords_rehearsal_tempo_and_words_go_to_their_staff() {
        let staves = [staff(100.0), staff(250.0)];
        let found = [
            // Over the first staff: a tempo mark in two boxes, a chord, a
            // rehearsal mark.
            read("metNote", (60.0, 68.0), (40.0, 56.0), "♩"),
            read("text", (72.0, 100.0), (42.0, 56.0), "= 132"),
            // Over the second, a tempo read without its "=".
            read("text", (60.0, 100.0), (190.0, 206.0), "♩ 96"),
            read("chordText", (200.0, 240.0), (70.0, 84.0), "B♭7"),
            read("rehearsalText", (300.0, 316.0), (60.0, 78.0), "A"),
            // Under it, an instruction; over the second, two chords read
            // as one.
            read("text", (400.0, 460.0), (160.0, 172.0), "Solo"),
            read("chordText", (500.0, 580.0), (220.0, 234.0), "Cm7 F7"),
            // Lyrics and a page number are no text to keep.
            read("text", (800.0, 812.0), (160.0, 172.0), "12"),
        ];
        let read = scan_text(&staves, &found, 400.0);
        assert_eq!(read[0].0, [(200.0, 204.9, "B♭7".to_string())]);
        assert_eq!(
            read[0].1,
            [
                (308.0, K::Rehearsal("A".into()), false),
                (
                    60.0,
                    K::Tempo {
                        beat_den: 4,
                        dotted: false,
                        per_minute: 132
                    },
                    false
                ),
                (400.0, K::Words("Solo".into()), true),
            ]
        );
        assert_eq!(
            read[1].1,
            [(
                60.0,
                K::Tempo {
                    beat_den: 4,
                    dotted: false,
                    per_minute: 96
                },
                false
            )]
        );
        let chords: Vec<_> = read[1]
            .0
            .iter()
            .map(|c| (c.0.round(), c.2.as_str()))
            .collect();
        assert_eq!(chords, [(500.0, "Cm7"), (553.0, "F7")]);
    }
}

//! Chord symbols as printed ("B♭7(♭9)/D", "F#m7♭5", "E♭Δ", "N.C.")
//! read into a root, a MusicXML chord kind, alterations and a bass.

use transcribr_ir::{ChordKind, ChordNote, Degree, DegreeKind, Harmony, Rational, Step};

/// What [`parse`] makes of a chord symbol (its offset is set later).
pub fn parse(printed: &str) -> Option<Harmony> {
    let text: String = printed.chars().filter_map(normalize).collect();
    let compact: String = text
        .chars()
        .filter(|c| !matches!(c, '(' | ')' | ',' | ' '))
        .collect();
    if matches!(compact.to_lowercase().as_str(), "n.c." | "nc" | "n.c") {
        return Some(Harmony {
            offset: Rational::ZERO,
            root: None,
            kind: ChordKind::None,
            text: printed.trim().to_string(),
            bass: None,
            degrees: Vec::new(),
        });
    }
    // "/G": the chord goes on, over another bass note.
    if let Some(bass) = compact.strip_prefix('/').and_then(note) {
        if bass.1.is_empty() {
            return Some(Harmony {
                offset: Rational::ZERO,
                root: None,
                kind: ChordKind::None,
                text: String::new(),
                bass: Some(bass.0),
                degrees: Vec::new(),
            });
        }
    }
    let (root, rest) = note(&compact)?;
    // A slash before a note name at the end is the bass ("6/9" is not).
    let (suffix, bass) = match rest.rfind('/') {
        Some(i) => match note(&rest[i + 1..]) {
            Some((bass, "")) => (&rest[..i], Some(bass)),
            _ => (rest, None),
        },
        None => (rest, None),
    };
    let (kind, degrees) = kind(suffix)?;
    // The text after the root as printed, for showing it as written.
    let printed_suffix = {
        let mut chars = printed.trim().chars();
        chars.next();
        let after: String = chars.collect();
        let after = after.trim_start_matches(['b', '#', '♭', '♯']);
        match after.rfind('/') {
            Some(i) if bass.is_some() => after[..i].to_string(),
            _ => after.to_string(),
        }
    };
    Some(Harmony {
        offset: Rational::ZERO,
        root: Some(root),
        kind,
        text: printed_suffix,
        bass,
        degrees,
    })
}

/// One character in plain spelling: flats and sharps as `b` and `#`,
/// the major-seventh triangle as `^`, the SMuFL chord-symbol glyphs as
/// what they stand for.
fn normalize(c: char) -> Option<char> {
    Some(match c {
        '♭' | '\u{E260}' | '\u{ED60}' => 'b',
        '♯' | '\u{E262}' | '\u{ED62}' => '#',
        '♮' | '\u{E261}' | '\u{ED61}' => return None,
        'Δ' | '∆' | '△' | '\u{E873}' => '^',
        'ø' | 'Ø' | '\u{E871}' => 'ø',
        '°' | 'º' | 'ο' | '\u{E870}' => 'o',
        '\u{E872}' => '+',
        '−' | '–' | '\u{E874}' => '-',
        c => c,
    })
}

/// A note name at the start of `s`, and what follows it.
fn note(s: &str) -> Option<(ChordNote, &str)> {
    let mut chars = s.chars();
    let step = match chars.next()? {
        'C' => Step::C,
        'D' => Step::D,
        'E' => Step::E,
        'F' => Step::F,
        'G' => Step::G,
        'A' => Step::A,
        'B' => Step::B,
        _ => return None,
    };
    let rest = chars.as_str();
    let (alter, rest) = match rest.chars().next() {
        Some('#') => (1, &rest[1..]),
        // A flat right after the root letter is the root's.
        Some('b') => (-1, &rest[1..]),
        _ => (0, rest),
    };
    Some((ChordNote { step, alter }, rest))
}

/// The chord kind and alterations a suffix ("m7b5", "^9", "7sus4",
/// "13#11") names. `None` if it isn't a chord suffix at all.
fn kind(suffix: &str) -> Option<(ChordKind, Vec<Degree>)> {
    let mut s = suffix.to_string();
    let take = |s: &mut String, prefixes: &[&str]| -> bool {
        for p in prefixes {
            if let Some(rest) = s.strip_prefix(p) {
                *s = rest.to_string();
                return true;
            }
        }
        false
    };
    #[derive(PartialEq)]
    enum Quality {
        Plain,
        Major,
        Minor,
        MinorMajor,
        Diminished,
        HalfDiminished,
        Augmented,
    }
    let quality = if take(&mut s, &["maj", "Maj", "MAJ", "ma", "Ma", "M", "^"]) {
        Quality::Major
    } else if take(
        &mut s,
        &["m^", "m(maj", "mmaj", "mMaj", "mM", "-^", "minmaj"],
    ) {
        Quality::MinorMajor
    } else if take(&mut s, &["min", "mi", "m", "-"]) {
        Quality::Minor
    } else if take(&mut s, &["dim", "o"]) {
        Quality::Diminished
    } else if take(&mut s, &["ø"]) {
        Quality::HalfDiminished
    } else if take(&mut s, &["aug", "+"]) {
        Quality::Augmented
    } else {
        Quality::Plain
    };
    // The extension: 5, 6, 6/9 (69), 7, 9, 11, 13.
    let mut six_nine = false;
    let extension: Option<u8> = if take(&mut s, &["6/9", "69"]) {
        six_nine = true;
        Some(6)
    } else {
        let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
        match digits.as_str() {
            "5" | "6" | "7" | "9" | "11" | "13" | "2" | "4" => {
                s = s[digits.len()..].to_string();
                digits.parse().ok()
            }
            _ => None,
        }
    };
    // The rest: sus, alterations, additions.
    let mut degrees = Vec::new();
    if six_nine {
        degrees.push(Degree {
            value: 9,
            alter: 0,
            kind: DegreeKind::Add,
        });
    }
    let mut sus: Option<u8> = match extension {
        Some(2) if quality == Quality::Plain => Some(2),
        Some(4) if quality == Quality::Plain => Some(4),
        _ => None,
    };
    let mut alt = false;
    while !s.is_empty() {
        if take(&mut s, &["sus2", "sus4", "sus"]) {
            let digit: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
            // "sus" alone, "sus4", "sus24" are a fourth; "sus2" a second.
            sus = Some(if suffix.contains("sus2") && !suffix.contains("sus24") {
                2
            } else {
                4
            });
            s = s[digit.len()..].to_string();
        } else if take(&mut s, &["alt"]) {
            alt = true;
        } else if take(&mut s, &["add", "ad"]) {
            let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
            let value: u8 = digits.parse().ok()?;
            s = s[digits.len()..].to_string();
            degrees.push(Degree {
                value: if value == 2 { 9 } else { value },
                alter: 0,
                kind: DegreeKind::Add,
            });
        } else if let Some(alter) =
            ['b', '#']
                .iter()
                .find(|&&c| s.starts_with(c))
                .map(|&c| if c == 'b' { -1 } else { 1 })
        {
            let digits: String = s[1..].chars().take_while(|c| c.is_ascii_digit()).collect();
            let value: u8 = digits.parse().ok()?;
            if !matches!(value, 2 | 4 | 5 | 6 | 9 | 11 | 13) {
                return None;
            }
            s = s[1 + digits.len()..].to_string();
            degrees.push(Degree {
                value,
                alter,
                kind: if value == 5 {
                    DegreeKind::Alter
                } else {
                    DegreeKind::Add
                },
            });
        } else if take(&mut s, &["omit", "no"]) {
            let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
            let value: u8 = digits.parse().ok()?;
            s = s[digits.len()..].to_string();
            degrees.push(Degree {
                value,
                alter: 0,
                kind: DegreeKind::Subtract,
            });
        } else if take(&mut s, &["7", "9", "11", "13"]) {
            // A further extension after sus ("sus4" then "7" is rare;
            // "7sus4" is read above): ignore.
        } else {
            return None;
        }
    }
    let _ = alt;
    let kind = {
        use ChordKind::*;
        match (quality, extension, sus) {
            (_, _, Some(2)) => SuspendedSecond,
            (_, _, Some(_)) => SuspendedFourth,
            (Quality::HalfDiminished, _, _) => HalfDiminished,
            (Quality::Diminished, Some(7), _) => DiminishedSeventh,
            (Quality::Diminished, _, _) => Diminished,
            (Quality::Augmented, Some(7), _) => AugmentedSeventh,
            (Quality::Augmented, _, _) => Augmented,
            (Quality::MinorMajor, _, _) => MajorMinor,
            (Quality::Minor, Some(7), _)
                if degrees.iter().any(|d| d.value == 5 && d.alter == -1) =>
            {
                degrees.retain(|d| !(d.value == 5 && d.alter == -1));
                HalfDiminished
            }
            (Quality::Minor, Option::None, _) => Minor,
            (Quality::Minor, Some(6), _) => MinorSixth,
            (Quality::Minor, Some(7), _) => MinorSeventh,
            (Quality::Minor, Some(9), _) => MinorNinth,
            (Quality::Minor, Some(11), _) => Minor11th,
            (Quality::Minor, Some(13), _) => Minor13th,
            (Quality::Major, Option::None | Some(7), _) => MajorSeventh,
            (Quality::Major, Some(6), _) => MajorSixth,
            (Quality::Major, Some(9), _) => MajorNinth,
            (Quality::Major, Some(11), _) => Major11th,
            (Quality::Major, Some(13), _) => Major13th,
            (Quality::Plain, Option::None, _) => Major,
            (Quality::Plain, Some(5), _) => Power,
            (Quality::Plain, Some(6), _) => MajorSixth,
            (Quality::Plain, Some(7), _) => Dominant,
            (Quality::Plain, Some(9), _) => DominantNinth,
            (Quality::Plain, Some(11), _) => Dominant11th,
            (Quality::Plain, Some(13), _) => Dominant13th,
            _ => Other,
        }
    };
    Some((kind, degrees))
}

#[cfg(test)]
mod tests {
    use super::*;

    type Read = (Option<(Step, i8)>, ChordKind, Option<(Step, i8)>);

    fn read(s: &str) -> Read {
        let h = parse(s).unwrap_or_else(|| panic!("{s:?} didn't parse"));
        (
            h.root.map(|r| (r.step, r.alter)),
            h.kind,
            h.bass.map(|b| (b.step, b.alter)),
        )
    }

    #[test]
    fn common_jazz_chords() {
        use ChordKind::{
            DiminishedSeventh, Dominant, Dominant13th, DominantNinth, HalfDiminished, Major,
            MajorSeventh, MajorSixth, MinorSeventh, SuspendedFourth, SuspendedSecond,
        };
        assert_eq!(read("C"), (Some((Step::C, 0)), Major, None));
        assert_eq!(read("B♭7"), (Some((Step::B, -1)), Dominant, None));
        assert_eq!(read("Fm7"), (Some((Step::F, 0)), MinorSeventh, None));
        assert_eq!(read("E♭Δ7"), (Some((Step::E, -1)), MajorSeventh, None));
        assert_eq!(read("EbΔ"), (Some((Step::E, -1)), MajorSeventh, None));
        assert_eq!(read("F#m7♭5"), (Some((Step::F, 1)), HalfDiminished, None));
        assert_eq!(read("Eo7"), (Some((Step::E, 0)), DiminishedSeventh, None));
        assert_eq!(read("C7♭9"), (Some((Step::C, 0)), Dominant, None));
        assert_eq!(read("D♭9#11"), (Some((Step::D, -1)), DominantNinth, None));
        assert_eq!(read("F13♭9"), (Some((Step::F, 0)), Dominant13th, None));
        assert_eq!(read("F7sus4"), (Some((Step::F, 0)), SuspendedFourth, None));
        assert_eq!(
            read("B♭sus24"),
            (Some((Step::B, -1)), SuspendedFourth, None)
        );
        assert_eq!(
            read("E♭6sus2"),
            (Some((Step::E, -1)), SuspendedSecond, None)
        );
        assert_eq!(read("A♭6/9"), (Some((Step::A, -1)), MajorSixth, None));
        assert_eq!(read("Gm7♭6"), (Some((Step::G, 0)), MinorSeventh, None));
        assert_eq!(read("Dbmaj7"), (Some((Step::D, -1)), MajorSeventh, None));
        assert_eq!(
            read("C7/E"),
            (Some((Step::C, 0)), Dominant, Some((Step::E, 0)))
        );
        assert_eq!(read("N.C."), (None, ChordKind::None, None));
        assert_eq!(read("/E♭"), (None, ChordKind::None, Some((Step::E, -1))));
    }

    #[test]
    fn words_are_not_chords() {
        for word in ["Swing", "Bossa", "Fine", "Coda", "Ballad", "D.S.", "Even"] {
            assert!(parse(word).is_none(), "{word:?} read as a chord");
        }
    }

    #[test]
    fn the_printed_suffix_is_kept() {
        let h = parse("B♭7(♭9)/D").unwrap();
        assert_eq!(h.text, "7(♭9)");
        assert_eq!(h.degrees.len(), 1);
    }
}

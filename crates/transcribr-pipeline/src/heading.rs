//! What the text over a page's first staff says: the piece's title, who
//! wrote and arranged it, and the part's name. The lines of text come from
//! the PDF's glyphs or from [`transcribr_detector::Ocr`]; which is which is
//! told from their size, place and wording, in English or Swedish.

use transcribr_ir::{Heading, HeadingLine};
use transcribr_omr::learned::Found;
use transcribr_omr::{chord_sequence, is_jump, is_music, metronome_note, HeaderLine, PageLayout};

use transcribr_sanitize::RawMarkingKind;

use crate::instrument;

/// Sets `layout.heading` from its header lines, and takes what is in it out
/// of the text the first line of music starts with. The size is the page's.
pub fn set(layout: &mut PageLayout, (width, height): (u32, u32)) {
    let heading = read(&layout.header, layout, (width as f64, height as f64));
    let same = |a: &str, b: &str| words(a) == words(b);
    let said = [
        &heading.title,
        &heading.composer,
        &heading.lyricist,
        &heading.arranger,
        &heading.part,
    ];
    // By their wording too, for the lines the heading's reader missed: a
    // credit, or a part's name over the first bar.
    let of_the_heading = |text: &str, first: bool| {
        said.into_iter().flatten().any(|s| same(s, text))
            || !credits(text, false).is_empty()
            || first && names_the_part(text)
    };
    if let Some(system) = layout.systems.first_mut() {
        for (i, measure) in system.measures.iter_mut().enumerate() {
            for markings in &mut measure.markings {
                markings.retain(|(_, kind, under)| match kind {
                    RawMarkingKind::Words(text) => *under || !of_the_heading(text, i == 0),
                    _ => true,
                });
            }
        }
    }
    layout.heading = heading;
}

/// `found` without the boxes of text that are on the lines `layout`'s heading
/// was read from, wherever the two readings differ; `None` if there are none.
pub fn without_heading(found: Vec<Found>, layout: &PageLayout) -> Option<Vec<Found>> {
    let used = layout.heading.lines.iter().map(|l| {
        let HeadingLine { x0, y0, x1, y1, .. } = *l;
        (x0 as f64, y0 as f64, x1 as f64, y1 as f64)
    });
    // A credit is of the heading even if another said the same.
    let credited = layout
        .header
        .iter()
        .filter(|l| !credits(&l.text, false).is_empty())
        .map(|l| (l.x0, l.y0, l.x1, l.y1));
    let lines: Vec<(f64, f64, f64, f64)> = used.chain(credited).collect();
    let on_heading = |f: &Found| {
        f.text.is_some()
            && matches!(f.class.as_str(), "text" | "rehearsalText" | "chordText")
            && lines.iter().any(|&(x0, y0, x1, y1)| {
                let across = (f.x1.min(x1) - f.x0.max(x0)).max(0.0);
                let down = (f.y1.min(y1) - f.y0.max(y0)).max(0.0);
                across * down > 0.5 * (f.x1 - f.x0) * (f.y1 - f.y0)
            })
    };
    let count = found.len();
    let rest: Vec<Found> = found.into_iter().filter(|f| !on_heading(f)).collect();
    (rest.len() < count).then_some(rest)
}

/// Reads the heading of a page from its `lines` of text. `width` and
/// `page_height` are the page's, in the same pixels.
pub fn read(
    lines: &[HeaderLine],
    layout: &PageLayout,
    (width, page_height): (f64, f64),
) -> Heading {
    let Some(first) = layout
        .staves
        .iter()
        .min_by(|a, b| a.staff.top().total_cmp(&b.staff.top()))
    else {
        return Heading::default();
    };
    let (top, sp) = (first.staff.top(), first.staff.staff_space);
    let lines: Vec<HeaderLine> = joined(lines, width)
        .into_iter()
        .filter(|l| (l.y0 + l.y1) / 2.0 < top && is_words(&l.text))
        .collect();

    let mut heading = Heading::default();
    let mut rest: Vec<&HeaderLine> = Vec::new();
    // The names under a "Music by" on a line of its own.
    let mut named: Vec<&HeaderLine> = Vec::new();
    // Those that something in the heading is from.
    let mut used: Vec<&HeaderLine> = Vec::new();
    for line in &lines {
        if named.contains(&line) {
            continue;
        }
        let mut credits = credits(&line.text, line.x0 > 0.5 * width);
        let mut from = vec![line];
        if let [(_, name)] = credits.as_mut_slice() {
            if name.is_empty() {
                let h = line.y1 - line.y0;
                let under = lines.iter().find(|l| {
                    (-0.5 * h..h).contains(&(l.y0 - line.y1)) && l.x0 < line.x1 && l.x1 > line.x0
                });
                if let Some(under) = under {
                    *name = trimmed(&under.text);
                    named.push(under);
                    from.push(under);
                }
            }
        }
        if credits.is_empty() {
            rest.push(line);
        }
        for (roles, name) in credits.into_iter().filter(|(_, name)| !name.is_empty()) {
            for role in roles {
                let to = match role {
                    Role::Composer => &mut heading.composer,
                    Role::Lyricist => &mut heading.lyricist,
                    Role::Arranger => &mut heading.arranger,
                };
                if to.is_none() {
                    *to = Some(name.clone());
                    used.append(&mut from);
                }
            }
        }
    }
    // "Arr. komponisten": the composer's own.
    if heading.arranger.as_deref().is_some_and(is_the_composer) {
        heading.arranger = heading.composer.clone();
    }

    // The title is the largest line, the more so in the middle of the page.
    let height = |l: &HeaderLine| l.y1 - l.y0;
    let centered = |l: &HeaderLine| ((l.x0 + l.x1) / 2.0 - width / 2.0).abs() < 0.12 * width;
    let size = |l: &HeaderLine| height(l) * if centered(l) { 1.2 } else { 1.0 };
    let title = rest
        .iter()
        .copied()
        .filter(|l| height(l) > if centered(l) { 2.0 } else { 3.0 } * sp)
        .filter(|l| !l.text.starts_with('('))
        // Lower down it is the words of a song whose first line of music
        // wasn't found.
        .filter(|l| (l.y0 + l.y1) / 2.0 < 0.18 * page_height)
        .filter(|l| !is_part_name(&l.text) && !is_about_the_score(&l.text) && !is_jump(&l.text))
        .max_by(|a, b| size(a).total_cmp(&size(b)));
    if let Some(title) = title {
        // It can be on two lines.
        let second = rest.iter().copied().find(|l| {
            let (upper, lower) = if l.y0 < title.y0 {
                (*l, title)
            } else {
                (title, *l)
            };
            *l != title
                && centered(l)
                && centered(title)
                && (height(l) / height(title) - 1.0).abs() < 0.1
                && (-0.4..0.5).contains(&((lower.y0 - upper.y1) / height(title)))
        });
        heading.title = Some(match second {
            Some(l) if l.y0 < title.y0 => format!("{} {}", trimmed(&l.text), trimmed(&title.text)),
            Some(l) => format!("{} {}", trimmed(&title.text), trimmed(&l.text)),
            None => trimmed(&title.text),
        });
        rest.retain(|l| *l != title && Some(*l) != second);
        used.push(title);
        used.extend(second);
    }

    let part = rest
        .iter()
        .copied()
        .find(|l| (l.x0 + l.x1) / 2.0 < 0.6 * width && is_part_name(&l.text));
    heading.part = part.map(|l| l.text.clone());
    used.extend(part);

    // A name by the right margin that doesn't say whose is the composer's.
    if let (None, Some(title)) = (&heading.composer, title) {
        let right = first.right as f64;
        let composer = rest
            .iter()
            .copied()
            .filter(|l| l.x0 > 0.5 * width && l.x1 > right - 0.12 * width)
            .filter(|l| l.y1 > title.y0 && l.y1 < top - 2.0 * sp)
            .find(|l| is_name(&trimmed(&l.text)));
        heading.composer = composer.map(|l| trimmed(&l.text));
        used.extend(composer);
    }

    used.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    heading.lines = used
        .into_iter()
        .map(|l| HeadingLine {
            text: l.text.clone(),
            x0: l.x0.round() as u32,
            y0: l.y0.round() as u32,
            x1: l.x1.round() as u32,
            y1: l.y1.round() as u32,
        })
        .collect();
    heading
}

/// The lines from the top, those on one row of the same size and close
/// together made one: a title in spaced letters is found in pieces. But a
/// line in the middle of the page isn't one with a note beside it.
fn joined(lines: &[HeaderLine], width: f64) -> Vec<HeaderLine> {
    let mut lines: Vec<HeaderLine> = lines
        .iter()
        .map(|l| HeaderLine {
            text: l
                .text
                .split(|c: char| c.is_whitespace() || c.is_control())
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
            ..l.clone()
        })
        .filter(|l| !l.text.is_empty())
        .collect();
    lines.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    let mut out: Vec<HeaderLine> = Vec::new();
    for line in lines {
        let h = line.y1 - line.y0;
        let before = out.iter_mut().find(|o| {
            let oh = o.y1 - o.y0;
            (o.y1 - line.y1).abs() < 0.25 * h
                && (oh / h - 1.0).abs() < 0.25
                && line.x0 - o.x1 < 0.6 * h
                && {
                    let off = |x0: f64, x1: f64| ((x0 + x1) / 2.0 - width / 2.0).abs();
                    let nearest = off(o.x0, o.x1).min(off(line.x0, line.x1));
                    nearest > 0.12 * width || off(o.x0, line.x1) <= nearest
                }
        });
        match before {
            Some(o) => {
                o.text.push(' ');
                o.text.push_str(&line.text);
                o.x1 = o.x1.max(line.x1);
                (o.y0, o.y1) = (o.y0.min(line.y0), o.y1.max(line.y1));
            }
            None => out.push(line),
        }
    }
    out.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    out
}

/// Whether `text` is words, rather than chord symbols, a tempo, a number
/// or what is read into stray marks.
fn is_words(text: &str) -> bool {
    let letters = text.chars().filter(|c| c.is_alphabetic()).count();
    let solid = text.chars().filter(|c| !c.is_whitespace()).count();
    // Chord symbols read a little wrong still have their numbers.
    let numbered = |w: &&str| w.chars().any(|c| c.is_ascii_digit());
    let all = text.split_whitespace().count();
    letters >= 3
        && (all < 3 || 2 * text.split_whitespace().filter(numbered).count() < all)
        && 2 * letters > solid
        && !text.contains('=')
        && !text
            .chars()
            .any(|c| is_music(c) || metronome_note(c).is_some())
        && !chord_sequence(text.trim_matches(|c: char| !c.is_alphanumeric()))
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

/// `text` without the dashes, footnote marks and spaces around it.
fn trimmed(text: &str) -> String {
    let inside = |c: char| c.is_alphanumeric() || "()[]'\"’”“!?.…".contains(c);
    text.trim_matches(|c| !inside(c)).to_string()
}

/// `text` with words of capitals and small letters mixed set in one of
/// them: lettering whose small letters look like capitals is read as
/// "WAdMAN" and "TRUmpet". Names such as "McCoy" are left alone.
pub fn even_case(text: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let finish = |word: &mut String, out: &mut String| {
        let letters: Vec<char> = word.chars().collect();
        let upper = letters.iter().filter(|c| c.is_uppercase()).count();
        let lower = letters.len() - upper;
        let inner = letters.iter().skip(1).filter(|c| c.is_uppercase()).count();
        let camel = inner == 1
            && ["Mc", "Mac", "De", "Di", "Du", "La", "Le", "Van", "Fitz"]
                .iter()
                .any(|p| {
                    let rest = word.strip_prefix(p);
                    rest.is_some_and(|r| r.starts_with(char::is_uppercase) && r.chars().count() > 2)
                });
        if inner == 0 || lower == 0 || camel {
            out.push_str(word);
        } else if upper >= lower {
            out.push_str(&word.to_uppercase());
        } else {
            out.extend(letters.first());
            out.push_str(&letters[1..].iter().collect::<String>().to_lowercase());
        }
        word.clear();
    };
    for c in text.chars() {
        if c.is_alphabetic() {
            word.push(c);
        } else {
            finish(&mut word, &mut out);
            out.push(c);
        }
    }
    finish(&mut word, &mut out);
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Composer,
    Lyricist,
    Arranger,
}

fn role(word: &str) -> Option<Role> {
    Some(match word {
        "music" | "musik" | "composer" | "composed" | "comp" | "komp" | "komponerad"
        | "kompositör" | "tonsättning" | "written" => Role::Composer,
        "words" | "lyrics" | "lyric" | "text" | "ord" | "lyricist" => Role::Lyricist,
        "arr" | "ar" | "arranged" | "arranger" | "arrangement" | "arrangemang" | "arrangör" => {
            Role::Arranger
        }
        _ => return None,
    })
}

/// Letters only, in lower case: a word without its dots and commas.
fn plain(word: &str) -> String {
    let letters = word.chars().filter(|c| c.is_alphabetic());
    letters.flat_map(char::to_lowercase).collect()
}

/// The label at the start of `words` ("Music by", "Musik och arr. :"): the
/// roles it names, how many words it is, and whether it can't be anything
/// else, for its "by" or colon.
fn label(words: &[&str]) -> Option<(Vec<Role>, usize, bool)> {
    let role_at = |i: usize| words.get(i).and_then(|w| role(&plain(w)));
    let mut roles = vec![role_at(0)?];
    let mut at = 1;
    let mut sure = false;
    loop {
        let joins = |w: &&str| matches!(plain(w).as_str(), "and" | "och") || "&+/,".contains(*w);
        if let Some(next) = role_at(at) {
            roles.push(next);
            at += 1;
        } else if words.get(at).is_some_and(joins) && role_at(at + 1).is_some() {
            at += 1;
        } else {
            break;
        }
    }
    if roles.last() == Some(&Role::Arranger) && words[at - 1].ends_with('.') {
        sure = true;
    }
    for ends in [":", "by", "av"] {
        if words.get(at).is_some_and(|w| w.to_lowercase() == ends) {
            sure = true;
            at += 1;
        }
    }
    Some((roles, at, sure))
}

/// Who a line says did what: "Words by A, music by B", "Musik och arr.: C".
/// Without a "by" or a colon ("MUSIK LARS GULLIN"), or with nothing else
/// ("By D"), it only counts if it is `aside`, on the right of the page,
/// where titles don't start.
fn credits(text: &str, aside: bool) -> Vec<(Vec<Role>, String)> {
    let mut spaced = text.replace(':', " : ");
    // "Text/Musik", but not "Dennis/Brent".
    for pair in text.split_whitespace().filter(|w| w.contains('/')) {
        let pair = pair.trim_end_matches(':');
        if pair.split('/').all(|w| role(&plain(w)).is_some()) {
            spaced = spaced.replace(pair, &pair.replace('/', " / "));
        }
    }
    let mut words: Vec<&str> = spaced.split_whitespace().collect();
    let by = |w: &&str| matches!(w.to_lowercase().as_str(), "by" | "av");
    if aside && words.first().is_some_and(by) {
        words.insert(0, "music");
    }
    let mut out: Vec<(Vec<Role>, Vec<&str>)> = Vec::new();
    let mut at = 0;
    while at < words.len() {
        match label(&words[at..]) {
            Some((roles, length, sure)) if sure || aside && at == 0 => {
                out.push((roles, Vec::new()));
                at += length;
            }
            _ => {
                // Something else comes first: not a line of credits.
                let Some((_, name)) = out.last_mut() else {
                    return Vec::new();
                };
                name.push(words[at]);
                at += 1;
            }
        }
    }
    let count = out.len();
    out.into_iter()
        .enumerate()
        .map(|(i, (roles, mut name))| {
            // "Words by A and music by B"
            let and = |w: &&str| matches!(plain(w).as_str(), "and" | "och") || *w == "&";
            if i + 1 < count && name.last().is_some_and(and) {
                name.pop();
            }
            (roles, trimmed(&name.join(" ")))
        })
        .collect()
}

/// "Arr. komponisten", "arranged by the composer".
fn is_the_composer(name: &str) -> bool {
    words(name)
        .last()
        .is_some_and(|w| matches!(w.as_str(), "komponisten" | "kompositören" | "composer"))
}

/// Whether `text`, over the first bar, is the name of the part and nothing
/// to play by ("Trumpet solo", "with flute").
fn names_the_part(text: &str) -> bool {
    let all = words(text);
    let for_players = |w: &String| matches!(w.as_str(), "instruments" | "instrument" | "conductor");
    let to_play = |w: &String| {
        matches!(
            w.as_str(),
            "solo"
                | "soli"
                | "tacet"
                | "with"
                | "med"
                | "tutti"
                | "only"
                | "cue"
                | "fill"
                | "to"
                | "play"
        )
    };
    !all.iter().any(to_play) && (is_part_name(text) || all.iter().any(for_players))
}

/// A person's or a band's name, as far as its looks say.
fn is_name(text: &str) -> bool {
    /// Words that are about how to play.
    const PLAYING: &[&str] = &[
        "tempo", "swing", "time", "only", "solo", "tacet", "medium", "slow", "fast", "ballad",
        "repeat", "rit", "fill", "open", "cue", "till", "x", "by",
    ];
    let count = words(text).len();
    text.chars().next().is_some_and(char::is_uppercase)
        && (1..=8).contains(&count)
        && !text.chars().any(|c| c.is_ascii_digit())
        && !words(text).iter().any(|w| PLAYING.contains(&w.as_str()))
        && !is_part_name(text)
        && !is_about_the_score(text)
        && !is_jump(text)
}

/// "Lead sheet", "Intro": what kind of score it is or where in the music,
/// not a part or a title.
fn is_about_the_score(text: &str) -> bool {
    matches!(
        words(text).join(" ").as_str(),
        "score"
            | "full score"
            | "conductor"
            | "partitur"
            | "lead sheet"
            | "leadsheet"
            | "intro"
            | "verse"
            | "vers"
            | "vers 1"
            | "verse 1"
            | "chorus"
            | "bridge"
    )
}

/// Whether `text` is a part's name: an instrument or a section, perhaps
/// with its key and number, and nothing more ("Trumpet in B♭ 2", "Reed 3",
/// "Tenor Saxophone/Clarinet 3").
fn is_part_name(text: &str) -> bool {
    /// Names of parts [`instrument::parse`] doesn't know.
    const PARTS: &[&str] = &[
        "reed",
        "sax",
        "saxofon",
        "saxophone",
        "woodwind",
        "brass",
        "rhythm",
        "komp",
        "lead",
        "violin",
        "viola",
        "cello",
        "oboe",
        "bassoon",
        "tuba",
        "vibraphone",
        "strings",
        "choir",
        "soprano",
        "sopran",
        "alt",
        "melody",
        "melodi",
    ];
    /// What else such a name can have in it.
    const WITH: &[&str] = &[
        "in", "i", "a", "b", "bb", "eb", "c", "d", "e", "f", "g", "ess", "and", "och", "flat",
        "electric", "acoustic", "double", "upright", "first", "second", "third", "solo", "set",
        "kit", "clef", "section", "stämma", "st",
    ];
    let words = words(&text.replace('♭', "b"));
    // "Baritonesax", in one word.
    let sax = |w: &str| {
        let size = ["saxophone", "saxofon", "sax"]
            .iter()
            .find_map(|s| w.strip_suffix(s));
        size.is_some_and(|s| {
            [
                "alto", "alt", "tenor", "bari", "baritone", "baryton", "soprano", "sopran", "bass",
            ]
            .contains(&s)
        })
    };
    let names = |w: &str| instrument::parse(w).is_some() || PARTS.contains(&w) || sax(w);
    let number = |w: &str| w.len() <= 2 && w.chars().all(|c| c.is_ascii_digit() || c == 'i');
    words.len() <= 8
        && !text.starts_with('(')
        && words.iter().any(|w| names(w))
        && words
            .iter()
            .all(|w| names(w) || number(w) || WITH.contains(&w.as_str()) || w.starts_with("sax"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use transcribr_omr::{Staff, StaffLayout};

    fn page() -> PageLayout {
        PageLayout {
            staves: vec![StaffLayout {
                staff: Staff {
                    line_ys: [500.0, 520.0, 540.0, 560.0, 580.0],
                    staff_space: 20.0,
                    line_thickness: 2.0,
                },
                left: 200,
                right: 2300,
                barlines: Vec::new(),
            }],
            ..PageLayout::default()
        }
    }

    #[test]
    fn a_part_s_name_is_told_from_what_to_play() {
        for name in [
            "Baritonesax",
            "Alto Sax 1",
            "Bb INSTRUMENTS",
            "PIANO/CONDUCTOR",
        ] {
            assert!(names_the_part(name), "{name}");
        }
        for text in [
            "Trumpet solo",
            "Medium swing",
            "with flute",
            "Slow",
            "Solo ad lib.",
        ] {
            assert!(!names_the_part(text), "{text}");
        }
    }

    #[test]
    fn the_heading_isn_t_the_first_staff_s_text() {
        let found = |class: &str, text: Option<&str>, x: (f64, f64), y: (f64, f64)| Found {
            class: class.into(),
            score: 0.9,
            x0: x.0,
            y0: y.0,
            x1: x.1,
            y1: y.1,
            text: text.map(String::from),
        };
        let mut layout = page();
        layout.heading.lines = vec![HeadingLine {
            text: "ALTO SAX 1".into(),
            x0: 200,
            y0: 300,
            x1: 500,
            y1: 340,
        }];
        layout.header = vec![
            line("ALTO SAX 1", (200.0, 500.0), (300.0, 340.0)),
            line("Medium swing", (200.0, 480.0), (400.0, 440.0)),
        ];
        let swing = found("text", Some("Medium swing"), (200.0, 480.0), (402.0, 438.0));
        let one = found("rehearsalText", Some("1"), (600.0, 630.0), (400.0, 440.0));
        let head = found("noteheadBlack", None, (300.0, 324.0), (310.0, 330.0));
        // Read otherwise there, and in two boxes.
        let name = [
            found("rehearsalText", Some("N1o"), (205.0, 390.0), (302.0, 338.0)),
            found("text", Some("SAX l"), (400.0, 498.0), (301.0, 341.0)),
        ];
        let mut all = vec![swing.clone(), one.clone(), head.clone()];
        assert_eq!(without_heading(all.clone(), &layout), None);
        all.extend(name);
        assert_eq!(without_heading(all, &layout), Some(vec![swing, one, head]));
    }

    fn line(text: &str, x: (f64, f64), y: (f64, f64)) -> HeaderLine {
        HeaderLine {
            text: text.into(),
            x0: x.0,
            y0: y.0,
            x1: x.1,
            y1: y.1,
        }
    }

    fn some(text: &str) -> Option<String> {
        Some(text.into())
    }

    /// The printed lines a heading was read from.
    fn printed(heading: &Heading) -> Vec<&str> {
        heading.lines.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn a_part_s_heading_is_read() {
        let lines = [
            line("Bort en stund", (975.0, 1505.0), (100.0, 201.0)),
            line("Clarinet 1", (168.0, 401.0), (179.0, 246.0)),
            line("Lite bluesigt", (295.0, 818.0), (240.0, 304.0)),
            line("Rikard Wadman", (2042.0, 2313.0), (279.0, 347.0)),
            line("A1", (842.0, 943.0), (326.0, 432.0)),
            line(". = 33", (375.0, 590.0), (383.0, 470.0)),
            line("2nd time only", (1998.0, 2253.0), (380.0, 440.0)),
        ];
        let heading = read(&lines, &page(), (2483.0, 3508.0));
        assert_eq!(
            printed(&heading),
            ["Bort en stund", "Clarinet 1", "Rikard Wadman"]
        );
        let title = &heading.lines[0];
        assert_eq!(
            (title.x0, title.y0, title.x1, title.y1),
            (975, 100, 1505, 201)
        );
        assert_eq!(
            heading,
            Heading {
                title: some("Bort en stund"),
                composer: some("Rikard Wadman"),
                part: some("Clarinet 1"),
                lines: heading.lines.clone(),
                ..Heading::default()
            }
        );
    }

    #[test]
    fn labelled_credits_go_to_who_they_name() {
        let read = |text: &str, aside| {
            let credit = |(roles, name): (Vec<Role>, String)| {
                let initial = |r: &Role| match r {
                    Role::Composer => 'c',
                    Role::Lyricist => 'l',
                    Role::Arranger => 'a',
                };
                format!("{}={name}", roles.iter().map(initial).collect::<String>())
            };
            let all: Vec<String> = credits(text, aside).into_iter().map(credit).collect();
            all.join(" ")
        };
        for (text, says) in [
            (
                "Words by Gerome Ragni and James Rado",
                "l=Gerome Ragni and James Rado",
            ),
            ("Words and Music by FREDDIE MERCURY", "lc=FREDDIE MERCURY"),
            ("Words by A. Bee and music by C. Dee", "l=A. Bee c=C. Dee"),
            ("Arranged by Ned Bennett", "a=Ned Bennett"),
            ("Musik och arr.: LARS GULLIN", "ca=LARS GULLIN"),
            ("Musik : Lars Gullin", "c=Lars Gullin"),
            ("Arr. :Lars Sjösten", "a=Lars Sjösten"),
            ("Text/Musik: Anna Ek", "lc=Anna Ek"),
            ("arr. Komponisten", "a=Komponisten"),
            // Titles, and a part for the rhythm section.
            ("Music Maestro Please", ""),
            ("The Sound of Music", ""),
            ("By the Time I Get to Phoenix", ""),
            ("Komp", ""),
            // The name is under it.
            ("Music by", "c="),
        ] {
            assert_eq!(read(text, false), says, "{text}");
        }
        assert_eq!(read("MUSIK LARS GULLIN", true), "c=LARS GULLIN");
        assert_eq!(read("By Duke Ellington", true), "c=Duke Ellington");
        assert_eq!(read("Dennis/Brent", true), "");
    }

    #[test]
    fn a_composer_who_arranged_it_is_named() {
        let lines = [
            line("FEDJA", (890.0, 1530.0), (100.0, 230.0)),
            line("Musik: Lars Gullin", (1860.0, 2280.0), (324.0, 377.0)),
            line("arr. Komponisten", (1860.0, 2220.0), (378.0, 425.0)),
        ];
        let heading = read(&lines, &page(), (2480.0, 3508.0));
        assert_eq!(heading.composer, some("Lars Gullin"));
        assert_eq!(heading.arranger, some("Lars Gullin"));
        assert_eq!(
            printed(&heading),
            ["FEDJA", "Musik: Lars Gullin", "arr. Komponisten"]
        );
    }

    #[test]
    fn a_name_can_be_under_its_label() {
        let lines = [
            line("TUNDRA", (979.0, 1369.0), (100.0, 200.0)),
            line("Music by", (2154.0, 2318.0), (300.0, 354.0)),
            line("OLA GJEILO", (2077.0, 2302.0), (339.0, 390.0)),
        ];
        let heading = read(&lines, &page(), (2480.0, 3508.0));
        assert_eq!(heading.composer, some("OLA GJEILO"));
        assert_eq!(printed(&heading), ["TUNDRA", "Music by", "OLA GJEILO"]);
    }

    #[test]
    fn a_larger_title_wins_over_a_line_in_the_middle() {
        let lines = [
            line("* Sommarpsalm", (636.0, 1221.0), (117.0, 206.0)),
            line("Waldemar Åhlén", (2068.0, 2342.0), (189.0, 239.0)),
            line("Ej långsamt", (1150.0, 1357.0), (264.0, 330.0)),
        ];
        let heading = read(&lines, &page(), (2480.0, 3507.0));
        assert_eq!(heading.title, some("Sommarpsalm"));
        assert_eq!(heading.composer, some("Waldemar Åhlén"));
    }

    #[test]
    fn a_note_beside_the_title_isn_t_in_it() {
        let lines = [
            line("2 b. intro!", (72.0, 796.0), (30.0, 236.0)),
            line("BENEDICTUS", (800.0, 1479.0), (46.0, 245.0)),
        ];
        let heading = read(&lines, &page(), (2480.0, 3508.0));
        assert_eq!(heading.title, some("BENEDICTUS"));
    }

    #[test]
    fn words_of_mixed_letters_are_made_even() {
        for (read, says) in [
            ("RIKARd WAdMAN", "RIKARD WADMAN"),
            ("TRUmpet in Bb", "Trumpet in Bb"),
            ("StReet", "Street"),
            ("I hOpe it's", "I hope it's"),
            ("Galt MacDermot, McCoy Tyner", "Galt MacDermot, McCoy Tyner"),
            ("R&B in E♭", "R&B in E♭"),
        ] {
            assert_eq!(even_case(read), says);
        }
    }

    #[test]
    fn a_title_can_be_in_pieces_and_on_two_lines() {
        let lines = [
            line("COME", (900.0, 1200.0), (100.0, 200.0)),
            line("SUNDAY", (1240.0, 1600.0), (102.0, 198.0)),
            line("and Monday", (1000.0, 1500.0), (205.0, 305.0)),
        ];
        let heading = read(&lines, &page(), (2480.0, 3508.0));
        assert_eq!(heading.title, some("COME SUNDAY and Monday"));
        assert_eq!(printed(&heading), ["COME SUNDAY", "and Monday"]);
    }

    #[test]
    fn only_names_of_parts_are_part_names() {
        for text in [
            "Trumpet in B♭",
            "Altosax in Eb",
            "Reed 3",
            "TENOR SAXOPHONE/CLARINET 3",
            "Drum Kit",
            "BASSO",
        ] {
            assert!(is_part_name(text), "{text}");
        }
        for text in [
            "Bass Street Blues",
            "(voice/gtr. solo)",
            "Medium up",
            "Horn of Plenty",
            "A1",
        ] {
            assert!(!is_part_name(text), "{text}");
        }
    }

    #[test]
    fn a_page_without_a_heading_has_none() {
        let lines = [
            line("Cm7 F7", (900.0, 1200.0), (400.0, 480.0)),
            line("2", (1200.0, 1240.0), (40.0, 80.0)),
        ];
        assert!(read(&lines, &page(), (2480.0, 3508.0)).is_empty());
        assert!(read(&lines, &PageLayout::default(), (2480.0, 3508.0)).is_empty());
    }
}

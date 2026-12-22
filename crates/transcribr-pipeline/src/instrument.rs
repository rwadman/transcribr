//! Which instrument a part is for (PLAN.md M5, transposing instruments).
//! The notes are read as written; a B♭ or E♭ part only sounds right once
//! the MusicXML says how it transposes. Band parts are almost always named
//! after it ("All of Me - Tenor Saxophone.pdf", "merlin barytonsax.pdf"),
//! so it is guessed from the file name, in English or Swedish, else from
//! the part name printed on the page, or given with `--instrument`.

use std::path::Path;

use transcribr_ir::Transpose;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Instrument {
    pub name: &'static str,
    pub transpose: Option<Transpose>,
}

const fn shift(diatonic: i8, chromatic: i8, octave_change: i8) -> Option<Transpose> {
    Some(Transpose {
        diatonic,
        chromatic,
        octave_change,
    })
}

const B_FLAT: Option<Transpose> = shift(-1, -2, 0);
const E_FLAT: Option<Transpose> = shift(-5, -9, 0);

/// Instruments and the words that name them, most specific first: "bass
/// clarinet" before "bass" and "clarinet", "tenor trombone" before
/// "tenor". A word ending in `*` matches
/// any word starting with it ("tenorsaxofon"); words joined with `+`
/// must all appear.
const INSTRUMENTS: &[(&str, Option<Transpose>, &[&str])] = &[
    (
        "Drum Set",
        None,
        &[
            "drum",
            "drums",
            "drumset",
            "trummor",
            "slagverk",
            "percussion",
        ],
    ),
    (
        "Bass Clarinet",
        shift(-1, -2, -1),
        &["bass+clarinet", "basklarinett*"],
    ),
    ("Bass Trombone", None, &["bass+trombone", "bastrombon*"]),
    (
        "Trombone",
        None,
        &["trombone*", "trombon*", "bone", "tbn", "basun"],
    ),
    ("Soprano Saxophone", B_FLAT, &["soprano+sax*", "sopransax*"]),
    (
        "Alto Saxophone",
        E_FLAT,
        &["alto", "altosax*", "altsax*", "alt+sax*"],
    ),
    (
        "Tenor Saxophone",
        shift(-1, -2, -1),
        &["tenor", "tenorsax*", "tenorsaxofon*"],
    ),
    (
        "Baritone Saxophone",
        shift(-5, -9, -1),
        &[
            "baritone",
            "bari",
            "bary",
            "barisax*",
            "barytonsax*",
            "baryton",
        ],
    ),
    (
        "Trumpet in B♭",
        B_FLAT,
        &[
            "trumpet*",
            "trp",
            "tpt",
            "cornet",
            "kornett",
            "flugelhorn",
            "flygelhorn",
        ],
    ),
    ("Clarinet in B♭", B_FLAT, &["clarinet*", "klarinett*"]),
    (
        "Horn in F",
        shift(-4, -7, 0),
        &["horn", "valthorn", "horns"],
    ),
    (
        "Bass",
        shift(0, 0, -1),
        &[
            "bass",
            "bas",
            "basso",
            "kontrabas",
            "kontrabass",
            "elbas",
            "basgitarr",
        ],
    ),
    ("Guitar", None, &["guitar", "gitarr", "gtr"]),
    ("Piano", None, &["piano", "keys", "keyboard", "pno"]),
    (
        "Voice",
        None,
        &["voice", "vocal", "vocals", "vox", "sang", "röst", "rost"],
    ),
    ("Flute", None, &["flute", "flöjt", "flojt"]),
];

/// Every instrument's name, in the order of the table: for a picker.
/// Each parses back to itself.
pub fn names() -> impl Iterator<Item = &'static str> {
    INSTRUMENTS.iter().map(|&(name, _, _)| name)
}

/// How far down in a score an instrument goes: woodwinds, brass, voice,
/// then the rhythm section, each from high to low. A part with no known
/// instrument goes last.
pub fn score_order(instrument: Option<&str>) -> usize {
    const ORDER: &[&str] = &[
        "Flute",
        "Clarinet in B♭",
        "Bass Clarinet",
        "Soprano Saxophone",
        "Alto Saxophone",
        "Tenor Saxophone",
        "Baritone Saxophone",
        "Horn in F",
        "Trumpet in B♭",
        "Trombone",
        "Bass Trombone",
        "Voice",
        "Guitar",
        "Piano",
        "Bass",
        "Drum Set",
    ];
    instrument
        .and_then(|name| ORDER.iter().position(|&n| n == name))
        .unwrap_or(ORDER.len())
}

/// The instrument a name such as "Tenor Saxophone" or "barytonsax"
/// refers to, if any.
pub fn parse(text: &str) -> Option<Instrument> {
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let has = |pattern: &str| match pattern.strip_suffix('*') {
        Some(prefix) => words.iter().any(|w| w.starts_with(prefix)),
        None => words.contains(&pattern),
    };
    INSTRUMENTS
        .iter()
        .find(|(_, _, names)| names.iter().any(|n| n.split('+').all(has)))
        .map(|&(name, transpose, _)| Instrument { name, transpose })
}

/// The instrument named by the input file's name, or else by the part's
/// name on the page (`printed`), or by the folder the file is in.
pub fn guess(input: &Path, printed: Option<&str>) -> Option<Instrument> {
    let stem = input.file_stem()?.to_string_lossy();
    parse(&stem)
        .or_else(|| printed.and_then(parse))
        .or_else(|| {
            let folder = input.parent()?.file_name()?.to_string_lossy();
            parse(&folder)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(text: &str) -> Option<&'static str> {
        parse(text).map(|i| i.name)
    }

    #[test]
    fn english_part_names() {
        assert_eq!(
            named("All of Me - Tenor Saxophone"),
            Some("Tenor Saxophone")
        );
        assert_eq!(
            named("woodchoppers-ball-trumpet-in-bb"),
            Some("Trumpet in B♭")
        );
        assert_eq!(
            named("never-no-lament-baritone-saxophone"),
            Some("Baritone Saxophone")
        );
        assert_eq!(named("tundra bass clarinet"), Some("Bass Clarinet"));
        assert_eq!(named("youd-be-so-nice-acoustic-bass"), Some("Bass"));
        assert_eq!(named("youd-be-so-nice-drum-kit"), Some("Drum Set"));
    }

    #[test]
    fn swedish_part_names() {
        assert_eq!(named("merlin-barytonsax"), Some("Baritone Saxophone"));
        assert_eq!(named("merlin-bas"), Some("Bass"));
        assert_eq!(named("Klarinett 1"), Some("Clarinet in B♭"));
        assert_eq!(named("Altsaxofon"), Some("Alto Saxophone"));
    }

    #[test]
    fn transpositions_sound_where_they_should() {
        let tenor = parse("tenor sax").unwrap().transpose.unwrap();
        // A major ninth down: 14 semitones, 8 steps.
        assert_eq!(
            tenor.chromatic as i32 + 12 * tenor.octave_change as i32,
            -14
        );
        assert_eq!(parse("trombone").unwrap().transpose, None);
    }

    #[test]
    fn every_name_parses_to_itself() {
        for name in names() {
            assert_eq!(named(name), Some(name));
        }
    }

    #[test]
    fn every_instrument_has_its_place_in_a_score() {
        let unknown = score_order(None);
        for name in names() {
            assert!(score_order(Some(name)) < unknown, "{name}");
        }
        assert!(score_order(Some("Alto Saxophone")) < score_order(Some("Trombone")));
    }

    #[test]
    fn unknown_names_guess_nothing() {
        assert_eq!(named("input"), None);
        assert_eq!(named("lindy-hoppers-delight-reed-3"), None);
    }

    #[test]
    fn the_folder_names_the_part_when_the_file_does_not() {
        let path = Path::new("/scores/merlin-alto-0dcbbf3b/input.pdf");
        let guessed = |printed| guess(path, printed).map(|i| i.name);
        assert_eq!(guessed(None), Some("Alto Saxophone"));
        assert_eq!(guessed(Some("Reed 2")), Some("Alto Saxophone"));
        // What the page says is surer.
        assert_eq!(guessed(Some("Trombone 1")), Some("Trombone"));
        let named = Path::new("/scores/merlin-bas.pdf");
        assert_eq!(guess(named, Some("Trombone")).map(|i| i.name), Some("Bass"));
    }
}

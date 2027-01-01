//! Which instrument a part is for (PLAN.md M5, transposing instruments).
//! The notes are read as written; a B♭ or E♭ part only sounds right once
//! the MusicXML says how it transposes. Band parts are almost always named
//! after it ("All of Me - Tenor Saxophone.pdf", "merlin barytonsax.pdf"),
//! so it is guessed from the file name, in English or Swedish, else from
//! the part name printed on the page, or given with `--instrument`.

use std::path::Path;

use transcribr_ir::{Sound, Transpose};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Instrument {
    pub name: &'static str,
    pub transpose: Option<Transpose>,
    /// MusicXML's name for how it sounds. MuseScore goes by it.
    pub sound: &'static str,
    pub short_name: &'static str,
}

impl Instrument {
    /// How a part called `name` sounds on it, for the score to say. A
    /// number in the name goes after the short one too.
    pub fn sound_as(&self, name: &str) -> Sound {
        let number = name
            .rsplit(' ')
            .next()
            .filter(|w| name.contains(' ') && w.len() < 3 && w.chars().all(|c| c.is_ascii_digit()));
        Sound {
            id: self.sound.to_string(),
            // MuseScore goes by this too, and takes "Bass" for a voice and
            // "Guitar" for one written in tablature.
            instrument: match self.name {
                "Bass" => "Acoustic Bass".to_string(),
                "Guitar" => "Acoustic Guitar".to_string(),
                name => name.to_string(),
            },
            short_name: match number {
                Some(number) => format!("{} {number}", self.short_name),
                None => self.short_name.to_string(),
            },
        }
    }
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

/// How far from what is written a part can sound, for one that isn't written
/// as its instrument usually is: a name to keep, what to call it, and how far.
const TRANSPOSITIONS: &[(&str, &str, Option<Transpose>)] = &[
    ("concert", "Concert pitch", None),
    ("octave-up", "C, an octave up", shift(0, 0, 1)),
    ("octave-down", "C, an octave down", shift(0, 0, -1)),
    ("b-flat", "B♭, a step down", B_FLAT),
    (
        "b-flat-low",
        "B♭, an octave and a step down",
        shift(-1, -2, -1),
    ),
    ("a", "A, a third down", shift(-2, -3, 0)),
    ("g", "G, a fourth down", shift(-3, -5, 0)),
    ("f", "F, a fifth down", shift(-4, -7, 0)),
    ("e-flat", "E♭, a sixth down", E_FLAT),
    (
        "e-flat-low",
        "E♭, an octave and a sixth down",
        shift(-5, -9, -1),
    ),
    ("e-flat-high", "E♭, a third up", shift(2, 3, 0)),
    ("d", "D, a step up", shift(1, 2, 0)),
];

/// The transpositions to choose from: the name kept, and what to call it.
pub fn transpositions() -> impl Iterator<Item = (&'static str, &'static str)> {
    TRANSPOSITIONS.iter().map(|&(name, label, _)| (name, label))
}

/// How far from what is written a part sounds: by the transposition of that
/// name if there is one, else as on `instrument`.
pub fn transposes(instrument: Option<Instrument>, name: Option<&str>) -> Option<Transpose> {
    let set = name.and_then(|name| TRANSPOSITIONS.iter().find(|t| t.0 == name));
    match set {
        Some(&(_, _, by)) => by,
        None => instrument.and_then(|i| i.transpose),
    }
}

/// The name in [`transpositions`] of how `instrument` usually transposes.
pub fn usual_transposition(instrument: Option<Instrument>) -> Option<&'static str> {
    let own = instrument.and_then(|i| i.transpose);
    TRANSPOSITIONS.iter().find(|t| t.2 == own).map(|t| t.0)
}

/// Instruments written on two staves or more.
pub fn has_staves(instrument: Instrument) -> bool {
    ["Piano", "Organ", "Harp", "Accordion"].contains(&instrument.name)
}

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
    (
        "Bass Trombone",
        None,
        &["bass+trombone", "bastrombon*", "b+tbn", "bass+tbn"],
    ),
    (
        "Trombone",
        None,
        &["trombone*", "trombon*", "bone", "tbn", "basun"],
    ),
    (
        "Soprano Saxophone",
        B_FLAT,
        &["soprano+sax*", "sopransax*", "s+sax*"],
    ),
    (
        "Alto Saxophone",
        E_FLAT,
        &["alto", "altosax*", "altsax*", "alt+sax*", "a+sax*"],
    ),
    (
        "Tenor Saxophone",
        shift(-1, -2, -1),
        &["tenor", "tenorsax*", "tenorsaxofon*", "t+sax*"],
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
            "bar+sax*",
            "b+sax*",
        ],
    ),
    (
        "Flugelhorn",
        B_FLAT,
        &["flugelhorn*", "flygelhorn*", "flug"],
    ),
    (
        "Trumpet in B♭",
        B_FLAT,
        &["trumpet*", "trp", "tpt", "cornet", "kornett"],
    ),
    ("Clarinet in B♭", B_FLAT, &["clarinet*", "klarinett*"]),
    (
        "Horn in F",
        shift(-4, -7, 0),
        &["horn", "valthorn", "horns"],
    ),
    (
        "Electric Bass",
        shift(0, 0, -1),
        &["electric+bass", "elbas", "basgitarr", "bass+guitar"],
    ),
    (
        "Bass",
        shift(0, 0, -1),
        &["bass", "bas", "basso", "kontrabas", "kontrabass"],
    ),
    (
        "Electric Guitar",
        None,
        &["electric+guitar", "elgitarr*", "e+gtr"],
    ),
    ("Guitar", None, &["guitar", "gitarr", "gtr"]),
    ("Banjo", None, &["banjo"]),
    ("Organ", None, &["organ", "orgel", "hammond"]),
    ("Accordion", None, &["accordion", "dragspel", "accordeon"]),
    ("Vibraphone", None, &["vibraphone", "vibrafon", "vibes"]),
    ("Harp", None, &["harp", "harpa"]),
    ("Piano", None, &["piano", "keys", "keyboard", "pno"]),
    (
        "Voice",
        None,
        &["voice", "vocal", "vocals", "vox", "sang", "röst", "rost"],
    ),
    (
        "Piccolo",
        shift(0, 0, 1),
        &["piccolo", "pickola*", "piccolaflöjt"],
    ),
    ("Flute", None, &["flute", "flöjt", "flojt", "fl"]),
    ("Oboe", None, &["oboe"]),
    ("Bassoon", None, &["bassoon", "fagott"]),
    ("Euphonium", None, &["euphonium", "eufonium"]),
    ("Tuba", None, &["tuba"]),
    ("Violin", None, &["violin*", "fiol", "vln"]),
    ("Viola", None, &["viola", "altfiol", "vla"]),
    ("Cello", None, &["cello", "violoncello", "violoncell", "vc"]),
];

/// How each sounds (MusicXML's names), and what it is called for short.
const SOUNDS: &[(&str, &str, &str)] = &[
    ("Drum Set", "drum.group.set", "Dr."),
    ("Bass Clarinet", "wind.reed.clarinet.bass", "B. Cl."),
    ("Bass Trombone", "brass.trombone.bass", "B. Tbn."),
    ("Trombone", "brass.trombone", "Tbn."),
    (
        "Soprano Saxophone",
        "wind.reed.saxophone.soprano",
        "S. Sax.",
    ),
    ("Alto Saxophone", "wind.reed.saxophone.alto", "A. Sax."),
    ("Tenor Saxophone", "wind.reed.saxophone.tenor", "T. Sax."),
    (
        "Baritone Saxophone",
        "wind.reed.saxophone.baritone",
        "Bar. Sax.",
    ),
    ("Flugelhorn", "brass.flugelhorn", "Flug."),
    ("Trumpet in B♭", "brass.trumpet.bflat", "Tpt."),
    ("Clarinet in B♭", "wind.reed.clarinet.bflat", "Cl."),
    ("Horn in F", "brass.french-horn", "Hn."),
    ("Electric Bass", "pluck.bass.electric", "E. Bass"),
    ("Bass", "pluck.bass.acoustic", "Bass"),
    ("Electric Guitar", "pluck.guitar.electric", "E. Gtr."),
    ("Guitar", "pluck.guitar.acoustic", "Gtr."),
    ("Banjo", "pluck.banjo", "Bjo."),
    ("Organ", "keyboard.organ", "Org."),
    ("Accordion", "keyboard.accordion", "Acc."),
    ("Vibraphone", "pitched-percussion.vibraphone", "Vib."),
    ("Harp", "pluck.harp", "Hrp."),
    ("Piano", "keyboard.piano", "Pno."),
    ("Voice", "voice.vocals", "Vo."),
    ("Piccolo", "wind.flutes.flute.piccolo", "Picc."),
    ("Flute", "wind.flutes.flute", "Fl."),
    ("Oboe", "wind.reed.oboe", "Ob."),
    ("Bassoon", "wind.reed.bassoon", "Bsn."),
    ("Euphonium", "brass.euphonium", "Euph."),
    ("Tuba", "brass.tuba", "Tba."),
    ("Violin", "strings.violin", "Vln."),
    ("Viola", "strings.viola", "Vla."),
    ("Cello", "strings.cello", "Vc."),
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
        "Piccolo",
        "Flute",
        "Oboe",
        "Clarinet in B♭",
        "Bass Clarinet",
        "Bassoon",
        "Soprano Saxophone",
        "Alto Saxophone",
        "Tenor Saxophone",
        "Baritone Saxophone",
        "Horn in F",
        "Trumpet in B♭",
        "Flugelhorn",
        "Trombone",
        "Bass Trombone",
        "Euphonium",
        "Tuba",
        "Voice",
        "Violin",
        "Viola",
        "Cello",
        "Vibraphone",
        "Harp",
        "Accordion",
        "Banjo",
        "Guitar",
        "Electric Guitar",
        "Organ",
        "Piano",
        "Bass",
        "Electric Bass",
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
        .map(|&(name, transpose, _)| {
            let own = SOUNDS.iter().find(|s| s.0 == name);
            let (_, sound, short_name) = own.expect("every instrument has a sound");
            Instrument {
                name,
                transpose,
                sound,
                short_name,
            }
        })
}

/// What the names beside the staves of a score say its parts are played
/// on. "Alto" or "Bass" alone is a voice in a choir, and an instrument in a
/// band: there, not all parts are written in the same key (`one_key`).
pub fn of_staves(names: &[Option<String>], one_key: bool) -> Vec<Option<Instrument>> {
    const VOICES: &[&str] = &[
        "soprano", "sopran", "mezzo", "alto", "alt", "tenor", "baritone", "baryton", "bass", "bas",
    ];
    let voice = |name: &str| {
        let lower = name.to_lowercase();
        let mut words = lower
            .split(|c: char| !c.is_alphabetic())
            .filter(|w| !w.is_empty())
            .peekable();
        words.peek().is_some() && words.all(|w| VOICES.contains(&w))
    };
    let choir = one_key && names.iter().flatten().filter(|n| voice(n)).count() > 1;
    names
        .iter()
        .map(|name| {
            let name = name.as_deref()?;
            parse(if choir && voice(name) { "voice" } else { name })
        })
        .collect()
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
    fn every_usual_transposition_has_a_name() {
        for name in names() {
            let instrument = parse(name);
            let usual = usual_transposition(instrument);
            assert!(usual.is_some(), "{name}");
            assert_eq!(transposes(None, usual), transposes(instrument, None));
        }
        assert_eq!(transposes(parse("horn"), Some("concert")), None);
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
    fn abbreviations_beside_a_staff() {
        assert_eq!(named("A. Sax. 1"), Some("Alto Saxophone"));
        assert_eq!(named("T. Sax."), Some("Tenor Saxophone"));
        assert_eq!(named("Bar. Sax."), Some("Baritone Saxophone"));
        assert_eq!(named("Tpt. in B♭ 2"), Some("Trumpet in B♭"));
        assert_eq!(named("B. Tbn."), Some("Bass Trombone"));
        assert_eq!(named("Bass Guitar"), Some("Electric Bass"));
    }

    #[test]
    fn voices_of_a_choir_are_not_saxophones() {
        let names = ["Soprano", "Alto 1", "Tenor", "Bass"].map(|n| Some(n.to_string()));
        let of = |one_key| -> Vec<_> {
            of_staves(&names, one_key)
                .iter()
                .map(|i| i.map(|i| i.name))
                .collect()
        };
        assert_eq!(of(true), [Some("Voice"); 4]);
        assert_eq!(
            of(false)[1..],
            [
                Some("Alto Saxophone"),
                Some("Tenor Saxophone"),
                Some("Bass")
            ]
        );
        // One bass among instruments is a bass.
        let band = ["Piano", "Bass"].map(|n| Some(n.to_string()));
        assert_eq!(of_staves(&band, true)[1].map(|i| i.name), Some("Bass"));
    }

    #[test]
    fn the_short_name_has_the_number_of_the_part() {
        let alto = parse("alto sax").unwrap();
        assert_eq!(alto.sound_as("Alto Sax 2").short_name, "A. Sax. 2");
        assert_eq!(alto.sound_as("Alto Saxophone").short_name, "A. Sax.");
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

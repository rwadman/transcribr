//! Parts that don't fit together: mended, or in scores of their own.

use transcribr_musicxml::{
    assemble, check_musicxml, join_staves, Assembled, Assembly, Element, Files, MergeInput,
};

const MEND: Assembly = Assembly {
    files: Files::One,
    write_out_repeats: true,
    same_keys: true,
};

fn note(step: &str, alter: i32, rest: &str) -> String {
    let alter = match alter {
        0 => String::new(),
        n => format!("<alter>{n}</alter>"),
    };
    format!(
        "<note><pitch><step>{step}</step>{alter}<octave>4</octave></pitch>\
         <duration>4</duration>{rest}</note>"
    )
}

fn whole(step: &str) -> String {
    note(step, 0, "<voice>1</voice><type>whole</type>")
}

const FORWARD: &str =
    "<barline location=\"left\"><bar-style>heavy-light</bar-style><repeat direction=\"forward\"/></barline>";
const BACK: &str =
    "<barline location=\"right\"><bar-style>light-heavy</bar-style><repeat direction=\"backward\"/></barline>";

fn ending(number: &str, music: &str, back: bool) -> String {
    let sign = if back {
        "<repeat direction=\"backward\"/>"
    } else {
        ""
    };
    format!(
        "<barline location=\"left\"><ending number=\"{number}\" type=\"start\"/></barline>{music}\
         <barline location=\"right\"><ending number=\"{number}\" type=\"stop\"/>{sign}</barline>"
    )
}

/// A file of one part in `fifths`, sounding `shift` (diatonic, chromatic)
/// from what is written.
fn file(name: &str, fifths: i32, shift: Option<(i32, i32)>, bars: &[String]) -> MergeInput {
    let transpose = shift.map_or(String::new(), |(d, c)| {
        format!("<transpose><diatonic>{d}</diatonic><chromatic>{c}</chromatic></transpose>")
    });
    let bars: String = bars
        .iter()
        .enumerate()
        .map(|(i, bar)| {
            let start = if i == 0 {
                format!(
                    "<attributes><divisions>1</divisions><key><fifths>{fifths}</fifths></key>\
                     <time><beats>4</beats><beat-type>4</beat-type></time>\
                     <clef><sign>G</sign><line>2</line></clef>{transpose}</attributes>"
                )
            } else {
                String::new()
            };
            format!("<measure number=\"{}\">{start}{bar}</measure>", i + 1)
        })
        .collect();
    MergeInput {
        name: format!("Song - {name}"),
        musicxml: format!(
            "<score-partwise version=\"4.0\"><part-list><score-part id=\"P1\">\
             <part-name>{name}</part-name><score-instrument id=\"P1-I1\">\
             <instrument-name>{name}</instrument-name></score-instrument></score-part></part-list>\
             <part id=\"P1\">{bars}</part></score-partwise>"
        ),
    }
}

fn made(inputs: &[MergeInput], how: Assembly) -> Assembled {
    let made = assemble(inputs, how).unwrap();
    for score in &made.scores {
        check_musicxml(&score.musicxml).unwrap();
    }
    made
}

/// The steps of each bar of each part.
fn steps(musicxml: &str) -> Vec<String> {
    let root = Element::parse(musicxml).unwrap();
    let step = |n: &Element| n.find("pitch")?.text_of("step").map(str::to_string);
    root.all("part")
        .map(|p| {
            let notes = p.all("measure").flat_map(|m| m.all("note"));
            notes.map(|n| step(n).unwrap_or("-".into())).collect()
        })
        .collect()
}

fn bars(steps: &str) -> Vec<String> {
    steps.chars().map(|c| whole(&c.to_string())).collect()
}

#[test]
fn a_repeat_others_have_written_out_is_too() {
    let mut comp = bars("ABC");
    comp[0].insert_str(0, FORWARD);
    comp[1].push_str(BACK);
    let inputs = [
        file("Flute", 0, None, &bars("CDEFG")),
        file("Piano", 0, None, &comp),
        file("Oboe", 0, None, &bars("GFEDC")),
    ];
    let m = made(&inputs, MEND);
    assert_eq!(steps(&m.scores[0].musicxml), ["CDEFG", "ABABC", "GFEDC"]);
    assert_eq!(m.repeats, ["Piano: the repeat of bars 1–2 is written out"]);
    assert_eq!(m.scores[0].warnings, [""; 0]);
    assert!(!m.scores[0].musicxml.contains("<repeat"));
    // Left alone, it gets bars of rest.
    let m = made(&inputs, Assembly::default());
    assert_eq!(steps(&m.scores[0].musicxml)[1], "ABC--");
    assert!(m.repeats.is_empty());
}

#[test]
fn a_repeat_all_have_stays() {
    // Both repeat the last bar, and one the first.
    let both = |mut bars: Vec<String>| {
        let last = bars.len() - 1;
        bars[last].insert_str(0, FORWARD);
        bars[last].push_str(BACK);
        bars
    };
    let mut comp = both(bars("ABC"));
    comp[0].push_str(BACK);
    let m = made(
        &[
            file("Flute", 0, None, &both(bars("CDEF"))),
            file("Piano", 0, None, &comp),
        ],
        MEND,
    );
    assert_eq!(steps(&m.scores[0].musicxml), ["CDEF", "AABC"]);
    assert_eq!(m.scores[0].musicxml.matches("\"backward\"").count(), 2);
    assert_eq!(m.repeats, ["Piano: the repeat of bar 1 is written out"]);
}

#[test]
fn endings_are_played_in_turn() {
    let comp = [
        whole("A"),
        ending("1, 2", &whole("B"), true),
        ending("3", &whole("C"), false),
        whole("D"),
    ];
    let m = made(
        &[
            file("Flute", 0, None, &bars("CDEFGAB")),
            file("Piano", 0, None, &comp),
        ],
        MEND,
    );
    assert_eq!(steps(&m.scores[0].musicxml)[1], "ABABACD");
    assert!(!m.scores[0].musicxml.contains("<ending"));
}

#[test]
fn a_repeat_is_played_as_often_as_printed() {
    let times = "<direction><direction-type><words>(4x)</words></direction-type></direction>";
    let comp = [format!("{times}{}{BACK}", whole("A"))];
    let m = made(
        &[
            file("Flute", 0, None, &bars("CDEF")),
            file("Piano", 0, None, &comp),
        ],
        MEND,
    );
    assert_eq!(steps(&m.scores[0].musicxml)[1], "AAAA");
    assert!(!m.scores[0].musicxml.contains("4x"));
}

#[test]
fn a_bar_missing_is_no_reason_to_write_out_repeats() {
    let repeated = |mut bars: Vec<String>| {
        bars[1].push_str(BACK);
        bars
    };
    let m = made(
        &[
            file("Flute", 0, None, &repeated(bars("CDEF"))),
            file("Oboe", 0, None, &repeated(bars("CDEF"))),
            file("Piano", 0, None, &repeated(bars("CDE"))),
        ],
        MEND,
    );
    assert!(m.repeats.is_empty());
    assert_eq!(m.scores[0].measures, 4);
    assert!(!m.scores[0].warnings.is_empty());
}

#[test]
fn what_goes_over_the_end_of_a_repeat_is_closed() {
    let tie = |kind: &str| {
        note(
            "B",
            0,
            &format!("<tie type=\"{kind}\"/><voice>1</voice><type>whole</type><notations><tied type=\"{kind}\"/><slur type=\"{kind}\" number=\"1\"/></notations>"),
        )
    };
    // Tied from the repeat into what follows, and played twice.
    let comp = [whole("A"), format!("{}{BACK}", tie("start")), tie("stop")];
    let change = "<attributes><key><fifths>2</fifths></key></attributes>";
    let mut flute = bars("CDEFG");
    flute[1].insert_str(0, change);
    let m = made(
        &[
            file("Flute", 0, None, &flute),
            file("Piano", 0, None, &comp),
        ],
        Assembly {
            same_keys: false,
            ..MEND
        },
    );
    let xml = &m.scores[0].musicxml;
    assert_eq!(steps(xml)[1], "ABABB");
    assert_eq!(xml.matches("<tie ").count(), 2);
    assert_eq!(xml.matches("<slur ").count(), 2);
}

#[test]
fn a_second_time_starts_in_the_key_of_the_first() {
    let mut comp = bars("AB");
    comp[1].insert_str(0, "<attributes><key><fifths>2</fifths></key></attributes>");
    comp[1].push_str(BACK);
    let m = made(
        &[
            file("Flute", 0, None, &bars("CDEF")),
            file("Piano", 0, None, &comp),
        ],
        Assembly {
            same_keys: false,
            ..MEND
        },
    );
    let root = Element::parse(&m.scores[0].musicxml).unwrap();
    let keys: Vec<Option<i64>> = root
        .all("part")
        .nth(1)
        .unwrap()
        .all("measure")
        .map(|m| m.find("attributes")?.find("key")?.number_of("fifths"))
        .collect();
    assert_eq!(keys, [Some(0), Some(2), Some(0), Some(2)]);
}

#[test]
fn a_part_without_the_key_signature_gets_it_and_keeps_its_notes() {
    let flat = |step| {
        note(
            step,
            -1,
            "<voice>1</voice><type>whole</type><accidental>flat</accidental>",
        )
    };
    let inputs = [
        file("Flute", -2, None, &bars("CD")),
        // Sounds a whole tone lower: no sharps or flats is the same key.
        file("Trumpet", 0, Some((-1, -2)), &bars("CD")),
        file("Piano", 0, None, &[flat("B"), whole("E")]),
    ];
    let m = made(&inputs, MEND);
    assert_eq!(m.keys.len(), 1, "{:?}", m.keys);
    assert!(m.keys[0].starts_with("Piano: from bar 1 it has a key signature of 2 flats"));
    assert_eq!(m.scores[0].warnings, [""; 0]);
    let xml = &m.scores[0].musicxml;
    let piano = &xml[xml.find("<part id=\"P3\">").unwrap()..];
    assert!(piano.contains("<fifths>-2</fifths>"));
    // The flat is the key's now, and the natural isn't.
    assert!(piano.contains("<alter>-1</alter>"));
    assert_eq!(piano.matches("<accidental>").count(), 1);
    assert!(piano.contains("<accidental>natural</accidental>"));
}

#[test]
fn of_two_keys_the_one_that_fits_the_notes_is_taken() {
    let flat = |step| note(step, -1, "<voice>1</voice><type>whole</type>");
    let comp = [flat("B"), flat("E")];
    let m = made(
        &[
            file("Piano", 0, None, &comp),
            file("Flute", -2, None, &comp),
        ],
        MEND,
    );
    assert!(m.keys[0].starts_with("Piano"), "{:?}", m.keys);
}

#[test]
fn a_part_whose_instrument_may_be_wrong_keeps_its_key() {
    let concert = file("Concert alto", 0, Some((-5, -9)), &bars("CD"));
    let mut unknown = file("Who", 3, None, &bars("CD"));
    unknown.musicxml = unknown.musicxml.replace("score-instrument", "group");
    let inputs = [
        file("Flute", 0, None, &bars("CD")),
        file("Oboe", 0, None, &bars("CD")),
        concert,
        unknown,
    ];
    let m = made(&inputs, MEND);
    assert!(m.keys.is_empty(), "{:?}", m.keys);
    assert_eq!(m.scores[0].warnings.len(), 2);
}

#[test]
fn parts_that_dont_agree_get_scores_of_their_own() {
    let inputs = [
        file("Piano", 0, None, &bars("CDE")),
        file("Flute", 0, None, &bars("CD")),
        file("Oboe", 0, None, &bars("CD")),
        file("Horn", 3, None, &bars("CD")),
    ];
    let m = made(
        &inputs,
        Assembly {
            files: Files::Agreeing,
            ..Assembly::default()
        },
    );
    let parts: Vec<String> = m.scores.iter().map(|s| s.parts.join("+")).collect();
    assert_eq!(parts, ["Flute+Oboe", "Piano", "Horn"]);
    for score in &m.scores {
        assert!(score.musicxml.contains("<work-title>Song</work-title>"));
        assert_eq!(score.warnings, [""; 0]);
    }
    // What is mended goes with the others.
    let m = made(
        &inputs,
        Assembly {
            files: Files::Agreeing,
            ..MEND
        },
    );
    assert_eq!(m.scores[0].parts, ["Flute", "Oboe", "Horn"]);
    let m = made(
        &inputs,
        Assembly {
            files: Files::Each,
            ..Assembly::default()
        },
    );
    assert_eq!(m.scores.len(), 4);
}

/// Two parts in one score, with a rehearsal mark over the first.
fn two_staves() -> String {
    let mark = "<direction><direction-type><rehearsal>A</rehearsal></direction-type></direction>";
    let slur = |kind: &str| {
        note("C", 0, &format!("<voice>1</voice><type>whole</type><notations><slur type=\"{kind}\" number=\"1\"/></notations>"))
    };
    let wedge = |kind: &str| {
        format!("<direction><direction-type><wedge type=\"{kind}\" number=\"1\"/></direction-type></direction>")
    };
    let part = |id: &str, first: &str, clef: &str| {
        format!(
            "<part id=\"{id}\"><measure number=\"1\"><attributes><divisions>1</divisions>\
             <key><fifths>1</fifths></key><time><beats>4</beats><beat-type>4</beat-type></time>\
             <clef><sign>{clef}</sign><line>2</line></clef></attributes>{first}{}{}</measure>\
             <measure number=\"2\">{}{}</measure></part>",
            wedge("crescendo"),
            slur("start"),
            wedge("stop"),
            slur("stop"),
        )
    };
    let entry =
        |id: &str| format!("<score-part id=\"{id}\"><part-name>Piano</part-name></score-part>");
    format!(
        "<score-partwise version=\"4.0\"><part-list>{}{}</part-list>{}{}</score-partwise>",
        entry("P1"),
        entry("P2"),
        part("P1", mark, "G"),
        part("P2", "", "F"),
    )
}

#[test]
fn parts_of_one_score_are_apart_with_its_marks() {
    let input = [MergeInput {
        name: "Song".into(),
        musicxml: two_staves(),
    }];
    let m = made(
        &input,
        Assembly {
            files: Files::Each,
            ..Assembly::default()
        },
    );
    assert_eq!(m.scores.len(), 2);
    for score in &m.scores {
        assert_eq!(score.musicxml.matches("<rehearsal>").count(), 1);
        assert_eq!(score.musicxml.matches("<score-part ").count(), 1);
    }
}

#[test]
fn staves_are_joined_into_one_part() {
    let apart = two_staves();
    let joined = join_staves(&apart, &[false, true]);
    check_musicxml(&joined).unwrap();
    for (what, count) in [
        ("<part ", 1),
        ("<score-part ", 1),
        ("<staves>2</staves>", 1),
        ("<clef number=\"2\">", 1),
        ("<key>", 1),
        ("<backup>", 2),
        ("<voice>5</voice>", 2),
        ("<staff>2</staff>", 4),
        ("<slur type=\"start\" number=\"2\"/>", 1),
        ("<rehearsal>", 1),
    ] {
        assert_eq!(joined.matches(what).count(), count, "{what}: {joined}");
    }
    assert_eq!(join_staves(&apart, &[false, false]), apart);
}

#[test]
fn a_score_at_concert_pitch_keeps_its_keys() {
    let part = |id: &str, chromatic: i32| {
        format!(
            "<part id=\"{id}\"><measure number=\"1\"><attributes><divisions>1</divisions>\
             <key><fifths>-3</fifths></key><time><beats>4</beats><beat-type>4</beat-type></time>\
             <clef><sign>G</sign><line>2</line></clef><transpose><diatonic>{}</diatonic>\
             <chromatic>{chromatic}</chromatic></transpose></attributes>{}</measure></part>",
            [(0, 0), (-2, -1), (-9, -5)]
                .iter()
                .find(|t| t.0 == chromatic)
                .unwrap()
                .1,
            whole("C"),
        )
    };
    let parts = [("P1", -9), ("P2", -9), ("P3", 0), ("P4", -2)];
    let list: String = parts
        .iter()
        .map(|(id, _)| {
            format!(
                "<score-part id=\"{id}\"><part-name>{id}</part-name><score-instrument id=\"{id}-I1\">\
                 <instrument-name>x</instrument-name></score-instrument></score-part>"
            )
        })
        .collect();
    let music: String = parts.iter().map(|(id, by)| part(id, *by)).collect();
    let input = [MergeInput {
        name: "Song".into(),
        musicxml: format!(
            "<score-partwise version=\"4.0\"><part-list>{list}</part-list>{music}</score-partwise>"
        ),
    }];
    let m = made(
        &input,
        Assembly {
            files: Files::Agreeing,
            ..MEND
        },
    );
    assert!(m.keys.is_empty(), "{:?}", m.keys);
    assert_eq!(m.scores.len(), 1);
    assert!(m.scores[0].warnings[0].contains("concert pitch"));
}

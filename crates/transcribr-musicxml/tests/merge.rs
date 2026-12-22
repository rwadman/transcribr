//! Merging part files into a full score.

use transcribr_musicxml::{check_musicxml, merge, MergeError, MergeInput, Merged};

const FOUR_FOUR: &str = "<time><beats>4</beats><beat-type>4</beat-type></time>";

/// A part file. Each bar is its contents; the first gets the attributes.
fn file(part_name: &str, attributes: &str, bars: &[&str]) -> String {
    let mut xml = format!(
        "<score-partwise version=\"4.0\"><part-list><score-part id=\"P1\">\
         <part-name>{part_name}</part-name>\
         <score-instrument id=\"P1-I1\"><instrument-name>x</instrument-name></score-instrument>\
         </score-part></part-list><part id=\"P1\">"
    );
    for (index, bar) in bars.iter().enumerate() {
        xml += &format!("<measure number=\"{}\">", index + 1);
        if index == 0 {
            xml += &format!("<attributes><divisions>2</divisions>{attributes}</attributes>");
        }
        xml += bar;
        xml += "</measure>";
    }
    xml + "</part></score-partwise>"
}

/// A note, `duration` eighths long.
fn note(step: &str, duration: u32) -> String {
    format!(
        "<note><pitch><step>{step}</step><octave>4</octave></pitch>\
         <duration>{duration}</duration><voice>1</voice></note>"
    )
}

const REST: &str = "<note><rest measure=\"yes\"/><duration>8</duration><voice>1</voice></note>";

fn rehearsal(mark: &str) -> String {
    format!("<direction><direction-type><rehearsal>{mark}</rehearsal></direction-type></direction>")
}

fn repeat(direction: &str) -> String {
    format!("<barline location=\"right\"><repeat direction=\"{direction}\"/></barline>")
}

fn merged(files: &[(&str, String)]) -> Merged {
    let inputs: Vec<MergeInput> = files
        .iter()
        .map(|(name, musicxml)| MergeInput {
            name: name.to_string(),
            musicxml: musicxml.clone(),
        })
        .collect();
    merge(&inputs).unwrap()
}

/// The text of each part, without indentation.
fn parts(merged: &Merged) -> Vec<String> {
    let flat: String = merged.musicxml.lines().map(str::trim).collect();
    flat.split("<part id=")
        .skip(1)
        .map(str::to_string)
        .collect()
}

fn count(text: &str, what: &str) -> usize {
    text.matches(what).count()
}

#[test]
fn parts_keep_their_order_names_and_own_ids() {
    let c = note("C", 8);
    let m = merged(&[
        ("a", file("Flute", FOUR_FOUR, &[&c, REST])),
        ("b", file("Bass", FOUR_FOUR, &[REST, &c])),
    ]);
    assert_eq!(m.parts, ["Flute", "Bass"]);
    assert_eq!(m.measures, 2);
    assert_eq!(m.warnings, Vec::<String>::new());
    assert_eq!(count(&m.musicxml, "id=\"P1-I1\""), 1);
    assert_eq!(count(&m.musicxml, "id=\"P2-I1\""), 1);
    check_musicxml(&m.musicxml).unwrap();
}

#[test]
fn titles_come_from_the_first_file_that_has_one() {
    let titled = file("Bass", FOUR_FOUR, &[REST]).replace(
        "<part-list>",
        "<work><work-title>Merlin</work-title></work><identification>\
         <creator type=\"composer\">Lars Gullin</creator></identification><part-list>",
    );
    let flute = file("Flute", FOUR_FOUR, &[REST]);
    let m = merged(&[("scan 1", flute), ("scan 2", titled)]);
    assert_eq!(m.parts, ["Flute", "Bass"]);
    assert_eq!(count(&m.musicxml, "<work-title>"), 1);
    assert!(m.musicxml.contains("<work-title>Merlin</work-title>"));
    assert!(m.musicxml.contains("Lars Gullin</creator>"));
}

#[test]
fn unnamed_and_same_named_parts_are_told_apart() {
    let bars: &[&str] = &[REST];
    let m = merged(&[
        ("Tundra - Piano", file("Part 1", FOUR_FOUR, bars)),
        ("Tundra - Tpt 1", file("Trumpet", FOUR_FOUR, bars)),
        ("Tundra - Tpt 2", file("Trumpet", FOUR_FOUR, bars)),
    ]);
    assert_eq!(m.parts, ["Piano", "Trumpet 1", "Trumpet 2"]);
    assert!(m.musicxml.contains("<work-title>Tundra</work-title>"));
}

#[test]
fn a_part_that_ends_early_is_filled_with_rests() {
    let c = note("C", 8);
    let m = merged(&[
        ("a", file("Flute", FOUR_FOUR, &[&c, &c, &c])),
        ("b", file("Bass", FOUR_FOUR, &[&c])),
    ]);
    assert_eq!(count(&parts(&m)[1], "<measure "), 3);
    assert_eq!(count(&parts(&m)[1], "<rest measure=\"yes\"/>"), 2);
    assert!(m.warnings[0].contains("Bass"), "{:?}", m.warnings);
    check_musicxml(&m.musicxml).unwrap();
}

#[test]
fn repeats_and_endings_are_the_ones_most_parts_have() {
    let c = note("C", 8);
    let real = format!(
        "{c}<barline location=\"right\"><ending number=\"1\" type=\"stop\"/>\
         <repeat direction=\"backward\"/></barline>"
    );
    let start =
        format!("<barline location=\"left\"><ending number=\"1\" type=\"start\"/></barline>{c}");
    let wrong = format!("{c}{}", repeat("backward"));
    let m = merged(&[
        ("a", file("Misread", FOUR_FOUR, &[&wrong, &c, &c])),
        ("b", file("Alto", FOUR_FOUR, &[&c, &start, &real])),
        ("c", file("Tenor", FOUR_FOUR, &[&c, &start, &real])),
    ]);
    let parts = parts(&m);
    for part in &parts {
        assert_eq!(count(part, "<repeat "), 1);
        assert!(part
            .split("</measure>")
            .nth(2)
            .unwrap()
            .contains("<repeat "));
    }
    // An ending is shown once, on top.
    assert_eq!(count(&parts[0], "<ending "), 2);
    assert_eq!(count(&parts[1], "<ending "), 0);
    assert_eq!(m.warnings.len(), 1);
    assert!(m.warnings[0].starts_with("Misread"), "{:?}", m.warnings);
}

#[test]
fn whole_score_marks_are_only_on_top() {
    let marked = format!("{}{}", rehearsal("A"), note("C", 8));
    let m = merged(&[
        ("a", file("Flute", FOUR_FOUR, &[REST, REST])),
        ("b", file("Alto", FOUR_FOUR, &[REST, &marked])),
        ("c", file("Tenor", FOUR_FOUR, &[REST, &marked])),
    ]);
    let parts = parts(&m);
    assert!(parts[0].split("</measure>").nth(1).unwrap().contains(">A<"));
    assert_eq!(count(&m.musicxml, "<rehearsal"), 1);
    assert_eq!(m.warnings, Vec::<String>::new());
}

#[test]
fn a_moved_rehearsal_mark_tells_of_a_missing_bar() {
    let c = note("C", 8);
    let marked = format!("{}{c}", rehearsal("B"));
    let m = merged(&[
        ("a", file("Flute", FOUR_FOUR, &[&c, &c, &marked, &c])),
        ("b", file("Alto", FOUR_FOUR, &[&c, &marked, &c])),
        ("c", file("Tenor", FOUR_FOUR, &[&c, &c, &marked, &c])),
    ]);
    assert!(
        m.warnings.iter().any(|w| w
            .starts_with("Alto: rehearsal mark B is at bar 2, but at bar 3")
            && w.ends_with("missing or too many")),
        "{:?}",
        m.warnings
    );
    // With as many bars, it's the mark that is off.
    let m = merged(&[
        ("a", file("Flute", FOUR_FOUR, &[&c, &c, &marked])),
        ("b", file("Alto", FOUR_FOUR, &[&c, &marked, &c])),
        ("c", file("Tenor", FOUR_FOUR, &[&c, &c, &marked])),
    ]);
    assert_eq!(m.warnings.len(), 1);
    assert!(m.warnings[0].contains("only the mark"), "{:?}", m.warnings);
}

#[test]
fn a_part_without_its_transposition_is_noticed() {
    let key = |fifths: i32| format!("<key><fifths>{fifths}</fifths></key>{FOUR_FOUR}");
    let b_flat = format!(
        "{}<transpose><diatonic>-1</diatonic><chromatic>-2</chromatic></transpose>",
        key(2)
    );
    let m = merged(&[
        ("a", file("Flute", &key(0), &[REST])),
        ("b", file("Trumpet", &b_flat, &[REST])),
        ("c", file("Clarinet", &key(2), &[REST])),
    ]);
    assert_eq!(m.warnings.len(), 1, "{:?}", m.warnings);
    assert!(m.warnings[0].starts_with("Clarinet: from bar 1"));
}

#[test]
fn a_misread_time_signature_gives_way() {
    let three = "<time><beats>3</beats><beat-type>4</beat-type></time>";
    let c = note("C", 8);
    let m = merged(&[
        ("a", file("Misread", three, &[&note("C", 6), &note("C", 6)])),
        ("b", file("Alto", FOUR_FOUR, &[&c, &c])),
        ("c", file("Tenor", FOUR_FOUR, &[&c, &c])),
    ]);
    assert_eq!(count(&m.musicxml, "<beats>4</beats>"), 3);
    assert_eq!(count(&m.musicxml, "<beats>3</beats>"), 0);
    // Its bars are filled up, so every bar adds up.
    check_musicxml(&m.musicxml).unwrap();
    assert_eq!(m.warnings.len(), 2, "{:?}", m.warnings);
}

#[test]
fn a_pickup_is_as_long_in_every_part_and_ends_together() {
    let c = note("C", 8);
    let m = merged(&[
        ("a", file("Flute", FOUR_FOUR, &[&note("C", 3), &c])),
        ("b", file("Alto", FOUR_FOUR, &[&note("D", 1), &c])),
        ("c", file("Resting", FOUR_FOUR, &[REST, &c])),
    ]);
    let parts = parts(&m);
    let first = |p: usize| parts[p].split("</measure>").next().unwrap().to_string();
    let alto = first(1);
    assert!(alto.contains("<rest/><duration>2</duration>"), "{alto}");
    assert!(alto.find("<rest").unwrap() < alto.find("<pitch>").unwrap());
    assert!(first(2).contains("<rest measure=\"yes\"/><duration>3</duration>"));
}

#[test]
fn a_length_a_parts_own_divisions_cannot_count() {
    // A bar of three sixteenths against a part that counts in eighths.
    let fine = file("Fine", FOUR_FOUR, &[&note("C", 3), &note("C", 16)])
        .replace("<divisions>2<", "<divisions>4<");
    let m = merged(&[
        ("a", fine),
        ("b", file("Coarse", FOUR_FOUR, &[REST, &note("C", 8)])),
    ]);
    let coarse = &parts(&m)[1];
    let number = |after: &str| -> i64 {
        let from = coarse.find(after).unwrap() + after.len();
        let digits: String = coarse[from..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse().unwrap()
    };
    let divisions = number("<divisions>");
    assert_eq!(
        number("<rest measure=\"yes\"/><duration>") * 4,
        3 * divisions
    );
    assert_eq!(number("</pitch><duration>"), 4 * divisions);
}

#[test]
fn page_breaks_and_multi_bar_rests_go() {
    let broken = format!("<print new-system=\"yes\"/>{REST}");
    let multi =
        format!("{FOUR_FOUR}<measure-style><multiple-rest>2</multiple-rest></measure-style>");
    let c = note("C", 8);
    let m = merged(&[
        ("a", file("Flute", FOUR_FOUR, &[&c, &c])),
        ("b", file("Bass", &multi, &[REST, &broken])),
    ]);
    assert!(!m.musicxml.contains("<print"));
    assert!(!m.musicxml.contains("measure-style"));
}

#[test]
fn what_cannot_be_merged_is_an_error() {
    let input = |musicxml: &str| {
        vec![MergeInput {
            name: "x".to_string(),
            musicxml: musicxml.to_string(),
        }]
    };
    assert_eq!(merge(&[]).unwrap_err(), MergeError::Nothing);
    assert_eq!(
        merge(&input("<score-timewise/>")).unwrap_err(),
        MergeError::NotPartwise("x".to_string())
    );
    assert_eq!(
        merge(&input("<score-partwise/>")).unwrap_err(),
        MergeError::Empty("x".to_string())
    );
    for bad in ["", "<html/>", "<score-partwise><part-list>"] {
        assert!(matches!(
            merge(&input(bad)),
            Err(MergeError::Unreadable { .. })
        ));
    }
}

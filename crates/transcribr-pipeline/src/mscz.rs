//! Finishing a MuseScore file that MuseScore made of our MusicXML. Its
//! importer takes the music over whole, but not all that goes with it: it
//! leaves out who arranged the piece, draws every glissando straight and makes
//! plain text of segnos, codas and jumps, which then aren't played.
//! And it knows nothing of the person's template, whose look (the style)
//! and title frame the score gets.
//!
//! Files are changed in place, as text: a MuseScore file has more in it
//! than we know of, and all else stays exactly as MuseScore wrote it.

use std::io::{Cursor, Read, Write};
use std::ops::Range;
use std::path::Path;

use quick_xml::escape::{escape, partial_escape};
use quick_xml::events::Event;
use quick_xml::Reader;
use transcribr_ir::Heading;
use transcribr_musicxml::{Sign, SignKind};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::mscx::Mscx;

/// Files a template can be.
pub const TEMPLATE_TYPES: &[&str] = &["mscz", "mscx", "mss"];

/// What scores are made to look like.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Template {
    /// Its style, as a style file (`.mss`).
    pub style: Option<String>,
    /// The frame over its first bar, with the titles.
    frame: Option<String>,
    /// The pictures that can be in the frame, by their place in the file.
    pictures: Vec<(String, Vec<u8>)>,
}

impl Template {
    /// Reads a MuseScore file, or just a style.
    pub fn read(path: &Path) -> Result<Template, String> {
        let failed = |e: String| format!("couldn't read the template {}: {e}", path.display());
        let bytes = std::fs::read(path).map_err(|e| failed(e.to_string()))?;
        Template::of(bytes).map_err(failed)
    }

    fn of(bytes: Vec<u8>) -> Result<Template, String> {
        if !bytes.starts_with(b"PK") {
            let text = String::from_utf8(bytes).map_err(|_| "it isn't a MuseScore file")?;
            return Template::of_score(&text);
        }
        let files = unzip(&bytes)?;
        let score = text_of(&files, main_score(&files)?)?;
        let mut template = Template::of_score(&score)?;
        if let Some((name, _)) = files.iter().find(|(n, _)| n == "score_style.mss") {
            template.style = Some(text_of(&files, name)?);
        }
        template.pictures = files
            .into_iter()
            .filter(|(n, _)| n.starts_with("Pictures/"))
            .collect();
        Ok(template)
    }

    /// Of a score or style that isn't zipped.
    fn of_score(xml: &str) -> Result<Template, String> {
        let elements = elements(xml)?;
        let root = elements.first().filter(|e| e.name == "museScore");
        let root = root.ok_or("it isn't a MuseScore file")?;
        let version = root.attribute.clone().unwrap_or_default();
        let style = elements
            .iter()
            .find(|e| e.name == "Style" && e.path.len() <= 2)
            .map(|e| {
                let style = &xml[e.all.clone()];
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<museScore version=\"{}\">\n{style}\n</museScore>\n",
                    escape(version.as_str())
                )
            });
        // Frames of earlier versions are written otherwise.
        let frame = first_frame(&elements)
            .filter(|_| version.starts_with("4."))
            .map(|e| without(xml, &elements, e, &["eid", "linkedMain"]));
        Ok(Template {
            style,
            frame,
            pictures: Vec::new(),
        })
    }
}

/// What the file has to be given that the importer left out.
pub struct Finish<'a> {
    pub credits: &'a Heading,
    /// For each glissando, in order, whether it is wavy.
    pub wavy_glissandos: &'a [bool],
    /// Segnos, codas and jumps, which it makes plain text of.
    pub signs: &'a [Sign],
    pub template: Option<&'a Template>,
}

/// Finishes `mscz`, a file MuseScore made.
pub fn finish(mscz: &[u8], with: &Finish) -> Result<Vec<u8>, String> {
    let mut files = unzip(mscz)?;
    let name = main_score(&files)?.to_string();
    let score = finish_score(&text_of(&files, &name)?, with)?;
    for (file, bytes) in &mut files {
        if *file == name {
            *bytes = score.clone().into_bytes();
        }
    }
    for (picture, bytes) in with.template.iter().flat_map(|t| &t.pictures) {
        if !files.iter().any(|(n, _)| n == picture) {
            files.push((picture.clone(), bytes.clone()));
        }
    }
    zipped(files)
}

fn zipped(files: Files) -> Result<Vec<u8>, String> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, bytes) in files {
        zip.start_file(name, options).map_err(|e| e.to_string())?;
        zip.write_all(&bytes).map_err(|e| e.to_string())?;
    }
    let zip = zip.finish().map_err(|e| e.to_string())?;
    Ok(zip.into_inner())
}

/// A MuseScore file of `score`, which we wrote ourselves: with the titles and
/// what `template` says about how it looks. `name` is what the score is
/// called inside it.
pub fn pack(
    score: &Mscx,
    name: &str,
    credits: &Heading,
    template: Option<&Template>,
) -> Result<Vec<u8>, String> {
    let with = Finish {
        credits,
        wavy_glissandos: &[],
        signs: &[],
        template,
    };
    let text = finish_score(&score.score, &with)?;
    let mut files: Files = vec![
        (
            "score_style.mss".to_string(),
            style(score, template)?.into(),
        ),
        (format!("{name}.mscx"), text.into_bytes()),
    ];
    let pictures = template.iter().flat_map(|t| &t.pictures);
    files.extend(pictures.map(|(n, bytes)| (n.clone(), bytes.clone())));
    let listed: String = files
        .iter()
        .map(|(n, _)| format!("<rootfile full-path=\"{}\"/>\n", escape(n.as_str())))
        .collect();
    let container = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container>\n<rootfiles>\n\
         {listed}</rootfiles>\n</container>\n"
    );
    files.push(("META-INF/container.xml".to_string(), container.into_bytes()));
    zipped(files)
}

/// The same as text, for a file that isn't zipped.
pub fn pack_plain(
    score: &Mscx,
    credits: &Heading,
    template: Option<&Template>,
) -> Result<String, String> {
    let with = Finish {
        credits,
        wavy_glissandos: &[],
        signs: &[],
        template,
    };
    let text = finish_score(&score.score, &with)?;
    let style = style(score, template)?;
    let inside = elements(&style)?;
    let own = inside.iter().find(|e| e.name == "Style");
    let own = own.map_or("", |e| &style[e.all.clone()]);
    Ok(text.replacen("<Score>\n", &format!("<Score>\n{own}\n"), 1))
}

/// The style of `score`: the template's, but multi-bar rests are printed as
/// such if there are any.
fn style(score: &Mscx, template: Option<&Template>) -> Result<String, String> {
    let mut style = template.and_then(|t| t.style.clone()).unwrap_or_else(|| {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<museScore version=\"{}\">\n\
             <Style>\n</Style>\n</museScore>\n",
            crate::mscx::VERSION
        )
    });
    if score.multi_rests {
        style = with_style(&style, "createMultiMeasureRests", 1)?;
        if template.is_none() {
            // A bar by itself is not one of them, and has no "1" over it.
            style = with_style(&style, "minEmptyMeasures", 2)?;
            style = with_style(&style, "singleMeasureMMRestShowNumber", 0)?;
        }
    }
    Ok(style)
}

/// `style` with `name` set to `value`.
fn with_style(style: &str, name: &str, value: u8) -> Result<String, String> {
    let found = elements(style)?;
    let set = format!("<{name}>{value}</{name}>");
    let change = if let Some(e) = found.iter().find(|e| e.name == name) {
        (e.all.clone(), set)
    } else {
        let whole = found.iter().find(|e| e.name == "Style");
        let whole = whole.ok_or("the template's style has nothing in it")?;
        if whole.inside.end == whole.all.end {
            // Just "<Style/>".
            (whole.all.clone(), format!("<Style>{set}</Style>"))
        } else {
            (whole.inside.end..whole.inside.end, set)
        }
    };
    Ok(replaced(style, vec![change]))
}

/// The same for a score that isn't zipped.
pub fn finish_score(xml: &str, with: &Finish) -> Result<String, String> {
    let found = elements(xml)?;
    let mut changes: Vec<(Range<usize>, String)> = Vec::new();

    let glissandos: Vec<&Found> = found
        .iter()
        .filter(|e| e.name == "Glissando" && e.path.last() == Some(&"Spanner"))
        .collect();
    // Should they not be the same ones, none is better than the wrong one.
    if glissandos.len() == with.wavy_glissandos.len() {
        for (glissando, _) in glissandos.iter().zip(with.wavy_glissandos).filter(|g| *g.1) {
            let at = glissando.inside.start;
            changes.push((at..at, "<subtype>1</subtype>".to_string()));
        }
    }

    play_signs(xml, &found, with.signs, &mut changes);

    let made = first_frame(&found);
    let frame = match with.template.and_then(|t| t.frame.as_deref()) {
        Some(frame) => Some(fill_frame(frame, with.credits)?),
        None => made
            .map(|e| fill_frame(&xml[e.all.clone()], with.credits))
            .transpose()?,
    };
    if let Some(frame) = frame {
        let first_bar = found.iter().find(|e| e.name == "Measure");
        let at = match (made, first_bar) {
            (Some(made), _) => Some(made.all.clone()),
            (None, bar) => bar.map(|b| b.all.start..b.all.start),
        };
        if let Some(at) = at {
            changes.push((at, frame));
        }
    }
    let finished = replaced(xml, changes);
    // As sure as can be without MuseScore: it is still whole.
    elements(&finished)?;
    Ok(finished)
}

/// Makes `signs` of the texts that the importer made of them, in any staff:
/// they are the whole score's, and go with its first staff.
fn play_signs(
    xml: &str,
    found: &[Found],
    signs: &[Sign],
    changes: &mut Vec<(Range<usize>, String)>,
) {
    // Its children called `name`. Elements are in the order they start in.
    let inside = |e: &Found| {
        let at = |place: usize| found.partition_point(|c| c.all.start < place);
        &found[at(e.inside.start)..at(e.inside.end)]
    };
    let within = |e: &Found, name: &'static str| {
        let depth = e.path.len() + 1;
        let own = move |c: &&Found| c.name == name && c.path.len() == depth;
        inside(e).iter().filter(own)
    };
    for (index, staff) in found
        .iter()
        .filter(|e| e.name == "Staff" && e.path == ["museScore", "Score"])
        .enumerate()
    {
        // The bars that stand for several bars' rest come on top of those.
        let bars: Vec<&Found> = within(staff, "Measure")
            .filter(|m| within(m, "multiMeasureRest").next().is_none())
            .collect();
        for sign in signs {
            let Some(bar) = bars.get(sign.measure) else {
                continue;
            };
            let printed = printed(sign);
            let is_it = |e: &&Found| {
                matches!(e.name.as_str(), "StaffText" | "SystemText")
                    && within(e, "text").any(|t| xml[t.inside.clone()].trim() == printed)
            };
            let texts: Vec<&Found> = inside(bar).iter().filter(is_it).collect();
            let gone = texts.iter().map(|t| (t.all.clone(), String::new()));
            changes.extend(gone);
            // None: MuseScore has made the sign itself.
            if let (0, false, Some(voice)) = (index, texts.is_empty(), within(bar, "voice").next())
            {
                let at = voice.all.start;
                changes.push((at..at, played(sign)));
            }
        }
    }
}

/// What is printed for `sign`, as MuseScore's text.
fn printed(sign: &Sign) -> String {
    match sign.kind {
        SignKind::Segno => "<sym>segno</sym>".to_string(),
        SignKind::Coda => "<sym>coda</sym>".to_string(),
        _ => partial_escape(sign.text.as_str()).into_owned(),
    }
}

/// `sign` as MuseScore writes it.
pub(crate) fn played(sign: &Sign) -> String {
    let printed = printed(sign);
    let marker = |side: &str, label: &str| {
        format!(
            "<Marker><style>repeat_{side}</style><text>{printed}</text>\
             <label>{label}</label><markerType>{label}</markerType></Marker>\n"
        )
    };
    let lower = sign.text.to_lowercase();
    let (until, go_on) = if lower.contains("coda") {
        ("coda", "codab")
    } else if lower.contains("fine") {
        ("fine", "")
    } else {
        ("end", "")
    };
    let jump = |to: &str| {
        format!(
            "<Jump><style>repeat_right</style><text>{printed}</text><jumpTo>{to}</jumpTo>\
             <playUntil>{until}</playUntil><continueAt>{go_on}</continueAt></Jump>\n"
        )
    };
    match sign.kind {
        SignKind::Segno => marker("left", "segno"),
        SignKind::Coda => marker("left", "codab"),
        SignKind::ToCoda => marker("right", "coda"),
        SignKind::Fine => marker("right", "fine"),
        SignKind::DalSegno => jump("segno"),
        SignKind::DaCapo => jump("start"),
    }
}

/// `frame` with `credits` for its texts. Those a score has for itself (the
/// template's own title, say) don't stay; other text and pictures do.
fn fill_frame(frame: &str, credits: &Heading) -> Result<String, String> {
    let found = elements(frame)?;
    let root = found.first().ok_or("an empty frame")?;
    let by = [
        credits.composer.clone(),
        credits.arranger.as_ref().map(|name| {
            if name.to_lowercase().starts_with("arr") {
                name.clone()
            } else {
                format!("Arr. {name}")
            }
        }),
    ];
    let by: Vec<String> = by.into_iter().flatten().collect();
    let mut wanted: Vec<(&[&str], Option<String>)> = vec![
        (&["title"], credits.title.clone()),
        (&["subtitle"], None),
        (&["composer"], (!by.is_empty()).then(|| by.join("\n"))),
        (&["poet", "lyricist"], credits.lyricist.clone()),
        (&["instrument_excerpt"], None),
    ];
    let mut changes = Vec::new();
    let is_text = |e: &&Found| e.name == "Text" && e.path.len() == 1;
    for text in found.iter().filter(is_text) {
        let part = |name: &str| {
            found
                .iter()
                .find(|e| e.name == name && e.path.len() == 2 && text.inside.contains(&e.all.start))
        };
        let style = part("style").map_or("", |e| frame[e.inside.clone()].trim());
        let Some((_, value)) = wanted.iter_mut().find(|(names, _)| names.contains(&style)) else {
            continue;
        };
        match (value.take(), part("text")) {
            (Some(value), Some(old)) => {
                let new = format!("<text>{}</text>", escape(value.as_str()));
                changes.push((old.all.clone(), new));
            }
            (new, _) => {
                changes.push((text.all.clone(), String::new()));
                // Put in below, if there is one.
                *value = new;
            }
        }
    }
    let missing: String = wanted
        .iter()
        .filter_map(|(names, value)| Some((names[0], value.as_ref()?)))
        .map(|(style, value)| {
            let value = escape(value.as_str());
            format!("<Text><style>{style}</style><text>{value}</text></Text>\n")
        })
        .collect();
    changes.push((root.inside.end..root.inside.end, missing));
    Ok(replaced(frame, changes))
}

/// An element and where it is in the text.
struct Found {
    name: String,
    /// The elements it is in, from the outermost.
    path: Vec<&'static str>,
    all: Range<usize>,
    /// Without its tags.
    inside: Range<usize>,
    /// Its `version`, if it has one.
    attribute: Option<String>,
}

/// The names [`Found::path`] tells apart.
const PLACES: &[&str] = &["museScore", "Score", "Staff", "Spanner", "VBox", "Text"];

/// Every element of `xml`, in order.
fn elements(xml: &str) -> Result<Vec<Found>, String> {
    let mut reader = Reader::from_str(xml);
    let mut found: Vec<Found> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event().map_err(|e| e.to_string())?;
        let end = reader.buffer_position() as usize;
        let (tag, empty) = match &event {
            Event::Start(tag) => (tag, false),
            Event::Empty(tag) => (tag, true),
            Event::End(_) => {
                let element = open.pop().ok_or("an end tag without its start")?;
                found[element].inside.end = start;
                found[element].all.end = end;
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        let place = |&i: &usize| {
            let name = found[i].name.as_str();
            PLACES.iter().find(|p| **p == name).copied().unwrap_or("")
        };
        let element = Found {
            name: String::from_utf8_lossy(tag.name().as_ref()).into_owned(),
            path: open.iter().map(place).collect(),
            all: start..end,
            inside: end..end,
            attribute: tag
                .try_get_attribute("version")
                .ok()
                .flatten()
                .and_then(|a| Some(a.unescape_value().ok()?.into_owned())),
        };
        if !empty {
            open.push(found.len());
        }
        found.push(element);
    }
    if !open.is_empty() || found.is_empty() {
        return Err("it isn't whole".to_string());
    }
    Ok(found)
}

/// The frame before the first bar, if there is one.
fn first_frame(elements: &[Found]) -> Option<&Found> {
    elements
        .iter()
        .take_while(|e| e.name != "Measure")
        .find(|e| e.name == "VBox" && e.path == ["museScore", "Score", "Staff"])
}

/// The text of `element`, without the elements in it called `names`.
fn without(xml: &str, elements: &[Found], element: &Found, names: &[&str]) -> String {
    let start = element.all.start;
    let changes = elements
        .iter()
        .filter(|e| element.inside.contains(&e.all.start) && names.contains(&e.name.as_str()))
        .map(|e| (e.all.start - start..e.all.end - start, String::new()))
        .collect();
    replaced(&xml[element.all.clone()], changes)
}

/// `text` with each of these places, which don't overlap, replaced.
fn replaced(text: &str, mut changes: Vec<(Range<usize>, String)>) -> String {
    changes.sort_by_key(|(at, _)| (at.start, at.end));
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (at, new) in changes {
        out.push_str(&text[from..at.start]);
        out.push_str(&new);
        from = at.end;
    }
    out.push_str(&text[from..]);
    out
}

type Files = Vec<(String, Vec<u8>)>;

fn unzip(bytes: &[u8]) -> Result<Files, String> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    for index in 0..zip.len() {
        let mut file = zip.by_index(index).map_err(|e| e.to_string())?;
        if file.is_dir() {
            continue;
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        files.push((file.name().to_string(), bytes));
    }
    Ok(files)
}

/// The score itself rather than those of its parts, which are in folders.
fn main_score(files: &Files) -> Result<&str, String> {
    files
        .iter()
        .map(|(name, _)| name.as_str())
        .find(|n| n.ends_with(".mscx") && !n.contains('/'))
        .ok_or("there is no score in it".to_string())
}

fn text_of(files: &Files, name: &str) -> Result<String, String> {
    let file = files.iter().find(|(n, _)| n == name);
    let (_, bytes) = file.ok_or_else(|| format!("there is no {name} in it"))?;
    String::from_utf8(bytes.clone()).map_err(|_| format!("{name} isn't text"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MADE: &str = r#"<?xml version="1.0"?>
<museScore version="4.70"><Score><Staff id="1">
<VBox><height>10</height><Text><eid>a</eid><style>title</style><text>Song</text></Text></VBox>
<Measure><voice><Chord><Note><Spanner type="Glissando"><Glissando><text/></Glissando></Spanner></Note></Chord>
<Chord><Note><Spanner type="Glissando"><Glissando><text/></Glissando></Spanner></Note></Chord>
<StaffText><text><sym>segno</sym></text></StaffText><StaffText><text>D.S. al Coda</text></StaffText>
<StaffText><text>a <b/>b &amp; <sym>x</sym> = 9</text></StaffText></voice></Measure>
<VBox><Text><style>title</style><text>Not this one</text></Text></VBox></Staff>
<Staff id="2"><Measure><voice><StaffText><text>D.S. al Coda</text></StaffText></voice></Measure></Staff></Score></museScore>"#;

    const TEMPLATE: &str = r#"<museScore version="4.40"><Score><Style><spatium>1.6</spatium></Style><Staff id="1">
<VBox><height>14</height><eid>7</eid><linkedMain/>
<Text><eid>8</eid><style>title</style><size>30</size><text>Old <b/>title</text></Text>
<Text><style>subtitle</style><text>Old subtitle</text></Text>
<Text><style>composer</style><offset x="1" y="2"/><text>Old name</text></Text>
<Text><style>frame</style><text>The Band</text></Text></VBox><Measure/></Staff></Score></museScore>"#;

    fn credits() -> Heading {
        Heading {
            title: Some("Song & Dance".into()),
            composer: Some("A. Bee".into()),
            arranger: Some("C. Dee".into()),
            lyricist: Some("E. Eff".into()),
            ..Heading::default()
        }
    }

    fn signs() -> [Sign; 2] {
        [(SignKind::Segno, ""), (SignKind::DalSegno, "D.S. al Coda")].map(|(kind, text)| Sign {
            measure: 0,
            kind,
            text: text.into(),
        })
    }

    fn finished(template: Option<&Template>, wavy: &[bool]) -> String {
        let with = Finish {
            credits: &credits(),
            wavy_glissandos: wavy,
            signs: &signs(),
            template,
        };
        finish_score(MADE, &with).unwrap()
    }

    #[test]
    fn what_the_importer_leaves_out_is_put_back() {
        let xml = finished(None, &[false, true]);
        assert!(xml.contains("<text>Song &amp; Dance</text>"));
        assert!(xml.contains("<text>A. Bee\nArr. C. Dee</text>"));
        assert!(xml.contains("<style>poet</style><text>E. Eff</text>"));
        assert_eq!(xml.matches("<Glissando><text/>").count(), 1);
        assert_eq!(xml.matches("<Glissando><subtype>1</subtype>").count(), 1);
        // All else is as it was.
        assert!(xml.contains("<text>a <b/>b &amp; <sym>x</sym> = 9</text>"));
        assert!(xml.contains("Not this one"));
        // The sign and the jump: once, before the notes, and no longer text.
        let sign = xml.find("<markerType>segno</markerType>").unwrap();
        let jump =
            "<jumpTo>segno</jumpTo><playUntil>coda</playUntil><continueAt>codab</continueAt>";
        assert!(sign < xml.find(jump).unwrap() && xml.find(jump) < xml.find("<voice>"));
        assert_eq!(xml.matches("D.S. al Coda").count(), 1);
        assert_eq!(xml.matches("<StaffText>").count(), 1);
        // Not the glissandos there are: left alone.
        assert!(!finished(None, &[true]).contains("<subtype>"));
    }

    #[test]
    fn a_template_gives_its_frame_but_not_its_titles() {
        let template = Template::of(TEMPLATE.as_bytes().to_vec()).unwrap();
        let style = template.style.as_deref().unwrap();
        assert!(style.contains(r#"<museScore version="4.40">"#) && style.contains("<spatium>1.6"));
        let xml = finished(Some(&template), &[]);
        assert!(xml.contains("<size>30</size><text>Song &amp; Dance</text>"));
        assert!(xml.contains(r#"<offset x="1" y="2"/><text>A. Bee"#));
        assert!(xml.contains("The Band") && xml.contains("E. Eff"));
        for gone in ["Old", "<eid>7", "<eid>8", "linkedMain", "<height>10<"] {
            assert!(!xml.contains(gone), "{gone}");
        }
        let nothing = fill_frame(template.frame.as_deref().unwrap(), &Heading::default());
        assert!(!nothing.unwrap().contains("Old"));
    }

    #[test]
    fn a_score_with_no_frame_gets_one_before_its_first_bar() {
        let bare = "<museScore version=\"4.70\"><Score><Staff id=\"1\"><Measure/></Staff></Score></museScore>";
        let template = Template::of(TEMPLATE.as_bytes().to_vec()).unwrap();
        let with = Finish {
            credits: &credits(),
            wavy_glissandos: &[],
            signs: &[],
            template: Some(&template),
        };
        let xml = finish_score(bare, &with).unwrap();
        assert!(xml.find("<VBox>").unwrap() < xml.find("<Measure/>").unwrap());
    }

    #[test]
    fn zipped_files_keep_what_else_is_in_them() {
        let zipped = |files: &[(&str, &str)]| {
            let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
            for (name, text) in files {
                zip.start_file(*name, SimpleFileOptions::default()).unwrap();
                zip.write_all(text.as_bytes()).unwrap();
            }
            zip.finish().unwrap().into_inner()
        };
        let template = Template::of(zipped(&[
            ("Excerpts/1/1.mscx", MADE),
            ("t.mscx", TEMPLATE),
            (
                "score_style.mss",
                "<museScore version=\"4.40\"><Style/></museScore>",
            ),
            ("Pictures/logo.png", "PNG"),
        ]))
        .unwrap();
        assert!(template.style.as_deref().unwrap().contains("<Style/>"));
        let with = Finish {
            credits: &credits(),
            wavy_glissandos: &[],
            signs: &[],
            template: Some(&template),
        };
        let made = zipped(&[("s.mscx", MADE), ("audiosettings.json", "{}")]);
        let files = unzip(&finish(&made, &with).unwrap()).unwrap();
        let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["s.mscx", "audiosettings.json", "Pictures/logo.png"]);
        assert!(text_of(&files, "s.mscx").unwrap().contains("The Band"));
    }

    #[test]
    fn other_files_are_no_templates() {
        for bytes in ["", "hello", "<a/>", "<museScore><Score>", "PK nonsense"] {
            assert!(
                Template::of(bytes.as_bytes().to_vec()).is_err(),
                "{bytes:?}"
            );
        }
    }

    #[test]
    fn our_own_score_is_packed_with_the_look_of_the_template() {
        let score = Mscx {
            score: MADE.to_string(),
            multi_rests: true,
            left_out: Vec::new(),
        };
        let template = Template::of(TEMPLATE.as_bytes().to_vec()).unwrap();
        let packed = pack(&score, "Song", &credits(), Some(&template)).unwrap();
        let files = unzip(&packed).unwrap();
        assert_eq!(main_score(&files).unwrap(), "Song.mscx");
        let style = text_of(&files, "score_style.mss").unwrap();
        assert!(style.contains("<spatium>1.6</spatium>"), "{style}");
        assert!(style.contains("<createMultiMeasureRests>1</createMultiMeasureRests>"));
        assert!(!style.contains("minEmptyMeasures"), "{style}");
        let text = text_of(&files, "Song.mscx").unwrap();
        assert!(text.contains("Song &amp; Dance"), "{text}");
        let listed = text_of(&files, "META-INF/container.xml").unwrap();
        assert!(listed.contains("full-path=\"Song.mscx\""), "{listed}");
    }
}

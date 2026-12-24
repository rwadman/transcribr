//! What a MuseScore file made from a score has to be given again: its
//! importer leaves some of it out.

use transcribr_ir::Heading;

use crate::tree::Element;

/// The title, and who made the piece.
pub fn credits(musicxml: &str) -> Result<Heading, String> {
    let score = Element::parse(musicxml)?;
    let text = |t: &str| Some(t.trim().to_string()).filter(|t| !t.is_empty());
    let by = |kind: &str| {
        score
            .find("identification")?
            .all("creator")
            .find(|c| c.get("type") == Some(kind))
            .and_then(|c| text(&c.text))
    };
    let title = score.find("work").and_then(|w| w.text_of("work-title"));
    Ok(Heading {
        title: title
            .or_else(|| score.text_of("movement-title"))
            .and_then(text),
        composer: by("composer"),
        lyricist: by("lyricist"),
        arranger: by("arranger"),
        ..Heading::default()
    })
}

/// For each glissando in the score, in order, whether it is a wavy one.
pub fn wavy_glissandos(musicxml: &str) -> Result<Vec<bool>, String> {
    fn gather(e: &Element, found: &mut Vec<bool>) {
        let line = e.is("glissando") || e.is("slide");
        if line && e.get("type") == Some("start") {
            found.push(e.get("line-type") == Some("wavy"));
        }
        e.children.iter().for_each(|c| gather(c, found));
    }
    let mut found = Vec::new();
    gather(&Element::parse(musicxml)?, &mut found);
    Ok(found)
}

/// A sign or words that say where to go on playing.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Sign {
    /// Which bar it is in, counting from 0.
    pub measure: usize,
    pub kind: SignKind,
    /// As printed; empty for a segno or coda sign.
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SignKind {
    Segno,
    Coda,
    ToCoda,
    Fine,
    /// Back to the segno ("D.S. al Coda").
    DalSegno,
    /// Back to the start ("D.C. al Fine").
    DaCapo,
}

/// The signs and jumps in the score, whichever parts they are on.
pub fn signs(musicxml: &str) -> Result<Vec<Sign>, String> {
    let score = Element::parse(musicxml)?;
    let mut found = std::collections::BTreeSet::new();
    let bars = score.all("part").flat_map(|p| p.all("measure").enumerate());
    for (measure, bar) in bars {
        for direction in bar.all("direction") {
            for printed in direction.all("direction-type").flat_map(|t| &t.children) {
                let Some(kind) = sign_kind(direction, printed) else {
                    continue;
                };
                found.insert(Sign {
                    measure,
                    kind,
                    text: printed.text.trim().to_string(),
                });
            }
        }
    }
    Ok(found.into_iter().collect())
}

/// Which sign `printed`, in a `<direction>`, is; `None` if it is other text
/// or another mark.
pub fn sign_kind(direction: &Element, printed: &Element) -> Option<SignKind> {
    let says = |name: &str| {
        let sound = direction.find("sound");
        sound.is_some_and(|s| s.get(name).is_some())
    };
    Some(match printed.name.as_str() {
        "segno" => SignKind::Segno,
        "coda" => SignKind::Coda,
        "words" if says("dalsegno") => SignKind::DalSegno,
        "words" if says("dacapo") => SignKind::DaCapo,
        "words" if says("tocoda") => SignKind::ToCoda,
        "words" if says("fine") => SignKind::Fine,
        _ => return None,
    })
}

/// Something printed at a note that says how it is played: an
/// articulation, an ornament, a slide into or out of it. A fermata, a
/// breath and a caesura can stand at a rest too ([`Mark::at_rest`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Mark {
    Staccato,
    Staccatissimo,
    Tenuto,
    Accent,
    Marcato,
    Fermata,
    Trill,
    /// A trill with a wavy line after it.
    TrillLine,
    /// The short trill: a zigzag, starting on the note.
    ShortTrill,
    /// The same with a stroke through it, to the note below.
    Mordent,
    Turn,
    InvertedTurn,
    /// Tremolo strokes through the stem, 1 to 3 of them.
    Tremolo1,
    Tremolo2,
    Tremolo3,
    /// Off the note, downwards; the `Wavy` ones are drawn as a wavy
    /// line, the others as a curve.
    Fall,
    FallWavy,
    /// Off the note, upwards.
    Doit,
    DoitWavy,
    /// Into the note, from below.
    Scoop,
    ScoopWavy,
    /// Into the note, from above.
    Plop,
    PlopWavy,
    /// A straight line on to the next note.
    Glissando,
    GlissandoWavy,
    /// "+": a muted or stopped note.
    Stopped,
    /// "o": an open one.
    Open,
    UpBow,
    DownBow,
    /// Printed after the note.
    Breath,
    Caesura,
}

impl Mark {
    /// Every mark, with the name it has in saved files and in the app.
    pub const NAMES: [(Mark, &'static str); 31] = [
        (Mark::Staccato, "staccato"),
        (Mark::Staccatissimo, "staccatissimo"),
        (Mark::Tenuto, "tenuto"),
        (Mark::Accent, "accent"),
        (Mark::Marcato, "marcato"),
        (Mark::Fermata, "fermata"),
        (Mark::Trill, "trill"),
        (Mark::TrillLine, "trill_line"),
        (Mark::ShortTrill, "short_trill"),
        (Mark::Mordent, "mordent"),
        (Mark::Turn, "turn"),
        (Mark::InvertedTurn, "inverted_turn"),
        (Mark::Tremolo1, "tremolo_1"),
        (Mark::Tremolo2, "tremolo_2"),
        (Mark::Tremolo3, "tremolo_3"),
        (Mark::Fall, "fall"),
        (Mark::FallWavy, "fall_wavy"),
        (Mark::Doit, "doit"),
        (Mark::DoitWavy, "doit_wavy"),
        (Mark::Scoop, "scoop"),
        (Mark::ScoopWavy, "scoop_wavy"),
        (Mark::Plop, "plop"),
        (Mark::PlopWavy, "plop_wavy"),
        (Mark::Glissando, "glissando"),
        (Mark::GlissandoWavy, "glissando_wavy"),
        (Mark::Stopped, "stopped"),
        (Mark::Open, "open"),
        (Mark::UpBow, "up_bow"),
        (Mark::DownBow, "down_bow"),
        (Mark::Breath, "breath"),
        (Mark::Caesura, "caesura"),
    ];

    pub fn name(self) -> &'static str {
        Mark::NAMES
            .iter()
            .find(|(m, _)| *m == self)
            .map_or("", |(_, name)| name)
    }

    pub fn from_name(name: &str) -> Option<Mark> {
        Mark::NAMES
            .iter()
            .find(|(_, n)| *n == name)
            .map(|(m, _)| *m)
    }

    /// Whether it can stand at a rest.
    pub fn at_rest(self) -> bool {
        matches!(self, Mark::Fermata | Mark::Breath | Mark::Caesura)
    }

    /// Whether it leads on to the next note.
    pub fn is_glissando(self) -> bool {
        matches!(self, Mark::Glissando | Mark::GlissandoWavy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mark_has_a_name_of_its_own() {
        for (mark, name) in Mark::NAMES {
            assert_eq!(mark.name(), name);
            assert_eq!(Mark::from_name(name), Some(mark));
        }
        assert_eq!(Mark::from_name("wobble"), None);
    }
}

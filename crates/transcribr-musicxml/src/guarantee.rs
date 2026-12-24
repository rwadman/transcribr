use transcribr_ir::{Key, Score, Time};

use crate::checker::check_musicxml;
use crate::writer::{write_beamed_musicxml, write_musicxml, WriteError};

/// A score is never written to disk unless the exact bytes we are about
/// to write pass the independent checker. If writing or checking fails —
/// a bug in our own code, since `Score` is supposed to be valid by
/// construction — this falls back to a skeleton with the same shape
/// (part count, measure count) instead of ever emitting a file that
/// failed verification.
pub struct Verified {
    pub musicxml: String,
    /// `true` if the real score had to be replaced by a skeleton because
    /// writing or verification failed.
    pub fell_back_to_skeleton: bool,
}

pub fn write_verified(score: &Score) -> Verified {
    verified(score, write_musicxml)
}

/// The same with its notes beamed, for drawing it as it is: score editors
/// beam by the time signature themselves, so exported scores don't.
pub fn write_beamed(score: &Score) -> Verified {
    verified(score, write_beamed_musicxml)
}

fn verified(score: &Score, write: fn(&Score) -> Result<String, WriteError>) -> Verified {
    if let Ok(xml) = write(score) {
        if check_musicxml(&xml).is_ok() {
            return Verified {
                musicxml: xml,
                fell_back_to_skeleton: false,
            };
        }
    }

    let part_names: Vec<String> = score.parts().iter().map(|p| p.name().to_string()).collect();
    let measure_count = score.measure_count().max(1);
    let fallback =
        transcribr_ir::skeleton(&part_names, measure_count, Key::c_major(), Time::common())
            .expect("a skeleton of plain measure rests is always a valid score");
    let fallback = fallback.with_heading(score.heading().clone());
    // Still for the same instruments.
    let fallback = score
        .parts()
        .iter()
        .enumerate()
        .fold(fallback, |s, (i, p)| {
            s.with_instrument(i, p.name(), p.transpose())
                .with_sound(i, p.sound().cloned())
        });
    let xml = write_musicxml(&fallback).expect("writing a skeleton never fails");
    check_musicxml(&xml).expect("a written skeleton always passes the checker");
    Verified {
        musicxml: xml,
        fell_back_to_skeleton: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use transcribr_ir::skeleton;

    #[test]
    fn well_formed_score_does_not_fall_back() {
        let names = vec!["Flute".to_string(), "Bass".to_string()];
        let score = skeleton(&names, 8, Key::c_major(), Time::new(4, 4).unwrap()).unwrap();
        let verified = write_verified(&score);
        assert!(!verified.fell_back_to_skeleton);
        assert!(check_musicxml(&verified.musicxml).is_ok());
    }
}

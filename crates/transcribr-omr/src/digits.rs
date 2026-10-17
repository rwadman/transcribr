//! Reading engraved digits (multi-bar rest counts) by template matching.
//! Engraving fonts have few digit shapes, so normalized bitmaps compared
//! by overlap are enough; the templates are generated from MuseScore
//! renders by `cargo xtask digit-templates`.

use image::GrayImage;

pub const GLYPH_WIDTH: usize = 20;
pub const GLYPH_HEIGHT: usize = 28;

/// A single glyph scaled to [`GLYPH_HEIGHT`] rows with its aspect ratio
/// kept (a "1" stays narrow), centered in [`GLYPH_WIDTH`] columns.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Glyph {
    bits: Vec<bool>,
}

impl Glyph {
    /// Normalizes the ink (`0`) pixels of `crop`, which should be cropped
    /// tightly around one glyph.
    pub fn from_crop(crop: &GrayImage) -> Glyph {
        let (w, h) = (crop.width().max(1) as f64, crop.height().max(1) as f64);
        let scale = GLYPH_HEIGHT as f64 / h;
        let scaled_w = ((w * scale).round() as usize).clamp(1, GLYPH_WIDTH);
        let x_offset = (GLYPH_WIDTH - scaled_w) / 2;
        let cell_w = w / scaled_w as f64;
        let cell_h = h / GLYPH_HEIGHT as f64;

        let mut bits = vec![false; GLYPH_WIDTH * GLYPH_HEIGHT];
        for ty in 0..GLYPH_HEIGHT {
            for tx in 0..scaled_w {
                let (sx0, sx1) = cell_range(tx, cell_w, crop.width());
                let (sy0, sy1) = cell_range(ty, cell_h, crop.height());
                let mut ink = 0;
                let mut total = 0;
                for sy in sy0..sy1 {
                    for sx in sx0..sx1 {
                        total += 1;
                        if crop.get_pixel(sx, sy)[0] == 0 {
                            ink += 1;
                        }
                    }
                }
                bits[ty * GLYPH_WIDTH + tx + x_offset] = ink * 5 >= total * 2 && total > 0;
            }
        }
        Glyph { bits }
    }

    /// Parses the `#`/`.` rows written by [`Glyph::to_rows`].
    pub fn from_rows(rows: &[&str]) -> Option<Glyph> {
        if rows.len() != GLYPH_HEIGHT || rows.iter().any(|r| r.len() != GLYPH_WIDTH) {
            return None;
        }
        let bits = rows
            .iter()
            .flat_map(|r| r.bytes().map(|b| b == b'#'))
            .collect();
        Some(Glyph { bits })
    }

    pub fn to_rows(&self) -> Vec<String> {
        self.bits
            .chunks(GLYPH_WIDTH)
            .map(|row| row.iter().map(|&b| if b { '#' } else { '.' }).collect())
            .collect()
    }

    /// Intersection over union of the ink pixels.
    pub(crate) fn similarity(&self, other: &Glyph) -> f64 {
        let mut both = 0;
        let mut either = 0;
        for (&a, &b) in self.bits.iter().zip(&other.bits) {
            both += (a && b) as u32;
            either += (a || b) as u32;
        }
        if either == 0 {
            0.0
        } else {
            both as f64 / either as f64
        }
    }
}

/// Source pixel range `[start, end)` covered by target cell `index`.
fn cell_range(index: usize, cell: f64, limit: u32) -> (u32, u32) {
    let start = ((index as f64 * cell).floor() as u32).min(limit.saturating_sub(1));
    let end = (((index + 1) as f64 * cell).ceil() as u32).clamp(start + 1, limit);
    (start, end)
}

/// A digit read from a glyph, with how sure the match is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DigitReading {
    pub digit: u8,
    /// Overlap with the best-matching template, 0..=1.
    pub score: f64,
    /// How much better the best digit matched than the best other digit.
    pub margin: f64,
}

impl DigitReading {
    pub fn is_confident(&self) -> bool {
        self.score >= 0.6 && self.margin >= 0.05
    }
}

pub struct DigitTemplates {
    samples: Vec<(u8, Glyph)>,
}

const BUILTIN: &str = include_str!("digit_templates.txt");

impl DigitTemplates {
    pub fn builtin() -> DigitTemplates {
        DigitTemplates::parse(BUILTIN)
    }

    /// Parses `digit N` headers each followed by [`GLYPH_HEIGHT`] rows;
    /// lines starting with `//` are comments. Malformed entries are
    /// skipped.
    pub fn parse(text: &str) -> DigitTemplates {
        let lines: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with("//"))
            .collect();
        let mut samples = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            let digit = lines[i]
                .strip_prefix("digit ")
                .and_then(|d| d.parse::<u8>().ok())
                .filter(|&d| d <= 9);
            match digit {
                Some(digit) if i + GLYPH_HEIGHT < lines.len() => {
                    if let Some(glyph) = Glyph::from_rows(&lines[i + 1..i + 1 + GLYPH_HEIGHT]) {
                        samples.push((digit, glyph));
                    }
                    i += 1 + GLYPH_HEIGHT;
                }
                _ => i += 1,
            }
        }
        DigitTemplates { samples }
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn classify(&self, glyph: &Glyph) -> Option<DigitReading> {
        let mut best = [0.0f64; 10];
        for (digit, sample) in &self.samples {
            let score = glyph.similarity(sample);
            let slot = &mut best[*digit as usize];
            *slot = slot.max(score);
        }
        let (digit, &score) = best.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
        if score == 0.0 {
            return None;
        }
        let runner_up = best
            .iter()
            .enumerate()
            .filter(|&(d, _)| d != digit)
            .map(|(_, &s)| s)
            .fold(0.0, f64::max);
        Some(DigitReading {
            digit: digit as u8,
            score,
            margin: score - runner_up,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Luma;

    fn bar(width: u32, height: u32) -> GrayImage {
        GrayImage::from_pixel(width, height, Luma([0]))
    }

    #[test]
    fn narrow_glyph_stays_narrow_and_centered() {
        let glyph = Glyph::from_crop(&bar(4, 40));
        let rows = glyph.to_rows();
        assert_eq!(rows.len(), GLYPH_HEIGHT);
        let ink_columns: Vec<usize> = (0..GLYPH_WIDTH)
            .filter(|&x| rows[0].as_bytes()[x] == b'#')
            .collect();
        assert_eq!(ink_columns.len(), 3);
        assert!(ink_columns[0] >= 8 && ink_columns[2] <= 11);
    }

    #[test]
    fn rows_round_trip() {
        let glyph = Glyph::from_crop(&bar(10, 14));
        let rows = glyph.to_rows();
        let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
        assert_eq!(Glyph::from_rows(&rows), Some(glyph));
    }

    #[test]
    fn builtin_templates_cover_every_digit() {
        let templates = DigitTemplates::builtin();
        for digit in 0..=9u8 {
            assert!(
                templates.samples.iter().any(|(d, _)| *d == digit),
                "no template for {digit}"
            );
        }
    }

    #[test]
    fn every_builtin_template_classifies_as_itself() {
        let templates = DigitTemplates::builtin();
        for (digit, glyph) in &templates.samples {
            let reading = templates.classify(glyph).unwrap();
            assert_eq!(reading.digit, *digit);
        }
    }
}

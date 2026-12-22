//! The text reader (`ml/train_text.py`): what a line of text says (a
//! chord symbol, a rehearsal mark, a tempo mark, words), given the box
//! the detector found it in.

use std::path::Path;

use image::imageops::FilterType;
use image::GrayImage;
use ort::session::builder::AutoDevicePolicy;
use ort::session::Session;
use ort::value::Tensor;

use crate::Error;

pub struct TextReader {
    session: Session,
    /// What each output column can say, after the blank.
    characters: Vec<char>,
    height: u32,
}

impl TextReader {
    /// Loads a model written by `ml/export_text.py`.
    pub fn load(path: &Path) -> Result<Self, Error> {
        let env = crate::environment()?;
        let session = Session::builder(&env)?
            .with_auto_device(AutoDevicePolicy::PreferCPU)
            .map_err(ort::Error::from)?
            .commit_from_file(path)?;
        let meta = session.metadata()?;
        let characters: Vec<String> = meta
            .custom("characters")
            .and_then(|s| serde_json::from_str(&s).ok())
            .ok_or(Error::Metadata("characters"))?;
        let height = meta
            .custom("height")
            .and_then(|s| s.parse().ok())
            .ok_or(Error::Metadata("height"))?;
        drop(meta);
        let characters = characters
            .iter()
            .map(|c| c.chars().next().ok_or(Error::Metadata("characters")))
            .collect::<Result<_, _>>()?;
        Ok(TextReader {
            session,
            characters,
            height,
        })
    }

    /// What the line in the box `x0, y0, x1, y1` of `page` (dark ink on
    /// light paper) says, and how sure the reader is of it (the least sure
    /// of its characters, 0..1). Empty if it reads nothing.
    pub fn read(
        &mut self,
        page: &GrayImage,
        (x0, y0, x1, y1): (f32, f32, f32, f32),
    ) -> Result<(String, f32), Error> {
        // With room around it, about as much as in training (where the
        // boxes were moved about by up to a third of their height): the
        // detector's boxes can cut into the first and last letters.
        let (pad, side) = (0.12 * (y1 - y0), 0.25 * (y1 - y0));
        let clamp = |v: f32, size: u32| (v.round().max(0.0) as u32).min(size);
        let (left, right) = (
            clamp(x0 - side, page.width()),
            clamp(x1 + side, page.width()),
        );
        let (top, bottom) = (
            clamp(y0 - pad, page.height()),
            clamp(y1 + pad, page.height()),
        );
        if right <= left + 1 || bottom <= top + 1 {
            return Ok((String::new(), 0.0));
        }
        let crop =
            image::imageops::crop_imm(page, left, top, right - left, bottom - top).to_image();
        let h = self.height;
        let w =
            ((crop.width() as f32 * h as f32 / crop.height() as f32).round() as u32).clamp(8, 4000);
        let scaled = image::imageops::resize(&crop, w, h, FilterType::Triangle);
        let padded = w.div_ceil(4) as usize * 4;
        let mut data = vec![255.0f32; padded * h as usize];
        for (x, y, p) in scaled.enumerate_pixels() {
            data[y as usize * padded + x as usize] = p.0[0] as f32;
        }
        let input = Tensor::from_array(([1usize, 1, h as usize, padded], data.into_boxed_slice()))?;
        let outputs = self.session.run(ort::inputs!["image" => input])?;
        let (shape, probs) = outputs["probs"].try_extract_tensor::<f32>()?;
        let [_, columns, classes] = shape[..] else {
            return Err(Error::Output(format!("probs has shape {shape:?}")));
        };
        let (columns, classes) = (columns as usize, classes as usize);
        if classes != self.characters.len() + 1 {
            return Err(Error::Output("characters disagree".into()));
        }
        Ok(decode(probs, columns, classes, &self.characters))
    }
}

/// Where the line of words in a box ends: the detector's boxes for long
/// lines can stop short. Its ink is followed to the right over columns
/// with ink in the middle of the box's rows, and gaps no wider than a space
/// between words, but not into one of `marks`: the boxes of the page's
/// rehearsal marks, whose frame and text are ink too.
pub fn line_end(
    page: &GrayImage,
    (_, y0, x1, y1): (f32, f32, f32, f32),
    marks: &[(f32, f32, f32, f32)],
) -> f32 {
    let h = y1 - y0;
    let (top, bottom) = (
        (y0 + 0.2 * h).max(0.0) as u32,
        ((y1 - 0.2 * h).max(0.0) as u32).min(page.height()),
    );
    let mut right = (x1.max(0.0) as u32).min(page.width());
    if bottom <= top {
        return x1;
    }
    let ink = |x: u32| (top..bottom).any(|y| page.get_pixel(x, y).0[0] < 110);
    let gap = (0.45 * h).max(2.0) as u32;
    let reach = (8.0 * h) as u32;
    let (mut x, mut blank) = (right, 0);
    while x < page.width() && x < right + reach && blank <= gap {
        if ink(x) {
            right = x + 1;
            blank = 0;
        } else {
            blank += 1;
        }
        x += 1;
    }
    let mark = marks
        .iter()
        .filter(|m| (m.0 + m.2) / 2.0 > x1 && m.1 < y1 && m.3 > y0)
        .map(|m| m.0)
        .fold(f32::INFINITY, f32::min);
    (right as f32).min(mark).max(x1)
}

/// Greedy CTC: each column's likeliest character, repeats and blanks
/// (class 0) dropped; and the least sure of the characters kept.
fn decode(probs: &[f32], columns: usize, classes: usize, characters: &[char]) -> (String, f32) {
    let mut text = String::new();
    let mut sure = 1.0f32;
    let mut last = 0;
    for c in 0..columns {
        let row = &probs[c * classes..(c + 1) * classes];
        let (best, p) = row
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or((0, 0.0));
        if best != 0 && best != last {
            text.push(characters[best - 1]);
            sure = sure.min(p);
        }
        last = best;
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let sure = if text.is_empty() { 0.0 } else { sure };
    (text, sure)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_short_of_its_line_takes_in_the_rest() {
        // Letters 10 high, 6 wide, 3 apart, from x = 20 to 104; a word
        // space at 59..64, and something else 20 further on.
        let mut page = GrayImage::from_pixel(200, 40, image::Luma([255]));
        let mut letter = |x: u32| {
            for dx in 0..6 {
                for y in 15..25 {
                    page.put_pixel(x + dx, y, image::Luma([0]));
                }
            }
        };
        for x in (20..59).step_by(9).chain((65..104).step_by(9)) {
            letter(x);
        }
        letter(130);
        let line = (40.0, 15.0, 70.0, 25.0);
        assert_eq!(line_end(&page, line, &[]), 107.0);
        // A rehearsal mark on the line ends it; one on another doesn't.
        assert_eq!(line_end(&page, line, &[(80.0, 12.0, 96.0, 28.0)]), 80.0);
        assert_eq!(line_end(&page, line, &[(80.0, 30.0, 96.0, 39.0)]), 107.0);
    }

    #[test]
    fn columns_become_text_without_repeats_or_blanks() {
        // Blank, a, a, blank, a, b: "aab".
        let characters = ['a', 'b'];
        let rows = [0, 1, 1, 0, 1, 2];
        let probs: Vec<f32> = rows
            .iter()
            .flat_map(|&k| (0..3).map(move |c| if c == k { 0.9 } else { 0.05 }))
            .collect();
        assert_eq!(
            decode(&probs, rows.len(), 3, &characters),
            ("aab".into(), 0.9)
        );
    }
}

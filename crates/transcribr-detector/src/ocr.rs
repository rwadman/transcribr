//! Ordinary text on a scan (titles, names, credits), found and read with
//! PaddleOCR's PP-OCRv5 models; words, rehearsal marks and tuplet numbers
//! that the detector found are read with them too. They don't know music's
//! signs: chord symbols and tempo marks are for [`crate::TextReader`].
//!
//! The finder says for every pixel whether it is in a line of text; the
//! reader reads one line at a time, as Latin letters.

use std::path::Path;

use image::imageops::FilterType;
use image::GrayImage;
use ort::session::builder::AutoDevicePolicy;
use ort::session::Session;
use ort::value::Tensor;

use crate::Error;

/// What the reader's output columns say, after the blank and before the
/// space: the `character_dict` of the model's `inference.yml`.
const CHARACTERS: &str = include_str!("ocr_characters.txt");

/// The finder sees the image with its longer side this long, in pixels.
const FIND_SIDE: f32 = 960.0;
/// Pixels at least this sure are in a line of text.
const FIND_PIXEL: f32 = 0.3;
/// Lines less sure than this, on average, are dropped.
const FIND_LINE: f32 = 0.6;
/// The finder marks the core of a line: it is grown by its area over its
/// perimeter times this.
const GROW: f32 = 1.5;
/// The height the reader sees a line at, and the least width.
const READ_HEIGHT: u32 = 48;
const READ_WIDTH: u32 = 320;

/// A line of text on the page.
#[derive(Clone, Debug, PartialEq)]
pub struct OcrLine {
    pub text: String,
    /// How sure the reader is of its characters on average, 0..1.
    pub sure: f32,
    /// Its box, in pixels of the image given to [`Ocr::read`].
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

pub struct Ocr {
    finder: Session,
    reader: Session,
    characters: Vec<char>,
}

impl Ocr {
    /// Loads PP-OCRv5's detection and Latin recognition models.
    pub fn load(finder: &Path, reader: &Path) -> Result<Self, Error> {
        let env = crate::environment()?;
        let open = |path: &Path| -> Result<Session, Error> {
            Ok(Session::builder(&env)?
                .with_auto_device(AutoDevicePolicy::PreferCPU)
                .map_err(ort::Error::from)?
                .commit_from_file(path)?)
        };
        let mut characters: Vec<char> = CHARACTERS
            .lines()
            .filter_map(|l| l.chars().next())
            .collect();
        characters.push(' ');
        Ok(Ocr {
            finder: open(finder)?,
            reader: open(reader)?,
            characters,
        })
    }

    /// The lines of text in `image` (dark ink on light paper, upright),
    /// from the top.
    pub fn read(&mut self, image: &GrayImage) -> Result<Vec<OcrLine>, Error> {
        let mut lines = Vec::new();
        for (x0, y0, x1, y1) in self.find(image)? {
            let (text, sure) = self.read_line(image, (x0, y0, x1, y1))?;
            if !text.is_empty() {
                lines.push(OcrLine {
                    text,
                    sure,
                    x0,
                    y0,
                    x1,
                    y1,
                });
            }
        }
        lines.sort_by(|a, b| a.y0.total_cmp(&b.y0));
        Ok(lines)
    }

    /// What the line in the box `x0, y0, x1, y1` of `image` says, and how
    /// sure the reader is of it. The box is right around the ink.
    pub fn read_box(
        &mut self,
        image: &GrayImage,
        (x0, y0, x1, y1): (f32, f32, f32, f32),
    ) -> Result<(String, f32), Error> {
        let (side, pad) = (0.15 * (y1 - y0), 0.1 * (y1 - y0));
        let (w, h) = (image.width() as f32, image.height() as f32);
        let around = (
            (x0 - side).max(0.0),
            (y0 - pad).max(0.0),
            (x1 + side).min(w),
            (y1 + pad).min(h),
        );
        if around.2 - around.0 < 2.0 || around.3 - around.1 < 2.0 {
            return Ok((String::new(), 0.0));
        }
        self.read_line(image, around)
    }

    fn find(&mut self, image: &GrayImage) -> Result<Vec<(f32, f32, f32, f32)>, Error> {
        let (w, h) = (image.width() as f32, image.height() as f32);
        if w < 8.0 || h < 8.0 {
            return Ok(Vec::new());
        }
        let scale = (FIND_SIDE / w.max(h)).min(1.0);
        let side = |n: f32| ((n * scale / 32.0).round().max(1.0) as u32) * 32;
        let (sw, sh) = (side(w), side(h));
        let scaled = image::imageops::resize(image, sw, sh, FilterType::Triangle);
        let mut data = Vec::with_capacity((3 * sw * sh) as usize);
        for (mean, std) in [(0.485, 0.229), (0.456, 0.224), (0.406, 0.225)] {
            data.extend(
                scaled
                    .pixels()
                    .map(|p| (p.0[0] as f32 / 255.0 - mean) / std),
            );
        }
        let shape = [1usize, 3, sh as usize, sw as usize];
        let input = Tensor::from_array((shape, data.into_boxed_slice()))?;
        let outputs = self.finder.run(ort::inputs![input])?;
        let (shape, map) = outputs[0].try_extract_tensor::<f32>()?;
        if map.len() != (sw * sh) as usize {
            return Err(Error::Output(format!("the text map has shape {shape:?}")));
        }
        let (fx, fy) = (w / sw as f32, h / sh as f32);
        Ok(blobs(map, sw as usize, sh as usize)
            .into_iter()
            .map(|(x0, y0, x1, y1)| {
                (
                    (x0 * fx).max(0.0),
                    (y0 * fy).max(0.0),
                    (x1 * fx).min(w),
                    (y1 * fy).min(h),
                )
            })
            .collect())
    }

    fn read_line(
        &mut self,
        image: &GrayImage,
        (x0, y0, x1, y1): (f32, f32, f32, f32),
    ) -> Result<(String, f32), Error> {
        let (left, top) = (x0 as u32, y0 as u32);
        let (w, h) = (
            (x1.ceil() as u32 - left).max(1),
            (y1.ceil() as u32 - top).max(1),
        );
        let crop = image::imageops::crop_imm(image, left, top, w, h).to_image();
        let width = (crop.width() as f32 * READ_HEIGHT as f32 / crop.height() as f32).ceil();
        let width = (width as u32).clamp(8, 3200);
        let scaled = image::imageops::resize(&crop, width, READ_HEIGHT, FilterType::Triangle);
        let padded = width.max(READ_WIDTH) as usize;
        let mut plane = vec![0.0f32; padded * READ_HEIGHT as usize];
        for (x, y, p) in scaled.enumerate_pixels() {
            plane[y as usize * padded + x as usize] = p.0[0] as f32 / 127.5 - 1.0;
        }
        let shape = [1usize, 3, READ_HEIGHT as usize, padded];
        let input = Tensor::from_array((shape, plane.repeat(3).into_boxed_slice()))?;
        let outputs = self.reader.run(ort::inputs![input])?;
        let (shape, probs) = outputs[0].try_extract_tensor::<f32>()?;
        let classes = self.characters.len() + 1;
        if shape.last().copied() != Some(classes as i64) {
            return Err(Error::Output(format!("the text has shape {shape:?}")));
        }
        Ok(decode(probs, classes, &self.characters))
    }
}

/// The boxes of the connected spots of text in the finder's `map`, grown to
/// the whole line.
fn blobs(map: &[f32], w: usize, h: usize) -> Vec<(f32, f32, f32, f32)> {
    let mut seen = vec![false; map.len()];
    let mut out = Vec::new();
    for start in 0..map.len() {
        if seen[start] || map[start] < FIND_PIXEL {
            continue;
        }
        seen[start] = true;
        let mut stack = vec![start];
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        let (mut sum, mut count) = (0.0, 0usize);
        while let Some(at) = stack.pop() {
            let (x, y) = (at % w, at / w);
            (x0, y0) = (x0.min(x), y0.min(y));
            (x1, y1) = (x1.max(x + 1), y1.max(y + 1));
            sum += map[at];
            count += 1;
            for ny in y.saturating_sub(1)..(y + 2).min(h) {
                for nx in x.saturating_sub(1)..(x + 2).min(w) {
                    let next = ny * w + nx;
                    if !seen[next] && map[next] >= FIND_PIXEL {
                        seen[next] = true;
                        stack.push(next);
                    }
                }
            }
        }
        let (bw, bh) = ((x1 - x0) as f32, (y1 - y0) as f32);
        if bw < 3.0 || bh < 3.0 || sum / (count as f32) < FIND_LINE {
            continue;
        }
        let grow = bw * bh * GROW / (2.0 * (bw + bh));
        out.push((
            x0 as f32 - grow,
            y0 as f32 - grow,
            x1 as f32 + grow,
            y1 as f32 + grow,
        ));
    }
    out
}

/// Greedy CTC: each column's likeliest character, repeats and blanks
/// (class 0) dropped; and how sure the kept ones are on average.
fn decode(probs: &[f32], classes: usize, characters: &[char]) -> (String, f32) {
    let mut text = String::new();
    let (mut sum, mut count) = (0.0, 0);
    let mut last = 0;
    for row in probs.chunks_exact(classes) {
        let (best, p) = row
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or((0, 0.0));
        if best != 0 && best != last {
            text.push(characters[best - 1]);
            sum += p;
            count += 1;
        }
        last = best;
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let sure = if text.is_empty() {
        0.0
    } else {
        sum / count as f32
    };
    (text, sure)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spots_of_text_become_the_boxes_of_their_lines() {
        // A line 20 by 4 at (10, 6), and a spot too unsure to be one.
        let (w, h) = (60, 20);
        let mut map = vec![0.0; w * h];
        for y in 6..10 {
            for x in 10..30 {
                map[y * w + x] = 0.9;
            }
            for x in 40..50 {
                map[y * w + x] = 0.4;
            }
        }
        // Grown by 20 * 4 * 1.5 / 48.
        assert_eq!(blobs(&map, w, h), [(7.5, 3.5, 32.5, 12.5)]);
    }

    #[test]
    fn columns_become_text() {
        let characters = ['a', 'b', ' '];
        let probs: Vec<f32> = [1, 1, 0, 1, 3, 2, 3]
            .iter()
            .flat_map(|&k| (0..4).map(move |c| if c == k { 0.8 } else { 0.05 }))
            .collect();
        let (text, sure) = decode(&probs, 4, &characters);
        assert_eq!(text, "aa b");
        assert!((sure - 0.8).abs() < 1e-6);
    }

    #[test]
    fn every_character_is_there() {
        let all: Vec<char> = CHARACTERS
            .lines()
            .filter_map(|l| l.chars().next())
            .collect();
        assert_eq!(all.len(), CHARACTERS.lines().count());
        assert!("åäöÅÄÖé".chars().all(|c| all.contains(&c)));
    }
}

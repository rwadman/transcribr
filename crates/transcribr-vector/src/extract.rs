//! What a PDF page draws, as plain data: glyphs (with the character
//! they stand for), straight lines and filled shapes, in pixels at
//! [`DPI`] with y growing downwards, the same frame the page is rendered
//! in for showing it.

use std::collections::HashMap;
use std::sync::Arc;

use hayro::hayro_interpret::font::{Glyph as PdfGlyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::hayro_syntax::Pdf;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, TransformExt,
};
use kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape};

use crate::read::is_music;

/// The resolution coordinates are given in, matching the page images.
pub const DPI: f64 = 300.0;

/// A drawn character.
#[derive(Clone, Debug, PartialEq)]
pub struct Glyph {
    pub ch: char,
    /// The glyph's origin: its left edge, on its baseline.
    pub x: f64,
    pub y: f64,
    /// The font size (one em).
    pub size: f64,
    /// How far the glyph advances, if the font says.
    pub width: Option<f64>,
    /// The box around its ink, if it is drawn from an outline.
    pub bounds: Option<Rect>,
}

/// A straight stroked line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    pub width: f64,
}

impl Line {
    pub fn is_vertical(&self) -> bool {
        (self.x1 - self.x0).abs() < 0.5 && (self.y1 - self.y0).abs() > 0.5
    }

    pub fn is_horizontal(&self) -> bool {
        (self.y1 - self.y0).abs() < 0.5 && (self.x1 - self.x0).abs() > 0.5
    }

    pub fn top(&self) -> f64 {
        self.y0.min(self.y1)
    }

    pub fn bottom(&self) -> f64 {
        self.y0.max(self.y1)
    }

    pub fn left(&self) -> f64 {
        self.x0.min(self.x1)
    }

    pub fn right(&self) -> f64 {
        self.x0.max(self.x1)
    }
}

/// A filled shape: a beam (straight sides) or a tie or slur (curved).
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    pub bounds: Rect,
    /// The outline's corners and curve end points, in order.
    pub points: Vec<Point>,
    pub curved: bool,
    /// Not a shape, but a curved line drawn with a pen (a fall): it ends
    /// somewhere else than it starts. (The outline of a tie is drawn with
    /// a pen too, over its filled shape.)
    pub stroked: bool,
}

#[derive(Clone, Debug, Default)]
pub struct VectorPage {
    pub width: f64,
    pub height: f64,
    pub glyphs: Vec<Glyph>,
    pub lines: Vec<Line>,
    pub fills: Vec<Fill>,
}

/// Every page of the PDF in `data`.
pub fn extract(data: Vec<u8>) -> Result<Vec<VectorPage>, String> {
    let pdf = Pdf::new(Arc::new(data)).map_err(|e| format!("{e:?}"))?;
    let cache = InterpreterCache::new();
    let scale = DPI / 72.0;
    let mut pages = Vec::new();
    for page in pdf.pages().iter() {
        let (w, h) = page.render_dimensions();
        let transform = Affine::scale(scale) * page.initial_transform(true).to_kurbo();
        let bbox = Rect::new(0.0, 0.0, w as f64 * scale, h as f64 * scale);
        let settings = InterpreterSettings {
            render_annotations: false,
            ..Default::default()
        };
        let mut ctx = Context::new(transform, bbox, &cache, page.xref(), settings);
        let mut collector = Collector {
            page: VectorPage {
                width: bbox.width(),
                height: bbox.height(),
                ..Default::default()
            },
        };
        hayro::hayro_interpret::interpret_page(page, &mut ctx, &mut collector);
        drop_overprints(&mut collector.page.glyphs);
        pages.push(collector.page);
    }
    Ok(pages)
}

/// How far apart, in ems, two copies of a character can be and still be
/// one character drawn twice. MuseScore's copies are 0.025 em apart; the
/// narrowest letters of a text font, set side by side ("ll"), 0.2 em.
const OVERPRINT: f64 = 0.06;

/// Keeps one of each text character drawn more than once in the same
/// place: a font without a bold of its own is made bold by drawing its
/// text again a hair to the side. Music glyphs are left alone: two
/// voices' noteheads can share a place.
fn drop_overprints(glyphs: &mut Vec<Glyph>) {
    let mut kept: HashMap<char, Vec<(f64, f64, f64)>> = HashMap::new(); // x, y, size
    glyphs.retain(|g| {
        if is_music(g.ch) {
            return true;
        }
        let same = kept.entry(g.ch).or_default();
        let near = OVERPRINT * g.size;
        let copy = same.iter().any(|&(x, y, size)| {
            (g.x - x).abs() < near && (g.y - y).abs() < near && (g.size - size).abs() < near
        });
        if !copy {
            same.push((g.x, g.y, g.size));
        }
        !copy
    });
}

/// The standard SMuFL character for a font's stylistic alternate of it.
/// Bravura and Petaluma (and so MuseScore with either) draw noteheads
/// with their "oversized" alternates; the code points are SMuFL's
/// recommended ones for optional glyphs, shared by its reference fonts.
/// Small alternates are left alone: they would read as normal-sized.
fn standard(ch: char) -> char {
    let c = ch as u32;
    let std = match c {
        0xF4BA => 0xE0A0,          // noteheadDoubleWholeOversized
        0xF4BC => 0xE0A2,          // noteheadWholeOversized
        0xF4BD => 0xE0A3,          // noteheadHalfOversized
        0xF4BE => 0xE0A4,          // noteheadBlackOversized
        0xF4E3 => 0xE100,          // noteheadSlashVerticalEndsOversized
        0xF4E4 => 0xE101,          // noteheadSlashHorizontalEndsOversized
        0xF4E5 => 0xE102,          // noteheadSlashWhiteWholeOversized
        0xF4E6 => 0xE103,          // noteheadSlashWhiteHalfOversized
        0xF40F | 0xF410 => 0xE240, // flag8thUpStraight, Short
        0xF411 => 0xE241,
        0xF412 | 0xF413 => 0xE242,
        0xF414 => 0xE243,
        0xF415 | 0xF416 => 0xE244,
        0xF417 => 0xE245,
        0xF440..=0xF449 => 0xE080 + (c - 0xF440), // timeSigNLarge
        0xF44A => 0xE08A,
        0xF44B => 0xE08B,
        _ => return ch,
    };
    char::from_u32(std).unwrap_or(ch)
}

struct Collector {
    page: VectorPage,
}

impl<'a> Device<'a> for Collector {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        let path = props.transform * path.clone();
        match mode {
            DrawMode::Stroke(stroke) | DrawMode::FillAndStroke(_, stroke) => {
                let width = stroke.line_width as f64
                    * props.transform.as_coeffs()[0].hypot(props.transform.as_coeffs()[1]);
                let mut start = None;
                let mut last = None;
                let mut straight = true;
                for el in path.elements() {
                    match *el {
                        PathEl::MoveTo(p) => {
                            start = Some(p);
                            last = Some(p);
                        }
                        PathEl::LineTo(p) => {
                            if let Some(a) = last {
                                self.page.lines.push(Line {
                                    x0: a.x,
                                    y0: a.y,
                                    x1: p.x,
                                    y1: p.y,
                                    width,
                                });
                            }
                            last = Some(p);
                        }
                        PathEl::ClosePath => {
                            if let (Some(a), Some(b)) = (last, start) {
                                if a != b {
                                    self.page.lines.push(Line {
                                        x0: a.x,
                                        y0: a.y,
                                        x1: b.x,
                                        y1: b.y,
                                        width,
                                    });
                                }
                            }
                        }
                        _ => straight = false,
                    }
                }
                if let (false, DrawMode::Stroke(_)) = (straight, mode) {
                    self.push_fill(&path, true);
                }
            }
            DrawMode::Fill(_) => self.push_fill(&path, false),
            DrawMode::Invisible => {}
        }
    }

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        if matches!(mode, DrawMode::Invisible) {
            return;
        }
        for g in run.glyphs() {
            let Some(BfString::Char(ch)) = g.as_unicode() else {
                continue;
            };
            let ch = standard(ch);
            let t = props.transform * g.transform();
            let c = t.as_coeffs();
            // Glyph space is a thousandth of an em.
            let unit = c[0].hypot(c[1]);
            let origin = t * Point::ORIGIN;
            let (width, bounds) = match &**g {
                PdfGlyph::Outline(o) => (
                    o.advance_width().map(|a| a as f64 * unit),
                    Some((t * o.outline()).bounding_box()).filter(|b| b.area() > 0.0),
                ),
                PdfGlyph::Type3(_) => (None, None),
            };
            self.page.glyphs.push(Glyph {
                ch,
                x: origin.x,
                y: origin.y,
                size: unit * 1000.0,
                width,
                bounds,
            });
        }
    }

    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}

    fn pop_clip(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}

impl Collector {
    fn push_fill(&mut self, path: &BezPath, stroked: bool) {
        let bounds = path.bounding_box();
        // The page's white background.
        if bounds.width() >= self.page.width * 0.9 && bounds.height() >= self.page.height * 0.9 {
            return;
        }
        let mut points: Vec<Point> = Vec::new();
        let mut curved = false;
        let mut closed = false;
        for el in path.elements() {
            match *el {
                PathEl::MoveTo(p) | PathEl::LineTo(p) => points.push(p),
                PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => {
                    curved = true;
                    points.push(p);
                }
                PathEl::ClosePath => closed = true,
            }
        }
        let ends = points.first().zip(points.last());
        let open = !closed && ends.is_some_and(|(a, b)| a.distance(*b) > 0.5);
        self.page.fills.push(Fill {
            bounds,
            points,
            curved,
            stroked: stroked && open,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_noteheads_are_noteheads() {
        assert_eq!(standard('\u{F4BE}'), '\u{E0A4}');
        assert_eq!(standard('\u{F443}'), '\u{E083}');
        assert_eq!(standard('\u{E0A4}'), '\u{E0A4}');
        assert_eq!(standard('a'), 'a');
    }

    /// The text a one-page PDF draws with `content` (Helvetica as /F).
    fn drawn(content: &str) -> String {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R \
             /Resources << /Font << /F 5 0 R >> >> >>"
                .to_string(),
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            ),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica \
             /Encoding /WinAnsiEncoding >>"
                .to_string(),
        ];
        let mut pdf = "%PDF-1.4\n".to_string();
        let mut offsets = Vec::new();
        for (i, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
        }
        let xref = pdf.len();
        pdf += "xref\n0 6\n0000000000 65535 f \n";
        for offset in offsets {
            pdf += &format!("{offset:010} 00000 n \n");
        }
        pdf += &format!("trailer << /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n");
        let pages = extract(pdf.into_bytes()).unwrap();
        pages[0].glyphs.iter().map(|g| g.ch).collect()
    }

    #[test]
    fn text_drawn_twice_for_boldness_is_read_once() {
        // As MuseScore does it: again, 0.025 em to the left.
        assert_eq!(
            drawn(
                "BT /F 20 Tf 100 200 Td (A) Tj -0.5 0 Td (A) Tj ET \
                 BT /F 20 Tf 100 100 Td (a tempo) Tj -0.5 0 Td (a tempo) Tj ET"
            ),
            "Aa tempo"
        );
    }

    #[test]
    fn doubled_letters_stay() {
        assert_eq!(
            drawn("BT /F 20 Tf 100 200 Td (AA) Tj 0 -50 Td (Coffee, all) Tj ET"),
            "AACoffee, all"
        );
        // Doubled letters that are themselves drawn twice.
        assert_eq!(
            drawn("BT /F 20 Tf 100 200 Td (AA ball) Tj -0.5 0 Td (AA ball) Tj ET"),
            "AA ball"
        );
    }

    #[test]
    fn music_glyphs_in_one_place_stay() {
        let head = |x| Glyph {
            ch: '\u{E0A4}',
            x,
            y: 100.0,
            size: 80.0,
            width: Some(24.0),
            bounds: None,
        };
        let mut glyphs = vec![head(50.0), head(50.0)];
        drop_overprints(&mut glyphs);
        assert_eq!(glyphs.len(), 2);
    }
}

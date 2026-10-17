//! `--debug-dir` overlays: what the layout stage found, drawn on the page.

use image::{GrayImage, Rgb, RgbImage};
use imageproc::drawing::{draw_filled_rect_mut, draw_hollow_rect_mut, draw_line_segment_mut};
use imageproc::rect::Rect;

use crate::layout::PageLayout;

const STAFF_LINE: Rgb<u8> = Rgb([226, 48, 29]);
const BARLINE: Rgb<u8> = Rgb([20, 150, 60]);
const SYSTEM: Rgb<u8> = Rgb([150, 40, 200]);
const MEASURE: Rgb<u8> = Rgb([40, 110, 220]);
const UNCERTAIN: Rgb<u8> = Rgb([245, 150, 20]);
const HEAD: Rgb<u8> = Rgb([20, 170, 200]);
const TIE: Rgb<u8> = Rgb([230, 30, 180]);

/// Staff lines in red, barlines in green, a purple bar left of each
/// system, measures as blue boxes (orange when uncertain; filled when a
/// multi-bar rest). Noteheads are cyan squares, with a magenta bar to
/// the right where a tie leaves them.
pub fn draw_layout_overlay(gray: &GrayImage, layout: &PageLayout) -> RgbImage {
    let mut out = RgbImage::from_fn(gray.width(), gray.height(), |x, y| {
        let v = gray.get_pixel(x, y)[0] / 2 + 128;
        Rgb([v, v, v])
    });

    for staff in &layout.staves {
        for &y in &staff.staff.line_ys {
            draw_line_segment_mut(
                &mut out,
                (staff.left as f32, y as f32),
                (staff.right as f32, y as f32),
                STAFF_LINE,
            );
        }
        for bar in &staff.barlines {
            let rect = Rect::at(bar.x0 as i32 - 2, staff.staff.top() as i32).of_size(
                bar.x1 - bar.x0 + 5,
                (staff.staff.bottom() - staff.staff.top()) as u32 + 1,
            );
            draw_filled_rect_mut(&mut out, rect, BARLINE);
        }
    }

    for system in &layout.systems {
        let (Some(&first), Some(&last)) = (system.staves.first(), system.staves.last()) else {
            continue;
        };
        let (upper, lower) = (&layout.staves[first], &layout.staves[last]);
        let top = upper.staff.top() as i32;
        let bottom = lower.staff.bottom() as i32;
        let x = upper.left as i32 - 30;
        draw_filled_rect_mut(
            &mut out,
            Rect::at(x, top).of_size(8, (bottom - top).max(1) as u32),
            SYSTEM,
        );

        for measure in &system.measures {
            let color = if measure.uncertain || measure.count_uncertain {
                UNCERTAIN
            } else {
                MEASURE
            };
            let pad = (upper.staff.staff_space / 2.0) as i32;
            let rect = Rect::at(measure.x0 as i32 + 3, top - pad).of_size(
                (measure.x1 - measure.x0).saturating_sub(6).max(1),
                (bottom - top + 2 * pad) as u32,
            );
            if measure.multi_rest.is_some() {
                draw_filled_rect_mut(
                    &mut out,
                    Rect::at(rect.left(), rect.top())
                        .of_size(rect.width(), (pad / 2).max(2) as u32),
                    color,
                );
            }
            for inset in 0..3 {
                let r = Rect::at(rect.left() + inset, rect.top() + inset).of_size(
                    rect.width().saturating_sub(2 * inset as u32).max(1),
                    rect.height().saturating_sub(2 * inset as u32).max(1),
                );
                draw_hollow_rect_mut(&mut out, r, color);
            }
            let sp = upper.staff.staff_space;
            for head in measure.heads.iter().flatten() {
                let (x, y) = (head.x as i32, head.y as i32);
                let half = (sp / 4.0) as i32;
                draw_filled_rect_mut(
                    &mut out,
                    Rect::at(x - half, y - half).of_size(2 * half as u32, 2 * half as u32),
                    HEAD,
                );
                if head.tied {
                    draw_filled_rect_mut(
                        &mut out,
                        Rect::at(x + half, y - 2).of_size((1.5 * sp) as u32, 5),
                        TIE,
                    );
                }
            }
        }
    }
    out
}

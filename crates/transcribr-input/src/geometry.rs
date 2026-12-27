//! Where each pixel of a straightened page comes from on the page as
//! photographed. Turning, flattening and cutting out a page are put together
//! in one [`Map`] and applied once, so the page is only resampled once.

use image::{GrayImage, Luma};

/// Pixels between the points where a [`Map`] is worked out; it is
/// interpolated between them.
pub(crate) const STEP: usize = 8;

/// For each point of a page being made, the point of another page to take
/// it from.
#[derive(Clone, Debug)]
pub struct Map {
    width: u32,
    height: u32,
    columns: usize,
    points: Vec<(f32, f32)>,
}

impl Map {
    /// The map to a page of this size that takes (x, y) from `from(x, y)`.
    pub fn new(width: u32, height: u32, from: impl Fn(f64, f64) -> (f64, f64)) -> Map {
        let columns = (width as usize).div_ceil(STEP) + 1;
        let rows = (height as usize).div_ceil(STEP) + 1;
        let mut points = Vec::with_capacity(columns * rows);
        for row in 0..rows {
            for column in 0..columns {
                let (x, y) = from((column * STEP) as f64, (row * STEP) as f64);
                points.push((x as f32, y as f32));
            }
        }
        Map {
            width,
            height,
            columns,
            points,
        }
    }

    /// A page of this size turned upright, whose staff lines run at
    /// `degrees` (clockwise is positive), and made as large as it needs.
    pub fn turning(width: u32, height: u32, degrees: f64) -> Map {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let (w, h) = (width as f64, height as f64);
        let to_w = (w * cos.abs() + h * sin.abs()).round().max(1.0);
        let to_h = (w * sin.abs() + h * cos.abs()).round().max(1.0);
        Map::new(to_w as u32, to_h as u32, |x, y| {
            let (x, y) = (x - to_w / 2.0, y - to_h / 2.0);
            (w / 2.0 + cos * x - sin * y, h / 2.0 + sin * x + cos * y)
        })
    }

    /// The page with these corners (top left, top right, bottom right,
    /// bottom left), seen straight from the front. `None` if they aren't the
    /// corners of anything.
    pub fn cutting_out(corners: [(f64, f64); 4]) -> Option<Map> {
        // Going round, it must turn the same way at each corner.
        let convex = (0..4).all(|i| {
            let (a, b, c) = (corners[i], corners[(i + 1) % 4], corners[(i + 2) % 4]);
            (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0) > 1.0
        });
        if !convex {
            return None;
        }
        let side =
            |i: usize, j: usize| (corners[i].0 - corners[j].0).hypot(corners[i].1 - corners[j].1);
        let width = side(0, 1).max(side(3, 2)).round();
        let height = side(0, 3).max(side(1, 2)).round();
        if width < 16.0 || height < 16.0 {
            return None;
        }
        // x = (a X + b Y + c) / (g X + h Y + 1), and the same for y.
        let to = [(0.0, 0.0), (width, 0.0), (width, height), (0.0, height)];
        let mut rows = Vec::new();
        for ((x, y), (to_x, to_y)) in corners.into_iter().zip(to) {
            rows.push(vec![
                to_x,
                to_y,
                1.0,
                0.0,
                0.0,
                0.0,
                -to_x * x,
                -to_y * x,
                x,
            ]);
            rows.push(vec![
                0.0,
                0.0,
                0.0,
                to_x,
                to_y,
                1.0,
                -to_x * y,
                -to_y * y,
                y,
            ]);
        }
        let p = solve(rows)?;
        Some(Map::new(width as u32, height as u32, |x, y| {
            let z = p[6] * x + p[7] * y + 1.0;
            (
                (p[0] * x + p[1] * y + p[2]) / z,
                (p[3] * x + p[4] * y + p[5]) / z,
            )
        }))
    }

    /// Where (x, y) comes from. Beyond the page it goes on as at its edge.
    pub fn at(&self, x: f64, y: f64) -> (f64, f64) {
        let rows = self.points.len() / self.columns;
        let (x, y) = (x / STEP as f64, y / STEP as f64);
        let column = (x.max(0.0) as usize).min(self.columns - 2);
        let row = (y.max(0.0) as usize).min(rows - 2);
        let (fx, fy) = (x - column as f64, y - row as f64);
        let point = |c: usize, r: usize| {
            let (x, y) = self.points[r * self.columns + c];
            (x as f64, y as f64)
        };
        let mix =
            |a: (f64, f64), b: (f64, f64), f: f64| (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
        mix(
            mix(point(column, row), point(column + 1, row), fx),
            mix(point(column, row + 1), point(column + 1, row + 1), fx),
            fy,
        )
    }

    /// This map from the page `first` makes, as one from the page that
    /// `first` is from.
    pub fn after(mut self, first: &Map) -> Map {
        for point in &mut self.points {
            let (x, y) = first.at(point.0 as f64, point.1 as f64);
            *point = (x as f32, y as f32);
        }
        self
    }

    /// The page made out of `image`, smoothly; white where there was none.
    pub fn apply(&self, image: &GrayImage) -> GrayImage {
        let (w, h) = (image.width() as i64, image.height() as i64);
        let raw = image.as_raw();
        let pixel = |x: i64, y: i64| {
            if x < 0 || y < 0 || x >= w || y >= h {
                255.0
            } else {
                raw[(y * w + x) as usize] as f32
            }
        };
        let mut out = GrayImage::from_pixel(self.width, self.height, Luma([255]));
        for (y, row) in out.rows_mut().enumerate() {
            let points = &self.points[y / STEP * self.columns..][..2 * self.columns];
            let (above, below) = points.split_at(self.columns);
            let fy = (y % STEP) as f32 / STEP as f32;
            let at = |c: usize| {
                let (a, b) = (above[c], below[c]);
                (a.0 + (b.0 - a.0) * fy, a.1 + (b.1 - a.1) * fy)
            };
            let (mut left, mut right) = (at(0), at(1));
            for (x, to) in row.enumerate() {
                if x > 0 && x % STEP == 0 {
                    left = right;
                    right = at(x / STEP + 1);
                }
                let fx = (x % STEP) as f32 / STEP as f32;
                let from_x = left.0 + (right.0 - left.0) * fx;
                let from_y = left.1 + (right.1 - left.1) * fx;
                let (x0, y0) = (from_x.floor(), from_y.floor());
                let (dx, dy) = (from_x - x0, from_y - y0);
                let (x0, y0) = (x0 as i64, y0 as i64);
                let top = pixel(x0, y0) * (1.0 - dx) + pixel(x0 + 1, y0) * dx;
                let bottom = pixel(x0, y0 + 1) * (1.0 - dx) + pixel(x0 + 1, y0 + 1) * dx;
                to[0] = (top * (1.0 - dy) + bottom * dy).round() as u8;
            }
        }
        out
    }
}

/// Solves linear equations, each its factors and then what they add up to.
/// `None` if they don't have one solution.
pub(crate) fn solve(mut rows: Vec<Vec<f64>>) -> Option<Vec<f64>> {
    let n = rows.len();
    for i in 0..n {
        let best = (i..n).max_by(|&a, &b| rows[a][i].abs().total_cmp(&rows[b][i].abs()))?;
        rows.swap(i, best);
        if rows[i][i].abs() < 1e-12 {
            return None;
        }
        let (done, rest) = rows.split_at_mut(i + 1);
        let pivot = &done[i];
        for row in rest {
            let by = row[i] / pivot[i];
            if by != 0.0 {
                for (to, from) in row[i..].iter_mut().zip(&pivot[i..]) {
                    *to -= by * from;
                }
            }
        }
    }
    let mut out = vec![0.0; n];
    for i in (0..n).rev() {
        let known: f64 = (i + 1..n).map(|j| rows[i][j] * out[j]).sum();
        out[i] = (rows[i][n] - known) / rows[i][i];
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dot(at: (u32, u32)) -> GrayImage {
        GrayImage::from_fn(100, 60, |x, y| {
            let near = x.abs_diff(at.0) <= 1 && y.abs_diff(at.1) <= 1;
            Luma([if near { 0 } else { 255 }])
        })
    }

    #[test]
    fn a_map_that_changes_nothing_keeps_the_page() {
        let page = dot((20, 30));
        assert_eq!(Map::new(100, 60, |x, y| (x, y)).apply(&page), page);
    }

    #[test]
    fn maps_are_put_together_in_order() {
        let right = Map::new(100, 60, |x, y| (x - 10.0, y));
        let down = Map::new(100, 60, |x, y| (x, y - 5.0));
        let moved = down.after(&right).apply(&dot((20, 30)));
        assert_eq!(moved.get_pixel(30, 35)[0], 0);
        assert_eq!(moved.get_pixel(20, 30)[0], 255);
    }

    #[test]
    fn the_corners_of_a_page_become_the_corners() {
        let corners = [(10.0, 5.0), (90.0, 10.0), (95.0, 55.0), (5.0, 50.0)];
        let map = Map::cutting_out(corners).unwrap();
        let (w, h) = (map.width as f64, map.height as f64);
        for ((x, y), corner) in [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)]
            .into_iter()
            .zip(corners)
        {
            let at = map.at(x, y);
            let off = (at.0 - corner.0).hypot(at.1 - corner.1);
            assert!(off < 0.5, "{at:?} {corner:?}");
        }
        let crossed = [corners[1], corners[0], corners[2], corners[3]];
        assert!(Map::cutting_out(crossed).is_none());
    }
}

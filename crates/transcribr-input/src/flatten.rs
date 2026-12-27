//! Makes photographed pages flat. The staves are a ruler printed on the
//! page: five lines that are straight, level and evenly spaced on paper, so
//! how they bend and come closer on a photo says how the paper did, and
//! barlines and stems say the same for what goes up and down. The page is
//! then taken apart along them ([`Trace::flatten`]).
//!
//! First every staff is followed across the page in narrow strips, in each
//! of which it is all but straight. Then one smooth surface is fitted to all
//! of them at once, as it is one sheet of paper: a staff that is short or
//! hard to see is helped by the others. What a single staff differs from it
//! is followed too, as far as it goes on for some length.
//!
//! Binary images: ink is `0`, as in [`crate::preprocess`].

use image::GrayImage;

use crate::geometry::{solve, Map, STEP};

/// Bends are described by polynomials up to this degree across the page.
const DEGREE: usize = 5;
/// A staff off a straight line by less than this many spaces is as good as
/// straight.
const BENT: f64 = 0.2;
/// Uprights that lean (against the staves) by less than this slope aren't
/// worth putting right.
const LEANING: f64 = 0.02;

/// The direction the staff lines run in, in degrees from level, clockwise,
/// from -90 to 90; `None` for a page with next to nothing on it. Which way
/// is up can't be told from it.
///
/// Every part of the page is asked for the direction its ink lines up in, so
/// that a bent page still has one.
pub fn tilt(binary: &GrayImage) -> Option<f64> {
    /// Pixels on the longer side of what is looked at.
    const SIZE: u32 = 1200;
    const RADIUS: i32 = 75;
    let (width, height) = binary.dimensions();
    let by = (width.max(height)).div_ceil(SIZE).max(1);
    let (w, h) = ((width / by) as i32, (height / by) as i32);
    let mut ink = vec![false; (w * h).max(0) as usize];
    for (x, y, p) in binary.enumerate_pixels() {
        let (x, y) = ((x / by) as i32, (y / by) as i32);
        if p[0] == 0 && x < w && y < h {
            ink[(y * w + x) as usize] = true;
        }
    }
    let turns: Vec<(f32, f32)> = (-90..90)
        .map(|d| (d as f32).to_radians().sin_cos())
        .collect();
    let mut total = vec![0f64; turns.len()];
    let mut bins = vec![0u32; 2 * RADIUS as usize + 3];
    for cy in (RADIUS / 2..h).step_by(RADIUS as usize) {
        for cx in (RADIUS / 2..w).step_by(RADIUS as usize) {
            let mut points = Vec::new();
            for y in (cy - RADIUS).max(0)..(cy + RADIUS).min(h) {
                for x in (cx - RADIUS).max(0)..(cx + RADIUS).min(w) {
                    let (dx, dy) = (x - cx, y - cy);
                    if ink[(y * w + x) as usize] && dx * dx + dy * dy < RADIUS * RADIUS {
                        points.push((dx as f32, dy as f32));
                    }
                }
            }
            if points.len() < 200 {
                continue;
            }
            let scores: Vec<f64> = turns
                .iter()
                .map(|&(sin, cos)| {
                    bins.fill(0);
                    for &(x, y) in &points {
                        let across = (y * cos - x * sin).round() as i32;
                        bins[(across + RADIUS + 1) as usize] += 1;
                    }
                    let sum: f64 = bins.iter().map(|&n| (n as f64).powi(2)).sum();
                    sum / (points.len() as f64).powi(2)
                })
                .collect();
            let mean = scores.iter().sum::<f64>() / scores.len() as f64;
            for (total, score) in total.iter_mut().zip(scores) {
                *total += score - mean;
            }
        }
    }
    let n = total.len() as i32;
    // The parts of a bent page differ by a few degrees.
    let around = |i: i32| -> f64 {
        (-2..=2)
            .map(|d| total[(i + d).rem_euclid(n) as usize])
            .sum()
    };
    let best = (0..n).max_by(|&a, &b| around(a).total_cmp(&around(b)))?;
    let (before, at, after) = (around(best - 1), around(best), around(best + 1));
    if at <= 0.0 {
        return None;
    }
    let curve = before - 2.0 * at + after;
    let part = if curve < 0.0 {
        0.5 * (before - after) / curve
    } else {
        0.0
    };
    Some(best as f64 - 90.0 + part.clamp(-0.5, 0.5))
}

/// A staff in one strip of the page.
#[derive(Clone, Copy, Debug)]
struct Piece {
    strip: usize,
    x: f64,
    /// Its middle line.
    y: f64,
    space: f64,
    score: f64,
}

/// A staff followed across the page.
#[derive(Clone, Debug)]
struct Track {
    pieces: Vec<Piece>,
}

impl Track {
    fn ends(&self) -> (f64, f64) {
        (
            self.pieces.first().map_or(0.0, |p| p.x),
            self.pieces.last().map_or(0.0, |p| p.x),
        )
    }
}

/// The staves of a page, followed across it.
pub struct Trace {
    width: f64,
    height: f64,
    /// The usual distance between staff lines.
    space: f64,
    /// Between the middles of strips.
    step: f64,
    tracks: Vec<Track>,
    strokes: Vec<Stroke>,
}

/// A barline or a stem: where its middle is, and how far it goes sideways
/// for each pixel down.
#[derive(Clone, Copy, Debug)]
struct Stroke {
    x: f64,
    y: f64,
    slope: f64,
    length: f64,
}

impl Trace {
    /// Follows the staves of a page that is upright, give or take a few
    /// degrees.
    pub fn of(binary: &GrayImage) -> Trace {
        let (width, height) = binary.dimensions();
        let mut trace = Trace {
            width: width as f64,
            height: height as f64,
            space: 0.0,
            step: 1.0,
            tracks: Vec::new(),
            strokes: Vec::new(),
        };
        let Some((thickness, space)) = line_sizes(binary) else {
            return trace;
        };
        trace.space = space;
        trace.step = space.round().max(1.0);
        let thin = thin_ink(binary, thickness, space);
        let strips = pieces(&thin, width as usize, height as usize, space);
        trace.tracks = follow(strips, space, trace.step, width as f64);
        if !trace.tracks.is_empty() {
            trace.strokes = strokes(binary, thickness, space);
        }
        trace
    }

    /// How many staves were followed for some length.
    pub fn staves(&self) -> usize {
        self.tracks.len()
    }

    /// Where the flat page's pixels come from; `None` if the page is flat
    /// already, or no staves show how it isn't.
    pub fn flatten(&self) -> Option<Map> {
        let surface = Surface::fit(self)?;
        let lean = Lean::fit(self);
        if !self.is_bent(&surface, &lean) {
            return None;
        }
        self.map(&surface, &lean)
    }

    fn is_bent(&self, surface: &Surface, lean: &Lean) -> bool {
        // Against one slope for the whole page: that is only turned.
        let (mut xy, mut xx) = (0.0, 0.0);
        let mut off = Vec::new();
        for track in &self.tracks {
            let n = track.pieces.len() as f64;
            let mx = track.pieces.iter().map(|p| p.x).sum::<f64>() / n;
            let my = track.pieces.iter().map(|p| p.y).sum::<f64>() / n;
            for p in &track.pieces {
                xy += (p.x - mx) * (p.y - my);
                xx += (p.x - mx).powi(2);
                off.push((p.x - mx, p.y - my));
            }
        }
        let slope = if xx > 0.0 { xy / xx } else { 0.0 };
        let mut off: Vec<f64> = off
            .into_iter()
            .map(|(x, y)| (y - slope * x).abs() / self.space)
            .collect();
        off.sort_by(f64::total_cmp);
        let most = off.get(off.len() * 19 / 20).copied().unwrap_or(0.0);
        // Uprights at a right angle to the staves lean by the opposite.
        let leans = [0.0, self.width]
            .into_iter()
            .flat_map(|x| [0.0, self.height].map(|y| (x, y)))
            .map(|(x, y)| (lean.at(x, y) + surface.slope(x, y)).abs())
            .fold(0.0, f64::max);
        most > BENT || (lean.known && leans > LEANING)
    }

    fn map(&self, surface: &Surface, lean: &Lean) -> Option<Map> {
        /// How far beyond the page its corners may come to be.
        const BEYOND: f64 = 0.15;
        let (w, h) = (self.width, self.height);
        let step = STEP as f64;
        // From the middle out: where a column crosses the page's middle row,
        // and which level each row is. Where the paper is nearer, more of
        // the photo goes into the same length.
        let out = |size: f64, near: &dyn Fn(f64) -> f64| -> Vec<f64> {
            let half = (size * (0.5 + BEYOND) / step).ceil() as usize;
            let march = |sign: f64| {
                let mut at = size / 2.0;
                (0..half)
                    .map(|_| {
                        at += sign * step * near(at.clamp(0.0, size));
                        at
                    })
                    .collect::<Vec<_>>()
            };
            let mut all = march(-1.0);
            all.reverse();
            all.push(size / 2.0);
            all.extend(march(1.0));
            all
        };
        let columns = out(w, &|x| surface.nearness(x));
        let rows = out(h, &|v| lean.nearness(v, h));
        let middle = rows.len() / 2;
        let mut points = vec![(0.0, 0.0); columns.len() * rows.len()];
        for (c, &x) in columns.iter().enumerate() {
            let start = (x, surface.y(x, rows[middle]));
            points[middle * columns.len() + c] = start;
            let down: Vec<usize> = (middle + 1..rows.len()).collect();
            let up: Vec<usize> = (0..middle).rev().collect();
            for way in [down, up] {
                let (mut x, mut y) = start;
                for r in way {
                    let level = rows[r];
                    let ahead = surface.y(x, level) - y;
                    x += lean.at(x, y + ahead / 2.0) * ahead;
                    y = surface.y(x, level);
                    points[r * columns.len() + c] = (x, y);
                }
            }
        }
        // What of it is on the page.
        let on = |c: usize, r: usize| {
            let (x, y) = points[r * columns.len() + c];
            (0.0..=w).contains(&x) && (0.0..=h).contains(&y)
        };
        let across: Vec<usize> = (0..columns.len())
            .filter(|&c| (0..rows.len()).any(|r| on(c, r)))
            .collect();
        let down: Vec<usize> = (0..rows.len())
            .filter(|&r| (0..columns.len()).any(|c| on(c, r)))
            .collect();
        let (c0, c1) = (*across.first()?, *across.last()?);
        let (r0, r1) = (*down.first()?, *down.last()?);
        if c1 <= c0 + 1 || r1 <= r0 + 1 {
            return None;
        }
        // One less, as a map has a point past its last pixel.
        let size = |a: usize, b: usize| ((b - a) * STEP) as u32;
        Some(Map::new(size(c0, c1), size(r0, r1), |x, y| {
            let (c, r) = (x as usize / STEP + c0, y as usize / STEP + r0);
            points[r.min(rows.len() - 1) * columns.len() + c.min(columns.len() - 1)]
        }))
    }
}

/// The usual thickness of a staff line and the distance from one to the
/// next, as most columns of the page have them.
fn line_sizes(binary: &GrayImage) -> Option<(f64, f64)> {
    let (width, height) = binary.dimensions();
    let most = (height / 20).clamp(8, 200) as usize;
    let mut black = vec![0u64; most + 1];
    // By thickness: a line and the white under it.
    let mut both = vec![vec![0u64; most + 1]; most + 1];
    for x in (0..width).step_by(3) {
        let (mut ink, mut white) = (0usize, 0usize);
        for y in 0..height {
            if binary.get_pixel(x, y)[0] == 0 {
                if white > 0 {
                    if ink > 0 && ink + white <= most {
                        both[ink][ink + white] += 1;
                    }
                    (ink, white) = (0, 0);
                }
                ink += 1;
            } else {
                if white == 0 && (1..=most).contains(&ink) {
                    black[ink] += 1;
                }
                white += 1;
            }
        }
    }
    let common = |counts: &[u64], from: usize| {
        (from..counts.len()).max_by_key(|&i| (counts[i], std::cmp::Reverse(i)))
    };
    let thickness = common(&black, 1).filter(|&t| black[t] > 0)?;
    let mut spaces = vec![0u64; most + 1];
    for row in &both[1..=(2 * thickness + 1).min(most)] {
        for (sum, n) in spaces.iter_mut().zip(row) {
            *sum += n;
        }
    }
    let near: Vec<u64> = (0..spaces.len())
        .map(|i| {
            let end = (i + 2).min(spaces.len());
            spaces[i.saturating_sub(1)..end].iter().sum()
        })
        .collect();
    let space = common(&near, 5).filter(|&s| near[s] > 0)?;
    Some((thickness as f64, space as f64))
}

/// Which pixels can be a staff line's: ink that isn't tall.
fn thin_ink(binary: &GrayImage, thickness: f64, space: f64) -> Vec<bool> {
    let (width, height) = (binary.width() as usize, binary.height() as usize);
    let most = (2.0 * thickness + 1.0).min(0.45 * space).max(2.0) as usize;
    let raw = binary.as_raw();
    let mut thin = vec![false; width * height];
    for x in 0..width {
        let mut start = None;
        for y in 0..=height {
            let ink = y < height && raw[y * width + x] == 0;
            match (ink, start) {
                (true, None) => start = Some(y),
                (false, Some(from)) => {
                    if y - from <= most {
                        (from..y).for_each(|y| thin[y * width + x] = true);
                    }
                    start = None;
                }
                _ => {}
            }
        }
    }
    thin
}

/// The staves in each strip of the page, looked for as five even lines.
fn pieces(thin: &[bool], width: usize, height: usize, space: f64) -> Vec<Vec<Piece>> {
    let step = space.round().max(1.0) as usize;
    let wide = (1.5 * space).round() as usize;
    let mut strips = Vec::new();
    for (strip, x0) in (0..width.saturating_sub(wide)).step_by(step).enumerate() {
        let share: Vec<f32> = (0..height)
            .map(|y| {
                let row = &thin[y * width + x0..y * width + x0 + wide];
                row.iter().filter(|&&t| t).count() as f32 / wide as f32
            })
            .collect();
        // A line that slopes is spread over some rows.
        let line: Vec<f32> = (0..height)
            .map(|y| {
                let near = &share[y.saturating_sub(1)..(y + 2).min(height)];
                near.iter().sum::<f32>().min(1.0)
            })
            .collect();
        let x = x0 as f64 + wide as f64 / 2.0;
        let mut found: Vec<Piece> = Vec::new();
        for y in (2.0 * space) as usize..height.saturating_sub((2.0 * space) as usize) {
            let mut best: Option<Piece> = None;
            for half in (1.4 * space) as usize..=(2.7 * space) as usize {
                let s = half as f64 / 2.0;
                let at = |by: f64| (y as f64 + by * s).round() as usize;
                if y as f64 - 2.0 * s < 0.0 || at(2.0) >= height {
                    continue;
                }
                let lines = [-2.0, -1.0, 0.0, 1.0, 2.0].map(|i| line[at(i)]);
                if lines.iter().filter(|&&l| l > 0.5).count() < 4 {
                    continue;
                }
                let between: f32 = [-1.5, -0.5, 0.5, 1.5].map(|i| share[at(i)]).iter().sum();
                let score = (lines.iter().sum::<f32>() / 5.0 - between / 4.0) as f64;
                if score > 0.5 && best.is_none_or(|b| score > b.score) {
                    best = Some(Piece {
                        strip,
                        x,
                        y: y as f64,
                        space: s,
                        score,
                    });
                }
            }
            found.extend(best);
        }
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        let mut own: Vec<Piece> = Vec::new();
        for piece in found {
            if own.iter().all(|o| (o.y - piece.y).abs() > 0.4 * space) {
                own.push(settled(piece, &share));
            }
        }
        strips.push(own);
    }
    strips
}

/// `piece` with its middle and space as its lines' ink has them, to a
/// fraction of a pixel.
fn settled(piece: Piece, share: &[f32]) -> Piece {
    let reach = (0.3 * piece.space).max(1.5);
    let (mut n, mut si, mut sy, mut sii, mut siy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for i in [-2.0, -1.0, 0.0, 1.0, 2.0f64] {
        let at = piece.y + i * piece.space;
        let rows = (at - reach).round().max(0.0) as usize
            ..((at + reach).round().max(0.0) as usize + 1).min(share.len());
        let (mut weight, mut sum) = (0.0, 0.0);
        for y in rows {
            weight += share[y] as f64;
            sum += share[y] as f64 * y as f64;
        }
        if weight < 0.5 {
            continue;
        }
        let y = sum / weight;
        n += 1.0;
        si += i;
        sy += y;
        sii += i * i;
        siy += i * y;
    }
    let apart = n * sii - si * si;
    if n < 4.0 || apart <= 0.0 {
        return piece;
    }
    let space = (n * siy - si * sy) / apart;
    Piece {
        y: (sy - space * si) / n,
        space,
        ..piece
    }
}

/// Puts the pieces of each staff together.
fn follow(mut strips: Vec<Vec<Piece>>, space: f64, step: f64, width: f64) -> Vec<Track> {
    /// How many strips in a row a staff can be hidden in.
    const GAP: usize = 10;
    let mut seeds: Vec<Piece> = strips.iter().flatten().copied().collect();
    seeds.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut tracks: Vec<Track> = Vec::new();
    for seed in seeds {
        let here = |p: &Piece| p.x == seed.x && p.y == seed.y;
        if !strips[seed.strip].iter().any(here) {
            continue;
        }
        let mut pieces = vec![seed];
        for forward in [true, false] {
            let mut gap = 1;
            while gap <= GAP {
                let last = if forward {
                    pieces[pieces.len() - 1]
                } else {
                    pieces[0]
                };
                let next = if forward {
                    last.strip + gap
                } else {
                    match last.strip.checked_sub(gap) {
                        Some(next) => next,
                        None => break,
                    }
                };
                let Some(strip) = strips.get(next) else {
                    break;
                };
                let slope = end_slope(&pieces, forward);
                let y = last.y + slope * (gap as f64) * step * if forward { 1.0 } else { -1.0 };
                let off = |p: &Piece| (p.y - y).abs();
                let near = strip
                    .iter()
                    .filter(|p| (p.space / last.space - 1.0).abs() < 0.12)
                    .min_by(|a, b| off(a).total_cmp(&off(b)))
                    .filter(|p| off(p) < (0.25 + 0.03 * gap as f64) * space);
                match near {
                    Some(&piece) => {
                        let at = if forward { pieces.len() } else { 0 };
                        pieces.insert(at, piece);
                        gap = 1;
                    }
                    None => gap += 1,
                }
            }
        }
        // What lies on it is of it.
        for piece in &pieces {
            strips[piece.strip].retain(|p| (p.y - piece.y).abs() > 2.5 * space);
        }
        let long = (pieces[pieces.len() - 1].x - pieces[0].x) / step;
        if long >= (0.1 * width / step).max(8.0) && pieces.len() as f64 > 0.4 * long {
            tracks.push(Track { pieces });
        }
    }
    // Beams and text can look like a short staff on top of the real one.
    tracks.sort_by_key(|t| std::cmp::Reverse(t.pieces.len()));
    let mut kept: Vec<Track> = Vec::new();
    for track in tracks {
        let on_another = kept.iter().any(|k| {
            let first = k.pieces[0].strip;
            track.pieces.iter().any(|p| {
                let at = k.pieces.partition_point(|o| o.strip < p.strip);
                let over = p.strip >= first && at < k.pieces.len();
                over && (k.pieces[at].y - p.y).abs() < 4.5 * space
            })
        });
        if !on_another {
            kept.push(track);
        }
    }
    let mut tracks = kept;
    let middle = |t: &Track| t.pieces[t.pieces.len() / 2].y;
    tracks.sort_by(|a, b| middle(a).total_cmp(&middle(b)));
    tracks
}

/// The slope of a staff at one of its ends.
fn end_slope(pieces: &[Piece], at_the_right: bool) -> f64 {
    const LAST: usize = 10;
    let near = if at_the_right {
        &pieces[pieces.len().saturating_sub(LAST)..]
    } else {
        &pieces[..pieces.len().min(LAST)]
    };
    let n = near.len() as f64;
    let mx = near.iter().map(|p| p.x).sum::<f64>() / n;
    let my = near.iter().map(|p| p.y).sum::<f64>() / n;
    let xy: f64 = near.iter().map(|p| (p.x - mx) * (p.y - my)).sum();
    let xx: f64 = near.iter().map(|p| (p.x - mx).powi(2)).sum();
    // With few, it is as likely the pixels as the staff.
    if near.len() < 4 {
        0.0
    } else {
        xy / xx
    }
}

/// The upright strokes of a page: barlines and stems.
fn strokes(binary: &GrayImage, thickness: f64, space: f64) -> Vec<Stroke> {
    let (width, height) = (binary.width() as i64, binary.height() as i64);
    let raw = binary.as_raw();
    let ink = |x: i64, y: i64| {
        (0..width).contains(&x) && (0..height).contains(&y) && raw[(y * width + x) as usize] == 0
    };
    let widest = (0.4 * space).max(2.0) as i64;
    // The middle of the ink at a row, if it isn't wide.
    let middle = |x: f64, y: i64| -> Option<f64> {
        let at = x.round() as i64;
        let at = [at, at - 1, at + 1].into_iter().find(|&x| ink(x, y))?;
        let left = (0..=widest).take_while(|d| ink(at - d, y)).count() as i64 - 1;
        let right = (0..=widest).take_while(|d| ink(at + d, y)).count() as i64 - 1;
        (left + right < widest).then_some(at as f64 + (right - left) as f64 / 2.0)
    };
    let cross = (2.0 * thickness + 2.0) as i64;
    let mut used = vec![false; raw.len()];
    let mut out = Vec::new();
    for y0 in (0..height).step_by((0.5 * space).max(1.0) as usize) {
        for x0 in 0..width {
            if !ink(x0, y0) || ink(x0 - 1, y0) || used[(y0 * width + x0) as usize] {
                continue;
            }
            let Some(start) = middle(x0 as f64, y0) else {
                continue;
            };
            // Down as far as it goes, over the lines it crosses.
            let mut points = vec![(start, y0)];
            let mut y = y0 + 1;
            while y < height {
                let &(x, last) = &points[points.len() - 1];
                if y - last > cross {
                    break;
                }
                match middle(x, y) {
                    Some(at) if (at - x).abs() <= 1.0 + 0.2 * (y - last) as f64 => {
                        points.push((at, y));
                    }
                    _ if !ink(x.round() as i64, y) => break,
                    _ => {}
                }
                y += 1;
            }
            let length = (points[points.len() - 1].1 - y0) as f64;
            if length < 2.5 * space || (points.len() as f64) < 0.5 * length {
                continue;
            }
            for &(x, y) in &points {
                for x in x as i64 - 2..=x as i64 + 2 {
                    if (0..width).contains(&x) {
                        used[(y * width + x) as usize] = true;
                    }
                }
            }
            let n = points.len() as f64;
            let mx = points.iter().map(|p| p.0).sum::<f64>() / n;
            let my = points.iter().map(|p| p.1 as f64).sum::<f64>() / n;
            let xy: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 as f64 - my)).sum();
            let yy: f64 = points.iter().map(|p| (p.1 as f64 - my).powi(2)).sum();
            let slope = xy / yy;
            if slope.abs() < 0.3 {
                out.push(Stroke {
                    x: mx,
                    y: my,
                    slope,
                    length,
                });
            }
        }
    }
    out
}

/// Where level lines on paper run on the photo.
struct Surface {
    width: f64,
    height: f64,
    /// For each polynomial across the page, what of it there is at the
    /// page's middle, and how that changes down the page, once and squared.
    bend: [[f64; 3]; DEGREE],
    /// What each staff differs from that: the level of its middle line,
    /// from which column to which, and by how much in each strip.
    own: Vec<(f64, (f64, f64), Vec<f64>)>,
    step: f64,
}

/// The Legendre polynomials from the first degree up: on the whole, each is
/// level.
fn polynomials(u: f64) -> [f64; DEGREE] {
    let mut out = [0.0; DEGREE];
    let (mut before, mut now) = (1.0, u);
    for (n, p) in out.iter_mut().enumerate() {
        *p = now;
        let n = n as f64 + 1.0;
        (before, now) = (now, ((2.0 * n + 1.0) * u * now - n * before) / (n + 1.0));
    }
    out
}

impl Surface {
    fn fit(trace: &Trace) -> Option<Surface> {
        /// How much it takes to believe in a bend, by how it changes down
        /// the page: pages bend alike from top to bottom.
        const DOUBT: [f64; 3] = [1e-4, 1e-3, 3e-2];
        if trace.tracks.is_empty() {
            return None;
        }
        let mut surface = Surface {
            width: trace.width,
            height: trace.height,
            bend: [[0.0; 3]; DEGREE],
            own: Vec::new(),
            step: trace.step,
        };
        // Each staff's top and bottom lines are followed: how they come
        // closer says how those between the staves do.
        let curves: Vec<Vec<(f64, f64)>> = trace
            .tracks
            .iter()
            .flat_map(|t| {
                [-2.0, 2.0].map(|i| t.pieces.iter().map(|p| (p.x, p.y + i * p.space)).collect())
            })
            .collect();
        let mut levels: Vec<f64> = curves
            .iter()
            .map(|c| c.iter().map(|p| p.1).sum::<f64>() / c.len() as f64)
            .collect();
        let count = curves.len();
        let unknown = count + 3 * DEGREE;
        for round in 0..4 {
            let mut rows = vec![vec![0.0; unknown + 1]; unknown];
            let mut seen = 0.0;
            for (i, curve) in curves.iter().enumerate() {
                let w = surface.down(levels[i]);
                for &(x, y) in curve {
                    // After a first look, what is far off counts for less.
                    let weight = if round == 0 {
                        1.0
                    } else {
                        let off = (y - levels[i] - surface.bent(x, levels[i])) / trace.space;
                        1.0 / (1.0 + (off / 0.2).powi(2))
                    };
                    seen += weight;
                    let p = polynomials(surface.across(x));
                    let mut factors = [(0, 0.0); 3 * DEGREE];
                    for (j, p) in p.iter().enumerate() {
                        for (k, w) in [1.0, w, w * w].into_iter().enumerate() {
                            factors[3 * j + k] = (count + 3 * j + k, p * w);
                        }
                    }
                    let all = || factors.into_iter().chain([(i, 1.0)]);
                    for (a, fa) in all() {
                        for (b, fb) in all() {
                            rows[a][b] += weight * fa * fb;
                        }
                        rows[a][unknown] += weight * fa * y;
                    }
                }
            }
            for j in 0..DEGREE {
                for (k, doubt) in DOUBT.into_iter().enumerate() {
                    let at = count + 3 * j + k;
                    rows[at][at] += doubt * ((j + 1) as f64).powi(2) * seen;
                }
            }
            let solved = solve(rows)?;
            levels.copy_from_slice(&solved[..count]);
            for j in 0..DEGREE {
                surface.bend[j].copy_from_slice(&solved[count + 3 * j..][..3]);
            }
        }
        for (i, track) in trace.tracks.iter().enumerate() {
            let level = (levels[2 * i] + levels[2 * i + 1]) / 2.0;
            let first = track.pieces[0].strip;
            let last = track.pieces[track.pieces.len() - 1].strip;
            let mut off = vec![None; last - first + 1];
            for p in &track.pieces {
                off[p.strip - first] = Some(p.y - level - surface.bent(p.x, level));
            }
            surface.own.push((level, track.ends(), smooth(&off)));
        }
        surface.own.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Levels must stay in order, from the top of the page to its end.
        let in_order = (0..=20).all(|c| {
            let x = c as f64 / 20.0 * trace.width;
            let ys: Vec<f64> = (0..=60)
                .map(|r| surface.y(x, r as f64 / 60.0 * trace.height))
                .collect();
            ys.windows(2)
                .all(|w| w[1] - w[0] > 0.4 * trace.height / 60.0)
        });
        in_order.then_some(surface)
    }

    /// From -1 at the left of the page to 1 at its right.
    fn across(&self, x: f64) -> f64 {
        (2.0 * x / self.width - 1.0).clamp(-1.1, 1.1)
    }

    fn down(&self, level: f64) -> f64 {
        (2.0 * level / self.height - 1.0).clamp(-1.1, 1.1)
    }

    /// How far the page's bend takes `level` down at `x`.
    fn bent(&self, x: f64, level: f64) -> f64 {
        let w = self.down(level);
        polynomials(self.across(x))
            .iter()
            .zip(&self.bend)
            .map(|(p, b)| p * (b[0] + w * (b[1] + w * b[2])))
            .sum()
    }

    /// The row where `level` is at `x`.
    fn y(&self, x: f64, level: f64) -> f64 {
        level + self.bent(x, level) + self.own_at(x, level)
    }

    /// What the staves nearest over and under `level` differ from the
    /// page's bend at `x`.
    fn own_at(&self, x: f64, level: f64) -> f64 {
        let off = |(_, (from, to), off): &(f64, (f64, f64), Vec<f64>)| {
            // Fading where it ends.
            let beyond = (from - x).max(x - to).max(0.0) / (8.0 * self.step);
            let at = ((x - from) / self.step).clamp(0.0, (off.len() - 1) as f64);
            let (i, part) = (at as usize, at.fract());
            let next = off[(i + 1).min(off.len() - 1)];
            (off[i] + (next - off[i]) * part) * (1.0 - beyond).max(0.0)
        };
        let under = self.own.iter().position(|o| o.0 >= level);
        match under {
            Some(0) => off(&self.own[0]),
            None => self.own.last().map_or(0.0, off),
            Some(i) => {
                let (a, b) = (&self.own[i - 1], &self.own[i]);
                let part = (level - a.0) / (b.0 - a.0).max(1.0);
                off(a) * (1.0 - part) + off(b) * part
            }
        }
    }

    fn slope(&self, x: f64, level: f64) -> f64 {
        let by = self.width / 50.0;
        let (a, b) = ((x - by).max(0.0), (x + by).min(self.width));
        (self.bent(b, level) - self.bent(a, level)) / (b - a)
    }

    /// How much of the photo a length along the staves takes at column `x`,
    /// against the page's middle: staves are larger where the paper was
    /// nearer. Where that is because the page leans away, going along it is
    /// going away too, which makes it that much shorter again.
    fn nearness(&self, x: f64) -> f64 {
        let p = polynomials(self.across(x));
        let larger = |more: f64| 1.0 + 2.0 * more / self.height;
        let all: f64 = p.iter().zip(&self.bend).map(|(p, b)| p * b[1]).sum();
        (larger(all) * larger(p[0] * self.bend[0][1])).clamp(0.6, 1.6)
    }
}

/// `off` without its gaps and jumps.
fn smooth(off: &[Option<f64>]) -> Vec<f64> {
    /// Strips looked at on each side.
    const REACH: usize = 6;
    let known: Vec<(usize, f64)> = off
        .iter()
        .enumerate()
        .filter_map(|(i, o)| Some((i, (*o)?)))
        .collect();
    let steady: Vec<(usize, f64)> = (0..known.len())
        .map(|i| {
            let near = &known[i.saturating_sub(2)..(i + 3).min(known.len())];
            let mut near: Vec<f64> = near.iter().map(|n| n.1).collect();
            near.sort_by(f64::total_cmp);
            (known[i].0, near[near.len() / 2])
        })
        .collect();
    let mut out = Vec::with_capacity(off.len());
    let mut from = 0;
    for i in 0..off.len() {
        while from < steady.len() && steady[from].0 + 2 * REACH < i {
            from += 1;
        }
        let near = steady[from..]
            .iter()
            .take_while(|(at, _)| *at <= i + 2 * REACH);
        let (mut sum, mut weights) = (0.0, 0.0);
        for &(at, o) in near {
            let by = at.abs_diff(i) as f64 / (REACH as f64 / 2.0);
            let weight = (-by * by / 2.0).exp() + 1e-6;
            sum += weight * o;
            weights += weight;
        }
        out.push(if weights > 0.0 { sum / weights } else { 0.0 });
    }
    out
}

/// How uprights lean over the page: the slope to the right for each pixel
/// down.
struct Lean {
    /// At the middle of the page, and the change from there to its right
    /// edge and to its bottom.
    slope: [f64; 3],
    width: f64,
    height: f64,
    /// Enough uprights show it.
    known: bool,
}

impl Lean {
    fn fit(trace: &Trace) -> Lean {
        let mut lean = Lean {
            slope: [0.0; 3],
            width: trace.width,
            height: trace.height,
            known: false,
        };
        // Only those on the staves: beside them may be anything.
        let on_staff = |s: &&Stroke| {
            trace.tracks.iter().any(|t| {
                let i = t.pieces.partition_point(|p| p.x < s.x);
                let near = t.pieces.get(i).or(t.pieces.last());
                let (from, to) = t.ends();
                near.is_some_and(|p| (p.y - s.y).abs() < 6.0 * p.space)
                    && (from - trace.space..=to + trace.space).contains(&s.x)
            })
        };
        let strokes: Vec<&Stroke> = trace.strokes.iter().filter(on_staff).collect();
        if strokes.len() < 8 {
            return lean;
        }
        let mut slopes: Vec<f64> = strokes.iter().map(|s| s.slope).collect();
        slopes.sort_by(f64::total_cmp);
        lean.slope[0] = slopes[slopes.len() / 2];
        for round in 0..8 {
            // Closer each time, down to what a stem's pixels leave open.
            let wide = (0.08 * 0.7f64.powi(round)).max(0.015);
            let mut rows = vec![vec![0.0; 4]; 3];
            let mut seen = 0.0;
            for s in &strokes {
                let off = (s.slope - lean.at(s.x, s.y)) / wide;
                let weight = (s.length / trace.space).min(12.0) / (1.0 + off * off).powi(2);
                seen += weight;
                let f = lean.place(s.x, s.y);
                for a in 0..3 {
                    for b in 0..3 {
                        rows[a][b] += weight * f[a] * f[b];
                    }
                    rows[a][3] += weight * f[a] * s.slope;
                }
            }
            rows[1][1] += 0.02 * seen;
            rows[2][2] += 0.02 * seen;
            match solve(rows) {
                Some(solved) => lean.slope.copy_from_slice(&solved),
                None => return lean,
            }
        }
        lean.known = true;
        lean
    }

    fn place(&self, x: f64, y: f64) -> [f64; 3] {
        [
            1.0,
            (2.0 * x / self.width - 1.0).clamp(-1.2, 1.2),
            (2.0 * y / self.height - 1.0).clamp(-1.2, 1.2),
        ]
    }

    fn at(&self, x: f64, y: f64) -> f64 {
        let place = self.place(x, y);
        self.slope.iter().zip(place).map(|(s, p)| s * p).sum()
    }

    /// How much of the photo a length down the page takes at `level`,
    /// against its middle: uprights that come closer say it is further away
    /// there, and as for [`Surface::nearness`], that counts twice.
    fn nearness(&self, level: f64, height: f64) -> f64 {
        let apart = 2.0 * self.slope[1] / self.width;
        (2.0 * apart * (level - height / 2.0)).exp().clamp(0.6, 1.6)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preprocess::{binarize_sauvola, deskew};
    use image::Luma;

    const SPACE: f64 = 12.0;
    const TOPS: [f64; 4] = [150.0, 320.0, 490.0, 660.0];

    /// A page with four staves with barlines and heads, seen through `from`,
    /// which says where each of its pixels is on the flat page.
    fn page(width: u32, height: u32, from: impl Fn(f64, f64) -> (f64, f64)) -> GrayImage {
        let ink = |x: f64, y: f64| {
            if !(80.0..920.0).contains(&x) {
                return false;
            }
            TOPS.iter().any(|top| {
                let down = (y - top) / SPACE;
                if !(-0.1..=4.1).contains(&down) {
                    return false;
                }
                let line = (down - down.round()).abs() * SPACE < 1.0;
                let bar = (x - 80.0) % 105.0 < 2.5;
                let (hx, hy) = ((x - 80.0) % 105.0 - 50.0, (down - 2.5) * SPACE);
                line || bar || (hx / 7.0).powi(2) + (hy / 5.0).powi(2) < 1.0
            })
        };
        GrayImage::from_fn(width, height, |x, y| {
            // Four looks at each pixel, for grey edges.
            let dark = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)]
                .into_iter()
                .filter(|(dx, dy)| {
                    let (x, y) = from(x as f64 + dx, y as f64 + dy);
                    ink(x, y)
                })
                .count();
            Luma([250 - 60 * dark as u8])
        })
    }

    fn binary(page: &GrayImage) -> GrayImage {
        binarize_sauvola(page, 25, 0.2)
    }

    /// How far the staves of a page are from level, in pixels, and the
    /// largest and smallest distance between their lines.
    fn unevenness(page: &GrayImage) -> (f64, f64, f64) {
        let trace = Trace::of(&binary(page));
        assert_eq!(trace.staves(), 4);
        let mut off: f64 = 0.0;
        let mut spaces = Vec::new();
        for track in &trace.tracks {
            let ys: Vec<f64> = track.pieces.iter().map(|p| p.y).collect();
            let mean = ys.iter().sum::<f64>() / ys.len() as f64;
            off = ys.iter().fold(off, |off, y| off.max((y - mean).abs()));
            let space: f64 = track.pieces.iter().map(|p| p.space).sum();
            spaces.push(space / ys.len() as f64);
        }
        let most = spaces.iter().copied().fold(0.0, f64::max);
        let least = spaces.iter().copied().fold(f64::MAX, f64::min);
        (off, least, most)
    }

    #[test]
    fn a_flat_page_is_left_alone() {
        let flat = page(1000, 820, |x, y| (x, y));
        assert!(Trace::of(&binary(&flat)).flatten().is_none());
        // Only turned: that is for deskewing.
        let turned = page(1000, 820, |x, y| (x, y - 0.02 * (x - 500.0)));
        let (_, angle) = deskew(&binary(&turned));
        assert!(angle < 0.0);
    }

    #[test]
    fn a_curled_page_is_flattened() {
        let bend = |x: f64| 45.0 * (-x / 180.0).exp() + 12.0 * (x / 160.0).sin();
        let bent = page(1000, 850, |x, y| (x, y - bend(x)));
        let map = Trace::of(&binary(&bent)).flatten().unwrap();
        let (off, least, most) = unevenness(&map.apply(&bent));
        assert!(off < 2.0, "{off}");
        assert!(most / least < 1.04, "{least} {most}");
    }

    #[test]
    fn a_page_seen_from_below_is_put_straight() {
        // The top is further away.
        let seen = |x: f64, y: f64| {
            let z = 1.0 + 0.00025 * (820.0 - y);
            (500.0 + (x - 500.0) * z, 820.0 - (820.0 - y) * z)
        };
        let page = page(1000, 820, seen);
        let trace = Trace::of(&binary(&page));
        let lean = Lean::fit(&trace);
        assert!(lean.known && lean.slope[1] > 0.05, "{:?}", lean.slope);
        let flat = trace.flatten().unwrap().apply(&page);
        let after = Trace::of(&binary(&flat));
        let lean = Lean::fit(&after);
        assert!(
            lean.slope.iter().all(|s| s.abs() < 0.012),
            "{:?}",
            lean.slope
        );
        let (off, least, most) = unevenness(&flat);
        assert!(off < 1.5, "{off}");
        assert!(most / least < 1.05, "{least} {most}");
    }

    #[test]
    fn the_direction_of_the_staves_is_found() {
        for degrees in [0.0f64, 8.0, -30.0, 90.0, -75.0] {
            let (sin, cos) = degrees.to_radians().sin_cos();
            let turned = page(1300, 1300, |x, y| {
                let (x, y) = (x - 650.0, y - 650.0);
                (500.0 + cos * x + sin * y, 410.0 - sin * x + cos * y)
            });
            let found = tilt(&binary(&turned)).unwrap();
            let off = (found - degrees + 90.0).rem_euclid(180.0) - 90.0;
            assert!(off.abs() < 0.7, "{degrees}: {found}");
        }
        assert_eq!(tilt(&GrayImage::from_pixel(500, 500, Luma([255]))), None);
    }

    #[test]
    fn pages_without_staves_are_left_alone() {
        for shade in [255, 0] {
            let blank = GrayImage::from_pixel(300, 200, Luma([shade]));
            let trace = Trace::of(&blank);
            assert_eq!(trace.staves(), 0);
            assert!(trace.flatten().is_none());
        }
        let tiny = GrayImage::from_pixel(3, 2, Luma([0]));
        assert!(Trace::of(&tiny).flatten().is_none());
        tilt(&tiny);
    }
}

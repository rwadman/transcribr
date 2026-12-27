//! Puts a scanned or photographed page straight before it is read: the
//! right way up, level and flat. What a person says about it
//! ([`Adjust`]) goes before what is found out.

use image::imageops::{rotate180, rotate270, rotate90};
use image::GrayImage;
use serde::{Deserialize, Serialize};
use transcribr_input::flatten::{tilt, Trace};
use transcribr_input::geometry::Map;
use transcribr_input::preprocess::{binarize_sauvola, denoise, deskew, straighten};
use transcribr_omr::detect_staves;
use transcribr_omr::learned::Found;

/// How to put a page straight, as said by a person.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Adjust {
    /// Quarter turns clockwise.
    pub turns: u8,
    /// Where the corners of the page are once it is turned: top left, top
    /// right, bottom right and bottom left, as shares of its width and
    /// height. `None`: as they are.
    pub corners: Option<[(f64, f64); 4]>,
    /// Then to level and flatten it by its staves.
    pub flatten: bool,
}

/// A page ready to be read.
pub(crate) struct Straight {
    /// Its ink.
    pub image: GrayImage,
    /// The page itself: the same size.
    pub display: GrayImage,
    /// How far it was turned, in degrees.
    pub angle: f64,
    pub flattened: bool,
}

/// Up to this many degrees [`deskew`] finds the angle by itself.
const SMALL_TILT: f64 = 4.5;

/// `page` the way it most likely was on paper, though it can still be
/// upside down (see [`is_doubtful`]).
pub(crate) fn straight(page: &GrayImage) -> Straight {
    let ink = ink_of(page);
    let tilt = tilt(&ink).unwrap_or(0.0);
    if tilt.abs() > 45.0 {
        // On its side. Without staves to show for it, it was something else.
        let (turned, by) = if tilt > 0.0 {
            (rotate270(page), -90.0)
        } else {
            (rotate90(page), 90.0)
        };
        let ink = ink_of(&turned);
        if let Some(mut straight) = level(&turned, &ink, tilt + by, true) {
            straight.angle += by;
            return straight;
        }
        return plain(page);
    }
    level(page, &ink, tilt, false).unwrap_or_else(|| plain(page))
}

/// `page` put straight as `adjust` says.
pub(crate) fn adjusted(page: &GrayImage, adjust: &Adjust) -> Result<Straight, String> {
    let turned = match adjust.turns % 4 {
        0 => page.clone(),
        1 => rotate90(page),
        2 => rotate180(page),
        _ => rotate270(page),
    };
    let cut = match adjust.corners {
        None => turned,
        Some(corners) => {
            let (w, h) = (turned.width() as f64, turned.height() as f64);
            let map = Map::cutting_out(corners.map(|(x, y)| (x * w, y * h)))
                .ok_or("those aren't the corners of a page")?;
            map.apply(&turned)
        }
    };
    let ink = ink_of(&cut);
    if adjust.flatten {
        let tilt = tilt(&ink).filter(|t| t.abs() <= 45.0).unwrap_or(0.0);
        return Ok(level(&cut, &ink, tilt, false).unwrap_or_else(|| plain(&cut)));
    }
    Ok(Straight {
        image: ink,
        display: cut,
        angle: 0.0,
        flattened: false,
    })
}

fn ink_of(page: &GrayImage) -> GrayImage {
    denoise(&binarize_sauvola(page, 25, 0.2))
}

/// A page that is all but level already.
fn plain(page: &GrayImage) -> Straight {
    let (deskewed, angle) = deskew(&binarize_sauvola(page, 25, 0.2));
    Straight {
        image: denoise(&deskewed),
        display: straighten(page, angle),
        angle,
        flattened: false,
    }
}

/// `page`, whose staves run at about `tilt` degrees, made level, and flat if
/// it is bent. `None` if it has no staves that say so, but `sure` they are
/// wanted, or it is turned too far to do without.
fn level(page: &GrayImage, ink: &GrayImage, tilt: f64, sure: bool) -> Option<Straight> {
    // Strips are taken straight across: no more than a little off level.
    let turning = (tilt.abs() > 0.7).then(|| Map::turning(page.width(), page.height(), tilt));
    let turned = turning.as_ref().map(|t| ink_of(&t.apply(page)));
    let trace = Trace::of(turned.as_ref().unwrap_or(ink));
    if trace.staves() == 0 && (sure || tilt.abs() > SMALL_TILT) {
        return None;
    }
    let as_it_is = || match &turning {
        Some(turning) if tilt.abs() > SMALL_TILT => {
            let mut straight = plain(&turning.apply(page));
            straight.angle -= tilt;
            straight
        }
        _ => plain(page),
    };
    let Some(map) = trace.flatten() else {
        return Some(as_it_is());
    };
    let map = match &turning {
        Some(turning) => map.after(turning),
        None => map,
    };
    let display = map.apply(page);
    let image = ink_of(&display);
    // If that didn't do it any good, better leave it.
    let before = as_it_is();
    if detect_staves(&image).len() < detect_staves(&before.image).len() {
        return Some(before);
    }
    Some(Straight {
        image,
        display,
        angle: -tilt,
        flattened: true,
    })
}

/// How much on a page is the right way up, by its clefs: they look like
/// nothing else, least of all upside down.
fn upright(found: &[Found]) -> f64 {
    let clefs = found.iter().filter(|f| f.class.starts_with("clef"));
    clefs.map(|f| f.score as f64).sum()
}

/// Whether a page with these symbols may be upside down: hardly any of its
/// `staves` has a clef.
pub(crate) fn is_doubtful(found: &[Found], staves: usize) -> bool {
    staves > 0 && upright(found) < 0.5 * staves as f64
}

/// Whether a page is upside down, by what is found on it as it is and
/// `turned` around.
pub(crate) fn is_upside_down(found: &[Found], turned: &[Found]) -> bool {
    upright(turned) > 1.5 * upright(found) + 0.5
}

/// `page` turned around.
pub(crate) fn turn_around(page: Straight) -> Straight {
    Straight {
        image: rotate180(&page.image),
        display: rotate180(&page.display),
        angle: page.angle + 180.0,
        flattened: page.flattened,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Luma;

    /// Two staves with barlines.
    fn page() -> GrayImage {
        GrayImage::from_fn(900, 500, |x, y| {
            let down = (y.max(100) - 100) % 150;
            let on = (100..400).contains(&y) && down <= 49;
            let ink = on && (80..802).contains(&x) && (down % 12 < 2 || (x - 80) % 180 < 2);
            Luma([if ink { 20 } else { 240 }])
        })
    }

    fn staves(page: &Straight) -> usize {
        assert_eq!(page.image.dimensions(), page.display.dimensions());
        detect_staves(&page.image).len()
    }

    #[test]
    fn a_level_page_stays_as_it_is() {
        let straight = straight(&page());
        assert_eq!((straight.angle, straight.flattened), (0.0, false));
        assert_eq!(straight.display, page());
        assert_eq!(staves(&straight), 2);
    }

    #[test]
    fn pages_turned_far_are_put_level() {
        for lying in [rotate90(&page()), rotate270(&page())] {
            let straight = straight(&lying);
            assert_eq!(straight.display.dimensions(), (900, 500));
            assert_eq!(staves(&straight), 2);
        }
        let tilted = Map::turning(900, 500, -20.0).apply(&page());
        let straight = straight(&tilted);
        assert!((straight.angle + 20.0).abs() < 1.0, "{}", straight.angle);
        assert_eq!(staves(&straight), 2);
    }

    #[test]
    fn a_page_without_staves_stays_as_it_is() {
        // Lines down the page, but not of a staff.
        let ruled = GrayImage::from_fn(400, 300, |x, _| Luma([if x % 90 < 3 { 0 } else { 255 }]));
        let straight = straight(&ruled);
        assert_eq!(straight.display.dimensions(), (400, 300));
    }

    #[test]
    fn a_page_is_put_straight_as_told() {
        let adjust = |turns, corners, flatten| Adjust {
            turns,
            corners,
            flatten,
        };
        let turned = adjusted(&rotate270(&page()), &adjust(1, None, false)).unwrap();
        assert_eq!(turned.display, page());
        // Only its top half, with one of the staves.
        let top = [(0.0, 0.0), (1.0, 0.0), (1.0, 0.4), (0.0, 0.4)];
        let cut = adjusted(&page(), &adjust(0, Some(top), true)).unwrap();
        assert_eq!(cut.display.dimensions(), (900, 200));
        assert_eq!(staves(&cut), 1);
        let crossed = [(1.0, 0.0), (0.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
        assert!(adjusted(&page(), &adjust(0, Some(crossed), true)).is_err());
    }

    #[test]
    fn clefs_say_which_way_is_up() {
        let found = |class: &str, score| Found {
            class: class.into(),
            score,
            x0: 0.0,
            y0: 0.0,
            x1: 9.0,
            y1: 9.0,
            text: None,
        };
        let right = vec![found("clefG", 0.9), found("clefF", 0.8)];
        let wrong = vec![found("noteheadBlack", 0.9), found("clefC", 0.3)];
        assert!(!is_doubtful(&right, 2) && is_doubtful(&wrong, 2));
        assert!(is_upside_down(&wrong, &right) && !is_upside_down(&right, &wrong));
        // Handwritten parts often have a clef on the first line only.
        assert!(!is_upside_down(&right[..1], &wrong));
        assert!(!is_doubtful(&[], 0));
    }
}

//! The staves that can be seen on a page, for the window to point out those
//! on no line read.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use serde::Serialize;
use transcribr_pipeline::SeenStaff;
use transcribr_sanitize::{Bounds, RawPage};

use crate::doc::{decoded, Doc};

/// A page as it is looked at.
pub struct Page {
    png: Arc<[u8]>,
    /// Where each staff is that recognition read there.
    read: Vec<Bounds>,
}

/// The staves on a page.
#[derive(Debug, Serialize)]
pub struct SeenPage {
    /// Which page it is, in whatever part it comes to be.
    pub key: String,
    pub staves: Vec<Staff>,
}

#[derive(Debug, Serialize)]
pub struct Staff {
    #[serde(flatten)]
    pub seen: SeenStaff,
    /// Recognition read it. If it's on no line now, someone took it out.
    pub read: bool,
}

impl Page {
    /// Page `index` of `doc`, to look at without holding on to it.
    pub fn of(doc: &Doc, index: usize) -> Option<Page> {
        Some(Page {
            png: doc.pages.get(index)?.clone(),
            read: doc.raw.get(index).map_or(Vec::new(), staves_read),
        })
    }

    pub fn look(&self) -> SeenPage {
        /// Each page is looked at once while the app runs: going to another
        /// part and back shows them at once.
        static SEEN: LazyLock<Mutex<HashMap<u64, Arc<Vec<SeenStaff>>>>> =
            LazyLock::new(Mutex::default);
        let known = || SEEN.lock().unwrap_or_else(PoisonError::into_inner);

        let mut hasher = DefaultHasher::new();
        self.png.hash(&mut hasher);
        let key = hasher.finish();
        let before = known().get(&key).cloned();
        let staves = before.unwrap_or_else(|| {
            let page = decoded(&self.png);
            let staves =
                Arc::new(page.map_or(Vec::new(), |p| transcribr_pipeline::staves_seen(&p)));
            known().insert(key, staves.clone());
            staves
        });
        let read = |s: &SeenStaff| {
            // Not one beside it, which is further off than a staff is high.
            let off = s.y1 - s.y0;
            let over =
                |b: &Bounds| b.y0 <= s.y1 && b.y1 >= s.y0 && b.x0 < s.x1 + off && b.x1 + off > s.x0;
            self.read.iter().any(over)
        };
        SeenPage {
            key: format!("{key:x}"),
            staves: staves
                .iter()
                .map(|s| Staff {
                    seen: s.clone(),
                    read: read(s),
                })
                .collect(),
        }
    }
}

fn staves_read(page: &RawPage) -> Vec<Bounds> {
    let staves = page.systems.iter().flat_map(|s| &s.staves);
    let whole = |bounds: Vec<Bounds>| {
        let first = *bounds.first()?;
        let x0 = bounds.iter().map(|b| b.x0).min()?;
        let x1 = bounds.iter().map(|b| b.x1).max()?;
        Some(Bounds { x0, x1, ..first })
    };
    staves
        .filter_map(|s| whole(s.measures.iter().filter_map(|m| m.bounds).collect()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_staff_read_is_told_from_one_that_was_missed() {
        let mut image = image::GrayImage::from_pixel(1000, 600, image::Luma([255]));
        for y in [100, 300]
            .into_iter()
            .flat_map(|top| (0..5).map(move |k| top + 10 * k))
        {
            for x in 50..950 {
                image.put_pixel(x, y, image::Luma([0]));
                image.put_pixel(x, y + 1, image::Luma([0]));
            }
        }
        // Notes, more or less: nothing is said of an empty staff.
        for (x, y) in (100..900).flat_map(|x| [(x, 115), (x, 315)]) {
            if x % 50 < 9 {
                (y..y + 9).for_each(|y| image.put_pixel(x, y, image::Luma([0])));
            }
        }
        let page = Page {
            png: crate::doc::png(&image).into(),
            read: vec![Bounds {
                x0: 60,
                y0: 98,
                x1: 900,
                y1: 143,
            }],
        };
        let seen = page.look();
        let read: Vec<bool> = seen.staves.iter().map(|s| s.read).collect();
        assert_eq!(read, [true, false]);
        let second = &seen.staves[1].seen;
        assert!(second.y0.abs_diff(300) <= 1 && second.y1.abs_diff(341) <= 1);
        // The same page again, with nothing read on it.
        let page = Page {
            read: vec![],
            ..page
        };
        let again = page.look();
        assert_eq!(again.key, seen.key);
        assert!(again.staves.iter().all(|s| !s.read));
    }
}

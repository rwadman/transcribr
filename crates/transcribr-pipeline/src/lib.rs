//! The whole run from input files to verified output, shared by the CLI
//! and the desktop app: recognize pages, open a review [`Session`], and
//! write the score through [`transcribr_musicxml::write_verified`].

pub mod compare;
pub mod heading;
pub mod instrument;
pub mod merge;
mod missed;
pub mod mscx;
pub mod mscz;
pub mod musescore;
mod page;
mod reread;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use image::GrayImage;
use transcribr_detector::{Detection, Detector, Ocr, TextReader};
use transcribr_ir::Score;
use transcribr_omr::learned::Found;
use transcribr_omr::lyrics::LYRICS;
use transcribr_omr::{parts, HeaderLine, PageLayout, Staff};
use transcribr_sanitize::{
    Attributes, ChoiceError, Fraction, Marking, Reading, ReadingError, ReadingEvent, ReadingVoice,
    Session, SessionPitch,
};

pub use instrument::Instrument;
pub use missed::{staves_seen, SeenStaff};
pub use page::Adjust;
pub use reread::{find_bars, find_staves, reread};

/// One page as recognized.
pub struct RecognizedPage {
    /// The page after binarizing, deskewing and denoising: the image the
    /// session's pixel boxes refer to.
    pub image: GrayImage,
    /// The page as scanned, straightened the same way, for showing to a
    /// person: the same size as `image`, so the boxes fit it too.
    pub display: GrayImage,
    /// The page as it was scanned or photographed, if `display` isn't just
    /// that.
    pub original: Option<GrayImage>,
    pub layout: PageLayout,
    pub dpi: f64,
    /// How far the page was turned to straighten it, in degrees.
    pub angle: f64,
    /// It was bent, or seen from the side, and has been flattened.
    pub flattened: bool,
    /// Read exactly from the PDF's music glyphs rather than from the
    /// image.
    pub exact: bool,
}

/// The pages of `input`, if it is a PDF, read from what it draws (see
/// [`transcribr_vector`]); empty if it isn't a PDF or can't be read so.
/// The pages must be rendered at [`transcribr_vector::DPI`] for the
/// coordinates to match. Setting `TRANSCRIBR_NO_VECTOR` turns this off,
/// to compare with reading the images.
fn vector_layouts(input: &Path) -> Vec<Option<PageLayout>> {
    let is_pdf = input
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    if !is_pdf || std::env::var_os("TRANSCRIBR_NO_VECTOR").is_some() {
        return Vec::new();
    }
    std::fs::read(input)
        .ok()
        .and_then(|data| transcribr_vector::read_pdf(data).ok())
        .unwrap_or_default()
}

/// Where the learned symbol detector's model is looked for:
/// `TRANSCRIBR_DETECTOR` if set (empty for none, to compare with the
/// classical detectors), else `detector.onnx` in transcribr's folder of
/// the user's application data (on macOS
/// `~/Library/Application Support/transcribr`), else the model the app
/// or the command-line tool brings along ([`set_bundled_models`]).
pub fn detector_path() -> Option<PathBuf> {
    model_path("TRANSCRIBR_DETECTOR", "detector.onnx")
}

/// Where the text reader's model is looked for, as for
/// [`detector_path`]: `TRANSCRIBR_TEXT` if set (empty for none), else
/// `text.onnx` in the user's data folder, else the app's own.
pub fn text_reader_path() -> Option<PathBuf> {
    model_path("TRANSCRIBR_TEXT", "text.onnx")
}

/// Where the models that read titles and names on scans are looked for:
/// the one that finds the lines and the one that reads them, as for
/// [`detector_path`]. `TRANSCRIBR_OCR` is the folder of both (empty for
/// none), else `ocr-find.onnx` and `ocr-read.onnx` in the user's data
/// folder, else the app's own.
pub fn ocr_paths() -> Option<(PathBuf, PathBuf)> {
    let path = |file: &str| match std::env::var_os("TRANSCRIBR_OCR") {
        Some(folder) => (!folder.is_empty()).then(|| Path::new(&folder).join(file)),
        None => user_model_path(file).or_else(|| bundled_model_path(file)),
    };
    Some((path("ocr-find.onnx")?, path("ocr-read.onnx")?))
}

fn model_path(variable: &str, file: &str) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(variable) {
        return (!path.is_empty()).then(|| path.into());
    }
    user_model_path(file).or_else(|| bundled_model_path(file))
}

fn bundled_model_path(file: &str) -> Option<PathBuf> {
    let path = BUNDLED_MODELS.get()?.join(file);
    path.exists().then_some(path)
}

/// The folder with the models installed along with the app or the
/// command-line tool.
static BUNDLED_MODELS: OnceLock<PathBuf> = OnceLock::new();

/// Tells transcribr the folder with the installed program's own copies of
/// the models (`detector.onnx`, `text.onnx` and so on): used for those the user hasn't
/// put in their data folder. Set it before the first page is read; only the
/// first call counts.
pub fn set_bundled_models(dir: PathBuf) {
    let _ = BUNDLED_MODELS.set(dir);
}

/// `file` in transcribr's folder of the user's application data, if it's
/// there.
pub fn user_model_path(file: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let data = if cfg!(target_os = "macos") {
        home.map(|h| h.join("Library/Application Support"))
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| home.map(|h| h.join(".local/share")))
    };
    let path = data?.join("transcribr").join(file);
    path.exists().then_some(path)
}

/// The learned symbol detector (PLAN.md M6), loaded once from
/// [`detector_path`]. Without one the classical detectors read the
/// noteheads and rests.
fn detector() -> Option<&'static Mutex<Detector>> {
    static DETECTOR: OnceLock<Option<Mutex<Detector>>> = OnceLock::new();
    DETECTOR
        .get_or_init(|| {
            let path = detector_path()?;
            match Detector::load(&path) {
                Ok(d) => Some(Mutex::new(d)),
                Err(e) => {
                    eprintln!("transcribr: can't load the detector {path:?}: {e}");
                    None
                }
            }
        })
        .as_ref()
}

/// The text reader, loaded once from [`text_reader_path`]. Without one
/// text on scans isn't read.
fn text_reader() -> Option<&'static Mutex<TextReader>> {
    static READER: OnceLock<Option<Mutex<TextReader>>> = OnceLock::new();
    READER
        .get_or_init(|| {
            let path = text_reader_path()?;
            match TextReader::load(&path) {
                Ok(r) => Some(Mutex::new(r)),
                Err(e) => {
                    eprintln!("transcribr: can't load the text reader {path:?}: {e}");
                    None
                }
            }
        })
        .as_ref()
}

/// The reader of titles and names, loaded once from [`ocr_paths`]. Without
/// one the headings on scans aren't read.
fn ocr() -> Option<&'static Mutex<Ocr>> {
    static OCR: OnceLock<Option<Mutex<Ocr>>> = OnceLock::new();
    OCR.get_or_init(|| {
        let (finder, reader) = ocr_paths()?;
        match Ocr::load(&finder, &reader) {
            Ok(o) => Some(Mutex::new(o)),
            Err(e) => {
                eprintln!("transcribr: can't load the title reader {finder:?}, {reader:?}: {e}");
                None
            }
        }
    })
    .as_ref()
}

/// Lines of a heading the reader is less sure of than this, on average,
/// are dropped: someone's scribbles, or music.
const HEADER_SURE: f32 = 0.7;

/// The lines of text over the first staff of a scanned `page`.
pub fn read_header(page: &GrayImage, layout: &PageLayout) -> Vec<HeaderLine> {
    let first = layout
        .staves
        .iter()
        .map(|s| &s.staff)
        .min_by(|a, b| a.top().total_cmp(&b.top()));
    let Some(first) = first else {
        return Vec::new();
    };
    // Some of the staff too, not to cut through text low down.
    let height = (first.bottom().max(0.0) as u32).min(page.height());
    let over = image::imageops::crop_imm(page, 0, 0, page.width(), height).to_image();
    ocr()
        .and_then(|o| o.lock().ok()?.read(&over).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|l| l.sure >= HEADER_SURE)
        .map(|l| HeaderLine {
            text: heading::even_case(&l.text),
            x0: l.x0 as f64,
            y0: l.y0 as f64,
            x1: l.x1 as f64,
            y1: l.y1 as f64,
        })
        .collect()
}

/// Boxes of text the detector is less sure of than this aren't read.
const TEXT_SCORE: f32 = 0.4;
/// Text the reader keeps: what it is less sure of than this is dropped.
const TEXT_SURE: f32 = 0.5;
/// The same for a jump ("D.S. al Coda"), which can't be taken for much
/// else: a letter in doubt matters less than missing it.
const JUMP_SURE: f32 = 0.3;

/// The same for lyrics: a syllable with a letter in doubt is quicker to
/// correct than one that is missing.
const LYRICS_SURE: f32 = 0.3;

/// The symbols the learned detector finds on `page` (dark ink on light
/// paper), or `None` without a detector; with what the text reader reads
/// in the boxes of text, where it is there.
fn learned_symbols(page: &GrayImage) -> Option<Vec<Found>> {
    learned_symbols_on(page, None)
}

/// [`learned_symbols`] on a page whose staves have a line about every `space`
/// pixels, if that is known: a guess from the page alone can be far off on a
/// photo that shows other things too.
fn learned_symbols_on(page: &GrayImage, space: Option<f32>) -> Option<Vec<Found>> {
    match symbol_cache(page) {
        Some(file) => cached_symbols(&file, || find_symbols(page, space)),
        None => find_symbols(page, space),
    }
}

/// The symbols on a page put straight, which has these `staves`: without
/// any, there is nothing they could belong to.
fn symbols_by_staves(page: &GrayImage, staves: &[Staff]) -> Option<Vec<Found>> {
    let mut spaces: Vec<f64> = staves.iter().map(|s| s.staff_space).collect();
    spaces.sort_by(f64::total_cmp);
    let space = *spaces.get(spaces.len() / 2)?;
    learned_symbols_on(page, Some(space as f32))
}

/// For working on what comes after the detector: with the folder
/// `TRANSCRIBR_SYMBOL_CACHE` names, the file in it for what these models
/// find on `page`.
fn symbol_cache(page: &GrayImage) -> Option<PathBuf> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let dir = std::env::var_os("TRANSCRIBR_SYMBOL_CACHE").filter(|d| !d.is_empty())?;
    let mut hash = DefaultHasher::new();
    // Counted up when more of what is found is read.
    2.hash(&mut hash);
    (page.dimensions(), page.as_raw()).hash(&mut hash);
    let words = ocr_paths().map(|(_, reader)| reader);
    for model in [detector_path(), text_reader_path(), words] {
        let data = model.as_ref().and_then(|p| std::fs::metadata(p).ok());
        let changed = data.as_ref().and_then(|m| m.modified().ok());
        (model, data.map(|m| m.len()), changed).hash(&mut hash);
    }
    Some(Path::new(&dir).join(format!("{:016x}.json", hash.finish())))
}

/// What `file` says was found, or else what `find` does, kept there.
fn cached_symbols(file: &Path, find: impl FnOnce() -> Option<Vec<Found>>) -> Option<Vec<Found>> {
    let kept = std::fs::read(file).ok();
    if let Some(found) = kept.and_then(|b| serde_json::from_slice(&b).ok()) {
        return Some(found);
    }
    let found = find()?;
    let saved = serde_json::to_vec(&found).map_err(std::io::Error::from);
    if let Err(e) = saved.and_then(|json| std::fs::write(file, json)) {
        eprintln!("transcribr: can't write {}: {e}", file.display());
    }
    Some(found)
}

fn find_symbols(page: &GrayImage, space: Option<f32>) -> Option<Vec<Found>> {
    let mut detector = detector()?.lock().ok()?;
    let guess = transcribr_detector::staff_space(page);
    // Close by, the guess is the finer one.
    let close = |g: &f32| space.is_none_or(|s| (g / s - 1.0).abs() < 0.25);
    let staff_space = guess.filter(close).or(space)?;
    let found = detector.detect(page, staff_space, 0.3).ok()?;
    let mut reader = text_reader().and_then(|r| r.lock().ok());
    let mut words = ocr().and_then(|o| o.lock().ok());
    let rehearsal = detector.class("rehearsalText");
    let marks: Vec<_> = found
        .iter()
        .filter(|d| Some(d.class) == rehearsal && d.score >= TEXT_SCORE)
        .map(|d| (d.x0, d.y0, d.x1, d.y1))
        .collect();
    let (sung, found): (Vec<_>, Vec<_>) = found
        .into_iter()
        .partition(|d| detector.classes()[d.class] == LYRICS);
    let mut symbols: Vec<Found> = found
        .into_iter()
        .map(|d| {
            let class = detector.classes()[d.class].clone();
            let is_text = matches!(
                class.as_str(),
                "chordText" | "rehearsalText" | "text" | "metNote" | "volta"
            );
            // A line of words is read to where its ink ends, or to
            // the rehearsal mark after it.
            let x1 = if class == "text" && (reader.is_some() || words.is_some()) {
                transcribr_detector::line_end(page, (d.x0, d.y0, d.x1, d.y1), &marks)
            } else {
                d.x1
            };
            let text = reader
                .as_mut()
                .filter(|_| is_text && d.score >= TEXT_SCORE)
                .and_then(|r| r.read(page, (d.x0, d.y0, x1, d.y1)).ok())
                .filter(|(text, sure)| {
                    !text.is_empty()
                        && (*sure >= TEXT_SURE
                            || (*sure >= JUMP_SURE && transcribr_omr::is_jump(text)))
                })
                .map(|(text, _)| text);
            let text = match words.as_mut() {
                Some(ocr) if is_text && d.score >= TEXT_SCORE => in_words(&class, text, || {
                    ocr.read_box(page, (d.x0, d.y0, x1, d.y1)).ok()
                }),
                _ => text,
            };
            Found {
                class,
                score: d.score,
                x0: d.x0 as f64,
                y0: d.y0 as f64,
                x1: x1 as f64,
                y1: d.y1 as f64,
                text,
            }
        })
        .collect();
    if let Some(ocr) = words.as_mut() {
        for d in sung.iter().filter(|d| d.score >= TEXT_SCORE) {
            symbols.extend(syllables(page, d, staff_space, ocr));
        }
        let numbers = tuplet_texts(page, &symbols, staff_space as f64, ocr);
        symbols.extend(numbers);
    }
    Some(symbols)
}

/// A box around text: left, top, right and bottom.
type Area = (f32, f32, f32, f32);

/// What a box of lyrics says: the whole of it read at once, or, where that
/// misses that there are several syllables in it, one by one.
fn syllables(page: &GrayImage, d: &Detection, sp: f32, ocr: &mut Ocr) -> Vec<Found> {
    let mut read = |area: Area| {
        let (text, sure) = ocr.read_box(page, area).ok()?;
        let kept = !text.trim().is_empty() && sure >= LYRICS_SURE;
        kept.then(|| Found {
            class: LYRICS.into(),
            score: d.score,
            x0: area.0 as f64,
            y0: area.1 as f64,
            x1: area.2 as f64,
            y1: area.3 as f64,
            text: Some(text),
        })
    };
    let all = (d.x0, d.y0, d.x1, d.y1);
    let whole = read(all);
    let said = whole.as_ref().and_then(|f| f.text.as_deref()).unwrap_or("");
    let count = said
        .split(|c: char| c.is_whitespace() || c == '-')
        .filter(|w| !w.is_empty())
        .count();
    let parts = apart(page, all, sp);
    if count >= parts.len() {
        whole.into_iter().collect()
    } else {
        parts.into_iter().filter_map(read).collect()
    }
}

/// How far apart two syllables are at least, in staff spaces: more than two
/// letters of one.
const SYLLABLE_GAP: f32 = 0.35;

/// The syllables in a box of lyrics, `sp` being a staff space: what is
/// printed there with a gap between, but for hyphens and lines.
fn apart(page: &GrayImage, (x0, y0, x1, y1): Area, sp: f32) -> Vec<Area> {
    let to = |v: f32, most: u32| (v.max(0.0) as u32).min(most);
    let (top, bottom) = (to(y0, page.height()), to(y1.ceil(), page.height()));
    let (left, right) = (to(x0, page.width()), to(x1.ceil(), page.width()));
    // Each run of ink: its first and last column, and its height.
    let mut runs: Vec<(u32, u32, u32, u32)> = Vec::new();
    for x in left..right {
        let mut ink = (top..bottom).filter(|&y| page.get_pixel(x, y).0[0] < 128);
        let Some(first) = ink.next() else { continue };
        let last = ink.next_back().unwrap_or(first);
        match runs.last_mut() {
            Some(run) if ((x - run.1) as f32) < SYLLABLE_GAP * sp => {
                *run = (run.0, x, run.2.min(first), run.3.max(last));
            }
            _ => runs.push((x, x, first, last)),
        }
    }
    if runs.len() < 2 {
        return vec![(x0, y0, x1, y1)];
    }
    let words = runs.iter().filter(|r| (r.3 - r.2) as f32 > 0.4 * sp);
    words
        .map(|r| (r.0 as f32, y0, r.1 as f32 + 1.0, y1))
        .collect()
}

/// What a box of `class` says. The text reader, whose reading is `text`,
/// knows chord symbols and music's signs, and `words` reads the reader of
/// titles and names, that is better at everything else.
fn in_words(
    class: &str,
    text: Option<String>,
    words: impl FnOnce() -> Option<(String, f32)>,
) -> Option<String> {
    let has_sign = |t: &String| t.chars().any(|c| "♭♮♯𝄪𝄫△Δø°♩♪𝅗𝅘𝅝".contains(c));
    let jump = |t: &String| transcribr_omr::is_jump(t);
    let chord = |t: &String| class == "text" && transcribr_omr::chord_sequence(t);
    if !matches!(class, "text" | "rehearsalText")
        || text.as_ref().is_some_and(|t| has_sign(t) || chord(t))
    {
        return text;
    }
    // A dashed line after the words is no part of them.
    let line = |c: char| c == '_' || c.is_whitespace();
    let read = words()
        .map(|(said, sure)| {
            let said: Vec<&str> = said.split(line).filter(|w| !w.is_empty()).collect();
            (said.join(" "), sure)
        })
        .filter(|(said, sure)| !said.is_empty() && *sure >= TEXT_SURE)
        .filter(|(said, _)| class != "text" || is_wordy(said));
    match read.map(|(said, _)| said) {
        Some(said) if text.as_ref().is_some_and(jump) && !jump(&said) => text,
        // A letter by itself in a frame.
        Some(said) if class == "rehearsalText" && said == "0" => Some("O".into()),
        Some(said) => Some(said),
        None => text,
    }
}

/// Whether `text` can be words, and not a scrap of a chord symbol written by
/// hand ("BMI", "Dm(7)", "ma 7") or of the music.
fn is_wordy(text: &str) -> bool {
    let plain: String = text
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    let quality = |t: &str| {
        ["maj", "mi", "ma", "m", "dim", "sus"].iter().any(|q| {
            t.strip_prefix(q).is_some_and(|rest| {
                rest.chars()
                    .all(|c| "il1".contains(c) || c.is_ascii_digit())
            })
        })
    };
    let root = plain.strip_prefix(|c: char| ('a'..='g').contains(&c) || c == '0');
    let flat = root.and_then(|r| r.strip_prefix('b'));
    let letters = plain.chars().filter(|c| c.is_alphabetic()).count();
    letters >= 3
        && ![Some(plain.as_str()), root, flat]
            .into_iter()
            .flatten()
            .any(quality)
}

/// The tuplet numbers printed in the gaps of the brackets among `found`,
/// as the reader of titles and names reads them.
fn tuplet_texts(page: &GrayImage, found: &[Found], sp: f64, ocr: &mut Ocr) -> Vec<Found> {
    let read = |(x0, x1, heights): (f64, f64, [f64; 2])| {
        heights
            .into_iter()
            .filter_map(|y| {
                let (x0, y0, x1, y1) = ink_around(page, (x0, x1), y, sp)?;
                let area = (x0 as f32, y0 as f32, x1 as f32, y1 as f32);
                let (text, sure) = ocr.read_box(page, area).ok()?;
                let text = text.replace(' ', "");
                transcribr_omr::tuplet_ratio(&text)?;
                (sure >= TEXT_SURE).then_some(Found {
                    class: transcribr_omr::learned::TUPLET_TEXT.into(),
                    score: sure,
                    x0,
                    y0,
                    x1,
                    y1,
                    text: Some(text),
                })
            })
            .max_by(|a, b| a.score.total_cmp(&b.score))
    };
    transcribr_omr::learned::bracket_gaps(found, sp)
        .into_iter()
        .filter_map(read)
        .collect()
}

/// The box of the ink between the columns `x`, in the rows around `y` that
/// have some without a break: a number printed there. `None` if it isn't as
/// high as one.
fn ink_around(page: &GrayImage, x: (f64, f64), y: f64, sp: f64) -> Option<(f64, f64, f64, f64)> {
    let clamp = |v: f64, size: u32| (v.round().max(0.0) as u32).min(size);
    // Not the ends of the bracket's line.
    let (left, right) = (
        clamp(x.0 + 0.1 * sp, page.width()),
        clamp(x.1 - 0.1 * sp, page.width()),
    );
    let (top, bottom) = (
        clamp(y - 1.4 * sp, page.height()),
        clamp(y + 1.4 * sp, page.height()),
    );
    let ink = |x: u32, y: u32| page.get_pixel(x, y).0[0] < 128;
    let row = |y: &u32| (left..right).any(|x| ink(x, *y));
    let middle = clamp(y, page.height());
    let near = (0.4 * sp) as u32;
    let start = (middle.saturating_sub(near).max(top)..(middle + near).min(bottom))
        .filter(row)
        .min_by_key(|y| y.abs_diff(middle))?;
    let y0 = (top..=start).rev().take_while(row).last()?;
    let y1 = (start..bottom).take_while(row).last()? + 1;
    let high = (y1 - y0) as f64 / sp;
    if !(0.6..=2.4).contains(&high) {
        return None;
    }
    let column = |x: &u32| (y0..y1).any(|y| ink(*x, y));
    let x0 = (left..right).find(column)?;
    let x1 = (left..right).rev().find(column)? + 1;
    Some((x0 as f64, y0 as f64, x1 as f64, y1 as f64))
}

/// Load → preprocess → layout and symbols (PLAN.md §3) for every page of
/// `inputs`, read as consecutive pages in the order given. `on_page` is
/// called as each page is done, before it's known which part each staff
/// belongs to.
pub fn recognize(
    inputs: &[PathBuf],
    on_page: impl FnMut(usize, &RecognizedPage),
) -> Result<Vec<RecognizedPage>, transcribr_input::InputError> {
    let read = recognize_while(inputs, |_, _| true, on_page)?;
    Ok(read.expect("nothing stops it"))
}

/// [`recognize`], asking `go_on` before each page, with its index and how
/// many there are. `None` once that says no.
pub fn recognize_while(
    inputs: &[PathBuf],
    mut go_on: impl FnMut(usize, usize) -> bool,
    mut on_page: impl FnMut(usize, &RecognizedPage),
) -> Result<Option<Vec<RecognizedPage>>, transcribr_input::InputError> {
    let mut pages = Vec::new();
    // Per page, its layout read exactly from the PDF's drawing, where
    // it draws music glyphs.
    let mut exact: Vec<Option<PageLayout>> = Vec::new();
    for input in inputs {
        let loaded = transcribr_input::load_pages(input)?;
        let mut read = vector_layouts(input);
        read.resize(loaded.len(), None);
        exact.extend(read);
        pages.extend(loaded);
    }
    let mut recognized = Vec::with_capacity(pages.len());
    for (index, page) in pages.iter().enumerate() {
        if !go_on(index, pages.len()) {
            return Ok(None);
        }
        if let Some(mut layout) = exact[index].take() {
            heading::set(&mut layout, page.gray.dimensions());
            let page = RecognizedPage {
                image: page.gray.clone(),
                display: page.gray.clone(),
                original: None,
                layout,
                dpi: page.dpi,
                angle: 0.0,
                flattened: false,
                exact: true,
            };
            on_page(index, &page);
            recognized.push(page);
            continue;
        }
        let page = read_scan(&page.gray, page.dpi);
        on_page(index, &page);
        recognized.push(page);
    }
    match_parts(&mut recognized);
    Ok(Some(recognized))
}

/// Puts a scanned page straight and reads it.
fn read_scan(gray: &GrayImage, dpi: f64) -> RecognizedPage {
    let mut straight = page::straight(gray);
    let staves = transcribr_omr::detect_staves(&straight.image);
    let mut found = symbols_by_staves(&straight.display, &staves);
    if let Some(symbols) = found
        .as_ref()
        .filter(|f| page::is_doubtful(f, staves.len()))
    {
        let turned = image::imageops::rotate180(&straight.display);
        let other = symbols_by_staves(&turned, &staves);
        if other
            .as_ref()
            .is_some_and(|o| page::is_upside_down(symbols, o))
        {
            straight = page::turn_around(straight);
            found = other;
        }
    }
    read_straight(gray, dpi, straight, found)
}

/// Reads one scanned page again from its `original`, put straight as a
/// person says. It is read on its own: which parts its staves are is told
/// as if there were no other pages.
pub fn read_adjusted(
    original: &GrayImage,
    dpi: f64,
    adjust: &Adjust,
) -> Result<RecognizedPage, String> {
    let straight = page::adjusted(original, adjust)?;
    let staves = transcribr_omr::detect_staves(&straight.image);
    let found = symbols_by_staves(&straight.display, &staves);
    let mut pages = [read_straight(original, dpi, straight, found)];
    match_parts(&mut pages);
    let [page] = pages;
    Ok(page)
}

/// Reads a page that was put straight, with the symbols `found` on it.
fn read_straight(
    gray: &GrayImage,
    dpi: f64,
    straight: page::Straight,
    found: Option<Vec<Found>>,
) -> RecognizedPage {
    let page::Straight {
        image,
        display,
        angle,
        flattened,
    } = straight;
    let mut layout = transcribr_omr::analyze_page_with(&image, found.as_deref());
    layout.header = read_header(&display, &layout);
    heading::set(&mut layout, display.dimensions());
    // The detector's boxes on the heading aren't the first staff's text.
    let music = found.and_then(|f| heading::without_heading(f, &layout));
    if let Some(music) = music {
        let header = std::mem::take(&mut layout.header);
        layout = transcribr_omr::analyze_page_with(&image, Some(&music));
        layout.header = header;
        heading::set(&mut layout, display.dimensions());
    }
    RecognizedPage {
        original: (display != *gray).then(|| gray.clone()),
        image,
        display,
        layout,
        dpi,
        angle,
        flattened,
        exact: false,
    }
}

/// Says which part each staff of a document's pages belongs to, reading
/// the names beside the staves of scans if it matters: if the number of
/// staves changes.
fn match_parts(pages: &mut [RecognizedPage]) {
    if parts::staves_change(pages.iter().map(|p| &p.layout)) {
        for page in pages.iter_mut().filter(|p| !p.exact) {
            read_names(&page.display, &mut page.layout, usize::MAX);
        }
    }
    let mut layouts: Vec<&mut PageLayout> = pages.iter_mut().map(|p| &mut p.layout).collect();
    parts::assign(&mut layouts);
    // Else they only say what the parts are played on: the first line does.
    let first = pages.iter_mut().find(|p| !p.layout.systems.is_empty());
    if let Some(page) = first.filter(|p| !p.exact) {
        let system = &page.layout.systems[0];
        if system.staves.len() > 1 && system.looks.is_empty() {
            read_names(&page.display, &mut page.layout, 1);
        }
    }
}

/// Reads the names printed left of the staves of a scanned `page`, on its
/// first `lines` lines of music.
fn read_names(page: &GrayImage, layout: &mut PageLayout, lines: usize) {
    let Some(mut ocr) = ocr().and_then(|o| o.lock().ok()) else {
        return;
    };
    let staves = &layout.staves;
    for system in layout.systems.iter_mut().take(lines) {
        let own: Vec<_> = system.staves.iter().map(|&i| &staves[i]).collect();
        let (Some(first), Some(last)) = (own.first(), own.last()) else {
            continue;
        };
        let sp = first.staff.staff_space;
        let left = own.iter().map(|s| s.left).min().unwrap_or(0);
        let top = (first.staff.top() - 2.0 * sp).max(0.0) as u32;
        let bottom = ((last.staff.bottom() + 2.0 * sp).max(0.0) as u32).min(page.height());
        // No room for a name.
        if (left as f64) < 2.0 * sp || bottom <= top {
            continue;
        }
        let beside = image::imageops::crop_imm(page, 0, top, left, bottom - top).to_image();
        let lines = ocr.read(&beside).unwrap_or_default();
        let bounds: Vec<(f64, f64)> = own
            .iter()
            .map(|s| (s.staff.top() - top as f64, s.staff.bottom() - top as f64))
            .collect();
        let lines: Vec<(f64, &str)> = lines
            .iter()
            .filter(|l| l.sure >= HEADER_SURE)
            .map(|l| ((l.y0 + l.y1) as f64 / 2.0, l.text.trim()))
            .collect();
        system.looks = names_beside(&bounds, &lines, sp)
            .into_iter()
            .enumerate()
            .map(|(k, name)| parts::look_of(system, k, name))
            .collect();
    }
}

/// The name of each of the staves from and to these rows, out of `lines`
/// of text (their middle row, and what they say, from the top). One
/// between two staves is both's: a piano's, beside its brace.
fn names_beside(staves: &[(f64, f64)], lines: &[(f64, &str)], sp: f64) -> Vec<String> {
    let mut names = vec![String::new(); staves.len()];
    for &(y, text) in lines {
        let beside = |&(top, bottom): &(f64, f64)| y > top - 1.5 * sp && y < bottom + 1.5 * sp;
        let over = staves.iter().rposition(|s| s.1 < y);
        let of = match (staves.iter().position(beside), over) {
            (Some(k), _) => k..k + 1,
            (None, Some(k)) if k + 1 < staves.len() => k..k + 2,
            _ => continue,
        };
        for name in &mut names[of] {
            if !name.is_empty() {
                name.push(' ');
            }
            name.push_str(text);
        }
    }
    names
}

/// The review session for recognized pages, with the parts of a full score
/// named as beside their staves, no instrument set for a single part, and
/// the bars that surely play the same linked ([`Session::link_lookalikes`]).
pub fn session(pages: &[RecognizedPage]) -> Session {
    let raw: Vec<_> = pages.iter().map(|p| p.layout.to_raw_page()).collect();
    let mut session = Session::from_pages(&raw);
    session.link_lookalikes();
    name_parts(&mut session, pages);
    session
}

/// Names the parts of a full score, and what they are played on, by what is
/// printed beside their staves the first time it is.
fn name_parts(session: &mut Session, pages: &[RecognizedPage]) {
    if session.parts.len() < 2 {
        return;
    }
    let mut names: Vec<Option<String>> = vec![None; session.parts.len()];
    for system in pages.iter().flat_map(|p| &p.layout.systems) {
        for (k, look) in system.looks.iter().enumerate() {
            let part = system.parts.get(k).copied().unwrap_or(k);
            let label = look.label.trim();
            if let Some(name) = names.get_mut(part).filter(|n| n.is_none()) {
                *name = (!label.is_empty()).then(|| label.to_string());
            }
        }
    }
    let first = |p: &transcribr_sanitize::SessionPart| p.measures.first().map(|m| m.attributes);
    let mut keys = session.parts.iter().map(|p| first(p).and_then(|a| a.key));
    let one_key = keys.next().is_none_or(|own| keys.all(|k| k == own));
    let played = instrument::of_staves(&names, one_key);
    for (index, (name, instrument)) in names.into_iter().zip(played).enumerate() {
        // As for a single part: no wind part is in the octave-down clef.
        let in_8vb = first(&session.parts[index])
            .and_then(|a| a.clef)
            .is_some_and(|c| c.octave_change != 0);
        session.parts[index].label = name;
        let instrument = instrument.filter(|i| !(in_8vb && i.transpose.is_some()));
        session.set_instrument_of(index, instrument.map(|i| i.name.to_string()));
    }
    join_hands(session);
}

/// Makes one part of two staves next to each other that are called the same
/// and are for an instrument that has two, the lower one in another clef.
/// More that are alike could be two pianos: those are left apart.
fn join_hands(session: &mut Session) {
    let clef = |p: &transcribr_sanitize::SessionPart| {
        let first = p.measures.first();
        first.and_then(|m| m.attributes.clef).map(|c| c.sign)
    };
    let hands = |a: usize, b: usize| {
        let (Some(a_part), Some(b_part)) = (session.parts.get(a), session.parts.get(b)) else {
            return false;
        };
        let own = session.instrument_of(a).and_then(instrument::parse);
        own.is_some_and(instrument::has_staves)
            && session.instrument_of(a) == session.instrument_of(b)
            && a_part.label == b_part.label
    };
    let pairs: Vec<usize> = (1..session.parts.len())
        .filter(|&i| {
            hands(i - 1, i)
                && !(i >= 2 && hands(i - 2, i - 1))
                && !hands(i, i + 1)
                && clef(&session.parts[i - 1]) != clef(&session.parts[i])
        })
        .collect();
    for i in pairs {
        session.parts[i].joined = true;
    }
}

/// The instrument that the first input's file name, the part name on the
/// page or the folder's name suggests for `session`, if it has a single part. A transposing instrument is not
/// suggested for a part in the octave-down treble clef: that's a tenor
/// voice, and no wind part is written that way.
pub fn guess_instrument(session: &Session, inputs: &[PathBuf]) -> Option<Instrument> {
    if session.parts.len() != 1 {
        return None;
    }
    let guess = instrument::guess(inputs.first()?, session.heading.part.as_deref())?;
    let score = session.score();
    let in_8vb = score.parts()[0].measures()[0]
        .attributes()
        .clef
        .is_some_and(|c| c.octave_change() != 0);
    (!(in_8vb && guess.transpose.is_some())).then_some(guess)
}

/// The score to write: the session's chosen readings, with each part
/// transposed for what it is played on and named by [`part_name`]. Also what
/// a single part is played on.
pub fn output_score(session: &Session) -> (Score, Option<Instrument>) {
    let mut score = session.score();
    let mut only = None;
    for part in 0..score.parts().len() {
        let instrument = session.instrument_of(part).and_then(instrument::parse);
        only = instrument;
        if let Some(name) = part_name(session, part) {
            let sound = instrument.map(|i| i.sound_as(&name));
            score = score
                .with_instrument(part, name, transpose_of(session, part))
                .with_sound(part, sound);
        } else if let Some(transpose) = transpose_of(session, part) {
            // Called as it was.
            let name = score.parts()[part].name().to_string();
            score = score.with_instrument(part, name, Some(transpose));
        }
    }
    let only = only.filter(|_| score.parts().len() == 1);
    (score, only)
}

/// How far from what is written `part` sounds.
pub fn transpose_of(session: &Session, part: usize) -> Option<transcribr_ir::Transpose> {
    transposes(&session.players()).get(part).copied().flatten()
}

/// How far from what is written each part sounds: a further staff of an
/// instrument as its first.
pub fn transposes(
    players: &[transcribr_sanitize::Player],
) -> Vec<Option<transcribr_ir::Transpose>> {
    let mut all: Vec<Option<transcribr_ir::Transpose>> = Vec::new();
    for player in players {
        let instrument = player.instrument.as_deref().and_then(instrument::parse);
        let own = instrument::transposes(instrument, player.transposition.as_deref());
        all.push(match all.last() {
            Some(&above) if player.joined => above,
            _ => own,
        });
    }
    all
}

/// What `part` is called in the score: what a person called it or is printed
/// beside its staff, or for a single part over the music ("Alto Sax 1") if
/// that is the same instrument, or else what it is played on. `None` if
/// nothing is known.
pub fn part_name(session: &Session, part: usize) -> Option<String> {
    let label = session.parts.get(part)?.label.clone();
    let instrument = session.instrument_of(part).and_then(instrument::parse);
    let printed = session.heading.part.as_deref().filter(|p| {
        let own = instrument
            .is_none_or(|i| instrument::parse(p).is_none_or(|printed| printed.name == i.name));
        own && session.parts.len() == 1
    });
    label
        .or_else(|| printed.map(str::to_string))
        .or_else(|| instrument.map(|i| i.name.to_string()))
}

/// A score written out and verified.
pub struct Written {
    pub bytes: Vec<u8>,
    /// Verification failed and a blank skeleton was written instead.
    pub fell_back_to_skeleton: bool,
}

/// Writes `score`, that of `session` ([`output_score`]), with the staves of
/// one instrument as one part.
pub fn write_session(session: &Session, score: &Score, mxl: bool) -> Written {
    let joined: Vec<bool> = session.parts.iter().map(|p| p.joined).collect();
    write_joined(score, &joined, mxl)
}

/// Writes `score` as MusicXML, or as compressed `.mxl` if `mxl` is set,
/// through [`transcribr_musicxml::write_verified`].
pub fn write(score: &Score, mxl: bool) -> Written {
    write_joined(score, &[], mxl)
}

fn write_joined(score: &Score, joined: &[bool], mxl: bool) -> Written {
    let mut verified = transcribr_musicxml::write_verified(score);
    verified.musicxml = transcribr_musicxml::join_staves(&verified.musicxml, joined);
    let bytes = if mxl {
        transcribr_musicxml::write_mxl(&verified.musicxml)
            .unwrap_or_else(|e| panic!("writing .mxl container failed: {e}"))
    } else {
        verified.musicxml.into_bytes()
    };
    Written {
        bytes,
        fell_back_to_skeleton: verified.fell_back_to_skeleton,
    }
}

/// Whether `path` asks for compressed output.
pub fn is_mxl(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mxl"))
}

/// A measure to show as notation: a verified MusicXML score with the
/// clef, key and time in force there. Around the measure are the ones
/// that ties and slurs lead in from and out to, if any, so that those, and
/// an accidental a tie carries in, are written as they will be in the score.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snippet {
    pub musicxml: String,
    /// Which of the score's measures it is, counting from 1.
    pub measure: usize,
}

/// One measure of `part` as reading `reading` would write it, for
/// showing the reading as notation. `None` if there is no such measure or
/// reading.
pub fn reading_musicxml(
    session: &Session,
    part: usize,
    measure: usize,
    reading: usize,
) -> Option<Snippet> {
    let m = session.parts.get(part)?.measures.get(measure)?;
    let reading = m.readings.get(reading)?;
    Some(snippet(session, part, measure, reading).0)
}

/// A measure to draw where it is on its page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacedSnippet {
    pub snippet: Snippet,
    /// How many bars its rest is, if more than one: the snippet has it as
    /// a single bar.
    pub bars: u32,
    /// Whether its clef, key and time belong at its start on the page:
    /// the snippet always states them.
    pub clef: bool,
    pub key: bool,
    pub time: bool,
    /// Whether a hairpin goes on into it from the measure before, and from
    /// it into the next: its first and last are cut at the barline.
    pub hairpins: (bool, bool),
}

/// One measure of `part` as the score has it now, for drawing it over
/// its place on the page. `None` if there is no such measure.
pub fn placed_musicxml(session: &Session, part: usize, measure: usize) -> Option<PlacedSnippet> {
    let source = session.parts.get(part)?;
    let m = source.measures.get(measure)?;
    let line_start = measure == 0 || m.new_system;
    Some(PlacedSnippet {
        snippet: snippet(session, part, measure, source.reading(measure)).0,
        bars: m.count.max(1),
        clef: line_start || m.attributes.clef.is_some(),
        key: line_start || m.attributes.key.is_some(),
        time: m.attributes.time.is_some(),
        hairpins: session.hairpins_across(part, measure),
    })
}

/// [`reading_musicxml`] for a reading written by hand, which isn't in
/// the session yet: an error if it doesn't fit the measure or can't be
/// written.
pub fn draft_musicxml(
    session: &Session,
    part: usize,
    measure: usize,
    reading: &Reading,
) -> Result<Snippet, ChoiceError> {
    let m = session
        .parts
        .get(part)
        .ok_or(ChoiceError::NoPart(part))?
        .measures
        .get(measure)
        .ok_or(ChoiceError::NoMeasure { part, measure })?;
    let invalid = |error| ChoiceError::Invalid {
        part,
        measure,
        error,
    };
    m.check(reading).map_err(invalid)?;
    let (snippet, fell_back_to_skeleton) = snippet(session, part, measure, reading);
    if fell_back_to_skeleton {
        return Err(invalid(ReadingError::Unwritable));
    }
    Ok(snippet)
}

/// [`Session::edit`], once [`draft_musicxml`] has checked that the
/// reading can be written: one that can't would blank the whole score.
pub fn edit(
    session: &mut Session,
    part: usize,
    measure: usize,
    reading: Reading,
) -> Result<usize, ChoiceError> {
    draft_musicxml(session, part, measure, &reading)?;
    session.edit(part, measure, reading)
}

/// [`Session::set_markings`], if the part can still be written with them:
/// if it couldn't, the whole score would come out blank.
pub fn set_markings(
    session: &mut Session,
    part: usize,
    measure: usize,
    markings: &[Marking],
) -> Result<(), ChoiceError> {
    let mut marked = session.clone();
    marked.set_markings(part, measure, markings)?;
    let alone = Session {
        parts: vec![marked.parts[part].clone()],
        instrument: None,
        heading: Default::default(),
    };
    if transcribr_musicxml::write_verified(&alone.score()).fell_back_to_skeleton {
        return Err(ChoiceError::Unmarkable {
            part,
            measure,
            reason: "the score can't be written with these",
        });
    }
    *session = marked;
    Ok(())
}

/// How many measures back a chain of ties is followed for the accidental
/// it carries.
const LONGEST_CHAIN: usize = 8;

/// `part`'s measure `measure` (which must exist) as `reading` would write
/// it, and whether it couldn't be written, leaving a blank one.
fn snippet(session: &Session, part: usize, measure: usize, reading: &Reading) -> (Snippet, bool) {
    let source = &session.parts[part];
    let in_force = |at: usize| {
        let mut a = Attributes::default();
        for earlier in &source.measures[..=at] {
            let e = earlier.attributes;
            a.clef = e.clef.or(a.clef);
            a.key = e.key.or(a.key);
            a.time = e.time.or(a.time);
        }
        a
    };
    let alone = |at: usize, reading: Reading, attributes: Attributes| {
        let mut one = source.measures[at].clone();
        one.attributes = attributes;
        one.new_system = false;
        one.count = 1;
        one.multi_rest = false;
        one.markings = session.markings_alone(part, at);
        one.readings = vec![reading];
        one.chosen = 0;
        one.same_as = None;
        // Shown as a candidate, not as something to review.
        one.reviewed = true;
        one
    };
    // `measures` are those from `first` on, and one more if `onward`.
    let write =
        |mut measures: Vec<transcribr_sanitize::SessionMeasure>, first: usize, onward: bool| {
            for (at, end) in session.slurs_around(part, first, measure, onward) {
                if let Some(m) = measures.get_mut(at) {
                    m.markings.push(end);
                }
            }
            let score = Session {
                parts: vec![transcribr_sanitize::SessionPart {
                    name: String::new(),
                    label: None,
                    instrument: None,
                    transposition: None,
                    joined: false,
                    measures,
                }],
                instrument: None,
                heading: Default::default(),
            }
            .score();
            transcribr_musicxml::write_beamed(&score)
        };

    // The measures before, as far back as ties lead on into this one.
    let mut first = measure;
    while first > 0
        && measure - first < LONGEST_CHAIN
        && ties_on(source.reading(first - 1))
        && (first == measure || held_through(source.reading(first)))
    {
        first -= 1;
    }
    // Or the one that a slur leads in from.
    let (into, on) = session.slurs_across(part, measure);
    if first == measure && !into.is_empty() {
        first -= 1;
    }
    let after = led_to(reading, source.measures[measure].length, &on);
    if first < measure || after.is_some() {
        let mut measures: Vec<_> = (first..measure)
            .map(|at| alone(at, source.reading(at).clone(), in_force(at)))
            .collect();
        measures.push(alone(measure, reading.clone(), in_force(measure)));
        let onward = after.is_some();
        if let Some(after) = after {
            let mut next = alone(measure, after, Attributes::default());
            next.chords.clear();
            next.markings.clear();
            next.structure = Default::default();
            measures.push(next);
        }
        let written = write(measures, first, onward);
        if !written.fell_back_to_skeleton {
            let snippet = Snippet {
                musicxml: written.musicxml,
                measure: measure - first + 1,
            };
            return (snippet, false);
        }
    }
    let alone = alone(measure, reading.clone(), in_force(measure));
    let written = write(vec![alone], measure, false);
    let snippet = Snippet {
        musicxml: written.musicxml,
        measure: 1,
    };
    (snippet, written.fell_back_to_skeleton)
}

/// The notes a voice's last event ties on to the next measure.
fn tied_out(voice: &ReadingVoice) -> &[SessionPitch] {
    match voice.events.last() {
        Some(ReadingEvent::Notes { tied, .. }) => tied,
        _ => &[],
    }
}

fn ties_on(reading: &Reading) -> bool {
    reading.voices.iter().any(|v| !tied_out(v).is_empty())
}

/// Whether a voice is one note through the measure, tied on: a tie into
/// it may carry an accidental further.
fn held_through(reading: &Reading) -> bool {
    let mut voices = reading.voices.iter();
    voices.any(|v| v.events.len() == 1 && !tied_out(v).is_empty())
}

/// A measure of `length` starting with the notes `reading` ties on to, and
/// in the voices `slurred` on, with a note where theirs ends: for its ties
/// and slurs to lead to whatever the next measure was read as (it may not
/// be right yet). `None` if nothing leads on.
fn led_to(reading: &Reading, length: Fraction, slurred: &[usize]) -> Option<Reading> {
    let last_notes = |voice: &ReadingVoice| {
        voice.events.iter().rev().find_map(|e| match e {
            ReadingEvent::Notes { pitches, .. } => Some(pitches.clone()),
            ReadingEvent::Rest { .. } => None,
        })
    };
    let led: Vec<Vec<SessionPitch>> = reading
        .voices
        .iter()
        .enumerate()
        .map(|(v, voice)| match tied_out(voice) {
            [] if slurred.contains(&v) => last_notes(voice).unwrap_or_default(),
            tied => tied.to_vec(),
        })
        .collect();
    if led.iter().all(Vec::is_empty) {
        return None;
    }
    // The length in plain note values, longest first.
    let mut values = Vec::new();
    let mut left = length;
    for k in 0..=6 {
        let den = 1i64 << k;
        while left.num * den >= left.den {
            values.push(Fraction { num: 1, den });
            left = Fraction {
                num: left.num * den - left.den,
                den: left.den * den,
            };
        }
    }
    let voices = led
        .iter()
        .map(|led| {
            let events = values.iter().enumerate().map(|(i, &duration)| {
                if i > 0 || led.is_empty() {
                    return ReadingEvent::Rest {
                        duration,
                        marks: Vec::new(),
                    };
                }
                ReadingEvent::Notes {
                    marks: Vec::new(),
                    duration,
                    pitches: led.clone(),
                    tied: Vec::new(),
                    slash: false,
                    cross: false,
                }
            });
            ReadingVoice {
                events: events.collect(),
                tuplets: Vec::new(),
            }
        })
        .collect();
    Some(Reading {
        voices,
        flags: Vec::new(),
        ..reading.clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scraps_of_chords_are_not_words() {
        for scrap in [
            "BMI", "DmI(7)", "MI'", "(ma 7)", "0mIll", "F#mi7", "Ebmaj7", "b9", "xo",
        ] {
            assert!(!is_wordy(scrap), "{scrap}");
        }
        for text in [
            "Slow",
            "Solo",
            "Medium",
            "Ej för långsamt",
            "dim. poco",
            "Fine",
            "BRIDGE",
        ] {
            assert!(is_wordy(text), "{text}");
        }
    }

    #[test]
    fn words_are_read_by_the_reader_that_knows_them() {
        let said = |class: &str, own: Option<&str>, words: Option<(&str, f32)>| {
            in_words(class, own.map(String::from), || {
                words.map(|(t, s)| (t.to_string(), s))
            })
        };
        let some = |t: &str| Some(t.to_string());
        assert_eq!(
            said("text", some("otro").as_deref(), Some(("OUTRO", 0.9))),
            some("OUTRO")
        );
        assert_eq!(said("rehearsalText", None, Some(("0", 0.6))), some("O"));
        // Music's signs, chord symbols and jumps are the other's.
        assert_eq!(
            said("text", Some("♩=120"), Some(("J=120", 0.9))),
            some("♩=120")
        );
        assert_eq!(
            said("chordText", Some("B♭7"), Some(("Bb7", 0.9))),
            some("B♭7")
        );
        assert_eq!(
            said("text", Some("D.S. al Coda"), Some(("Os al Coda", 0.9))),
            some("D.S. al Coda")
        );
        // Not when it isn't sure.
        assert_eq!(said("text", Some("Solo"), Some(("S§", 0.3))), some("Solo"));
    }

    use transcribr_ir::Rational;
    use transcribr_sanitize::{
        Bounds, RawEvent, RawEventKind, RawHead, RawMeasure, RawPage, RawStaff, RawSystem,
    };

    fn note(position: i32, duration: (i64, i64), tied: bool) -> RawEvent {
        RawEvent {
            marks: Vec::new(),
            kind: RawEventKind::Notes(vec![RawHead {
                tied,
                ..RawHead::plain(position)
            }]),
            durations: vec![(Rational::new(duration.0, duration.1), 0.0)],
            tuplet: None,
            voice: None,
            x: 0,
        }
    }

    /// Two systems of a single staff: full measures, a short one (to
    /// flag), a tie across the barline and a time change.
    fn page() -> RawPage {
        let bounds = Some(Bounds {
            x0: 10,
            y0: 20,
            x1: 110,
            y1: 60,
        });
        let quarters = |n: usize, tied_last: bool| {
            (0..n)
                .map(|i| note(i as i32, (1, 4), tied_last && i + 1 == n))
                .collect()
        };
        let first = RawMeasure {
            bounds,
            clef: Some(transcribr_sanitize::RawClef::Treble),
            key: Some(-2),
            time: Some((4, 4)),
            events: quarters(4, true),
            ..RawMeasure::default()
        };
        let staff = |measures| RawSystem {
            staves: vec![RawStaff { measures }],
            parts: Vec::new(),
        };
        RawPage {
            heading: Default::default(),
            systems: vec![
                staff(vec![
                    first,
                    RawMeasure {
                        bounds,
                        events: quarters(3, false),
                        ..RawMeasure::default()
                    },
                ]),
                staff(vec![
                    RawMeasure {
                        bounds,
                        time: Some((3, 4)),
                        events: quarters(3, false),
                        ..RawMeasure::default()
                    },
                    RawMeasure::default(),
                ]),
            ],
        }
    }

    #[test]
    fn every_reading_writes_a_verified_measure() {
        let session = Session::from_pages(&[page()]);
        assert!(!session.flagged().is_empty());
        for (p, part) in session.parts.iter().enumerate() {
            for (m, measure) in part.measures.iter().enumerate() {
                for (r, reading) in measure.readings.iter().enumerate() {
                    let Snippet {
                        musicxml: xml,
                        measure: shown,
                    } = reading_musicxml(&session, p, m, r).unwrap();
                    let at = format!("part {p} measure {m} reading {r}");
                    assert!(transcribr_musicxml::check_musicxml(&xml).is_ok(), "{at}");
                    // With its neighbours where ties cross the barlines.
                    let count = xml.matches("<measure ").count();
                    let empty = reading.voices.is_empty();
                    let expected = match m {
                        0 if !empty => (2, 1),
                        1 => (2, 2),
                        _ => (1, 1),
                    };
                    assert_eq!((count, shown), expected, "{at}");
                    assert!(xml.contains("<clef>") && xml.contains("<time>"), "{at}");
                    assert!(!xml.contains(">?</words>"), "{at}: shown unflagged");
                }
            }
        }
        assert!(reading_musicxml(&session, 0, 99, 0).is_none());
        assert!(reading_musicxml(&session, 0, 0, 99).is_none());
    }

    #[test]
    fn a_reading_that_cant_be_written_is_refused() {
        let mut session = Session::from_pages(&[page()]);
        let before = session.clone();
        let mut reading = session.parts[0].measures[0].readings[0].clone();
        let ReadingEvent::Notes { pitches, .. } = reading.voices[0].events[0].clone() else {
            panic!("the first measure starts with a note");
        };
        let note = |num, den| ReadingEvent::Notes {
            marks: Vec::new(),
            duration: Fraction { num, den },
            pitches: pitches.clone(),
            tied: Vec::new(),
            slash: false,
            cross: false,
        };
        // Five eighths add up with a dotted quarter, but aren't one note.
        reading.voices[0].events = vec![note(5, 8), note(3, 8)];
        reading.voices[0].tuplets.clear();
        assert_eq!(
            edit(&mut session, 0, 0, reading.clone()),
            Err(ChoiceError::Invalid {
                part: 0,
                measure: 0,
                error: ReadingError::Unwritable
            })
        );
        assert_eq!(session, before);

        reading.voices[0].events = vec![note(1, 2), note(3, 8), note(1, 8)];
        let shown = draft_musicxml(&session, 0, 0, &reading).unwrap();
        assert!(shown.musicxml.contains("<dot/>"), "{}", shown.musicxml);
        let index = edit(&mut session, 0, 0, reading).unwrap();
        assert_eq!(reading_musicxml(&session, 0, 0, index).unwrap(), shown);
        assert!(!session.flagged().contains(&(0, 0)));
    }

    #[test]
    fn a_voice_can_be_added_or_removed_by_hand() {
        let mut session = Session::from_pages(&[page()]);
        let mut reading = session.parts[0].measures[0].readings[0].clone();
        assert_eq!(reading.voices.len(), 1);
        // A second voice resting through the bar.
        reading.voices.push(ReadingVoice {
            events: vec![ReadingEvent::Rest {
                marks: Vec::new(),
                duration: Fraction { num: 1, den: 1 },
            }],
            tuplets: Vec::new(),
        });
        let xml = draft_musicxml(&session, 0, 0, &reading).unwrap().musicxml;
        assert!(xml.contains("<backup>"), "{xml}");
        assert!(xml.contains("<voice>2</voice>"), "{xml}");
        let index = edit(&mut session, 0, 0, reading.clone()).unwrap();
        assert_eq!(session.parts[0].measures[0].readings[index].voices.len(), 2);

        // And taken away again.
        reading.voices.remove(0);
        let index = edit(&mut session, 0, 0, reading).unwrap();
        let xml = reading_musicxml(&session, 0, 0, index).unwrap().musicxml;
        assert!(!xml.contains("<voice>2</voice>"), "{xml}");
    }

    /// The part of a snippet that is the measure it shows.
    fn shown(snippet: &Snippet) -> &str {
        let xml = &snippet.musicxml;
        let measure = xml.split("<measure ").nth(snippet.measure).unwrap();
        measure.split("</measure>").next().unwrap()
    }

    #[test]
    fn ties_across_the_barlines_are_shown() {
        let session = Session::from_pages(&[page()]);
        // Tied on from the first measure, though the second doesn't start
        // with that note as read.
        let first = reading_musicxml(&session, 0, 0, 0).unwrap();
        let xml = shown(&first);
        assert_eq!(xml.matches(r#"<tied type="start"/>"#).count(), 1, "{xml}");

        // Into the second, once it does.
        let Some(ReadingEvent::Notes { pitches, tied, .. }) =
            session.parts[0].reading(0).voices[0].events.last().cloned()
        else {
            panic!("the first measure ends with a note");
        };
        assert!(!tied.is_empty());
        let half = |pitches| ReadingEvent::Notes {
            marks: Vec::new(),
            duration: Fraction { num: 1, den: 2 },
            pitches,
            tied: Vec::new(),
            slash: false,
            cross: false,
        };
        let mut reading = session.parts[0].measures[1].readings[0].clone();
        reading.voices[0].events = vec![half(pitches.clone()), half(pitches)];
        reading.voices[0].tuplets.clear();
        let draft = draft_musicxml(&session, 0, 1, &reading).unwrap();
        let xml = shown(&draft);
        assert_eq!(xml.matches(r#"<tied type="stop"/>"#).count(), 1, "{xml}");
        assert!(!xml.contains(r#"<tied type="start"/>"#), "{xml}");
    }

    #[test]
    fn an_accidental_tied_in_is_shown_as_it_will_be_written() {
        // An F natural held through a whole measure into the next, where
        // F is sharp by the key: only that tie says it's natural there.
        let held = |tied, accidental| RawEvent {
            kind: RawEventKind::Notes(vec![RawHead {
                tied,
                accidental,
                ..RawHead::plain(1)
            }]),
            ..note(1, (1, 1), false)
        };
        let measure = |event| RawMeasure {
            events: vec![event],
            ..RawMeasure::default()
        };
        let start = RawMeasure {
            clef: Some(transcribr_sanitize::RawClef::Treble),
            key: Some(1),
            time: Some((4, 4)),
            ..measure(held(true, Some(0)))
        };
        let measures = vec![start, measure(held(true, None)), measure(held(false, None))];
        let session = Session::from_pages(&[RawPage {
            heading: Default::default(),
            systems: vec![RawSystem {
                staves: vec![RawStaff { measures }],
                parts: Vec::new(),
            }],
        }]);
        for (m, sharp, natural) in [(0, 0, 1), (1, 0, 0), (2, 0, 0)] {
            let snippet = reading_musicxml(&session, 0, m, 0).unwrap();
            let xml = shown(&snippet);
            let count = |text| xml.matches(text).count();
            assert_eq!(count("<alter>1</alter>"), sharp, "measure {m}: {xml}");
            assert_eq!(count(">natural<"), natural, "measure {m}: {xml}");
            assert_eq!(count(r#"<tied type="stop"/>"#), usize::from(m > 0), "{xml}");
            assert_eq!(
                count(r#"<tied type="start"/>"#),
                usize::from(m < 2),
                "{xml}"
            );
        }
    }

    #[test]
    fn snippets_carry_the_time_in_force() {
        let session = Session::from_pages(&[page()]);
        let xml = reading_musicxml(&session, 0, 3, 0).unwrap().musicxml;
        assert!(xml.contains("<beats>3</beats>"), "{xml}");
        assert!(xml.contains("<fifths>-2</fifths>"), "{xml}");
    }

    #[test]
    fn a_placed_measure_shows_what_the_page_does() {
        let mut session = Session::from_pages(&[page()]);
        let shown = |session: &Session, m| {
            let p = placed_musicxml(session, 0, m).unwrap();
            (p.clef, p.key, p.time)
        };
        assert_eq!(shown(&session, 0), (true, true, true));
        assert_eq!(shown(&session, 1), (false, false, false));
        // The second line, in a new time.
        assert_eq!(shown(&session, 2), (true, true, true));
        assert_eq!(shown(&session, 3), (false, false, false));
        assert!(placed_musicxml(&session, 0, 9).is_none());

        // It is the reading chosen, or that of the measure it follows.
        let last = session.parts[0].measures[1].readings.len() - 1;
        session.choose(0, 1, last).unwrap();
        let placed = placed_musicxml(&session, 0, 1).unwrap();
        assert_eq!(Some(placed.snippet), reading_musicxml(&session, 0, 1, last));
        session.link(0, 1, 0).unwrap();
        let placed = placed_musicxml(&session, 0, 1).unwrap().snippet;
        assert!(placed.musicxml.contains("<pitch>"));
        session.unlink(0, 1).unwrap();

        // A multi-bar rest is one bar, with its count.
        session.parts[0].measures[3].count = 5;
        let placed = placed_musicxml(&session, 0, 3).unwrap();
        assert_eq!((placed.bars, placed.snippet.measure), (5, 1));
        assert_eq!(placed.snippet.musicxml.matches("<measure ").count(), 1);
    }

    #[test]
    fn written_output_round_trips() {
        let session = Session::from_pages(&[page()]);
        let (score, _) = output_score(&session);
        let plain = write(&score, false);
        assert!(!plain.fell_back_to_skeleton);
        let mxl = write(&score, true);
        assert_eq!(&mxl.bytes[..2], b"PK");
        assert!(is_mxl(Path::new("a/b.MXL")));
        assert!(!is_mxl(Path::new("a/b.musicxml")));
    }

    #[test]
    fn a_bar_shows_the_slurs_across_its_barlines() {
        let mut session = Session::from_pages(&[page()]);
        let at = |num, den| Fraction { num, den };
        let slur = Marking {
            offset: at(1, 4),
            below: false,
            kind: transcribr_sanitize::MarkingKind::Slur {
                voice: 0,
                to_measure: 2,
                to: at(1, 4),
            },
        };
        set_markings(&mut session, 0, 0, &[slur]).unwrap();
        // How many slurs start and stop in each measure of a bar's snippet,
        // and which is the bar.
        let shown = |measure| {
            let snippet = placed_musicxml(&session, 0, measure).unwrap().snippet;
            let ends: Vec<(usize, usize)> = snippet
                .musicxml
                .split("<measure ")
                .skip(1)
                .map(|m| {
                    let count = |kind: &str| {
                        m.matches(&format!("<slur number=\"1\" type=\"{kind}\""))
                            .count()
                    };
                    (count("start"), count("stop"))
                })
                .collect();
            (ends, snippet.measure)
        };
        assert_eq!(shown(0), (vec![(1, 0), (0, 1)], 1));
        assert_eq!(shown(1), (vec![(1, 0), (0, 0), (0, 1)], 2));
        assert_eq!(shown(2), (vec![(1, 0), (0, 1)], 2));
        assert_eq!(shown(3).0, vec![(0, 0)]);
    }

    #[test]
    fn names_go_to_the_staves_they_are_beside() {
        let staves = [(20.0, 60.0), (120.0, 160.0), (220.0, 260.0)];
        let lines = [
            (30.0, "Solo"),
            (50.0, "Violin"),
            (190.0, "Piano"),
            (400.0, "x"),
        ];
        assert_eq!(
            names_beside(&staves, &lines, 10.0),
            ["Solo Violin", "Piano", "Piano"]
        );
    }
}

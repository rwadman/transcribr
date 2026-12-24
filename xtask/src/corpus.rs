//! `cargo xtask corpus`: build the local test corpus described in PLAN.md §5.
//!
//! Sources are only ever read. Everything is written under `corpus/` (git-ignored), plus the
//! small `corpus.manifest.toml` at the workspace root.

use crate::degrade::{self, DegradeParams};
use crate::musescore::{JobEntry, MuseScore};
use crate::musicxml::{self, Stats};
use crate::pdf::{self, PdfInfo};
use crate::util::*;
use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Style variants: (name, music font, music text font). All of them also turn on multi-measure rests.
const STYLES: &[(&str, &str, &str)] = &[
    ("bravura", "Bravura", "Bravura Text"),
    ("petaluma", "Petaluma", "Petaluma Text"),
    ("musejazz", "MuseJazz", "MuseJazz Text"),
];

const EXAMPLE_CONFIG: &str = r#"# Folders the corpus is built from. They are only ever read, never written.
# musescore = "/Applications/MuseScore 4.app/Contents/MacOS/mscore"
# dpi = 300                                      # clean renders
# variant_dpi = 200                              # style variants
# variants = ["bravura", "petaluma", "musejazz"]

[[source]]
name = "musescore4"
path = "~/Documents/MuseScore4/Scores"

[[source]]
name = "musescore3"
path = "~/Documents/MuseScore3/Scores"
"#;

#[derive(clap::Args)]
pub struct Args {
    /// Corpus directory [default: <workspace>/corpus]
    #[arg(long)]
    root: Option<PathBuf>,
    /// Only process the first N scores (to try things out)
    #[arg(long)]
    limit: Option<usize>,
    /// Only read this source (repeatable). What was built earlier from the
    /// other sources stays in the corpus as it is
    #[arg(long, value_name = "SOURCE", conflicts_with = "limit")]
    only: Vec<String>,
    /// Skip the style variants
    #[arg(long)]
    no_variants: bool,
    /// Skip the scan-like degraded copies
    #[arg(long)]
    no_degrade: bool,
    /// MuseScore processes to run at the same time
    #[arg(long, default_value_t = 3)]
    jobs: usize,
}

#[derive(Deserialize)]
struct Config {
    musescore: Option<String>,
    #[serde(default = "default_dpi")]
    dpi: u32,
    #[serde(default = "default_variant_dpi")]
    variant_dpi: u32,
    #[serde(default = "default_variants")]
    variants: Vec<String>,
    #[serde(rename = "source")]
    sources: Vec<SourceCfg>,
}
fn default_dpi() -> u32 {
    300
}
fn default_variant_dpi() -> u32 {
    200
}
fn default_variants() -> Vec<String> {
    STYLES.iter().map(|s| s.0.to_string()).collect()
}

#[derive(Deserialize)]
struct SourceCfg {
    name: String,
    path: String,
    #[serde(default)]
    exclude: Vec<String>,
    /// Put everything from this source in "dev" or "test", instead of going by
    /// the titles. For folders where one tune has files with different titles.
    split: Option<Split>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Split {
    Dev,
    Test,
}

impl Config {
    /// Dev or test for a file with this title from this source.
    fn split(&self, source: &str, title: &str) -> String {
        match self
            .sources
            .iter()
            .find(|s| s.name == source)
            .and_then(|s| s.split)
        {
            Some(Split::Dev) => "dev".into(),
            Some(Split::Test) => "test".into(),
            None => split_of(title),
        }
    }

    /// Keep only the named sources; returns the names of the others.
    fn restrict(&mut self, only: &[String]) -> Result<Vec<String>> {
        if only.is_empty() {
            return Ok(vec![]);
        }
        if let Some(n) = only
            .iter()
            .find(|n| !self.sources.iter().any(|s| s.name == **n))
        {
            bail!("No source named \"{n}\" in sources.toml");
        }
        let (kept, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.sources)
            .into_iter()
            .partition(|s| only.contains(&s.name));
        self.sources = kept;
        Ok(rest.into_iter().map(|s| s.name).collect())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct SourceRef {
    source: String,
    path: String,
}

/// A file found in the sources; identical copies share one entry.
struct Found {
    hash: String,
    refs: Vec<SourceRef>,
    bytes: Vec<u8>,
}

/// The file types read as scores. All but `.mscz` are MusicXML, which MuseScore converts first.
const SCORE_TYPES: &[&str] = &["mscz", "mxl", "musicxml"];

impl Found {
    fn extension(&self) -> String {
        Path::new(&self.refs[0].path)
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
    }

    /// The id of the score made from this file, which also names its directory.
    fn unit_id(&self) -> String {
        format!("{}-{}", slugify(&self.stem()), &self.hash[..8])
    }

    fn stem(&self) -> String {
        Path::new(&self.refs[0].path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// What an earlier build recorded about the sources, in `manifest.json`.
#[derive(Default, Deserialize)]
struct Earlier {
    #[serde(default)]
    stale: Vec<Stale>,
    #[serde(default)]
    skipped: Vec<Skipped>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Skipped {
    source: SourceRef,
    reason: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PartRef {
    id: String,
    name: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct VariantInfo {
    pages: usize,
    stats: Option<Stats>,
}

/// An old PDF from the sources that matches a unit and is used as an extra input.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct AttachedInput {
    file: String,
    source: SourceRef,
    pages: usize,
    producer: String,
}

/// A score or part with ground truth. Written as `<dir>/meta.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Unit {
    id: String,
    kind: String,
    parent: Option<String>,
    title: String,
    part_name: Option<String>,
    dir: String,
    source_hash: String,
    sources: Vec<SourceRef>,
    split: String,
    #[serde(default)]
    parts_extracted: bool,
    #[serde(default)]
    parts: Vec<PartRef>,
    #[serde(default)]
    pages: usize,
    #[serde(default)]
    stats: Option<Stats>,
    #[serde(default)]
    variants: BTreeMap<String, VariantInfo>,
    #[serde(default)]
    degraded: Vec<DegradeParams>,
    #[serde(default)]
    inputs: Vec<AttachedInput>,
    #[serde(default)]
    errors: Vec<String>,
}

impl Unit {
    fn new(
        id: String,
        kind: &str,
        title: String,
        dir: String,
        source_hash: String,
        sources: Vec<SourceRef>,
        split: String,
    ) -> Self {
        Unit {
            id,
            kind: kind.into(),
            parent: None,
            title,
            part_name: None,
            dir,
            source_hash,
            sources,
            split,
            parts_extracted: false,
            parts: vec![],
            pages: 0,
            stats: None,
            variants: BTreeMap::new(),
            degraded: vec![],
            inputs: vec![],
            errors: vec![],
        }
    }
}

/// A PDF without ground truth (tier B: vector, tier C: scan).
#[derive(Clone, Debug, Serialize, Deserialize)]
struct InputMeta {
    id: String,
    dir: String,
    tier: String,
    title: String,
    sources: Vec<SourceRef>,
    hash: String,
    pdf: PdfInfo,
    /// A unit that may be the same music (matched by title and part name; not verified)
    possible_truth: Option<String>,
    split: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Stale {
    source: SourceRef,
    unit: String,
    pdf_pages: usize,
    fresh_pages: usize,
}

pub fn run(args: Args) -> Result<()> {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf();
    let root = args
        .root
        .clone()
        .unwrap_or_else(|| workspace.join("corpus"));
    fs::create_dir_all(&root)?;
    let cfg_path = root.join("sources.toml");
    if !cfg_path.exists() {
        fs::write(&cfg_path, EXAMPLE_CONFIG)?;
        bail!(
            "Created {} with example sources. Check the paths, then run again.",
            cfg_path.display()
        );
    }
    let mut cfg: Config = toml::from_str(&fs::read_to_string(&cfg_path)?)
        .with_context(|| format!("reading {}", cfg_path.display()))?;
    for v in &cfg.variants {
        if !STYLES.iter().any(|s| s.0 == v) {
            bail!(
                "Unknown variant \"{v}\" in sources.toml. Known: {}",
                default_variants().join(", ")
            );
        }
    }
    let unread = cfg.restrict(&args.only)?;
    let ms = MuseScore::locate(cfg.musescore.as_deref())?;
    let version = ms.version();
    eprintln!("Using {version}");
    let work = root.join("work");
    fs::create_dir_all(&work)?;

    let before = snapshot(&cfg);

    eprintln!("Scanning sources…");
    let (mut scores, pdfs, mut skipped) = discover(&cfg);
    scores.sort_by_key(|f| f.stem().to_lowercase());
    if let Some(n) = args.limit {
        scores.truncate(n);
    }
    eprintln!(
        "  {} scores, {} PDFs, {} skipped",
        scores.len(),
        pdfs.len(),
        skipped.len()
    );

    import_musicxml(&ms, &root, &work, &mut scores, &mut skipped, args.jobs)?;
    let mut units = scores
        .iter()
        .map(|f| score_unit(&root, &cfg, f, &unread))
        .collect::<Result<Vec<_>>>()?;
    extract_parts(&ms, &root, &work, &mut units, args.jobs)?;
    if args.limit.is_none() {
        let kept = unreachable_units(&root, &units, &skipped, &unread);
        if !kept.is_empty() {
            eprintln!(
                "  keeping {} units built earlier from files that aren't read now",
                kept.len()
            );
        }
        units.extend(kept);
    }

    for u in units.iter_mut() {
        if let Err(e) = prepare_render(&root.join(&u.dir)) {
            u.errors.push(format!("preparing render.mscz: {e:#}"));
        }
    }
    export(
        &ms,
        &root,
        &work,
        &mut units,
        &ExportSpec {
            phase: "base",
            style: None,
            dpi: cfg.dpi,
            sub: None,
            outputs: &["truth.musicxml", "score.pdf", "page.png", "page.svg"],
        },
        args.jobs,
    )?;
    let variants: Vec<String> = if args.no_variants {
        vec![]
    } else {
        cfg.variants.clone()
    };
    for v in &variants {
        let style = write_style(&root, v)?;
        let sub = format!("variants/{v}");
        export(
            &ms,
            &root,
            &work,
            &mut units,
            &ExportSpec {
                phase: v,
                style: Some(style),
                dpi: cfg.variant_dpi,
                sub: Some(sub),
                // The PDF and SVG give the detector's training data symbol
                // boxes in each font (`cargo xtask labels`, `dataset`).
                outputs: &["truth.musicxml", "score.pdf", "page.png", "page.svg"],
            },
            args.jobs,
        )?;
    }

    eprintln!("Post-processing page images…");
    units
        .par_iter_mut()
        .for_each(|u| postprocess(&root, u, &variants, !args.no_degrade));

    eprintln!("Sorting {} PDFs into tiers…", pdfs.len());
    let (mut inputs, mut stale) = place_pdfs(&root, &cfg, &mut units, &pdfs, args.limit.is_some())?;
    if !unread.is_empty() {
        inputs.extend(unread_inputs(&root, &inputs, &unread));
        let earlier: Earlier = match fs::read(root.join("manifest.json")) {
            Ok(b) => serde_json::from_slice(&b).context("reading manifest.json")?,
            Err(_) => Earlier::default(),
        };
        let from_unread = |r: &SourceRef| unread.contains(&r.source);
        stale.extend(earlier.stale.into_iter().filter(|s| from_unread(&s.source)));
        skipped.extend(
            earlier
                .skipped
                .into_iter()
                .filter(|s| from_unread(&s.source)),
        );
    }

    for u in &units {
        write_json(&root.join(&u.dir).join("meta.json"), u)?;
    }
    let after = snapshot(&cfg);
    let changes = diff(&before, &after);

    #[derive(Serialize)]
    struct Manifest<'a> {
        generated_by: &'static str,
        musescore: &'a str,
        dpi: u32,
        variant_dpi: u32,
        variants: &'a [String],
        sources_unchanged: bool,
        units: &'a [Unit],
        inputs: &'a [InputMeta],
        stale: &'a [Stale],
        skipped: &'a [Skipped],
    }
    write_json(
        &root.join("manifest.json"),
        &Manifest {
            generated_by: "cargo xtask corpus",
            musescore: &version,
            dpi: cfg.dpi,
            variant_dpi: cfg.variant_dpi,
            variants: &variants,
            sources_unchanged: changes.is_empty(),
            units: &units,
            inputs: &inputs,
            stale: &stale,
            skipped: &skipped,
        },
    )?;
    if args.limit.is_none() {
        remove_orphans(&root, &units, &inputs)?;
        write_committed_manifest(&workspace.join("corpus.manifest.toml"), &units, &inputs)?;
    }

    let text = report(&root, &version, &units, &inputs, &stale, &skipped, &changes);
    fs::write(root.join("report.md"), &text)?;
    println!("{text}");
    if !changes.is_empty() {
        bail!("A source folder changed while the corpus was built. See the report above.");
    }
    Ok(())
}

// ---------- 1. discover ----------

fn discover(cfg: &Config) -> (Vec<Found>, Vec<Found>, Vec<Skipped>) {
    let mut scores: BTreeMap<String, Found> = BTreeMap::new();
    let mut pdfs: BTreeMap<String, Found> = BTreeMap::new();
    let mut skipped = Vec::new();
    for src in &cfg.sources {
        let root = expand_tilde(&src.path);
        if !root.is_dir() {
            skipped.push(Skipped {
                source: SourceRef {
                    source: src.name.clone(),
                    path: String::new(),
                },
                reason: format!("folder not found: {}", root.display()),
            });
            continue;
        }
        let walker = walkdir::WalkDir::new(&root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy();
                e.depth() == 0
                    || (!name.starts_with('.') && !src.exclude.iter().any(|x| *x == name))
            });
        for entry in walker.flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let ext = entry
                .path()
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase);
            let map = match ext.as_deref() {
                Some(e) if SCORE_TYPES.contains(&e) => &mut scores,
                Some("pdf") => &mut pdfs,
                _ => continue,
            };
            let rel = entry
                .path()
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let sref = SourceRef {
                source: src.name.clone(),
                path: rel,
            };
            let Ok(meta) = entry.metadata() else { continue };
            if is_dataless(&meta) {
                skipped.push(Skipped {
                    source: sref,
                    reason: "online-only (Google Drive hasn't downloaded it)".into(),
                });
                continue;
            }
            match read_with_retry(entry.path()) {
                Ok(bytes) if bytes.is_empty() => skipped.push(Skipped {
                    source: sref,
                    reason: "empty file".into(),
                }),
                Ok(bytes) => {
                    let hash = sha256_hex(&bytes);
                    map.entry(hash.clone())
                        .or_insert_with(|| Found {
                            hash,
                            refs: vec![],
                            bytes,
                        })
                        .refs
                        .push(sref);
                }
                Err(e) => skipped.push(Skipped {
                    source: sref,
                    reason: format!("unreadable: {e}"),
                }),
            }
        }
    }
    (
        scores.into_values().collect(),
        pdfs.into_values().collect(),
        skipped,
    )
}

/// The units built earlier, and their parts, from source files that are
/// there but can't be read now (online-only in Google Drive), whose source
/// folder is missing, or whose source is left out with `--only`. They stay as they were: a file Drive hasn't
/// downloaded hasn't been deleted, and their `render.mscz` is enough to
/// export from.
fn unreachable_units(
    root: &Path,
    units: &[Unit],
    skipped: &[Skipped],
    unread: &[String],
) -> Vec<Unit> {
    let unreachable = |r: &SourceRef| {
        unread.contains(&r.source)
            || skipped.iter().any(|s| {
                s.source.source == r.source
                    && (s.source.path == r.path || s.source.path.is_empty())
                    && !s.reason.starts_with("empty")
            })
    };
    let mut kept = Vec::new();
    for e in fs::read_dir(root.join("scores"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let Some(u) = load_meta(&e.path()) else {
            continue;
        };
        if u.kind != "score"
            || units.iter().any(|x| x.id == u.id)
            || !u.sources.iter().any(unreachable)
        {
            continue;
        }
        kept.push(u);
        for p in fs::read_dir(e.path().join("parts"))
            .into_iter()
            .flatten()
            .flatten()
        {
            kept.extend(load_meta(&p.path()));
        }
    }
    kept
}

/// The PDFs without ground truth placed earlier from the sources left out with `--only`.
fn unread_inputs(root: &Path, inputs: &[InputMeta], unread: &[String]) -> Vec<InputMeta> {
    let mut kept: Vec<InputMeta> = fs::read_dir(root.join("inputs"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| serde_json::from_slice(&fs::read(e.path().join("meta.json")).ok()?).ok())
        .filter(|m: &InputMeta| {
            m.sources.iter().any(|r| unread.contains(&r.source))
                && !inputs.iter().any(|x| x.id == m.id)
        })
        .collect();
    kept.sort_by(|a, b| a.hash.cmp(&b.hash));
    kept
}

/// Make `source.mscz` for the MusicXML files among the scores. The file it was made from is kept
/// next to it. Files MuseScore can't read are moved to `skipped`.
fn import_musicxml(
    ms: &MuseScore,
    root: &Path,
    work: &Path,
    scores: &mut Vec<Found>,
    skipped: &mut Vec<Skipped>,
    jobs: usize,
) -> Result<()> {
    let made = |f: &Found| root.join("scores").join(f.unit_id()).join("source.mscz");
    let mut todo: Vec<(PathBuf, PathBuf)> = Vec::new();
    for f in scores.iter().filter(|f| f.extension() != "mscz") {
        let out = made(f);
        if out.exists() {
            continue;
        }
        fs::create_dir_all(out.parent().unwrap())?;
        let original = out.with_file_name(format!("source.{}", f.extension()));
        write_if_missing(&original, &f.bytes)?;
        todo.push((original, out));
    }
    if todo.is_empty() {
        return Ok(());
    }
    eprintln!("Converting {} MusicXML files…", todo.len());
    let entries: Vec<JobEntry> = todo
        .iter()
        .map(|(original, out)| JobEntry {
            input: original.to_string_lossy().into_owned(),
            out: vec![out.to_string_lossy().into_owned()],
        })
        .collect();
    ms.run_jobs(&entries, None, 300, jobs, work, "import")?;
    todo.retain(|(_, out)| !out.exists());
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(jobs.max(1))
        .build()?;
    pool.install(|| {
        todo.par_iter().for_each(|(original, out)| {
            let _ = ms.export_one(original, out, None, 300, &work.join("import-retry.log"));
        })
    });
    let (read, unread): (Vec<_>, Vec<_>) = std::mem::take(scores)
        .into_iter()
        .partition(|f| f.extension() == "mscz" || made(f).exists());
    *scores = read;
    skipped.extend(
        unread
            .into_iter()
            .flat_map(|f| f.refs)
            .map(|source| Skipped {
                source,
                reason: "MuseScore couldn't read the MusicXML".into(),
            }),
    );
    Ok(())
}

// ---------- 2–3. score and part units ----------

/// Dev or test, from the normalized title, so different files of the same tune
/// (e.g. a library copy and the band's copy) never end up on both sides.
fn split_of(title: &str) -> String {
    if seed_of(&norm(title)).is_multiple_of(5) {
        "test"
    } else {
        "dev"
    }
    .into()
}

fn load_meta(dir: &Path) -> Option<Unit> {
    serde_json::from_slice(&fs::read(dir.join("meta.json")).ok()?).ok()
}

fn write_if_missing(path: &Path, bytes: &[u8]) -> Result<()> {
    if !path.exists() {
        fs::write(path, bytes).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(())
}

fn score_unit(root: &Path, cfg: &Config, f: &Found, unread: &[String]) -> Result<Unit> {
    let title = f.stem();
    let id = f.unit_id();
    let dir_rel = format!("scores/{id}");
    let dir = root.join(&dir_rel);
    fs::create_dir_all(&dir)?;
    // `import_musicxml` has made it from the others.
    if f.extension() == "mscz" {
        write_if_missing(&dir.join("source.mscz"), &f.bytes)?;
    }
    let split = cfg.split(&f.refs[0].source, &title);
    let mut u = Unit::new(
        id,
        "score",
        title.clone(),
        dir_rel,
        f.hash.clone(),
        f.refs.clone(),
        split,
    );
    if let Some(old) = load_meta(&dir).filter(|o| o.source_hash == f.hash) {
        u.parts_extracted = old.parts_extracted;
        u.parts = old.parts;
        // The same file in a source that isn't read now: that copy came first.
        let mut refs: Vec<SourceRef> = old.sources;
        refs.retain(|r| unread.contains(&r.source));
        if !refs.is_empty() {
            u.split = old.split;
            refs.append(&mut u.sources);
            u.sources = refs;
        }
    }
    Ok(u)
}

fn part_unit(root: &Path, score: &Unit, p: &PartRef) -> Result<Unit> {
    let slug =
        p.id.strip_prefix(&format!("{}--", score.id))
            .unwrap_or(&p.id);
    let dir_rel = format!("{}/parts/{slug}", score.dir);
    let bytes = fs::read(root.join(&dir_rel).join("source.mscz"))?;
    let mut u = Unit::new(
        p.id.clone(),
        "part",
        score.title.clone(),
        dir_rel,
        sha256_hex(&bytes),
        score.sources.clone(),
        score.split.clone(),
    );
    u.parent = Some(score.id.clone());
    u.part_name = Some(p.name.clone());
    Ok(u)
}

fn extract_parts(
    ms: &MuseScore,
    root: &Path,
    work: &Path,
    units: &mut Vec<Unit>,
    jobs: usize,
) -> Result<()> {
    let todo: Vec<usize> = (0..units.len())
        .filter(|&i| {
            let u = &units[i];
            !u.parts_extracted || u.parts.iter().any(|p| part_unit(root, u, p).is_err())
        })
        .collect();
    if !todo.is_empty() {
        eprintln!("Extracting parts from {} scores…", todo.len());
    }
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(jobs.max(1))
        .build()?;
    let results: Vec<(usize, Result<crate::musescore::Parts>)> = pool.install(|| {
        todo.par_iter()
            .map(|&i| {
                let u = &units[i];
                let src = root.join(&u.dir).join("source.mscz");
                (
                    i,
                    ms.score_parts(
                        &src,
                        &work.join(format!("parts-{}.json", u.id)),
                        &work.join(format!("parts-{}.log", u.id)),
                    ),
                )
            })
            .collect()
    });
    for (i, res) in results {
        match res {
            Ok(parts) => {
                let named: Vec<_> = parts.into_iter().filter(|(n, _)| n != "Score").collect();
                let mut refs = Vec::new();
                // a single-instrument score is its own part
                if named.len() >= 2 {
                    for (name, bytes) in named {
                        let mut slug = slugify(&name);
                        let base = slug.clone();
                        let mut k = 2;
                        while refs
                            .iter()
                            .any(|r: &PartRef| r.id.ends_with(&format!("--{slug}")))
                        {
                            slug = format!("{base}-{k}");
                            k += 1;
                        }
                        let dir = root.join(&units[i].dir).join("parts").join(&slug);
                        fs::create_dir_all(&dir)?;
                        let src = dir.join("source.mscz");
                        if fs::read(&src).map(|b| sha256_hex(&b)).ok() != Some(sha256_hex(&bytes)) {
                            fs::write(&src, &bytes)?;
                        }
                        refs.push(PartRef {
                            id: format!("{}--{slug}", units[i].id),
                            name,
                        });
                    }
                }
                units[i].parts = refs;
                units[i].parts_extracted = true;
            }
            Err(e) => units[i]
                .errors
                .push(format!("splitting into parts failed: {e:#}")),
        }
    }
    let mut parts = Vec::new();
    for u in units.iter().filter(|u| u.kind == "score") {
        for p in &u.parts {
            parts.push(part_unit(root, u, p)?);
        }
    }
    units.extend(parts);
    Ok(())
}

// ---------- 4–5. MuseScore exports ----------

struct ExportSpec<'a> {
    phase: &'a str,
    style: Option<PathBuf>,
    dpi: u32,
    /// subdirectory of the unit, e.g. "variants/bravura"
    sub: Option<String>,
    /// file names; "page.png" / "page.svg" mean MuseScore's numbered page files
    outputs: &'a [&'a str],
}

fn output_done(dir: &Path, name: &str) -> bool {
    match name.strip_prefix("page.") {
        Some(ext) => {
            dir.join(format!("page-1.{ext}")).exists()
                || dir.join(format!("page-1.{ext}.gz")).exists()
        }
        None => dir.join(name).exists(),
    }
}

fn export(
    ms: &MuseScore,
    root: &Path,
    work: &Path,
    units: &mut [Unit],
    spec: &ExportSpec,
    jobs: usize,
) -> Result<()> {
    let target = |u: &Unit| match &spec.sub {
        Some(s) => root.join(&u.dir).join(s),
        None => root.join(&u.dir),
    };
    let todo: Vec<usize> = (0..units.len())
        .filter(|&i| {
            spec.outputs
                .iter()
                .any(|o| !output_done(&target(&units[i]), o))
        })
        .collect();
    if todo.is_empty() {
        return Ok(());
    }
    eprintln!(
        "Exporting {} scores and parts with MuseScore ({})…",
        todo.len(),
        spec.phase
    );
    let path = |p: PathBuf| p.to_string_lossy().into_owned();
    let entries: Vec<JobEntry> = todo
        .iter()
        .map(|&i| {
            let d = target(&units[i]);
            fs::create_dir_all(&d).ok();
            JobEntry {
                input: path(root.join(&units[i].dir).join("render.mscz")),
                out: spec.outputs.iter().map(|o| path(d.join(o))).collect(),
            }
        })
        .collect();
    ms.run_jobs(
        &entries,
        spec.style.as_deref(),
        spec.dpi,
        jobs,
        work,
        spec.phase,
    )?;

    // Retry whatever the batch didn't produce, one output per process.
    let mut missing: Vec<(usize, &str)> = Vec::new();
    for &i in &todo {
        let d = target(&units[i]);
        missing.extend(
            spec.outputs
                .iter()
                .filter(|o| !output_done(&d, o))
                .map(|o| (i, *o)),
        );
    }
    if !missing.is_empty() {
        eprintln!(
            "  retrying {} missing outputs one at a time…",
            missing.len()
        );
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(jobs.max(1))
            .build()?;
        pool.install(|| {
            missing.par_iter().for_each(|&(i, o)| {
                let u = &units[i];
                let log = work.join(format!("{}-retry-{}.log", spec.phase, u.id));
                let _ = ms.export_one(
                    &root.join(&u.dir).join("render.mscz"),
                    &target(u).join(o),
                    spec.style.as_deref(),
                    spec.dpi,
                    &log,
                );
            })
        });
    }
    for &i in &todo {
        for o in spec.outputs {
            if !output_done(&target(&units[i]), o) {
                let msg = format!("MuseScore did not produce {o} ({})", spec.phase);
                units[i].errors.push(msg);
            }
        }
    }
    Ok(())
}

/// MuseScore renders `render.mscz`, a copy of `source.mscz` forced to page layout; `source.mscz`
/// stays byte-identical to the original. If the copy differs, outputs from an earlier run were
/// rendered from the saved view (possibly a panoramic strip), so they are removed and redone.
fn prepare_render(dir: &Path) -> Result<()> {
    let render = dir.join("render.mscz");
    if render.exists() {
        return Ok(());
    }
    let src = fs::read(dir.join("source.mscz"))?;
    let (bytes, changed) = crate::mscz::page_layout(&src)?;
    if changed {
        for name in ["truth.musicxml", "score.pdf"] {
            let _ = fs::remove_file(dir.join(name));
        }
        for e in fs::read_dir(dir)?.flatten() {
            if e.file_name().to_string_lossy().starts_with("page-") {
                let _ = fs::remove_file(e.path());
            }
        }
        let _ = fs::remove_dir_all(dir.join("variants"));
    }
    fs::write(&render, if changed { &bytes } else { &src })?;
    Ok(())
}

fn write_style(root: &Path, name: &str) -> Result<PathBuf> {
    let (_, symbols, text) = STYLES.iter().find(|s| s.0 == name).unwrap();
    let dir = root.join("styles");
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{name}.mss"));
    fs::write(
        &path,
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<museScore version=\"4.70\">\n  <Style>\n    <musicalSymbolFont>{symbols}</musicalSymbolFont>\n    <musicalTextFont>{text}</musicalTextFont>\n    <createMultiMeasureRests>1</createMultiMeasureRests>\n  </Style>\n</museScore>\n"
        ),
    )?;
    Ok(path)
}

// ---------- 6. post-processing ----------

fn gzip_file(path: &Path) -> Result<()> {
    use std::io::Write;
    let bytes = fs::read(path)?;
    let mut gz = flate2::write::GzEncoder::new(
        fs::File::create(path.with_extension("svg.gz"))?,
        flate2::Compression::default(),
    );
    gz.write_all(&bytes)?;
    gz.finish()?;
    fs::remove_file(path)?;
    Ok(())
}

fn postprocess(root: &Path, u: &mut Unit, variants: &[String], do_degrade: bool) {
    let dir = root.join(&u.dir);
    let pages = page_files(&dir, "page", "png");
    u.pages = pages.len();
    for (_, p) in &pages {
        if let Err(e) = degrade::flatten_png(p) {
            u.errors.push(format!("{e:#}"));
        }
    }
    for (_, svg) in page_files(&dir, "page", "svg") {
        if let Err(e) = gzip_file(&svg) {
            u.errors
                .push(format!("compressing {}: {e:#}", svg.display()));
        }
    }
    u.degraded.clear();
    if do_degrade {
        for (n, p) in &pages {
            let params = degrade::params_for(&u.id, *n);
            let out = dir.join(format!("page-{n}.degraded.jpg"));
            if !out.exists() {
                if let Err(e) = degrade::degrade(p, &out, &params, &u.id) {
                    u.errors.push(format!("degrading page {n}: {e:#}"));
                    continue;
                }
            }
            u.degraded.push(params);
        }
    }
    let truth = dir.join("truth.musicxml");
    u.stats = match musicxml::stats(&truth) {
        Ok(s) => Some(s),
        Err(e) => {
            if truth.exists() {
                u.errors.push(format!("{e:#}"));
            }
            None
        }
    };
    u.variants.clear();
    for v in variants {
        let vd = dir.join("variants").join(v);
        let vp = page_files(&vd, "page", "png");
        if vp.is_empty() {
            continue;
        }
        for (_, p) in &vp {
            if let Err(e) = degrade::flatten_png(p) {
                u.errors.push(format!("{e:#}"));
            }
        }
        for (_, svg) in page_files(&vd, "page", "svg") {
            if let Err(e) = gzip_file(&svg) {
                u.errors
                    .push(format!("compressing {}: {e:#}", svg.display()));
            }
        }
        let stats = musicxml::stats(&vd.join("truth.musicxml")).ok();
        u.variants.insert(
            v.clone(),
            VariantInfo {
                pages: vp.len(),
                stats,
            },
        );
    }
}

// ---------- 7. PDFs: attach, mark stale, or keep as inputs without truth ----------

fn place_pdfs(
    root: &Path,
    cfg: &Config,
    units: &mut [Unit],
    pdfs: &[Found],
    attach_only: bool,
) -> Result<(Vec<InputMeta>, Vec<Stale>)> {
    let infos: Vec<PdfInfo> = pdfs.par_iter().map(|f| pdf::inspect(&f.bytes)).collect();
    let scores: Vec<(usize, String)> = units
        .iter()
        .enumerate()
        .filter(|(_, u)| u.kind == "score")
        .map(|(i, u)| (i, norm(&u.title)))
        .filter(|(_, t)| !t.is_empty())
        .collect();
    let (mut inputs, mut stale) = (Vec::new(), Vec::new());
    for (f, info) in pdfs.iter().zip(&infos) {
        let stem = f.stem();
        let n = norm(&stem);
        // Longest score title the file name starts with; the rest names the part: "Blue Skies-Trumpet_in_Bb".
        let longest = scores
            .iter()
            .filter(|(_, t)| n.starts_with(t.as_str()))
            .map(|(_, t)| t.len())
            .max();
        let mut targets: Vec<(usize, Option<usize>)> = Vec::new();
        if let Some(len) = longest {
            let rest = &n[len..];
            for (si, _) in scores
                .iter()
                .filter(|(_, t)| t.len() == len && n.starts_with(t.as_str()))
            {
                let target = if ["", "score", "partitur", "fullscore"].contains(&rest) {
                    Some(*si)
                } else {
                    units.iter().position(|u| {
                        u.parent.as_deref() == Some(units[*si].id.as_str())
                            && u.part_name.as_deref().map(norm).as_deref() == Some(rest)
                    })
                };
                targets.push((*si, target));
            }
        }
        // Same title in several scores (big band vs octet): prefer a matching page count, then the shallower path.
        targets.sort_by_key(|&(si, t)| {
            (
                t.is_none(),
                t.map(|t| units[t].pages != info.pages).unwrap_or(true),
                units[si].sources[0].path.matches('/').count(),
            )
        });
        let target = targets.first().and_then(|&(_, t)| t);

        if let Some(t) = target.filter(|_| info.musescore && info.kind != "scan") {
            if info.pages > 0 && units[t].pages == info.pages {
                let rel = format!(
                    "{}/inputs/{}-{}.pdf",
                    units[t].dir,
                    slugify(&f.refs[0].source),
                    slugify(&stem)
                );
                fs::create_dir_all(root.join(&units[t].dir).join("inputs"))?;
                write_if_missing(&root.join(&rel), &f.bytes)?;
                units[t].inputs.push(AttachedInput {
                    file: rel,
                    source: f.refs[0].clone(),
                    pages: info.pages,
                    producer: info.producer.clone(),
                });
            } else {
                stale.push(Stale {
                    source: f.refs[0].clone(),
                    unit: units[t].id.clone(),
                    pdf_pages: info.pages,
                    fresh_pages: units[t].pages,
                });
            }
            continue;
        }
        if attach_only {
            continue;
        }
        let id = format!("{}-{}", slugify(&stem), &f.hash[..8]);
        let dir_rel = format!("inputs/{id}");
        fs::create_dir_all(root.join(&dir_rel))?;
        write_if_missing(&root.join(&dir_rel).join("input.pdf"), &f.bytes)?;
        let possible_truth = target.map(|t| units[t].id.clone());
        let split = target
            .map(|t| units[t].split.clone())
            .unwrap_or_else(|| cfg.split(&f.refs[0].source, &stem));
        let tier = if info.kind == "scan" { "C" } else { "B" };
        let meta = InputMeta {
            id,
            dir: dir_rel.clone(),
            tier: tier.into(),
            title: stem,
            sources: f.refs.clone(),
            hash: f.hash.clone(),
            pdf: info.clone(),
            possible_truth,
            split,
        };
        write_json(&root.join(&dir_rel).join("meta.json"), &meta)?;
        inputs.push(meta);
    }
    Ok((inputs, stale))
}

// ---------- 8. read-only check, manifests, report ----------

type Snapshot = BTreeMap<String, (u64, Option<SystemTime>)>;

/// Metadata only (never reads contents, so online-only files stay online-only).
fn snapshot(cfg: &Config) -> Snapshot {
    let mut snap = Snapshot::new();
    for src in &cfg.sources {
        let root = expand_tilde(&src.path);
        for e in walkdir::WalkDir::new(&root)
            .follow_links(false)
            .into_iter()
            .flatten()
        {
            if let Ok(m) = e.metadata() {
                let rel = e
                    .path()
                    .strip_prefix(&root)
                    .unwrap_or(e.path())
                    .to_string_lossy();
                snap.insert(
                    format!("{}:{}", src.name, rel),
                    (if m.is_file() { m.len() } else { 0 }, m.modified().ok()),
                );
            }
        }
    }
    snap
}

fn diff(a: &Snapshot, b: &Snapshot) -> Vec<String> {
    let mut out = Vec::new();
    for (k, v) in a {
        match b.get(k) {
            None => out.push(format!("removed: {k}")),
            Some(w) if w != v => out.push(format!("changed: {k}")),
            _ => {}
        }
    }
    out.extend(
        b.keys()
            .filter(|k| !a.contains_key(*k))
            .map(|k| format!("added: {k}")),
    );
    out
}

/// Remove unit and input folders that no longer correspond to anything in the sources
/// (a score deleted from the library, or a PDF that is now attached to its score).
fn remove_orphans(root: &Path, units: &[Unit], inputs: &[InputMeta]) -> Result<()> {
    let keep: std::collections::HashSet<&str> = units
        .iter()
        .filter(|u| u.kind == "score")
        .map(|u| u.dir.as_str())
        .chain(inputs.iter().map(|i| i.dir.as_str()))
        .collect();
    for top in ["scores", "inputs"] {
        for e in fs::read_dir(root.join(top)).into_iter().flatten().flatten() {
            let rel = format!("{top}/{}", e.file_name().to_string_lossy());
            if e.path().is_dir() && !keep.contains(rel.as_str()) {
                fs::remove_dir_all(e.path())?;
            }
        }
    }
    for u in units.iter().filter(|u| u.kind == "score") {
        let parts_dir = root.join(&u.dir).join("parts");
        let keep: Vec<String> = u
            .parts
            .iter()
            .map(|p| p.id.trim_start_matches(&format!("{}--", u.id)).to_string())
            .collect();
        for e in fs::read_dir(&parts_dir).into_iter().flatten().flatten() {
            if !keep.contains(&e.file_name().to_string_lossy().into_owned()) {
                fs::remove_dir_all(e.path())?;
            }
        }
    }
    Ok(())
}

/// The committed manifest identifies files by hash alone, in hash order, so
/// that it does not publish the titles in a private library.
fn write_committed_manifest(path: &Path, units: &[Unit], inputs: &[InputMeta]) -> Result<()> {
    #[derive(Serialize)]
    struct Entry<'a> {
        sha256: &'a str,
        kind: &'a str,
        split: &'a str,
    }
    #[derive(Serialize)]
    struct Committed<'a> {
        unit: Vec<Entry<'a>>,
        input: Vec<Entry<'a>>,
    }
    let mut committed = Committed {
        unit: units
            .iter()
            .map(|u| Entry {
                sha256: &u.source_hash[..16],
                kind: &u.kind,
                split: &u.split,
            })
            .collect(),
        input: inputs
            .iter()
            .map(|i| Entry {
                sha256: &i.hash[..16],
                kind: if i.tier == "C" { "scan" } else { "vector" },
                split: &i.split,
            })
            .collect(),
    };
    committed.unit.sort_by_key(|e| e.sha256);
    committed.input.sort_by_key(|e| e.sha256);
    let header = "# Generated by `cargo xtask corpus`. What the local, git-ignored corpus/ contains.\n# Rebuild it with the sources in corpus/sources.toml; see PLAN.md §5.\n\n";
    fs::write(path, format!("{header}{}", toml::to_string(&committed)?))?;
    Ok(())
}

fn report(
    root: &Path,
    version: &str,
    units: &[Unit],
    inputs: &[InputMeta],
    stale: &[Stale],
    skipped: &[Skipped],
    changes: &[String],
) -> String {
    let scores: Vec<&Unit> = units.iter().filter(|u| u.kind == "score").collect();
    let parts: Vec<&Unit> = units.iter().filter(|u| u.kind == "part").collect();
    let count = |us: &[&Unit], f: &dyn Fn(&Stats) -> usize| {
        us.iter()
            .filter_map(|u| u.stats.as_ref())
            .map(f)
            .sum::<usize>()
    };
    let mut by_source: BTreeMap<&str, usize> = BTreeMap::new();
    for u in &scores {
        *by_source.entry(u.sources[0].source.as_str()).or_default() += 1;
    }
    let base_pages: usize = units.iter().map(|u| u.pages).sum();
    let variant_pages: usize = units
        .iter()
        .flat_map(|u| u.variants.values())
        .map(|v| v.pages)
        .sum();
    let degraded: usize = units.iter().map(|u| u.degraded.len()).sum();
    let attached: usize = units.iter().map(|u| u.inputs.len()).sum();
    let test = units.iter().filter(|u| u.split == "test").count();
    let online_only = skipped
        .iter()
        .filter(|s| s.reason.starts_with("online-only"))
        .count();

    let mut r = String::new();
    let _ = writeln!(
        r,
        "# Corpus report\n\nBuilt with `cargo xtask corpus` using {version}.\n"
    );
    let _ = writeln!(r, "## With ground truth (tier A)\n");
    let _ = writeln!(
        r,
        "- **{} scores** ({}) and **{} parts**: {} units, {} dev / {} test",
        scores.len(),
        by_source
            .iter()
            .map(|(s, n)| format!("{n} from {s}"))
            .collect::<Vec<_>>()
            .join(", "),
        parts.len(),
        units.len(),
        units.len() - test,
        test
    );
    let _ = writeln!(r, "- **Pages:** {base_pages} clean renders, {variant_pages} in style variants, {degraded} degraded scan-like copies");
    let _ = writeln!(r, "- **Old PDFs from the sources** used as extra inputs: {attached}; stale (page count differs from the current score): {}", stale.len());
    let _ = writeln!(
        r,
        "\nContent of the full scores (parts repeat the same music):\n"
    );
    let _ = writeln!(r, "| measures | notes | rests | chord notes | tuplets | accidentals | ties | grace notes | chord symbols |");
    let _ = writeln!(r, "|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    let _ = writeln!(
        r,
        "| {} | {} | {} | {} | {} | {} | {} | {} | {} |",
        count(&scores, &|s| s.measures),
        count(&scores, &|s| s.notes),
        count(&scores, &|s| s.rests),
        count(&scores, &|s| s.chord_notes),
        count(&scores, &|s| s.tuplets),
        count(&scores, &|s| s.accidentals),
        count(&scores, &|s| s.ties),
        count(&scores, &|s| s.grace_notes),
        count(&scores, &|s| s.chord_symbols)
    );
    let _ = writeln!(
        r,
        "\nIn the parts: {} multi-bar rests, {} of {} parts are transposing instruments.",
        count(&parts, &|s| s.multi_rests),
        parts
            .iter()
            .filter(|u| u.stats.as_ref().is_some_and(|s| s.transposing))
            .count(),
        parts.len()
    );

    let _ = writeln!(r, "\n## Without ground truth\n");
    let (b, c): (Vec<&InputMeta>, Vec<&InputMeta>) = inputs.iter().partition(|i| i.tier == "B");
    let _ = writeln!(r, "- **Tier B (vector PDFs):** {}", b.len());
    let _ = writeln!(
        r,
        "- **Tier C (scans):** {}{}",
        c.len(),
        if c.is_empty() {
            String::new()
        } else {
            format!(
                ": {}",
                c.iter()
                    .map(|i| i.title.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    );

    let _ = writeln!(r, "\n## Skipped\n");
    if skipped.is_empty() {
        let _ = writeln!(r, "Nothing.");
    }
    if online_only > 0 {
        let _ = writeln!(r, "- **{online_only} online-only files.** Google Drive hasn't downloaded them. Start Google Drive, mark the folder \"Available offline\", wait for it to sync, then run `cargo xtask corpus` again. Finished work is kept.");
    }
    for s in skipped
        .iter()
        .filter(|s| !s.reason.starts_with("online-only"))
    {
        let _ = writeln!(r, "- {}:{}: {}", s.source.source, s.source.path, s.reason);
    }

    let errors: Vec<&Unit> = units.iter().filter(|u| !u.errors.is_empty()).collect();
    let _ = writeln!(r, "\n## Problems\n");
    if errors.is_empty() {
        let _ = writeln!(r, "None.");
    }
    for u in errors {
        let _ = writeln!(r, "- `{}`: {}", u.id, u.errors.join("; "));
    }

    let _ = writeln!(r, "\n## Source folders\n");
    if changes.is_empty() {
        let _ = writeln!(
            r,
            "Unchanged: same files, sizes and modification times before and after the build."
        );
    } else {
        let _ = writeln!(r, "**Changed during the build ({}):**", changes.len());
        for c in changes.iter().take(30) {
            let _ = writeln!(r, "- {c}");
        }
    }
    let _ = writeln!(
        r,
        "\nCorpus size on disk: {:.0} MB",
        dir_size(root) as f64 / 1e6
    );
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        toml::from_str(
            r#"
            [[source]]
            name = "library"
            path = "/a"
            [[source]]
            name = "band"
            path = "/b"
            split = "dev"
            "#,
        )
        .unwrap()
    }

    #[test]
    fn a_source_can_fix_the_split() {
        // By its title alone this one is a test file.
        let title = "Some Tune, trp 7";
        assert_eq!(config().split("library", title), "test");
        assert_eq!(config().split("band", title), "dev");
    }

    #[test]
    fn only_leaves_out_the_other_sources() {
        let mut cfg = config();
        assert_eq!(cfg.restrict(&["band".into()]).unwrap(), ["library"]);
        assert_eq!(cfg.sources.len(), 1);
        assert!(config().restrict(&["nope".into()]).is_err());
        assert!(config().restrict(&[]).unwrap().is_empty());
    }

    #[test]
    fn musicxml_files_are_scores() {
        let dir = std::env::temp_dir().join(format!("transcribr-musicxml-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for name in ["A Tune.mxl", "B Tune.musicxml", "C Tune.mscz", "index.tsv"] {
            fs::write(dir.join(name), name).unwrap();
        }
        let cfg: Config = toml::from_str(&format!(
            "[[source]]\nname = \"x\"\npath = {:?}",
            dir.to_string_lossy()
        ))
        .unwrap();
        let (mut scores, _, _) = discover(&cfg);
        fs::remove_dir_all(&dir).unwrap();
        scores.sort_by_key(Found::stem);
        let types: Vec<String> = scores.iter().map(Found::extension).collect();
        assert_eq!(types, ["mxl", "musicxml", "mscz"]);
        assert_eq!(
            scores[0].unit_id(),
            format!("a-tune-{}", &scores[0].hash[..8])
        );
    }

    #[test]
    fn units_and_inputs_of_unread_sources_are_kept() {
        let root = std::env::temp_dir().join(format!("transcribr-corpus-{}", std::process::id()));
        let from = |s: &str| {
            vec![SourceRef {
                source: s.into(),
                path: "x".into(),
            }]
        };
        for s in ["library", "band"] {
            let unit = Unit::new(
                s.into(),
                "score",
                s.into(),
                format!("scores/{s}"),
                "h".into(),
                from(s),
                "dev".into(),
            );
            let input = InputMeta {
                id: s.into(),
                dir: format!("inputs/{s}"),
                tier: "C".into(),
                title: s.into(),
                sources: from(s),
                hash: "h".into(),
                pdf: pdf::inspect(b""),
                possible_truth: None,
                split: "dev".into(),
            };
            fs::create_dir_all(root.join(&unit.dir)).unwrap();
            fs::create_dir_all(root.join(&input.dir)).unwrap();
            write_json(&root.join(&unit.dir).join("meta.json"), &unit).unwrap();
            write_json(&root.join(&input.dir).join("meta.json"), &input).unwrap();
        }
        let unread = ["library".to_string()];
        let units = unreachable_units(&root, &[], &[], &unread);
        let inputs = unread_inputs(&root, &[], &unread);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(units.iter().map(|u| &u.id).collect::<Vec<_>>(), ["library"]);
        assert_eq!(
            inputs.iter().map(|i| &i.id).collect::<Vec<_>>(),
            ["library"]
        );
    }
}

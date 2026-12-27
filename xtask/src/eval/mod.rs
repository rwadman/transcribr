//! `cargo xtask eval`: run transcribr over the corpus and compare each output with
//! its ground truth (PLAN.md §5).
//!
//! Every output, with or without ground truth, must also pass the "never corrupt"
//! gate (transcribr's own independent checker); a failure there makes the command
//! fail. Missing output (transcribr exits with an error, or times out) is not
//! corruption: it scores zero but isn't a gate failure.

mod compare;
mod history;
mod parse;

use anyhow::{bail, Context, Result};
use compare::Counts;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const INPUT_KINDS: &[&str] = &[
    "clean",
    "degraded",
    "pdf",
    "variants",
    "attached",
    "scans",
    "untruthed",
];

#[derive(clap::Args)]
pub struct Args {
    /// Corpus directory [default: <workspace>/corpus]
    #[arg(long)]
    root: Option<PathBuf>,
    /// Which split to evaluate: dev (day-to-day), test (held out, for reported
    /// numbers only), or all
    #[arg(long, default_value = "dev")]
    split: String,
    /// Inputs to run on, comma-separated: clean (300 dpi page PNGs), degraded
    /// (scan-like JPEGs), pdf (the vector score.pdf), variants (other music fonts,
    /// multi-measure rests on), attached (old PDFs from the sources), scans
    /// (real scans of a score in the corpus), untruthed (PDFs without ground truth: only the corruption gate applies), or all
    #[arg(long, default_value = "clean", value_delimiter = ',')]
    inputs: Vec<String>,
    /// Only units of this kind: score (full scores) or part (extracted parts)
    #[arg(long)]
    kind: Option<String>,
    /// Only units whose id contains this text
    #[arg(long)]
    unit: Option<String>,
    /// Only units in this split of the learned detector's dataset (`train`,
    /// `val` or `test`; see `cargo xtask dataset`). Use `val` to measure the
    /// detector on titles it wasn't trained on.
    #[arg(long)]
    detector_split: Option<String>,
    /// Only the first N runs (to try things out)
    #[arg(long)]
    limit: Option<usize>,
    /// transcribr runs to do at the same time [default: half the CPUs]
    #[arg(long)]
    jobs: Option<usize>,
    /// Seconds before a transcribr run is killed and counted as "no output"
    #[arg(long, default_value_t = 300)]
    timeout: u64,
    /// Use the ground truth itself as the prediction. Every metric should be 100%;
    /// anything less is a bug in the evaluation, not in transcribr.
    #[arg(long)]
    oracle: bool,
    /// Compare the outputs of the last run again instead of making new ones
    #[arg(long, conflicts_with = "save")]
    rescore: bool,
    /// Save the summary to eval-results/ (committed to the repo) together with the
    /// commit it measured. Needs a clean working tree.
    #[arg(long)]
    save: bool,
}

#[derive(Deserialize)]
struct Manifest {
    units: Vec<ManifestUnit>,
    #[serde(default)]
    inputs: Vec<ManifestInput>,
}

#[derive(Deserialize)]
struct ManifestUnit {
    id: String,
    kind: String,
    dir: String,
    split: String,
    #[serde(default)]
    variants: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    inputs: Vec<AttachedInput>,
}

#[derive(Deserialize)]
struct AttachedInput {
    file: String,
}

#[derive(Deserialize)]
struct ManifestInput {
    id: String,
    dir: String,
    split: String,
    #[serde(default)]
    tier: String,
    /// The unit it seems to be a printed copy of.
    #[serde(default)]
    possible_truth: Option<String>,
}

/// One transcribr run: some input files and, usually, the truth to compare against.
struct Job {
    id: String,
    input: String,
    unit_kind: String,
    files: Vec<PathBuf>,
    truth: Option<PathBuf>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Status {
    Ok,
    NoOutput,
    Corrupt,
}

#[derive(Debug, Serialize, Deserialize)]
struct RunResult {
    id: String,
    input: String,
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    truth_measure_count: Option<usize>,
    pred_measure_count: Option<usize>,
    counts: Option<Counts>,
    seconds: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Summary {
    runs: usize,
    no_output: usize,
    corrupt: usize,
    with_truth: usize,
    measure_count_exact: usize,
    counts: Counts,
}

/// What was evaluated. Two reports are only compared if this matches.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct RunConfig {
    recognizer: String,
    split: String,
    inputs: Vec<String>,
    kind: Option<String>,
    unit: Option<String>,
    limit: Option<usize>,
}

#[derive(Serialize, Deserialize)]
struct Report {
    recognizer: String,
    split: String,
    #[serde(default)]
    config: Option<RunConfig>,
    finished_unix: u64,
    summaries: BTreeMap<String, Summary>,
    runs: Vec<RunResult>,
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
    let manifest_path = root.join("manifest.json");
    if !manifest_path.exists() {
        bail!(
            "{} not found; build the corpus first with `cargo xtask corpus`",
            manifest_path.display()
        );
    }
    let manifest: Manifest = serde_json::from_slice(&std::fs::read(&manifest_path)?)
        .with_context(|| format!("reading {}", manifest_path.display()))?;

    let commit = if args.save {
        Some(history::clean_head(&workspace)?)
    } else {
        None
    };
    let inputs = expand_inputs(&args.inputs)?;
    let mut jobs = collect_jobs(&root, &manifest, &args, &inputs);
    if let Some(n) = args.limit {
        jobs.truncate(n);
    }
    if jobs.is_empty() {
        bail!("nothing to evaluate with these filters");
    }

    let recognizer = if args.oracle { "oracle" } else { "transcribr" };
    let binary = if args.oracle {
        None
    } else {
        Some(build_transcribr(&workspace)?)
    };
    let pred_dir = root.join("eval").join(format!("pred-{recognizer}"));
    let threads = args.jobs.unwrap_or_else(|| {
        std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).max(1))
    });
    eprintln!(
        "evaluating {recognizer} on {} runs ({} split, inputs: {}) with {threads} at a time",
        jobs.len(),
        args.split,
        inputs.join(", ")
    );

    let timeout = Duration::from_secs(args.timeout);
    let done = std::sync::atomic::AtomicUsize::new(0);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()?;
    let runs: Vec<RunResult> = pool.install(|| {
        jobs.par_iter()
            .map(|job| {
                let result = run_job(job, binary.as_deref(), args.rescore, &pred_dir, timeout);
                let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                if n.is_multiple_of(25) || n == jobs.len() {
                    eprintln!("  {n}/{}", jobs.len());
                }
                result
            })
            .collect()
    });

    let mut summaries: BTreeMap<String, Summary> = BTreeMap::new();
    for (job, r) in jobs.iter().zip(&runs) {
        for key in [r.input.clone(), format!("{}:{}", r.input, job.unit_kind)] {
            let s = summaries.entry(key).or_default();
            s.runs += 1;
            s.no_output += (r.status == Status::NoOutput) as usize;
            s.corrupt += (r.status == Status::Corrupt) as usize;
            if let Some(c) = &r.counts {
                s.with_truth += 1;
                s.counts.add(c);
                s.measure_count_exact += (r.truth_measure_count == r.pred_measure_count) as usize;
            }
        }
    }

    let report = Report {
        recognizer: recognizer.into(),
        split: args.split.clone(),
        config: Some(RunConfig {
            recognizer: recognizer.into(),
            split: args.split.clone(),
            inputs: inputs.clone(),
            kind: args.kind.clone(),
            unit: args.unit.clone(),
            limit: args.limit,
        }),
        finished_unix: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs(),
        summaries,
        runs,
    };

    let eval_dir = root.join("eval");
    std::fs::create_dir_all(&eval_dir)?;
    let latest = eval_dir.join(format!("latest-{recognizer}-{}.json", args.split));
    let previous: Option<Report> = std::fs::read(&latest)
        .ok()
        .and_then(|b| serde_json::from_slice::<Report>(&b).ok())
        .filter(|p| p.config.is_some() && p.config == report.config);
    print_report(&report, previous.as_ref());
    crate::util::write_json(&latest, &report)?;
    eprintln!("\nper-run details: {}", latest.display());
    eprintln!("predictions:     {}", pred_dir.display());
    if let Some(commit) = &commit {
        let saved = history::save(&workspace, commit, &report)?;
        eprintln!("saved:           {}", saved.display());
    }

    let corrupt: Vec<&RunResult> = report
        .runs
        .iter()
        .filter(|r| r.status == Status::Corrupt)
        .collect();
    if !corrupt.is_empty() {
        eprintln!("\nCORRUPT OUTPUT (the never-corrupt gate failed):");
        for r in &corrupt {
            eprintln!(
                "  {} [{}]: {}",
                r.id,
                r.input,
                r.error.as_deref().unwrap_or("")
            );
        }
        bail!("{} run(s) produced corrupt output", corrupt.len());
    }
    Ok(())
}

fn expand_inputs(requested: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for r in requested {
        if r == "all" {
            return Ok(INPUT_KINDS.iter().map(|s| s.to_string()).collect());
        }
        if !INPUT_KINDS.contains(&r.as_str()) {
            bail!("unknown input {r:?}; expected one of {INPUT_KINDS:?} or all");
        }
        out.push(r.clone());
    }
    Ok(out)
}

fn split_matches(split: &str, wanted: &str) -> bool {
    wanted == "all" || split == wanted
}

fn collect_jobs(root: &Path, manifest: &Manifest, args: &Args, inputs: &[String]) -> Vec<Job> {
    let wants = |k: &str| inputs.iter().any(|i| i == k);
    let mut jobs = Vec::new();
    for u in &manifest.units {
        if !split_matches(&u.split, &args.split)
            || args.kind.as_ref().is_some_and(|k| k != &u.kind)
            || args
                .unit
                .as_ref()
                .is_some_and(|f| !u.id.contains(f.as_str()))
            || args.detector_split.as_ref().is_some_and(|want| {
                crate::dataset::split_of(&root.join(&u.dir))
                    .map_or(true, |(split, _)| split != *want)
            })
        {
            continue;
        }
        let dir = root.join(&u.dir);
        let truth = dir.join("truth.musicxml");
        let mut push = |input: String, files: Vec<PathBuf>, truth: PathBuf| {
            if !files.is_empty() && truth.exists() {
                jobs.push(Job {
                    id: u.id.clone(),
                    input,
                    unit_kind: u.kind.clone(),
                    files,
                    truth: Some(truth),
                });
            }
        };
        if wants("clean") {
            push("clean".into(), pages(&dir, ".png"), truth.clone());
        }
        if wants("degraded") {
            push(
                "degraded".into(),
                pages(&dir, ".degraded.jpg"),
                truth.clone(),
            );
        }
        if wants("pdf") {
            let pdf = dir.join("score.pdf");
            if pdf.exists() {
                push("pdf".into(), vec![pdf], truth.clone());
            }
        }
        if wants("variants") {
            for style in u.variants.keys() {
                let vdir = dir.join("variants").join(style);
                push(
                    format!("variant-{style}"),
                    pages(&vdir, ".png"),
                    vdir.join("truth.musicxml"),
                );
            }
        }
        if wants("attached") {
            for a in &u.inputs {
                let f = root.join(&a.file);
                if f.exists() {
                    push("attached".into(), vec![f], truth.clone());
                }
            }
        }
    }
    if wants("scans") {
        for i in manifest.inputs.iter().filter(|i| i.tier == "C") {
            let unit = manifest
                .units
                .iter()
                .find(|u| Some(&u.id) == i.possible_truth.as_ref());
            let pdf = root.join(&i.dir).join("input.pdf");
            let Some(unit) = unit.filter(|_| pdf.exists()) else {
                continue;
            };
            if split_matches(&i.split, &args.split)
                && args.unit.as_ref().is_none_or(|f| i.id.contains(f.as_str()))
            {
                jobs.push(Job {
                    id: i.id.clone(),
                    input: "scans".into(),
                    unit_kind: unit.kind.clone(),
                    files: vec![pdf],
                    truth: Some(root.join(&unit.dir).join("truth.musicxml")),
                });
            }
        }
    }
    if wants("untruthed") && args.kind.is_none() {
        for i in &manifest.inputs {
            let pdf = root.join(&i.dir).join("input.pdf");
            if split_matches(&i.split, &args.split)
                && args.unit.as_ref().is_none_or(|f| i.id.contains(f.as_str()))
                && pdf.exists()
            {
                jobs.push(Job {
                    id: i.id.clone(),
                    input: "untruthed".into(),
                    unit_kind: "input".into(),
                    files: vec![pdf],
                    truth: None,
                });
            }
        }
    }
    jobs
}

/// `page-1<suffix>`, `page-2<suffix>`, … in page order.
fn pages(dir: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut pages: Vec<(usize, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let n = name.strip_prefix("page-")?.strip_suffix(suffix)?;
            Some((n.parse().ok()?, e.path()))
        })
        .collect();
    pages.sort();
    pages.into_iter().map(|(_, p)| p).collect()
}

fn build_transcribr(workspace: &Path) -> Result<PathBuf> {
    eprintln!("building transcribr (release)…");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let status = Command::new(cargo)
        .args(["build", "--release", "--quiet", "-p", "transcribr-cli"])
        .current_dir(workspace)
        .status()
        .context("running cargo build")?;
    if !status.success() {
        bail!("building transcribr failed");
    }
    Ok(crate::util::target_dir()
        .join("release")
        .join(format!("transcribr{}", std::env::consts::EXE_SUFFIX)))
}

fn run_job(
    job: &Job,
    binary: Option<&Path>,
    rescore: bool,
    pred_dir: &Path,
    timeout: Duration,
) -> RunResult {
    let started = Instant::now();
    let dir = pred_dir.join(&job.input);
    let pred = dir.join(format!("{}.musicxml", job.id));
    let log = dir.join(format!("{}.log", job.id));
    let mut result = RunResult {
        id: job.id.clone(),
        input: job.input.clone(),
        status: Status::NoOutput,
        error: None,
        truth_measure_count: None,
        pred_measure_count: None,
        counts: None,
        seconds: 0.0,
    };

    let truth = match job.truth.as_deref().map(parse::parse_file).transpose() {
        Ok(t) => t,
        Err(e) => {
            result.error = Some(format!("ground truth unreadable: {e:#}"));
            return result;
        }
    };
    result.truth_measure_count = truth.as_ref().map(compare::measure_count);

    let produced = std::fs::create_dir_all(&dir)
        .map_err(anyhow::Error::from)
        .and_then(|_| {
            if rescore {
                return Ok(());
            }
            let _ = std::fs::remove_file(&pred);
            match binary {
                Some(bin) => run_transcribr(bin, &job.files, &pred, &log, timeout),
                None => match &job.truth {
                    Some(t) => std::fs::copy(t, &pred).map(|_| ()).map_err(Into::into),
                    None => bail!("no ground truth to copy"),
                },
            }
        });
    if let Err(e) = produced {
        result.error = Some(format!("{e:#}"));
    }

    if pred.exists() {
        // The gate is for transcribr's output; MuseScore's own files (the oracle)
        // legitimately use things the checker doesn't accept yet, like pickup measures.
        match check_and_parse(&pred, binary.is_some()) {
            Ok(doc) => {
                result.status = Status::Ok;
                result.pred_measure_count = Some(compare::measure_count(&doc));
                result.counts = truth.as_ref().map(|t| compare::compare(t, &doc));
            }
            Err(e) => {
                result.status = Status::Corrupt;
                result.error = Some(format!("{e:#}"));
            }
        }
    }
    if result.status == Status::NoOutput && truth.is_some() {
        result.pred_measure_count = Some(0);
        result.counts = truth
            .as_ref()
            .map(|t| compare::compare(t, &parse::Doc::default()));
    }
    result.seconds = started.elapsed().as_secs_f64();
    result
}

fn check_and_parse(path: &Path, gate: bool) -> Result<parse::Doc> {
    let text = std::fs::read_to_string(path)?;
    if gate {
        transcribr_musicxml::check_musicxml(&text).context("checker")?;
    }
    parse::parse(&text)
}

fn run_transcribr(
    bin: &Path,
    files: &[PathBuf],
    pred: &Path,
    log: &Path,
    timeout: Duration,
) -> Result<()> {
    let log_file = std::fs::File::create(log)?;
    let mut child = Command::new(bin)
        .args(files)
        .arg("-o")
        .arg(pred)
        .stdout(Stdio::null())
        .stderr(log_file)
        .spawn()
        .with_context(|| format!("starting {}", bin.display()))?;
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            if status.success() {
                return Ok(());
            }
            let tail = std::fs::read_to_string(log).unwrap_or_default();
            let last = tail.lines().last().unwrap_or("").trim().to_string();
            bail!("transcribr exited with {status}: {last}");
        }
        if started.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            bail!("timed out after {}s", timeout.as_secs());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn pct(num: usize, den: usize) -> Option<f64> {
    (den > 0).then_some(100.0 * num as f64 / den as f64)
}

fn f1(matched: usize, truth: usize, pred: usize) -> Option<f64> {
    pct(2 * matched, truth + pred)
}

/// The [`Counts::marks`] reported together; the rest are ornaments and
/// the like.
const ARTICULATIONS: &[&str] = &["staccato", "staccatissimo", "tenuto", "accent", "marcato"];
const SLIDES: &[&str] = &[
    "fall",
    "fall_wavy",
    "doit",
    "doit_wavy",
    "scoop",
    "scoop_wavy",
    "plop",
    "plop_wavy",
    "glissando",
    "glissando_wavy",
];

/// (label, value) rows for one summary; `None` means "nothing to measure".
fn metrics(s: &Summary) -> Vec<(&'static str, Option<f64>)> {
    let c = &s.counts;
    let marks = |names: &[&str]| {
        let of = |count: fn(&compare::Tally) -> usize| {
            names
                .iter()
                .filter_map(|&n| c.marks.get(n))
                .map(count)
                .sum()
        };
        f1(of(|t| t.matched), of(|t| t.truth), of(|t| t.pred))
    };
    let other: Vec<&compare::Tally> = c
        .marks
        .iter()
        .filter(|(n, _)| !ARTICULATIONS.contains(&n.as_str()) && !SLIDES.contains(&n.as_str()))
        .map(|(_, tally)| tally)
        .collect();
    vec![
        (
            "output ok (%)",
            pct(s.runs - s.no_output - s.corrupt, s.runs),
        ),
        (
            "measure count exact (%)",
            pct(s.measure_count_exact, s.with_truth),
        ),
        (
            "measures aligned (F1)",
            f1(c.aligned_measures, c.truth_measures, c.pred_measures),
        ),
        (
            "measures exact (%)",
            pct(c.exact_measures, c.truth_measures),
        ),
        (
            "notes, pitch (F1)",
            f1(c.matched_notes, c.truth_notes, c.pred_notes),
        ),
        (
            "rests (F1)",
            f1(c.matched_rests, c.truth_rests, c.pred_rests),
        ),
        (
            "duration (% of matched)",
            pct(c.matched_same_duration, c.matched_events),
        ),
        (
            "accidentals (recall)",
            pct(c.matched_accidentals, c.truth_accidentals),
        ),
        (
            "tuplets (recall)",
            pct(c.matched_tuplet_events, c.truth_tuplet_events),
        ),
        (
            "tuplets (F1)",
            f1(
                c.matched_tuplet_events,
                c.truth_tuplet_events,
                c.pred_tuplet_events,
            ),
        ),
        (
            "bars, invented tuplet (%)",
            pct(c.invented_tuplet_measures, c.aligned_measures),
        ),
        (
            "bars, rhythm too fine (%)",
            pct(c.finer_measures, c.aligned_measures),
        ),
        ("ties (F1)", f1(c.matched_ties, c.truth_ties, c.pred_ties)),
        (
            "chord symbols (F1)",
            f1(c.matched_chords, c.truth_chords, c.pred_chords),
        ),
        (
            "repeats, endings, jumps (F1)",
            f1(c.matched_structure, c.truth_structure, c.pred_structure),
        ),
        (
            "dynamics, hairpins (F1)",
            f1(
                c.markings[0].matched,
                c.markings[0].truth,
                c.markings[0].pred,
            ),
        ),
        (
            "rehearsal, tempo marks (F1)",
            f1(
                c.markings[1].matched,
                c.markings[1].truth,
                c.markings[1].pred,
            ),
        ),
        (
            "other text (F1)",
            f1(
                c.markings[2].matched,
                c.markings[2].truth,
                c.markings[2].pred,
            ),
        ),
        (
            "lyrics (F1)",
            f1(c.lyrics.matched, c.lyrics.truth, c.lyrics.pred),
        ),
        (
            "  a syllable on the right note (F1)",
            f1(c.placed_lyrics, c.lyrics.truth, c.lyrics.pred),
        ),
        (
            "  words joined right (% of matched)",
            pct(c.joined_lyrics, c.lyrics.matched),
        ),
        ("articulations (F1)", marks(ARTICULATIONS)),
        ("falls, glissandos (F1)", marks(SLIDES)),
        (
            "ornaments, other marks (F1)",
            f1(
                other.iter().map(|t| t.matched).sum(),
                other.iter().map(|t| t.truth).sum(),
                other.iter().map(|t| t.pred).sum(),
            ),
        ),
        (
            "chord roots (F1)",
            f1(c.matched_chord_roots, c.truth_chords, c.pred_chords),
        ),
        (
            "transposition (% of staves)",
            pct(c.matched_transpose, c.paired_staves),
        ),
        (
            "  missed: bar not aligned (%)",
            pct(c.missed.unaligned_bar, c.truth_notes),
        ),
        (
            "  missed: bar has no notes (%)",
            pct(c.missed.empty_bar, c.truth_notes),
        ),
        (
            "  missed: accidental (%)",
            pct(c.missed.accidental, c.truth_notes),
        ),
        (
            "  missed: other pitch (%)",
            pct(c.missed.other_pitch, c.truth_notes),
        ),
        ("  missed: onset (%)", pct(c.missed.onset, c.truth_notes)),
        (
            "  missed: not found (%)",
            pct(c.missed.not_found, c.truth_notes),
        ),
        (
            "extra notes (% of predicted)",
            pct(c.extra_notes, c.pred_notes),
        ),
        (
            "multi-bar rests (recall)",
            pct(c.matched_multi_rests, c.truth_multi_rests),
        ),
        (
            "clef (% of aligned)",
            pct(c.matched_clef, c.aligned_measures),
        ),
        ("key (% of aligned)", pct(c.matched_key, c.aligned_measures)),
        (
            "time (% of aligned)",
            pct(c.matched_time, c.aligned_measures),
        ),
    ]
}

fn print_report(report: &Report, previous: Option<&Report>) {
    // One column per input kind; the per-unit-kind breakdowns go in the JSON only.
    let columns: Vec<&str> = report
        .summaries
        .keys()
        .map(String::as_str)
        .filter(|k| !k.contains(':'))
        .collect();
    const W: usize = 18;
    println!();
    print!(
        "{:<26}",
        format!("{} / {}", report.recognizer, report.split)
    );
    for c in &columns {
        print!("{c:>W$}");
    }
    println!();
    let row = |label: &str, cell: &dyn Fn(&str) -> String| {
        print!("{label:<26}");
        for c in &columns {
            print!("{:>W$}", cell(c));
        }
        println!();
    };
    row("runs", &|k| report.summaries[k].runs.to_string());
    row("no output", &|k| report.summaries[k].no_output.to_string());
    row("corrupt", &|k| report.summaries[k].corrupt.to_string());

    for (i, (label, _)) in metrics(&Summary::default()).into_iter().enumerate() {
        row(label, &|k| {
            let now = metrics(&report.summaries[k])[i].1;
            let before = previous
                .and_then(|p| p.summaries.get(k))
                .and_then(|p| metrics(p)[i].1);
            fmt_cell(now, before)
        });
    }
}

fn fmt_cell(now: Option<f64>, before: Option<f64>) -> String {
    match (now, before) {
        (None, _) => "-".into(),
        (Some(n), Some(b)) if (n - b).abs() >= 0.05 => format!("{n:.1} ({:+.1})", n - b),
        (Some(n), _) => format!("{n:.1}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHORT_MEASURE: &str = r#"<score-partwise version="4.0"><part id="P1"><measure number="1">
<attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><rest/><duration>3</duration><voice>1</voice></note></measure></part></score-partwise>"#;

    #[test]
    fn gate_rejects_a_measure_that_does_not_add_up() {
        let dir = std::env::temp_dir().join(format!("xtask-eval-gate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pred.musicxml");
        std::fs::write(&path, SHORT_MEASURE).unwrap();
        assert!(check_and_parse(&path, true).is_err());
        assert!(check_and_parse(&path, false).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

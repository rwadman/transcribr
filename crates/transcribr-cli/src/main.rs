use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use thiserror::Error;
use transcribr_ir::{skeleton, Key, Time};

/// Read PDFs and images of sheet music and produce a score that MuseScore
/// opens.
#[derive(Parser)]
#[command(name = "transcribr")]
struct Cli {
    /// Input files to transcribe (PDFs or images), read as consecutive
    /// pages in the order given. Mutually exclusive with `--empty`.
    inputs: Vec<PathBuf>,

    /// Make an empty skeleton score instead of transcribing a file, shaped
    /// `PARTSxMEASURES` (e.g. `3x16` for 3 parts and 16 measures).
    #[arg(long, value_name = "PARTSxMEASURES")]
    empty: Option<String>,

    /// Where to write the MusicXML (or .mxl, if `--mxl` is set). Required
    /// with `--empty`; with an input file, full transcription isn't
    /// implemented yet, so this is only useful together with
    /// `--debug-dir`.
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// Also write a compressed `.mxl` instead of plain `.musicxml`.
    #[arg(long)]
    mxl: bool,

    /// Write a debug overlay PNG per input page per pipeline stage (for
    /// now: detected staff lines) into this directory.
    #[arg(long, value_name = "DIR")]
    debug_dir: Option<PathBuf>,
}

#[derive(Error, Debug)]
enum CliError {
    #[error("--empty must look like PARTSxMEASURES (e.g. 3x16), got {0:?}")]
    BadEmptyShape(String),
    #[error(transparent)]
    Score(#[from] transcribr_ir::ScoreError),
    #[error("--output is required with --empty")]
    MissingOutput,
    #[error("full transcription is not implemented yet; use --debug-dir to see the pipeline so far, or --empty for a skeleton score")]
    TranscriptionNotImplemented,
    #[error("no input file and no --empty given")]
    NoInput,
    #[error(transparent)]
    Input(#[from] transcribr_input::InputError),
    #[error("io error writing {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

fn parse_empty_shape(s: &str) -> Result<(usize, usize), CliError> {
    let (parts, measures) = s
        .split_once('x')
        .ok_or_else(|| CliError::BadEmptyShape(s.to_string()))?;
    let parts: usize = parts
        .parse()
        .map_err(|_| CliError::BadEmptyShape(s.to_string()))?;
    let measures: usize = measures
        .parse()
        .map_err(|_| CliError::BadEmptyShape(s.to_string()))?;
    if parts == 0 || measures == 0 {
        return Err(CliError::BadEmptyShape(s.to_string()));
    }
    Ok((parts, measures))
}

fn run(cli: Cli) -> Result<(), CliError> {
    if let Some(shape) = &cli.empty {
        let (part_count, measure_count) = parse_empty_shape(shape)?;
        let part_names: Vec<String> = (1..=part_count).map(|i| format!("Part {i}")).collect();
        let score = skeleton(
            &part_names,
            measure_count,
            Key::c_major(),
            Time::new(4, 4).unwrap(),
        )?;
        let output = cli.output.as_ref().ok_or(CliError::MissingOutput)?;
        write_score(&score, output, cli.mxl)?;
        return Ok(());
    }

    if cli.inputs.is_empty() {
        return Err(CliError::NoInput);
    }

    run_pipeline_so_far(&cli.inputs, cli.debug_dir.as_deref())?;

    if cli.output.is_some() {
        return Err(CliError::TranscriptionNotImplemented);
    }
    Ok(())
}

fn write_score(score: &transcribr_ir::Score, output: &PathBuf, mxl: bool) -> Result<(), CliError> {
    let verified = transcribr_musicxml::write_verified(score);
    if verified.fell_back_to_skeleton {
        eprintln!("warning: output failed verification and was replaced with a blank skeleton");
    }

    if mxl {
        let bytes = transcribr_musicxml::write_mxl(&verified.musicxml)
            .unwrap_or_else(|e| panic!("writing .mxl container failed: {e}"));
        std::fs::write(output, bytes).map_err(|source| CliError::Io {
            path: output.clone(),
            source,
        })?;
    } else {
        std::fs::write(output, &verified.musicxml).map_err(|source| CliError::Io {
            path: output.clone(),
            source,
        })?;
    }
    Ok(())
}

/// Runs load → preprocess → staff detection (PLAN.md §3 stages 1–3, the
/// only ones implemented so far) and, if `debug_dir` is set, writes an
/// overlay PNG of the detected staff lines for each page.
fn run_pipeline_so_far(
    inputs: &[PathBuf],
    debug_dir: Option<&std::path::Path>,
) -> Result<(), CliError> {
    if let Some(dir) = debug_dir {
        std::fs::create_dir_all(dir).map_err(|source| CliError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
    }

    let mut pages = Vec::new();
    for input in inputs {
        pages.extend(transcribr_input::load_pages(input)?);
    }
    for (page_index, page) in pages.iter().enumerate() {
        let binary = transcribr_input::preprocess::binarize_sauvola(&page.gray, 25, 0.2);
        let (deskewed, angle) = transcribr_input::preprocess::deskew(&binary);
        let denoised = transcribr_input::preprocess::denoise(&deskewed);
        let staves = transcribr_omr::detect_staves(&denoised);

        eprintln!(
            "page {}: {:.0} dpi, deskewed {:.2} degrees, {} staff(s) found",
            page_index + 1,
            page.dpi,
            angle,
            staves.len()
        );

        if let Some(dir) = debug_dir {
            let overlay = transcribr_omr::draw_debug_overlay(&denoised, &staves);
            let path = dir.join(format!("page-{}-staves.png", page_index + 1));
            overlay.save(&path).map_err(|source| CliError::Io {
                path: path.clone(),
                source: std::io::Error::other(source.to_string()),
            })?;
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

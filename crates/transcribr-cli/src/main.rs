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
    /// Input file to transcribe (PDF or image). Mutually exclusive with
    /// `--empty`, which this milestone supports instead.
    input: Option<PathBuf>,

    /// Make an empty skeleton score instead of transcribing a file, shaped
    /// `PARTSxMEASURES` (e.g. `3x16` for 3 parts and 16 measures).
    #[arg(long, value_name = "PARTSxMEASURES")]
    empty: Option<String>,

    /// Where to write the MusicXML (or .mxl, if `--mxl` is set).
    #[arg(short, long)]
    output: PathBuf,

    /// Also write a compressed `.mxl` instead of plain `.musicxml`.
    #[arg(long)]
    mxl: bool,
}

#[derive(Error, Debug)]
enum CliError {
    #[error("--empty must look like PARTSxMEASURES (e.g. 3x16), got {0:?}")]
    BadEmptyShape(String),
    #[error(transparent)]
    Score(#[from] transcribr_ir::ScoreError),
    #[error("transcribing an input file is not implemented yet; use --empty for now")]
    TranscriptionNotImplemented,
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
    let score = if let Some(shape) = &cli.empty {
        let (part_count, measure_count) = parse_empty_shape(shape)?;
        let part_names: Vec<String> = (1..=part_count).map(|i| format!("Part {i}")).collect();
        skeleton(
            &part_names,
            measure_count,
            Key::c_major(),
            Time::new(4, 4).unwrap(),
        )?
    } else if cli.input.is_some() {
        return Err(CliError::TranscriptionNotImplemented);
    } else {
        return Err(CliError::BadEmptyShape(
            "(no --empty given, and no input file)".to_string(),
        ));
    };

    let verified = transcribr_musicxml::write_verified(&score);
    if verified.fell_back_to_skeleton {
        eprintln!("warning: output failed verification and was replaced with a blank skeleton");
    }

    if cli.mxl {
        let bytes = transcribr_musicxml::write_mxl(&verified.musicxml)
            .unwrap_or_else(|e| panic!("writing .mxl container failed: {e}"));
        std::fs::write(&cli.output, bytes).map_err(|source| CliError::Io {
            path: cli.output.clone(),
            source,
        })?;
    } else {
        std::fs::write(&cli.output, &verified.musicxml).map_err(|source| CliError::Io {
            path: cli.output.clone(),
            source,
        })?;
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

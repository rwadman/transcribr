mod instrument;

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
    /// pages in the order given. Recognition covers layout, clefs, keys,
    /// time signatures, notes and rests in up to two voices, accidentals,
    /// ties and triplets.
    inputs: Vec<PathBuf>,

    /// Make an empty skeleton score instead of transcribing a file, shaped
    /// `PARTSxMEASURES` (e.g. `3x16` for 3 parts and 16 measures).
    #[arg(long, value_name = "PARTSxMEASURES")]
    empty: Option<String>,

    /// Where to write the MusicXML (or .mxl, if `--mxl` is set). Required
    /// unless only `--debug-dir` output is wanted.
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// Also write a compressed `.mxl` instead of plain `.musicxml`.
    #[arg(long)]
    mxl: bool,

    /// Write a debug overlay PNG per input page (staff lines, barlines,
    /// systems, measures) into this directory.
    #[arg(long, value_name = "DIR")]
    debug_dir: Option<PathBuf>,

    /// The instrument a single-part input is for, e.g. "tenor sax" or
    /// "trumpet" (English or Swedish), so a transposing part sounds at
    /// the right pitch. Guessed from the input's file or folder name if
    /// not given.
    #[arg(long, value_name = "NAME")]
    instrument: Option<String>,

    /// Also save the review session (every measure's likeliest readings,
    /// why it is flagged, and which reading was taken) as JSON.
    #[arg(long, value_name = "FILE")]
    session: Option<PathBuf>,

    /// Debugging: start from a saved session instead of input files.
    #[arg(long, value_name = "FILE", hide = true)]
    from_session: Option<PathBuf>,

    /// Debugging: apply choices of reading, a JSON list of
    /// `{"part": P, "measure": M, "reading": R}`, before writing.
    #[arg(long, value_name = "FILE", hide = true)]
    choices: Option<PathBuf>,
}

#[derive(Error, Debug)]
enum CliError {
    #[error("--empty must look like PARTSxMEASURES (e.g. 3x16), got {0:?}")]
    BadEmptyShape(String),
    #[error(transparent)]
    Score(#[from] transcribr_ir::ScoreError),
    #[error("--output is required (or --debug-dir, for overlays only)")]
    MissingOutput,
    #[error("no input file and no --empty given")]
    NoInput,
    #[error("unknown instrument {0:?} (try e.g. \"alto sax\", \"trumpet\" or \"bass\")")]
    UnknownInstrument(String),
    #[error(transparent)]
    Input(#[from] transcribr_input::InputError),
    #[error("{path}: {source}")]
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error(transparent)]
    Choice(#[from] transcribr_sanitize::ChoiceError),
    #[error("io error with {path}: {source}")]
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

    if cli.inputs.is_empty() && cli.from_session.is_none() {
        return Err(CliError::NoInput);
    }

    if cli.output.is_none() && cli.debug_dir.is_none() && cli.session.is_none() {
        return Err(CliError::MissingOutput);
    }
    let instrument = match &cli.instrument {
        Some(name) => {
            Some(instrument::parse(name).ok_or_else(|| CliError::UnknownInstrument(name.clone()))?)
        }
        None => cli.inputs.first().and_then(|i| instrument::guess(i)),
    };
    let mut session = match &cli.from_session {
        Some(path) => read_json(path)?,
        None => {
            let raw_pages = recognize(&cli.inputs, cli.debug_dir.as_deref())?;
            if cli.output.is_none() && cli.session.is_none() {
                return Ok(());
            }
            transcribr_sanitize::Session::from_pages(&raw_pages)
        }
    };
    if let Some(path) = &cli.choices {
        let choices: Vec<transcribr_sanitize::Choice> = read_json(path)?;
        session.apply(&choices)?;
    }
    if let Some(path) = &cli.session {
        let json = serde_json::to_string_pretty(&session).map_err(|source| CliError::Json {
            path: path.clone(),
            source,
        })?;
        std::fs::write(path, json).map_err(|source| CliError::Io {
            path: path.clone(),
            source,
        })?;
    }
    if let Some(output) = &cli.output {
        let mut score = session.score();
        // A full score's parts would each need their own name; only a
        // single part is named after the file.
        // A part in the octave-down treble clef is a tenor voice, not a
        // tenor saxophone: no wind part is written that way.
        let in_8vb = score.parts()[0].measures()[0]
            .attributes()
            .clef
            .is_some_and(|c| c.octave_change() != 0);
        let instrument =
            instrument.filter(|i| cli.instrument.is_some() || !(in_8vb && i.transpose.is_some()));
        if let (Some(instrument), 1) = (instrument, score.parts().len()) {
            score = score.with_instrument(0, instrument.name, instrument.transpose);
            eprintln!("instrument: {}", instrument.name);
        }
        write_score(&score, output, cli.mxl)?;
        eprintln!(
            "wrote {} part(s), {} measure(s)",
            score.parts().len(),
            score.measure_count(),
        );
    }
    eprintln!("{} measure(s) flagged for review", session.flagged().len());
    Ok(())
}

fn read_json<T: serde::de::DeserializeOwned>(path: &PathBuf) -> Result<T, CliError> {
    let text = std::fs::read_to_string(path).map_err(|source| CliError::Io {
        path: path.clone(),
        source,
    })?;
    serde_json::from_str(&text).map_err(|source| CliError::Json {
        path: path.clone(),
        source,
    })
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

/// Load → preprocess → layout and symbols (PLAN.md §3) for every page,
/// writing an overlay per page if `debug_dir` is set.
fn recognize(
    inputs: &[PathBuf],
    debug_dir: Option<&std::path::Path>,
) -> Result<Vec<transcribr_sanitize::RawPage>, CliError> {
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
    let mut raw_pages = Vec::with_capacity(pages.len());
    for (page_index, page) in pages.iter().enumerate() {
        let binary = transcribr_input::preprocess::binarize_sauvola(&page.gray, 25, 0.2);
        let (deskewed, angle) = transcribr_input::preprocess::deskew(&binary);
        let denoised = transcribr_input::preprocess::denoise(&deskewed);
        let layout = transcribr_omr::analyze_page(&denoised);

        let measures: usize = layout.systems.iter().map(|s| s.measures.len()).sum();
        eprintln!(
            "page {}: {:.0} dpi, deskewed {:.2} degrees, {} staves in {} system(s), {} measure(s)",
            page_index + 1,
            page.dpi,
            angle,
            layout.staves.len(),
            layout.systems.len(),
            measures
        );

        if let Some(dir) = debug_dir {
            let overlay = transcribr_omr::draw_layout_overlay(&denoised, &layout);
            let path = dir.join(format!("page-{}-layout.png", page_index + 1));
            overlay.save(&path).map_err(|source| CliError::Io {
                path: path.clone(),
                source: std::io::Error::other(source.to_string()),
            })?;
        }
        raw_pages.push(layout.to_raw_page());
    }
    Ok(raw_pages)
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

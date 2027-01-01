mod review;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use thiserror::Error;
use transcribr_ir::{skeleton, Key, Time};
use transcribr_musicxml::{Assembly, Files};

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

    /// Where to write the score: MusicXML, compressed if the name ends in
    /// `.mxl`, or `.mscz`. Required unless only
    /// `--debug-dir` output is wanted.
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// Write compressed MusicXML whatever the output's name.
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

    /// Open the input in the transcribr app to review its uncertain
    /// measures, instead of writing anything here. Several PDFs are the
    /// parts of one score there; images are the pages of one part. Without
    /// this flag the CLI never opens a window.
    #[arg(long, conflicts_with_all = ["empty", "output", "debug_dir", "session", "from_session", "choices"])]
    review: bool,

    /// Merge score files, usually one part each, into one full score
    /// instead of transcribing anything. Takes MusicXML (`.musicxml`,
    /// `.mxl`) and `.mscz`, which only MuseScore can read; the parts are in
    /// the order given. `--output` may be any of these too.
    #[arg(long, requires = "output", conflicts_with_all = ["empty", "debug_dir", "instrument", "session", "review", "from_session", "choices"])]
    merge: bool,

    /// With `--merge`: write out a part's repeats where others have them
    /// written out.
    #[arg(long, requires = "merge")]
    write_out_repeats: bool,

    /// With `--merge`: give all parts the same key signatures, as they
    /// sound. The notes stay the same.
    #[arg(long, requires = "merge")]
    same_keys: bool,

    /// With `--merge`: write parts that aren't as long as the others, or in
    /// another key, to scores of their own, or each part to one. They are
    /// named after `--output` and the parts in them.
    #[arg(long, requires = "merge", value_name = "WHICH")]
    split: Option<Split>,

    /// Debugging: start from a saved session instead of input files.
    #[arg(long, value_name = "FILE", hide = true)]
    from_session: Option<PathBuf>,

    /// Debugging: apply choices of reading, a JSON list of
    /// `{"part": P, "measure": M, "reading": R}`, before writing.
    #[arg(long, value_name = "FILE", hide = true)]
    choices: Option<PathBuf>,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Split {
    /// The parts that disagree with the others.
    Disagreeing,
    /// Each part.
    Each,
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
    #[error("{0}")]
    Review(String),
    #[error("{0}")]
    Merge(String),
    #[error("{0}")]
    Save(String),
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
    if let (true, Some(output)) = (cli.merge, &cli.output) {
        let how = Assembly {
            files: match cli.split {
                None => Files::One,
                Some(Split::Disagreeing) => Files::Agreeing,
                Some(Split::Each) => Files::Each,
            },
            write_out_repeats: cli.write_out_repeats,
            same_keys: cli.same_keys,
        };
        return merge(&cli.inputs, output, cli.mxl, how);
    }
    if cli.review {
        return review::open(&cli.inputs).map_err(CliError::Review);
    }

    if cli.output.is_none() && cli.debug_dir.is_none() && cli.session.is_none() {
        return Err(CliError::MissingOutput);
    }
    let named = match &cli.instrument {
        Some(name) => Some(
            transcribr_pipeline::instrument::parse(name)
                .ok_or_else(|| CliError::UnknownInstrument(name.clone()))?,
        ),
        None => None,
    };
    let mut session: transcribr_sanitize::Session = match &cli.from_session {
        Some(path) => read_json(path)?,
        None => {
            let pages = recognize(&cli.inputs, cli.debug_dir.as_deref())?;
            if cli.output.is_none() && cli.session.is_none() {
                return Ok(());
            }
            let mut session = transcribr_pipeline::session(&pages);
            session.instrument = transcribr_pipeline::guess_instrument(&session, &cli.inputs)
                .map(|i| i.name.to_string());
            session
        }
    };
    if let Some(instrument) = named {
        session.instrument = Some(instrument.name.to_string());
    }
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
        let (score, instrument) = transcribr_pipeline::output_score(&session);
        if let Some(instrument) = instrument {
            eprintln!("instrument: {}", instrument.name);
        }
        save_score(
            transcribr_pipeline::write_session(&session, &score, false),
            output,
            cli.mxl,
        )?;
        eprintln!(
            "wrote {} part(s), {} measure(s)",
            score.parts().len(),
            score.measure_count(),
        );
    }
    eprintln!("{} measure(s) flagged for review", session.flagged().len());
    Ok(())
}

fn merge(
    inputs: &[PathBuf],
    output: &std::path::Path,
    mxl: bool,
    how: Assembly,
) -> Result<(), CliError> {
    use transcribr_pipeline::merge::{check_output, merge, outputs, save};
    check_output(inputs, output).map_err(CliError::Merge)?;
    let made = merge(inputs, how).map_err(CliError::Merge)?;
    let names: Vec<Vec<String>> = made.scores.iter().map(|s| s.parts.clone()).collect();
    let paths = outputs(output, &names, how.files == Files::Each);
    for path in &paths {
        check_output(inputs, path).map_err(CliError::Merge)?;
        // The one given is asked for by name; these aren't.
        if path != output && path.exists() {
            let there = format!("{} is there already; move it first", path.display());
            return Err(CliError::Merge(there));
        }
    }
    for what in made.repeats.iter().chain(&made.keys) {
        eprintln!("mended: {what}");
    }
    for (score, path) in made.scores.iter().zip(&paths) {
        let left_out = save(&score.musicxml, path, mxl, None).map_err(CliError::Merge)?;
        warn_left_out(&left_out);
        for warning in &score.warnings {
            eprintln!("warning: {warning}");
        }
        eprintln!(
            "wrote {}: {} part(s), {} measure(s): {}",
            path.display(),
            score.parts.len(),
            score.measures,
            score.parts.join(", ")
        );
    }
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

/// Writes `score` to `output` as the kind of file its name says.
fn write_score(
    score: &transcribr_ir::Score,
    output: &std::path::Path,
    mxl: bool,
) -> Result<(), CliError> {
    save_score(transcribr_pipeline::write(score, false), output, mxl)
}

fn save_score(
    written: transcribr_pipeline::Written,
    output: &std::path::Path,
    mxl: bool,
) -> Result<(), CliError> {
    if written.fell_back_to_skeleton {
        eprintln!("warning: output failed verification and was replaced with a blank skeleton");
    }
    let musicxml = String::from_utf8(written.bytes)
        .map_err(|e| CliError::Save(format!("{}: {e}", output.display())))?;
    let left_out = transcribr_pipeline::merge::save(&musicxml, output, mxl, None);
    warn_left_out(&left_out.map_err(CliError::Save)?);
    Ok(())
}

/// Says what of a score there was no place for in a MuseScore file.
fn warn_left_out(what: &[String]) {
    if !what.is_empty() {
        eprintln!(
            "warning: left out, as only MuseScore itself can take them over: {}",
            what.join(", ")
        );
    }
}

/// Recognizes every page, logging each and writing an overlay per page
/// if `debug_dir` is set.
fn recognize(
    inputs: &[PathBuf],
    debug_dir: Option<&std::path::Path>,
) -> Result<Vec<transcribr_pipeline::RecognizedPage>, CliError> {
    if let Some(dir) = debug_dir {
        std::fs::create_dir_all(dir).map_err(|source| CliError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
    }
    let mut overlay_error = None;
    let pages = transcribr_pipeline::recognize(inputs, |index, page| {
        let layout = &page.layout;
        let measures: usize = layout.systems.iter().map(|s| s.measures.len()).sum();
        eprintln!(
            "page {}: {:.0} dpi, deskewed {:.2} degrees{}, {} staves in {} system(s), {} measure(s)",
            index + 1,
            page.dpi,
            page.angle,
            if page.flattened { ", flattened" } else { "" },
            layout.staves.len(),
            layout.systems.len(),
            measures
        );
        if let (Some(dir), None) = (debug_dir, &overlay_error) {
            let overlay = transcribr_omr::draw_layout_overlay(&page.image, layout);
            let path = dir.join(format!("page-{}-layout.png", index + 1));
            if let Err(e) = overlay.save(&path) {
                overlay_error = Some(CliError::Io {
                    path,
                    source: std::io::Error::other(e.to_string()),
                });
            }
        }
    })?;
    match overlay_error {
        Some(e) => Err(e),
        None => Ok(pages),
    }
}

/// Where `cargo xtask install` puts the models: `share/transcribr`, next to
/// the `bin` folder this program is in.
fn installed_models() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    Some(exe.parent()?.parent()?.join("share/transcribr"))
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Some(dir) = installed_models() {
        transcribr_pipeline::set_bundled_models(dir);
    }
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_output_s_name_says_what_kind_of_file_it_is() {
        let dir = std::env::temp_dir().join(format!("transcribr-cli-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let score = skeleton(&["Flute".to_string()], 2, Key::c_major(), Time::common()).unwrap();
        let start = |name: &str, mxl: bool| {
            let path = dir.join(name);
            write_score(&score, &path, mxl).unwrap();
            std::fs::read(&path).unwrap()[..2].to_vec()
        };
        let found = [
            start("a.mxl", false),
            start("a.musicxml", false),
            start("b.musicxml", true),
        ];
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, [b"PK", b"<?", b"PK"]);
    }
}

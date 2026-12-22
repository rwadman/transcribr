//! Driving the MuseScore command line.
//!
//! MuseScore 4.7.5 sometimes aborts (exit 134) after it has written its output, so exit codes
//! are logged but never trusted: callers check that the expected files exist.

use anyhow::{bail, Context, Result};
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Serialize)]
pub struct JobEntry {
    #[serde(rename = "in")]
    pub input: String,
    pub out: Vec<String>,
}

/// Part name and .mscz bytes for each part of a score.
pub type Parts = Vec<(String, Vec<u8>)>;

pub struct MuseScore {
    pub bin: PathBuf,
}

/// How a MuseScore process ended. A crash after writing the output shows up as `Signal(6)`.
pub enum Outcome {
    Exited(i32),
    Signal(i32),
    TimedOut,
}

impl MuseScore {
    pub fn locate(configured: Option<&str>) -> Result<Self> {
        let found = match configured {
            Some(p) => Some(crate::util::expand_tilde(p)).filter(|p| p.exists()),
            None => transcribr_pipeline::musescore::find()
                .or_else(|| Some("/usr/bin/musescore".into()).filter(|p: &PathBuf| p.exists())),
        };
        match found {
            Some(bin) => Ok(MuseScore { bin }),
            None => bail!(
                "MuseScore not found. Set MSCORE_BIN to its program file, or for the corpus \
                 `musescore = \"/path/to/mscore\"` in corpus/sources.toml."
            ),
        }
    }

    pub fn version(&self) -> String {
        Command::new(&self.bin)
            .arg("--version")
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    }

    /// Run MuseScore with all output appended to `log`. Kills it after `timeout`.
    fn run(&self, args: &[OsString], log: &Path, timeout: Duration) -> Result<Outcome> {
        let out = File::options().create(true).append(true).open(log)?;
        let mut child = Command::new(&self.bin)
            .args(args)
            .stdin(Stdio::null())
            .stdout(out.try_clone()?)
            .stderr(out)
            .spawn()
            .context("starting MuseScore")?;
        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(match status.code() {
                    Some(c) => Outcome::Exited(c),
                    None => Outcome::Signal(signal(status)),
                });
            }
            if start.elapsed() > timeout {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(Outcome::TimedOut);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn common_args(style: Option<&Path>, dpi: u32) -> Vec<OsString> {
        let mut args = Vec::new();
        if let Some(s) = style {
            args.push("-S".into());
            args.push(s.into());
        }
        args.push("-r".into());
        args.push(dpi.to_string().into());
        args
    }

    /// Run batch jobs in chunks, `parallel` MuseScore processes at a time.
    pub fn run_jobs(
        &self,
        entries: &[JobEntry],
        style: Option<&Path>,
        dpi: u32,
        parallel: usize,
        work: &Path,
        phase: &str,
    ) -> Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        fs::create_dir_all(work)?;
        let chunks: Vec<(usize, Vec<JobEntry>)> = entries
            .chunks(10)
            .map(<[JobEntry]>::to_vec)
            .enumerate()
            .collect();
        let total = chunks.len();
        let queue = Mutex::new(VecDeque::from(chunks));
        std::thread::scope(|s| {
            for _ in 0..parallel.max(1) {
                s.spawn(|| loop {
                    let Some((i, chunk)) = queue.lock().unwrap().pop_front() else {
                        break;
                    };
                    let job = work.join(format!("{phase}-{i:03}.json"));
                    let log = work.join(format!("{phase}-{i:03}.log"));
                    if fs::write(&job, serde_json::to_vec_pretty(&chunk).unwrap()).is_err() {
                        continue;
                    }
                    let mut args = Self::common_args(style, dpi);
                    args.push("-j".into());
                    args.push(job.into());
                    let code = self.run(&args, &log, Duration::from_secs(20 * 60));
                    eprintln!(
                        "  [{phase}] batch {}/{total} finished ({})",
                        i + 1,
                        describe(&code)
                    );
                });
            }
        });
        Ok(())
    }

    /// Export one output file (used to retry what a batch job didn't produce).
    pub fn export_one(
        &self,
        input: &Path,
        output: &Path,
        style: Option<&Path>,
        dpi: u32,
        log: &Path,
    ) -> Result<Outcome> {
        let mut args = Self::common_args(style, dpi);
        args.push("-o".into());
        args.push(output.into());
        args.push(input.into());
        self.run(&args, log, Duration::from_secs(5 * 60))
    }

    /// Split a score into its parts. Returns (part name, .mscz bytes); the list includes "Score".
    pub fn score_parts(&self, input: &Path, json_out: &Path, log: &Path) -> Result<Parts> {
        #[derive(Deserialize)]
        struct PartsJson {
            parts: Vec<String>,
            #[serde(rename = "partsBin")]
            parts_bin: Vec<String>,
        }
        let args: Vec<OsString> = vec![
            "--score-parts".into(),
            input.into(),
            "-o".into(),
            json_out.into(),
        ];
        let code = self.run(&args, log, Duration::from_secs(5 * 60))?;
        let text = fs::read(json_out)
            .with_context(|| format!("MuseScore wrote no parts data ({})", describe(&Ok(code))))?;
        let _ = fs::remove_file(json_out);
        let parsed: PartsJson =
            serde_json::from_slice(&text).context("parsing MuseScore parts data")?;
        let b64 = base64::engine::general_purpose::STANDARD;
        parsed
            .parts
            .into_iter()
            .zip(parsed.parts_bin)
            .map(|(name, data)| Ok((name, b64.decode(data.trim())?)))
            .collect()
    }
}

/// The signal that ended a process which has no exit code.
#[cfg(unix)]
fn signal(status: std::process::ExitStatus) -> i32 {
    std::os::unix::process::ExitStatusExt::signal(&status).unwrap_or(0)
}

/// On Windows every process has an exit code.
#[cfg(not(unix))]
fn signal(_: std::process::ExitStatus) -> i32 {
    0
}

fn describe(outcome: &Result<Outcome>) -> String {
    match outcome {
        Ok(Outcome::Exited(0)) => "ok".into(),
        Ok(Outcome::Exited(c)) => format!("exit {c}"),
        Ok(Outcome::Signal(6)) => "MuseScore aborted on exit; outputs are checked next".into(),
        Ok(Outcome::Signal(s)) => format!("killed by signal {s}"),
        Ok(Outcome::TimedOut) => "timed out".into(),
        Err(e) => format!("error: {e}"),
    }
}

//! Saved evaluation results, committed to the repository under `eval-results/`.
//!
//! Each saved run is one JSON file with the summaries (no per-score details) and the
//! commit that was measured. `eval-results/README.md` is regenerated from all of them
//! on every save, so the table there is the project's accuracy history.

use super::{metrics, Report, RunConfig, Summary};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Serialize, Deserialize)]
struct SavedRun {
    commit: String,
    finished_unix: u64,
    config: RunConfig,
    summaries: BTreeMap<String, Summary>,
}

/// The commit `HEAD` points at. Fails if tracked files have uncommitted changes,
/// since the results then wouldn't describe that commit.
pub fn clean_head(workspace: &Path) -> Result<String> {
    let git = |args: &[&str]| -> Result<String> {
        let out = Command::new("git")
            .args(args)
            .current_dir(workspace)
            .output()
            .context("running git")?;
        if !out.status.success() {
            bail!("git {} failed", args.join(" "));
        }
        Ok(String::from_utf8(out.stdout)?.trim().to_string())
    };
    let changes = git(&["status", "--porcelain", "--untracked-files=no"])?;
    if !changes.is_empty() {
        bail!("--save needs a clean working tree, so the results describe a commit; uncommitted changes:\n{changes}");
    }
    git(&["rev-parse", "HEAD"])
}

pub fn save(workspace: &Path, commit: &str, report: &Report) -> Result<PathBuf> {
    let dir = workspace.join("eval-results");
    std::fs::create_dir_all(&dir)?;
    let config = report
        .config
        .clone()
        .context("report has no run configuration")?;
    let name = format!(
        "{}-{}-{}-{}.json",
        date(report.finished_unix),
        &commit[..commit.len().min(10)],
        config.recognizer,
        config.split
    );
    let path = dir.join(name);
    let saved = SavedRun {
        commit: commit.to_string(),
        finished_unix: report.finished_unix,
        config,
        summaries: report
            .summaries
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    };
    std::fs::write(&path, serde_json::to_string_pretty(&saved)? + "\n")?;
    write_index(&dir)?;
    Ok(path)
}

fn write_index(dir: &Path) -> Result<()> {
    let mut runs: Vec<(String, SavedRun)> = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "json") {
            let saved = serde_json::from_slice(&std::fs::read(&path)?)
                .with_context(|| format!("reading {}", path.display()))?;
            let file = path.file_name().unwrap().to_string_lossy().into_owned();
            runs.push((file, saved));
        }
    }
    runs.sort_by_key(|(_, r)| std::cmp::Reverse(r.finished_unix));

    let labels: Vec<&str> = metrics(&Summary::default())
        .into_iter()
        .map(|(l, _)| l)
        .collect();
    let mut md = String::from(
        "# Evaluation results\n\n\
         Saved with `cargo xtask eval --save`, which only runs on a clean working tree, so\n\
         each row describes exactly the commit shown. Newest first; one row per input.\n\
         The JSON files hold the full summaries, including the split into full scores\n\
         and parts. Regenerated on every save; don't edit by hand.\n\n\
         | date | commit | recognizer | split | input | runs | corrupt |",
    );
    for l in &labels {
        write!(md, " {l} |")?;
    }
    md.push_str("\n|---|---|---|---|---|--:|--:|");
    md.push_str(&"--:|".repeat(labels.len()));
    md.push('\n');
    for (file, run) in &runs {
        let mut filters = String::new();
        if let Some(k) = &run.config.kind {
            write!(filters, ", kind={k}")?;
        }
        if let Some(u) = &run.config.unit {
            write!(filters, ", unit={u}")?;
        }
        if let Some(n) = run.config.limit {
            write!(filters, ", limit={n}")?;
        }
        for (input, s) in run.summaries.iter().filter(|(k, _)| !k.contains(':')) {
            write!(
                md,
                "| {} | [`{}`]({file}) | {} | {}{filters} | {input} | {} | {} |",
                date(run.finished_unix),
                &run.commit[..run.commit.len().min(10)],
                run.config.recognizer,
                run.config.split,
                s.runs,
                s.corrupt
            )?;
            for (_, value) in metrics(s) {
                match value {
                    Some(v) => write!(md, " {v:.1} |")?,
                    None => md.push_str(" - |"),
                }
            }
            md.push('\n');
        }
    }
    std::fs::write(dir.join("README.md"), md)?;
    Ok(())
}

/// `YYYY-MM-DD` (UTC) for a Unix timestamp.
fn date(unix: u64) -> String {
    // Howard Hinnant's days-to-civil algorithm.
    let z = (unix / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + (month <= 2) as i64;
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_dates() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(951_782_400), "2000-02-29");
        assert_eq!(date(1_791_590_400), "2026-10-10");
    }
}

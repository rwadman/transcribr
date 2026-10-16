use std::path::Path;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "xtask")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Build the test corpus from the sources listed in
    /// `corpus/sources.toml` (git-ignored: it names personal folders).
    /// Read-only against every source; only ever writes inside `corpus/`.
    Corpus,
    /// Run transcribr over the corpus and report accuracy. Prints a
    /// report with every metric at zero until recognition exists
    /// (milestones M1+); the point for M0 is that the plumbing works.
    Eval,
}

fn main() {
    let cli = Cli::parse();
    match cli.command {
        Command::Corpus => corpus(),
        Command::Eval => eval(),
    }
}

fn corpus() {
    let sources_path = Path::new("corpus/sources.toml");
    if !sources_path.exists() {
        println!("corpus/sources.toml not found — nothing to build.");
        println!();
        println!("Create it (git-ignored) with entries like:");
        println!();
        println!("  [[source]]");
        println!("  name = \"musescore-library\"");
        println!("  path = \"~/Documents/MuseScore4/Scores\"");
        println!();
        println!("  [[source]]");
        println!("  name = \"band-library\"");
        println!(
            "  path = \"~/Library/CloudStorage/GoogleDrive-.../My Drive/Swing swing swing/Noter\""
        );
        println!("  read_only = true");
        println!();
        println!("See PLAN.md §5 for the full corpus layout and the MuseScore batch-export steps.");
        return;
    }

    // The real discover/copy/export/manifest pipeline (PLAN.md §5) is not
    // implemented yet — only the entry point and the sources.toml contract
    // exist so `cargo xtask eval` has somewhere to look.
    println!("corpus/sources.toml found, but the corpus builder itself is not implemented yet.");
    println!("See PLAN.md §5 (\"Task: corpus build script\") for what it needs to do.");
}

fn eval() {
    let corpus_dir = Path::new("corpus");
    let entries: Vec<_> = if corpus_dir.is_dir() {
        std::fs::read_dir(corpus_dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter(|e| e.path().is_dir())
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    println!("corpus entries found: {}", entries.len());
    println!();
    println!(
        "{:<28} {:>10} {:>10} {:>10} {:>10}",
        "metric", "measures", "pitch", "duration", "rest"
    );
    println!(
        "{:<28} {:>10} {:>10} {:>10} {:>10}",
        "(no recognizer yet)", 0, "0.0%", "0.0%", "0.0%"
    );
    println!();
    println!("Recognition does not exist yet (M1+); this prints the report format and zeros.");
}

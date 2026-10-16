//! Project tasks for transcribr. Run with `cargo xtask <task>`.

mod corpus;
mod degrade;
mod eval;
mod mscz;
mod musescore;
mod musicxml;
mod pdf;
mod util;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "xtask", about = "Project tasks for transcribr")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Build or update the test corpus from the folders listed in corpus/sources.toml
    /// (git-ignored: it names personal folders). Read-only against every source;
    /// only ever writes inside corpus/ and corpus.manifest.toml.
    Corpus(corpus::Args),
    /// Run transcribr over the corpus and report accuracy. Prints a report with every
    /// metric at zero until recognition exists (milestones M1+).
    Eval,
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().cmd {
        Cmd::Corpus(args) => corpus::run(args),
        Cmd::Eval => eval::run(),
    }
}

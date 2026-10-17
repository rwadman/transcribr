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
    /// Run transcribr over the corpus, compare each output with its ground truth,
    /// and fail if any output is corrupt.
    Eval(eval::Args),
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().cmd {
        Cmd::Corpus(args) => corpus::run(args),
        Cmd::Eval(args) => eval::run(args),
    }
}

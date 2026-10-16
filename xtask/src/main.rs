//! Project tasks for transcribr. Run with `cargo xtask <task>`.

mod corpus;
mod degrade;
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
    Corpus(corpus::Args),
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().cmd {
        Cmd::Corpus(args) => corpus::run(args),
    }
}

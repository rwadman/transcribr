//! Project tasks for transcribr. Run with `cargo xtask <task>`.

mod app;
mod corpus;
mod dataset;
mod degrade;
mod detect;
mod digit_templates;
mod eval;
mod install;
mod labels;
mod licenses;
mod model;
mod mscz;
mod musescore;
mod musicxml;
mod pdf;
mod round_trip;
mod setup;
mod signature_templates;
mod util;
mod xsd;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "xtask", about = "Project tasks for transcribr")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Install everything: what the build needs, the command-line tool and the
    /// desktop app, with the models. Run it again to update.
    Install,
    /// Install what development on transcribr needs, or with --check only say
    /// what is missing. Run it first in a new checkout.
    Setup(setup::Args),
    /// Build the desktop app with the models, install it on this system and
    /// start it (macOS, Windows and Linux).
    App(app::Args),
    /// Check that MusicXML files survive a round trip through MuseScore.
    RoundTrip(round_trip::Args),
    /// Validate MusicXML files against the MusicXML 4.0 schema (needs xmllint).
    Xsd(xsd::Args),
    /// Build or update the test corpus from the folders listed in corpus/sources.toml
    /// (git-ignored: it names personal folders). Read-only against every source;
    /// only ever writes inside corpus/ and corpus.manifest.toml.
    Corpus(corpus::Args),
    /// Run transcribr over the corpus, compare each output with its ground truth,
    /// and fail if any output is corrupt.
    Eval(eval::Args),
    /// Turn MuseScore's SVG page exports into per-symbol bounding boxes
    /// (`page-N.labels.json`, in page-PNG pixels): ground truth for symbol detection.
    Labels(labels::Args),
    /// Check the symbol detectors against the corpus labels, page by page (much
    /// faster than `eval`; run `cargo xtask labels` first).
    Detect(detect::Args),
    /// Export page images with per-symbol boxes and fine classes, read from the
    /// vector PDFs and SVG labels: training data for the learned detector
    /// (writes corpus/dataset/, git-ignored with the rest of the corpus).
    Dataset(dataset::Args),
    /// Regenerate the digit templates for multi-bar rest counts by rendering known
    /// counts with MuseScore (writes crates/transcribr-omr/src/digit_templates.txt).
    DigitTemplates(digit_templates::Args),
    /// Regenerate the templates for clefs, key signatures and time signatures by
    /// rendering known ones with MuseScore (writes
    /// crates/transcribr-omr/src/signature_templates.txt).
    SignatureTemplates(signature_templates::Args),
    /// Collect the license texts of the Rust crates transcribr ships (writes
    /// licenses/rust-crates.txt).
    Licenses(licenses::Args),
    /// Fetch the models this commit goes with (to
    /// crates/transcribr-app/models/), or publish a new one as a GitHub release.
    Model(model::Args),
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().cmd {
        Cmd::Install => install::run(),
        Cmd::Setup(args) => setup::run(args),
        Cmd::App(args) => app::run(args),
        Cmd::RoundTrip(args) => round_trip::run(args),
        Cmd::Xsd(args) => xsd::run(args),
        Cmd::Corpus(args) => corpus::run(args),
        Cmd::Eval(args) => eval::run(args),
        Cmd::Labels(args) => labels::run(args),
        Cmd::DigitTemplates(args) => digit_templates::run(args),
        Cmd::Detect(args) => detect::run(args),
        Cmd::Dataset(args) => dataset::run(args),
        Cmd::SignatureTemplates(args) => signature_templates::run(args),
        Cmd::Licenses(args) => licenses::run(args),
        Cmd::Model(args) => model::run(args),
    }
}

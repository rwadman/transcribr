//! `cargo xtask install`: everything it takes to use transcribr from this
//! checkout. Gets what the build needs (`cargo xtask setup`), then installs
//! the command-line tool and the app (`cargo xtask app`), both with the
//! models. Run it again to update.

use anyhow::{Context, Result};
use std::path::PathBuf;
use std::process::Command;

use crate::app::{self, cargo, exec};
use crate::{model, setup, util};

pub fn run() -> Result<()> {
    setup::prepare(false)?;
    println!("\nInstalling the command-line tool");
    install_cli()?;
    println!("\nInstalling the app");
    app::run(app::Args::default())
}

/// Installs the command-line tool where Cargo puts programs, and the models
/// where it looks for them: in `share/transcribr`, next to its `bin`.
fn install_cli() -> Result<()> {
    let root = cargo_root()?;
    exec(
        Command::new(cargo())
            .args(["install", "--locked", "--path"])
            .arg(util::workspace().join("crates/transcribr-cli"))
            .arg("--root")
            .arg(&root),
    )?;
    model::install(util::workspace(), &root.join("share/transcribr"))
}

/// The folder whose `bin` Cargo installs programs in.
fn cargo_root() -> Result<PathBuf> {
    ["CARGO_INSTALL_ROOT", "CARGO_HOME"]
        .into_iter()
        .filter_map(std::env::var_os)
        .find(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".cargo")))
        .context("can't find your home folder")
}

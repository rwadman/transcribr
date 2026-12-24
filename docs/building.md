# Building transcribr yourself

The app has [ready-made downloads](../README.md#installing). Build from source
for the command-line tool, for a system without a download, or to change the
code. You need:

- [Rust](https://rustup.rs): the first build downloads the version in
  `rust-toolchain.toml`. Without rustup, use 1.92 or later
- [Node.js](https://nodejs.org) 20 or later, for the app
- an internet connection for the first build, which downloads the
  dependencies and ONNX Runtime

`cargo xtask install`, in the steps below, installs what else the build needs,
then the app and the command-line tool. It names what you have to install
yourself. Run it again to update after a `git pull`.

It does what these do, which you can also run on their own:

| Command | What it does |
|---|---|
| `cargo xtask setup` | Installs what's needed to work on transcribr. With `--check` it only says what's missing. |
| `cargo xtask app` | Builds the app, installs it and starts it. |
| `cargo install --path crates/transcribr-cli --locked` | Installs the command-line tool, without [the models](#the-models). It doesn't need `cargo xtask setup`, or Node.js. |

## macOS

1. Install Apple's command line tools:

   ```bash
   xcode-select --install
   ```

2. Get the code, and install the app and the command-line tool:

   ```bash
   git clone https://github.com/rwadman/transcribr.git
   cd transcribr
   cargo xtask install
   ```

The app goes to `/Applications`, and is started. This replaces any transcribr
already installed there, unless it's running with unsaved work.

## Linux

1. Install a C compiler and OpenSSL's headers.

   Debian and Ubuntu:

   ```bash
   sudo apt update
   sudo apt install git curl build-essential pkg-config libssl-dev
   ```

   Fedora:

   ```bash
   sudo dnf install git curl gcc gcc-c++ make pkgconf-pkg-config openssl-devel
   ```

   The next step installs the other libraries on these systems, with `sudo`. For
   other distributions, see
   [Tauri's prerequisites](https://v2.tauri.app/start/prerequisites/#linux).

2. Get the code, and install the app and the command-line tool:

   ```bash
   git clone https://github.com/rwadman/transcribr.git
   cd transcribr
   cargo xtask install
   ```

The app is installed as a `.deb` or `.rpm` package, with `sudo`, and started. On
distributions with neither apt nor dnf it's only built: put
`target/release/transcribr-app` on your `PATH`.

## Windows

1. Install the
   [Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)
   with the "Desktop development with C++" workload, and
   [Rust](https://rustup.rs) with its default MSVC toolchain.

2. Get the code, and install the app and the command-line tool, in PowerShell:

   ```powershell
   git clone https://github.com/rwadman/transcribr.git
   cd transcribr
   cargo xtask install
   ```

The app is started when it's installed. Its installer ends up in
`target\release\bundle\nsis`, in the `transcribr` folder.

## The models

transcribr reads scans and photos with learned models: `detector.onnx` finds
the symbols, `text.onnx` reads chord symbols, rehearsal and tempo marks and
other text around the music, and `ocr-find.onnx` and `ocr-read.onnx` read the
title, the credits and the part's name. PDFs exported from a notation program
are read without them. The downloads of the app include them all, and so do
`cargo xtask install` and `cargo xtask app`, which download them from where the
`.toml` files in
[crates/transcribr-app/models](../crates/transcribr-app/models) say.

To use other models, or to add them to a command-line tool installed with
`cargo install`, put them in this folder, where both the app and the
command-line tool look first:

| System | Folder |
|---|---|
| macOS | `~/Library/Application Support/transcribr/` |
| Linux | `~/.local/share/transcribr/` |
| Windows | `%APPDATA%\transcribr\` |

Models there are used instead of the installed ones, also after an update.
`cargo xtask model fetch` downloads the usual ones to
`crates/transcribr-app/models`. If you run `cargo tauri build` yourself, in
`crates/transcribr-app`, add `--config tauri.model.json` to include them.

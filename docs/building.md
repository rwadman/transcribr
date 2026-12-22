# Building transcribr yourself

The app has [ready-made downloads](../README.md#installing). Build from source
for the command-line tool, for a system without a download, or to change the
code. You need:

- [Rust](https://rustup.rs) 1.92 or later
- [Node.js](https://nodejs.org) 20 or later, for the app
- an internet connection for the first build, which downloads the
  dependencies and ONNX Runtime

`cargo xtask setup`, in the steps below, installs what else is needed to work on
transcribr, and names what you have to install yourself. Run it again whenever
something seems to be missing; with `--check` it changes nothing.

The app and the command-line tool can be installed separately. The command-line
tool doesn't need `cargo xtask setup`.

## macOS

1. Install Apple's command line tools:

   ```bash
   xcode-select --install
   ```

2. Get the code and what else it needs:

   ```bash
   git clone https://github.com/rwadman/transcribr.git
   cd transcribr
   cargo xtask setup
   ```

3. Build the app, install it in `/Applications` and start it:

   ```bash
   cargo xtask app
   ```

   This replaces any transcribr already installed there, unless it's running
   with unsaved work. Run it again to update after a `git pull`.

4. Install the command-line tool:

   ```bash
   cargo install --path crates/transcribr-cli --locked
   ```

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

2. Get the code and what else it needs:

   ```bash
   git clone https://github.com/rwadman/transcribr.git
   cd transcribr
   cargo xtask setup
   ```

3. Build the app, install it and start it:

   ```bash
   cargo xtask app
   ```

   This installs a `.deb` or `.rpm` package with `sudo`. On distributions with
   neither apt nor dnf it only builds the app: put
   `target/release/transcribr-app` on your `PATH`.

4. Install the command-line tool:

   ```bash
   cargo install --path crates/transcribr-cli --locked
   ```

## Windows

### The command-line tool

1. Install the
   [Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)
   with the "Desktop development with C++" workload, and
   [Rust](https://rustup.rs) with its default MSVC toolchain.

2. Get the code and install the tool, in PowerShell:

   ```powershell
   git clone https://github.com/rwadman/transcribr.git
   cd transcribr
   cargo install --path crates/transcribr-cli --locked
   ```

### The app

With the tools above and Node.js installed, run this in the `transcribr`
folder to build the app, install it and start it:

```powershell
cargo xtask setup
cargo xtask app
```

The installer leaves out the models; see [below](#the-models).

The installer ends up in `target\release\bundle\nsis`, in the `transcribr`
folder.

## The models

transcribr reads scans and photos with learned models: `detector.onnx` finds
the symbols, `text.onnx` reads chord symbols, rehearsal and tempo marks and
other text around the music, and `ocr-find.onnx` and `ocr-read.onnx` read the
title, the credits and the part's name. PDFs exported from a notation program
are read without them. The downloads of the app include them all, but a build of
your own doesn't unless you add them, and the command-line tool never does.

The `.toml` files in
[crates/transcribr-app/models](../crates/transcribr-app/models) say where they
are published. This downloads them all to that folder:

```bash
cargo xtask model fetch
```

Then put them in this folder, where both the app and the command-line tool look:

| System | Folder |
|---|---|
| macOS | `~/Library/Application Support/transcribr/` |
| Linux | `~/.local/share/transcribr/` |
| Windows | `%APPDATA%\transcribr\` |

Models there are used instead of the ones the app brings along. To build an app
that includes them instead, leave them in `crates/transcribr-app/models` and add
`--config tauri.model.json` when you run `cargo tauri build` in
`crates/transcribr-app`.

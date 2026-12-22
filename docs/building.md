# Building transcribr yourself

The app has [ready-made downloads](../README.md#installing). Build from source
for the command-line tool, for a system without a download, or to change the
code. You need:

- [Rust](https://rustup.rs) 1.92 or later
- [Node.js](https://nodejs.org) 20 or later, for the app
- an internet connection for the first build, which downloads the
  dependencies and ONNX Runtime

The app and the command-line tool can be installed separately.

## macOS

1. Install Apple's command line tools:

   ```bash
   xcode-select --install
   ```

2. Get the code and Tauri's build tool:

   ```bash
   git clone https://github.com/rwadman/transcribr.git
   cd transcribr
   cargo install tauri-cli --version "^2" --locked
   ```

3. Build the app, install it in `/Applications` and start it:

   ```bash
   scripts/run-app.sh
   ```

   This replaces any transcribr already installed there, unless it's running
   with unsaved work. Run it again to update after a `git pull`.

4. Install the command-line tool:

   ```bash
   cargo install --path crates/transcribr-cli --locked
   ```

## Linux

1. Install the system libraries.

   Debian and Ubuntu:

   ```bash
   sudo apt update
   sudo apt install git build-essential pkg-config curl file libssl-dev \
     libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev \
     librsvg2-dev libxdo-dev
   ```

   Fedora:

   ```bash
   sudo dnf install git curl file openssl-devel webkit2gtk4.1-devel \
     libappindicator-gtk3-devel librsvg2-devel libxdo-devel
   sudo dnf group install "c-development"
   ```

   For other distributions, see
   [Tauri's prerequisites](https://v2.tauri.app/start/prerequisites/#linux).

2. Get the code and Tauri's build tool:

   ```bash
   git clone https://github.com/rwadman/transcribr.git
   cd transcribr
   cargo install tauri-cli --version "^2" --locked
   ```

3. Build the app's package and install it.

   Debian and Ubuntu:

   ```bash
   (cd crates/transcribr-app && npm ci && cargo tauri build --bundles deb)
   sudo apt install ./target/release/bundle/deb/*.deb
   ```

   Fedora:

   ```bash
   (cd crates/transcribr-app && npm ci && cargo tauri build --bundles rpm)
   sudo dnf install ./target/release/bundle/rpm/*.rpm
   ```

   Elsewhere, use `cargo tauri build --no-bundle` and put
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

3. To let `transcribr --review` find the app, set `TRANSCRIBR_APP`, then open
   a new terminal:

   ```powershell
   setx TRANSCRIBR_APP "$env:LOCALAPPDATA\transcribr\transcribr-app.exe"
   ```

### The app

With the tools above and Node.js installed, run this in the `transcribr`
folder:

```powershell
cargo install tauri-cli --version "^2" --locked
cd crates\transcribr-app
npm ci
cargo tauri build --bundles nsis
```

That installer leaves out the models; see [below](#the-models).

The installer ends up in `target\release\bundle\nsis`, in the `transcribr`
folder.

## The models

transcribr reads scans and photos with two learned models: `detector.onnx`
finds the symbols, and `text.onnx` reads chord symbols, rehearsal and tempo
marks and other text. PDFs exported from a notation program are read without
them. The downloads of the app include both, but a build of your own doesn't
unless you add them, and the command-line tool never does.

Get them from the releases that
[detector.toml](../crates/transcribr-app/models/detector.toml) and
[text.toml](../crates/transcribr-app/models/text.toml) name. On macOS and
Linux, this downloads both to `crates/transcribr-app/models`:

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
`--config tauri.model.json` to the `cargo tauri build` command.

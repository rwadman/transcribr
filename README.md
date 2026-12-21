# transcribr

Reads PDFs and images of sheet music and writes a score that MuseScore
opens. There is a desktop app, where you check the bars transcribr isn't
sure of, and a command-line tool. Both write MusicXML.

Input can be PDF, PNG, JPEG, TIFF or BMP.

## Supported systems

| System | Processor | Status |
|---|---|---|
| macOS | Apple silicon | Used for development |
| Linux | x86-64 | Built and tested in CI, on Ubuntu |
| Linux | ARM64 | Should work, not tested |
| Windows 10 and 11 | x86-64 | Built and tested in CI, with an installer |
| Windows 11 | ARM64 | Should work, not tested |

Intel Macs aren't supported: the ONNX Runtime version transcribr uses has no
prebuilt library for them.

## Installing

For Windows there is an [installer](#windows) for the app. On macOS and Linux,
and for the command-line tool, you build transcribr yourself. That takes:

- [Rust](https://rustup.rs) 1.92 or later
- [Node.js](https://nodejs.org) 20 or later, for the app
- an internet connection for the first build, which downloads the
  dependencies and ONNX Runtime

The app and the command-line tool can be installed separately. To open scores
in MuseScore straight from the app, also install
[MuseScore 4](https://musescore.org).

### macOS

1. Install Apple's command line tools:

   ```bash
   xcode-select --install
   ```

2. Get the code and Tauri's build tool:

   ```bash
   git clone git@github.com:rwadman/transcribr.git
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

### Linux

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
   git clone git@github.com:rwadman/transcribr.git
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

### Windows

#### The app

1. Download the installer. Open the latest successful run on `main` of the
   [Windows build](https://github.com/rwadman/transcribr/actions/workflows/windows.yml?query=branch%3Amain+is%3Asuccess)
   workflow, and get `transcribr-windows-x64` under "Artifacts". You have to be
   signed in to GitHub. Or use the [GitHub CLI](https://cli.github.com):

   ```powershell
   gh run list -R rwadman/transcribr --workflow windows.yml --branch main --status success --limit 1
   gh run download <run-id> -R rwadman/transcribr -n transcribr-windows-x64
   ```

   GitHub deletes the installers after 90 days. If there is none left, or you
   want the latest code, start a new build:

   ```powershell
   gh workflow run windows.yml -R rwadman/transcribr --ref main
   ```

2. Unzip the download if you got it in the browser, and run the
   `-setup.exe`. It isn't signed, so SmartScreen warns about it: choose "More
   info", then "Run anyway".

The app is installed for the current user only, in `%LOCALAPPDATA%\transcribr`.
The installer brings the Visual C++ runtime, and fetches WebView2 if Windows
lacks it.

#### The command-line tool

1. Install the
   [Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)
   with the "Desktop development with C++" workload, and
   [Rust](https://rustup.rs) with its default MSVC toolchain.

2. Get the code and install the tool, in PowerShell:

   ```powershell
   git clone git@github.com:rwadman/transcribr.git
   cd transcribr
   cargo install --path crates/transcribr-cli --locked
   ```

3. To let `transcribr --review` find the app, set `TRANSCRIBR_APP`, then open
   a new terminal:

   ```powershell
   setx TRANSCRIBR_APP "$env:LOCALAPPDATA\transcribr\transcribr-app.exe"
   ```

#### Building the app yourself

With the tools above and Node.js installed, run this in the `transcribr`
folder:

```powershell
cargo install tauri-cli --version "^2" --locked
cd crates\transcribr-app
npm ci
cargo tauri build --bundles nsis
```

That installer leaves out the models. To include them, download `detector.onnx`
and `text.onnx` from the releases that
[models/detector.toml](crates/transcribr-app/models/detector.toml) and
[models/text.toml](crates/transcribr-app/models/text.toml) name, put them in
`crates\transcribr-app\models`, and add `--config tauri.model.json` to the
build command.

The installer ends up in `target\release\bundle\nsis`, in the `transcribr`
folder.

## Using it

Open the app and drop in a PDF or an image, or a PDF for each part of a piece
to make one score of them. "Save progress" keeps unfinished work in a
`.transcribr` file, which you can open later to go on. From the
command line:

```bash
transcribr sheet.pdf -o sheet.musicxml   # transcribe to MusicXML
transcribr --review sheet.pdf            # open the sheet in the app
transcribr --help                        # all options
```

If the app can't find MuseScore, set `MSCORE_BIN` to the full path of its
program file.

### Scans and photos

Scans and photos read much better with the learned symbol detector, and their
chord symbols, rehearsal and tempo marks and other text are read only with the
text reader beside it. The app's installers include both models. They aren't
kept in the repository: each model is attached to a GitHub release of its own,
and `cargo xtask model fetch` downloads the ones the code goes with (see
[crates/transcribr-app/README.md](crates/transcribr-app/README.md)). The
command-line tool, and the app if you want other models than its own, load them
from this folder:

| System | Folder |
|---|---|
| macOS | `~/Library/Application Support/transcribr/` |
| Linux | `~/.local/share/transcribr/` |
| Windows | `%APPDATA%\transcribr\` |

The detector is `detector.onnx` and the text reader `text.onnx`.

## Developing

- [PLAN.md](PLAN.md): design, testing strategy and milestones
- [crates/transcribr-app/README.md](crates/transcribr-app/README.md): running
  and checking the desktop app, and its Windows build
- [ml/README.md](ml/README.md): training the symbol detector and the text reader

## License

transcribr is free software under the GNU Affero General Public License,
version 3 or later: see [LICENSE](LICENSE). [NOTICE.md](NOTICE.md) has the
credits and the licenses of the software and fonts it includes. The scores you
make with it are yours.

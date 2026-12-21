# transcribr app

The desktop app: drop in a PDF or scan of a part, check the bars
transcribr isn't sure of, and export MusicXML or open it in MuseScore 4.

- **Backend** (`src/`, Rust, Tauri v2). Commands call the library
  directly through `transcribr-pipeline`: recognize, `Session::choose`,
  and output through `transcribr_musicxml::write_verified`.
- **Frontend** (`ui/`, plain TypeScript, no framework or bundler).
  `tsc` compiles it into `dist/`, and `scripts/copy-assets.mjs` copies the
  page, its stylesheet and Verovio (npm `verovio`, ESM build with the
  wasm inlined), which draws each reading from a one-measure MusicXML
  snippet.

The app is its own Cargo workspace, so the library crates' CI doesn't
need a webview. It builds into the main `target/` directory, where
`transcribr --review sheet.pdf` finds it next to the CLI.

## Running

```bash
cargo install tauri-cli --version "^2"   # once
npm ci                                   # once, in this directory
cargo tauri dev                          # build the UI and start the app
```

`transcribr --review sheet.pdf` opens a sheet in the app. It looks for
the app in `TRANSCRIBR_APP`, next to the `transcribr` binary, on the
`PATH`, and in `/Applications/transcribr.app`. "Open in MuseScore" finds
MuseScore the way `scripts/mscore-smoke-test.sh` does: `MSCORE_BIN`,
`mscore` on the `PATH`, then the default MuseScore 4 install location.

## Windows

The "Windows build" workflow (`.github/workflows/windows.yml`) builds an
installer for 64-bit Windows, installs it on the runner and checks that
the window opens:

```bash
gh workflow run windows.yml --ref main
gh run download <run-id> -n transcribr-windows-x64
```

The installer isn't signed, so SmartScreen warns when it's started: "More
info", then "Run anyway". It installs for the current user, and fetches
WebView2 if Windows lacks it. The learned detector isn't included; to use
it for scans and photos, copy `detector.onnx` to `%APPDATA%\transcribr\`.

## Checks

```bash
npm run build && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

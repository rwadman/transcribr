#!/usr/bin/env bash
# Build the desktop app in release mode and start it.
#
# Unlike `cargo tauri dev`, the frontend is embedded in the binary, so the
# window never reloads when dist/ or the Rust sources change underneath it.
# `--no-bundle` skips the .app/.dmg; the binary still gets Tauri's
# custom-protocol feature, which a plain `cargo build --release` leaves out.
#
# Usage: scripts/run-app.sh [sheet.pdf]

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_DIR="$ROOT/crates/transcribr-app"

if ! cargo tauri --version >/dev/null 2>&1; then
    echo "error: tauri-cli not found; install it with:" >&2
    echo '  cargo install tauri-cli --version "^2"' >&2
    exit 2
fi

if [ ! -d "$APP_DIR/node_modules" ]; then
    (cd "$APP_DIR" && npm ci)
fi

(cd "$APP_DIR" && cargo tauri build --no-bundle)

exec "$ROOT/target/release/transcribr-app" "$@"

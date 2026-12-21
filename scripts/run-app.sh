#!/usr/bin/env bash
# Build the desktop app, install it in /Applications and start it.
#
# Builds only the macOS .app bundle (no .dmg), replaces any installed copy
# of it, and opens the new one. A copy that's already running is quit first:
# otherwise `open` would just bring the old one to the front.
#
# Usage: scripts/run-app.sh [sheet.pdf]

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_DIR="$ROOT/crates/transcribr-app"
APP_NAME="transcribr.app"
BUNDLE="$ROOT/target/release/bundle/macos/$APP_NAME"
INSTALLED="/Applications/$APP_NAME"

if ! cargo tauri --version >/dev/null 2>&1; then
    echo "error: tauri-cli not found; install it with:" >&2
    echo '  cargo install tauri-cli --version "^2"' >&2
    exit 2
fi

if [ ! -d "$APP_DIR/node_modules" ]; then
    (cd "$APP_DIR" && npm ci)
fi

(cd "$APP_DIR" && cargo tauri build --bundles app)

if pgrep -x transcribr-app >/dev/null; then
    osascript -e 'tell application id "com.transcribr.desktop" to quit'
    while pgrep -x transcribr-app >/dev/null; do sleep 0.2; done
fi

rm -rf "$INSTALLED"
ditto "$BUNDLE" "$INSTALLED"

# The app runs from /, so hand it absolute paths.
files=()
for f in "$@"; do
    files+=("$(cd "$(dirname "$f")" && pwd)/$(basename "$f")")
done

open -a "$INSTALLED" --args ${files[@]+"${files[@]}"}

#!/usr/bin/env bash
# Build the desktop app, install it in /Applications and start it.
#
# Builds only the macOS .app bundle (no .dmg), replaces any installed copy
# of it, and opens the new one. A copy that's already running is quit first:
# otherwise `open` would just bring the old one to the front. If it has
# unsaved work, nothing is replaced.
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
    # It refuses to quit while it has unsaved work, and asks about it there.
    if ! osascript -e 'tell application id "com.transcribr.desktop" to quit'; then
        echo "error: transcribr is still running, probably because it has unsaved work." >&2
        echo "Save it there, then run this again. The installed app wasn't changed." >&2
        exit 1
    fi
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

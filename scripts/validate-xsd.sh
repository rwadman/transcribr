#!/usr/bin/env bash
# Validates MusicXML files against the official MusicXML 4.0 XSD (PLAN.md §2,
# layer 4). Our own checker verifies durations and ties; this catches what it
# doesn't look at: element order, unknown elements, out-of-range values.
#
# The schema is downloaded once from the W3C repository (pinned to the v4.0
# tag, checked against known hashes) into target/musicxml-xsd/.
#
# Usage: validate-xsd.sh file.musicxml...

set -eu -o pipefail

[ "$#" -gt 0 ] || { echo "usage: validate-xsd.sh file.musicxml..." >&2; exit 2; }

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
XSD_DIR="$ROOT/target/musicxml-xsd"
BASE="https://raw.githubusercontent.com/w3c/musicxml/v4.0/schema"

sha256() {
    if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1
}

fetch() {
    local name="$1" expected="$2" path="$XSD_DIR/$1"
    if [ ! -f "$path" ] || [ "$(sha256 "$path")" != "$expected" ]; then
        curl -sfL --retry 3 -o "$path.tmp" "$BASE/$name"
        if [ "$(sha256 "$path.tmp")" != "$expected" ]; then
            echo "error: $name from $BASE doesn't match the expected hash" >&2
            rm -f "$path.tmp"
            exit 1
        fi
        mv "$path.tmp" "$path"
    fi
}

mkdir -p "$XSD_DIR"
fetch musicxml.xsd bfe37ed25a9ec00e6f2591d53df260b84efe12aed209ba3ac0a76f9287665a99
fetch xml.xsd 616a3077df5cfc954ac74a75abe9697b95eef7a85dbe09367d995a483e840eb5
fetch xlink.xsd 6e601f8eeb41618b50e4c7f944dff754e57ea43b602755470dda24c9c2f6df92

# The schema imports xml.xsd and xlink.xsd by URL; point it at the local copies.
LOCAL="$XSD_DIR/musicxml-local.xsd"
sed 's#schemaLocation="http://www.musicxml.org/xsd/#schemaLocation="#' \
    "$XSD_DIR/musicxml.xsd" > "$LOCAL"

xmllint --noout --nonet --schema "$LOCAL" "$@" 2> "$XSD_DIR/last-run.log" || {
    grep -v ' validates$' "$XSD_DIR/last-run.log" >&2
    echo "FAIL: XSD validation failed (see above)" >&2
    exit 1
}
echo "OK: $# file(s) valid against the MusicXML 4.0 XSD"

#!/usr/bin/env bash
# "Never corrupt" CI gate (PLAN.md §5, "MuseScore smoke test in CI"):
# every golden MusicXML file must round-trip through MuseScore cleanly.
#
# MuseScore's own exit code is not trusted: MuseScore 4.7.5 on macOS has
# been observed to abort (exit 134) *after* writing its output file, even
# for MusicXML MuseScore exported itself. So this script instead checks,
# in order: (1) the .mscz was actually written, (2) converting it back to
# MusicXML exits cleanly, and (3) the measure/note/rest/tie counts match what
# we started with.
#
# Usage: mscore-smoke-test.sh input.musicxml [path-to-mscore-binary]

set -u -o pipefail

INPUT="${1:?usage: mscore-smoke-test.sh input.musicxml [mscore-binary]}"
MSCORE="${2:-${MSCORE_BIN:-mscore}}"

if ! command -v "$MSCORE" >/dev/null 2>&1 && [ ! -x "$MSCORE" ]; then
    echo "error: MuseScore binary not found/executable: $MSCORE" >&2
    echo "pass it as the second argument, or set MSCORE_BIN, e.g.:" >&2
    echo '  MSCORE_BIN="/Applications/MuseScore 4.app/Contents/MacOS/mscore"' >&2
    exit 2
fi

WORKDIR="$(mktemp -d)"
trap 'rm -rf "$WORKDIR"' EXIT

MSCZ="$WORKDIR/out.mscz"
BACK="$WORKDIR/back.musicxml"

"$MSCORE" -o "$MSCZ" "$INPUT" >"$WORKDIR/export.log" 2>&1
if [ ! -s "$MSCZ" ]; then
    echo "FAIL: $INPUT — MuseScore did not produce $MSCZ" >&2
    cat "$WORKDIR/export.log" >&2
    exit 1
fi

"$MSCORE" -o "$BACK" "$MSCZ" >"$WORKDIR/reimport.log" 2>&1
if [ ! -s "$BACK" ]; then
    echo "FAIL: $INPUT — round-trip re-export to MusicXML did not produce output" >&2
    cat "$WORKDIR/reimport.log" >&2
    exit 1
fi

count() {
    grep -E -o "$1" "$2" | wc -l | tr -d ' '
}

# MuseScore's own export adds attributes to tags we write bare (e.g.
# `<note default-x="..." ...>` instead of our plain `<note>`), so these
# match on the opening of the tag rather than the exact tag text.
measures_before="$(count '<measure[ >]' "$INPUT")"
measures_after="$(count '<measure[ >]' "$BACK")"
notes_before="$(count '<note[ >]' "$INPUT")"
notes_after="$(count '<note[ >]' "$BACK")"
rests_before="$(count '<rest[ />]' "$INPUT")"
rests_after="$(count '<rest[ />]' "$BACK")"
ties_before="$(count '<tie type="start"' "$INPUT")"
ties_after="$(count '<tie type="start"' "$BACK")"

ok=1
if [ "$measures_before" != "$measures_after" ]; then
    echo "FAIL: $INPUT — measure count changed across the round trip: $measures_before -> $measures_after" >&2
    ok=0
fi
if [ "$notes_before" != "$notes_after" ]; then
    echo "FAIL: $INPUT — note count changed across the round trip: $notes_before -> $notes_after" >&2
    ok=0
fi
if [ "$rests_before" != "$rests_after" ]; then
    echo "FAIL: $INPUT — rest count changed across the round trip: $rests_before -> $rests_after" >&2
    ok=0
fi
if [ "$ties_before" != "$ties_after" ]; then
    echo "FAIL: $INPUT — tie count changed across the round trip: $ties_before -> $ties_after" >&2
    ok=0
fi

if [ "$ok" -eq 1 ]; then
    echo "OK: $INPUT ($measures_before measures, $notes_before notes, $rests_before rests, $ties_before ties)"
    exit 0
fi
exit 1

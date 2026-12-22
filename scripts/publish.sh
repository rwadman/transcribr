#!/usr/bin/env bash
# Publish the installers in a folder as a GitHub release. Run by
# .github/workflows/release.yml, for a push of:
#
# - a version tag: a release of its own, with what changed since the last;
# - main: the pre-release `main-build`, whose files are replaced each time.
#   It's updated rather than made anew, so that nobody watching the
#   repository's releases is notified of every commit.
#
# Usage: scripts/publish.sh <folder>
# Needs the GitHub CLI and GITHUB_REF_TYPE, GITHUB_REF_NAME, GITHUB_SHA,
# GITHUB_REPOSITORY and GH_TOKEN, as in a workflow.

set -euo pipefail
installers=$(cd "$1" && pwd)
cd "$(dirname "$0")/.."
notes=.github/release-notes.md
assets=$(mktemp -d)

# Named without the version, so that links to releases/latest/download/<name>
# keep working.
add() {
    local found
    found=$(find "$installers" -type f -name "$1")
    if [ -z "$found" ] || [ "$(wc -l <<<"$found")" -ne 1 ]; then
        echo "error: expected one $1 in $installers, found: ${found:-none}" >&2
        exit 1
    fi
    cp "$found" "$assets/$2"
}
add '*.dmg' transcribr-macos-arm64.dmg
add '*.deb' transcribr-linux-x64.deb
add '*.rpm' transcribr-linux-x64.rpm
add '*-setup.exe' transcribr-windows-x64-setup.exe

if [ "$GITHUB_REF_TYPE" = tag ]; then
    # The models and main-build have releases too.
    previous=$(gh release list --exclude-drafts --limit 100 --json tagName \
        -q '[.[].tagName | select(test("^v[0-9]"))][0] // ""')
    changes=()
    if [ -n "$previous" ]; then
        changes=(--generate-notes --notes-start-tag "$previous")
    fi
    gh release create "$GITHUB_REF_NAME" "$assets"/* --verify-tag --latest \
        --title "transcribr ${GITHUB_REF_NAME#v}" \
        --notes-file "$notes" ${changes[@]+"${changes[@]}"}
elif [ "$GITHUB_REF_NAME" = main ]; then
    tag=main-build
    title="Latest build from main"
    main_notes=$(mktemp)
    {
        echo "The newest code, built from commit $GITHUB_SHA. It may be unfinished:"
        echo "for a released version, see the"
        echo "[latest release](https://github.com/$GITHUB_REPOSITORY/releases/latest)."
        echo
        echo "Its version number is the last release's. To put it over an installed"
        echo "transcribr on Linux, use \`apt install --reinstall\` or \`dnf reinstall\`."
        echo
        cat "$notes"
    } >"$main_notes"
    if [ -n "$(gh release list --limit 100 --json tagName -q ".[].tagName | select(. == \"$tag\")")" ]; then
        gh api --silent -X PATCH "repos/$GITHUB_REPOSITORY/git/refs/tags/$tag" \
            -f sha="$GITHUB_SHA" -F force=true
        gh release upload "$tag" "$assets"/* --clobber
        gh release edit "$tag" --title "$title" --notes-file "$main_notes" --prerelease
    else
        gh release create "$tag" "$assets"/* --target "$GITHUB_SHA" --prerelease \
            --latest=false --title "$title" --notes-file "$main_notes"
    fi
else
    echo "error: nothing to publish for $GITHUB_REF_TYPE $GITHUB_REF_NAME" >&2
    exit 1
fi

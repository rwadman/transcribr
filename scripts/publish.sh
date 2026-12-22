#!/usr/bin/env bash
# Publish the installers in a folder as a GitHub release. Run by
# .github/workflows/release.yml, for a push of:
#
# - a version tag: a release of its own, with what changed since the last;
# - main: the pre-release `main-build`, whose files are replaced each time.
#   It's updated rather than made anew, so that nobody watching the
#   repository's releases is notified of every commit. macOS is published
#   apart from the others, so its file can be of another commit: the notes
#   have the commit of each. Files of a newer commit are left alone.
#
# Usage: scripts/publish.sh <folder>                         for a tag
#        scripts/publish.sh <folder> linux-windows | macos   for main
# Needs the GitHub CLI and GITHUB_REF_TYPE, GITHUB_REF_NAME, GITHUB_SHA,
# GITHUB_REPOSITORY and GH_TOKEN, as in a workflow, and for main VERSION, the
# build's version, and the whole git history.

set -euo pipefail
installers=$(cd "$1" && pwd)
systems=${2:-all}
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
case $GITHUB_REF_TYPE/$GITHUB_REF_NAME/$systems in
    tag/*/all | branch/main/linux-windows | branch/main/macos) ;;
    *)
        echo "error: nothing to publish for $GITHUB_REF_TYPE $GITHUB_REF_NAME ($systems)" >&2
        exit 1
        ;;
esac
if [ "$systems" != linux-windows ]; then
    add '*.dmg' transcribr-macos-arm64.dmg
fi
if [ "$systems" != macos ]; then
    add '*.deb' transcribr-linux-x64.deb
    add '*.rpm' transcribr-linux-x64.rpm
    add '*-setup.exe' transcribr-windows-x64-setup.exe
fi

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
else
    tag=main-build
    title="Latest build from main"
    exists=$(gh release list --limit 100 --json tagName -q ".[].tagName | select(. == \"$tag\")")
    old_notes=
    if [ -n "$exists" ]; then
        old_notes=$(gh release view "$tag" --json body -q .body | tr -d '\r')
    fi

    # The notes' line on some systems' files, which this also reads back.
    line_of() { grep -m 1 "^- $1: version " <<<"$old_notes" || true; }
    linux_windows=$(line_of "Linux and Windows")
    macos=$(line_of macOS)
    built="version $VERSION, commit $GITHUB_SHA"
    if [ "$systems" = macos ]; then
        published=$macos
        macos="- macOS: $built"
    else
        published=$linux_windows
        linux_windows="- Linux and Windows: $built"
    fi

    # A slower build of an older commit can end after a newer one's.
    published=${published##* }
    if [ -n "$published" ] && [ "$published" != "$GITHUB_SHA" ] &&
        git merge-base --is-ancestor "$GITHUB_SHA" "$published"; then
        echo "Already published from a newer commit, $published."
        exit 0
    fi

    main_notes=$(mktemp)
    {
        echo "The newest code, built from:"
        echo
        echo "${linux_windows:-- Linux and Windows: an earlier commit}"
        echo "${macos:-- macOS: an earlier commit}"
        echo
        echo "The macOS build can take longer, and be of an earlier commit until then."
        echo "These builds may be unfinished: for a released version, see the"
        echo "[latest release](https://github.com/$GITHUB_REPOSITORY/releases/latest)."
        echo
        cat "$notes"
    } >"$main_notes"
    if [ -n "$exists" ]; then
        # The tag is the commit of the Linux and Windows files.
        if [ "$systems" != macos ]; then
            gh api --silent -X PATCH "repos/$GITHUB_REPOSITORY/git/refs/tags/$tag" \
                -f sha="$GITHUB_SHA" -F force=true
        fi
        gh release upload "$tag" "$assets"/* --clobber
        gh release edit "$tag" --title "$title" --notes-file "$main_notes" --prerelease
    else
        gh release create "$tag" "$assets"/* --target "$GITHUB_SHA" --prerelease \
            --latest=false --title "$title" --notes-file "$main_notes"
    fi
fi

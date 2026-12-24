#!/usr/bin/env bash
# Which CI jobs a change needs: reads the changed files' paths, one a line,
# and prints `job=true` or `job=false` for each job of ci.yml, and for each
# system that pull requests build installers for: not macOS, whose runners can
# take long to get. The first match counts, and a file that matches nothing
# gets every check but the installers.
#
# Usage: git diff --name-only --no-renames main...HEAD | scripts/ci-jobs.sh

set -euo pipefail

app=crates/transcribr-app
needed=" "

while IFS= read -r file; do
    case $file in
        # Bundled with the app, whose build fails if they're gone.
        LICENSE | NOTICE.md | licenses/*) jobs="app" ;;

        # Nothing here is built or tested. publish.sh only runs on pushes.
        *.md | docs/* | ml/* | poc/* | eval-results/* | corpus.manifest.toml | \
            .gitignore | */.gitignore | scripts/publish.sh) jobs="" ;;

        # What everything is built with.
        rust-toolchain.toml) jobs="test app output-gates linux windows" ;;

        # How the app is packaged.
        .github/workflows/release.yml | scripts/fetch-models.sh | scripts/version.sh)
            jobs="linux windows" ;;
        .github/actions/apt-install/*) jobs="app linux" ;;
        .github/workflows/windows.yml) jobs="windows" ;;
        $app/tauri.conf.json | $app/tauri.model.json | $app/build.rs | $app/models/* | $app/icons/*)
            jobs="app linux windows" ;;

        # The webview and its bindings differ by system. The app job has Linux's.
        $app/Cargo.toml | $app/Cargo.lock) jobs="app windows" ;;
        $app/*) jobs="app" ;;

        # What writes MusicXML, and what checks it.
        crates/transcribr-ir/* | crates/transcribr-musicxml/* | crates/transcribr-pipeline/*)
            jobs="test app output-gates" ;;
        crates/transcribr-cli/*) jobs="test output-gates" ;;
        xtask/src/main.rs | xtask/src/util.rs | xtask/src/xsd.rs | \
            xtask/src/round_trip.rs | xtask/src/musescore.rs | xtask/Cargo.toml)
            jobs="test output-gates" ;;
        xtask/*) jobs="test" ;;

        # The other libraries, which the app uses too.
        crates/transcribr-sanitize/* | crates/transcribr-input/* | crates/transcribr-omr/* | \
            crates/transcribr-vector/* | crates/transcribr-detector/*) jobs="test app" ;;

        *) jobs="test app output-gates" ;;
    esac
    needed+="$jobs "
done

is_needed() { [[ $needed == *" $1 "* ]] && echo true || echo false; }

for job in test app output-gates linux windows; do
    echo "$job=$(is_needed $job)"
done
echo "smoke=$(is_needed app)"  # the app's window, in a job of its own
if [[ $needed =~ \ (linux|windows)\  ]]; then echo installers=true; else echo installers=false; fi

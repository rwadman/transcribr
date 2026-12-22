#!/usr/bin/env bash
# Print the version of this commit, or set its first two numbers.
#
# The first two numbers are chosen by hand. The third is the number of
# commits, so that every build of main is newer than the one before, and a
# release has the same number as the build of main it was made from.
#
# The first two are in two manifests, because the app is a Cargo workspace of
# its own: Cargo.toml and crates/transcribr-app/Cargo.toml, both with 0 as the
# third. This fails if they differ. The workflows hand the full version to
# Tauri; a build made without them has the 0.
#
# Usage: scripts/version.sh        print it, like 0.1.59
#        scripts/version.sh 0.2    set the first two, in the lock files too

set -euo pipefail
cd "$(dirname "$0")/.."

manifests=(Cargo.toml crates/transcribr-app/Cargo.toml)

if [ $# -gt 0 ]; then
    if ! [[ $1 =~ ^[0-9]+\.[0-9]+$ ]]; then
        echo "error: '$1' isn't two numbers like 0.2; the third is counted" >&2
        exit 2
    fi
    for manifest in "${manifests[@]}"; do
        VERSION=$1.0 perl -pi -e 's/^version = ".*"$/version = "$ENV{VERSION}"/' "$manifest"
        cargo update --quiet --workspace --offline --manifest-path "$manifest"
    done
fi

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' "${manifests[0]}")
app=$(sed -n 's/^version = "\(.*\)"$/\1/p' "${manifests[1]}")
if [ "$version" != "$app" ]; then
    echo "error: ${manifests[0]} has version $version, but ${manifests[1]} has $app" >&2
    exit 1
fi
if [ "$(git rev-parse --is-shallow-repository)" = true ]; then
    echo "error: a shallow clone doesn't have all the commits to count" >&2
    exit 1
fi
echo "${version%.*}.$(git rev-list --count HEAD)"

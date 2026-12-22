#!/usr/bin/env bash
# Print transcribr's version, or set it.
#
# The version is in two manifests, because the app is a Cargo workspace of
# its own: Cargo.toml and crates/transcribr-app/Cargo.toml. tauri.conf.json
# has none, so Tauri takes the app's. This fails if the two differ.
#
# Only releases have the version that's written there. Other builds keep its
# first two numbers and have the number of commits as the third, so that each
# is newer than the one before.
#
# Usage: scripts/version.sh          print it
#        scripts/version.sh 0.2.0    set it, in the lock files too
#        scripts/version.sh --build  print the version of a build of this commit

set -euo pipefail
cd "$(dirname "$0")/.."

manifests=(Cargo.toml crates/transcribr-app/Cargo.toml)

if [ $# -gt 0 ] && [ "$1" != --build ]; then
    if ! [[ $1 =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
        echo "error: '$1' isn't a version like 0.2.0" >&2
        exit 2
    fi
    for manifest in "${manifests[@]}"; do
        VERSION=$1 perl -pi -e 's/^version = ".*"$/version = "$ENV{VERSION}"/' "$manifest"
        cargo update --quiet --workspace --offline --manifest-path "$manifest"
    done
fi

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' "${manifests[0]}")
app=$(sed -n 's/^version = "\(.*\)"$/\1/p' "${manifests[1]}")
if [ "$version" != "$app" ]; then
    echo "error: ${manifests[0]} has version $version, but ${manifests[1]} has $app" >&2
    exit 1
fi
if [ "${1:-}" = --build ]; then
    if [ "$(git rev-parse --is-shallow-repository)" = true ]; then
        echo "error: a shallow clone doesn't have all the commits to count" >&2
        exit 1
    fi
    version=${version%.*}.$(git rev-list --count HEAD)
fi
echo "$version"

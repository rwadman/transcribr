#!/usr/bin/env bash
# Download the models this commit goes with to crates/transcribr-app/models
# and check their hashes, as `cargo xtask model fetch` does, but without
# building xtask. For CI; needs the GitHub CLI.

set -euo pipefail
cd "$(dirname "$0")/../crates/transcribr-app/models"

for name in detector text; do
    release=$(sed -n 's/^release = "\(.*\)"$/\1/p' "$name.toml")
    sha256=$(sed -n 's/^sha256 = "\(.*\)"$/\1/p' "$name.toml")
    gh release download "$release" --pattern "$name.onnx" --clobber
    echo "$sha256  $name.onnx" | shasum -a 256 -c -
done

for name in ocr-find ocr-read; do
    url=$(sed -n 's/^url = "\(.*\)"$/\1/p' "$name.toml")
    sha256=$(sed -n 's/^sha256 = "\(.*\)"$/\1/p' "$name.toml")
    curl --fail --location --silent --show-error --retry 3 --output "$name.onnx" "$url"
    echo "$sha256  $name.onnx" | shasum -a 256 -c -
done

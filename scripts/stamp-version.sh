#!/usr/bin/env bash
# stamp-version.sh X.Y.Z: set the version in Cargo.toml, crates/*/Cargo.toml and tauri.conf.json.
# The package workflow runs it on the tag's checkout, so a release needs no version commit.
set -euo pipefail
cd "$(dirname "$0")/.."
new="${1:?usage: stamp-version.sh X.Y.Z}"
[[ "$new" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "not x.y.z: $new" >&2; exit 1; }
old=$(sed -nE 's/^version = "([^"]+)".*/\1/p' Cargo.toml | head -1)
[ -n "$old" ] || { echo "no version in Cargo.toml" >&2; exit 1; }
perl -pi -e "s/^(version = \")\Q$old\E\"/\${1}$new\"/; s/(mypal-core = \{ version = \")\Q$old\E\"/\${1}$new\"/" Cargo.toml crates/*/Cargo.toml
perl -pi -e "s/(\"version\": \")\Q$old\E\"/\${1}$new\"/" app/src-tauri/tauri.conf.json
echo "version $old -> $new"

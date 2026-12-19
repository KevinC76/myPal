#!/usr/bin/env bash
# Build the pinned ChironDB (without jemalloc) plus our patches into target/chirondb/bin, for
# bundling next to the agent. Patches: scripts/chirondb-patches/*.patch, applied on every OS.
# Skips the build when target/chirondb/stamp already matches the commit and the patches.
set -euo pipefail
cd "$(dirname "$0")/.."
command -v protoc >/dev/null || { echo "build-chirondb: protoc is missing (macOS: brew install protobuf; CI: arduino/setup-protoc)" >&2; exit 1; }

REV=9cbdca6f2c641ff661212134489b5e494c918da2 # 9cbdca6, the 0.7.5 image
SRC=target/chirondb-src
OUT=target/chirondb
PATCHES=("$PWD"/scripts/chirondb-patches/*.patch)
STAMP="$REV $(cat "${PATCHES[@]}" | git hash-object --stdin)"
EXE=; case $(uname -s) in MINGW* | MSYS* | CYGWIN*) EXE=.exe ;; esac

if [ -f "$OUT/bin/chirondb$EXE" ] && [ "$(cat "$OUT/stamp" 2>/dev/null)" = "$STAMP" ]; then
  echo "build-chirondb: $OUT/bin/chirondb$EXE is up to date"
  exit 0
fi

# A restored CI cache can leave a gutted .git: git would then walk up and fetch from myPal's remote.
if [ "$(git -C "$SRC" rev-parse --git-dir 2>/dev/null)" != .git ]; then
  rm -rf "$SRC/.git"
  git init -q "$SRC"
  git -C "$SRC" config core.autocrlf false # LF sources, so the LF patches apply on Windows too
  git -C "$SRC" remote add origin https://github.com/Gaussian-id/ChironDB
fi
git -C "$SRC" fetch -q --depth 1 origin "$REV"
git -C "$SRC" checkout -q -f "$REV"
git -C "$SRC" clean -fdq # keeps the ignored target/, so rebuilds are incremental
for p in "${PATCHES[@]}"; do
  git -C "$SRC" apply --verbose "$p" || { echo "build-chirondb: patch does not apply: $p" >&2; exit 1; }
done

cargo install --locked --force --path "$SRC/chirondb-server" --bin chirondb --root "$OUT"
echo "$STAMP" > "$OUT/stamp"

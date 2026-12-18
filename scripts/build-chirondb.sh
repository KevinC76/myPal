#!/usr/bin/env bash
# Build the pinned ChironDB (without jemalloc) into target/chirondb/bin for bundling next to the agent.
set -euo pipefail
cd "$(dirname "$0")/.."
command -v protoc >/dev/null || { echo "build-chirondb: protoc is missing (macOS: brew install protobuf; CI: arduino/setup-protoc)" >&2; exit 1; }
cargo install --locked --git https://github.com/Gaussian-id/ChironDB --rev 9cbdca6 chirondb --bin chirondb --root target/chirondb

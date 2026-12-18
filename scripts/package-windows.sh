#!/usr/bin/env bash
# Windows NSIS installer (Git Bash): mypal-app.exe with mypal-agent.exe, chirondb.exe and dist\
# beside it in the install dir. The files come in through the --config overlay only, so a plain
# `cargo build` never needs them. Output: target/release/bundle/nsis/myPal_<version>_x64-setup.exe.
set -euo pipefail
cd "$(dirname "$0")/.."
npm --prefix app ci
npm --prefix app run build # before cargo: mypal-app embeds app/dist
cargo build --release -p mypal-agent -p mypal-app
scripts/build-chirondb.sh
cd app && npx tauri build --config src-tauri/tauri.bundle-windows.conf.json

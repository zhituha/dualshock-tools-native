#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
rustup target add x86_64-pc-windows-gnu >/dev/null
cargo test
cargo build --release --target x86_64-pc-windows-gnu
mkdir -p dist
cp -f target/x86_64-pc-windows-gnu/release/dualshock-tools.exe dist/dualshock-tools.exe
x86_64-w64-mingw32-strip dist/dualshock-tools.exe || true
ls -l dist/dualshock-tools.exe
file dist/dualshock-tools.exe

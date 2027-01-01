#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

# Preferred delivered artifact: Windows x64 MSVC.
# From Linux this uses cargo-xwin; on Windows use `cargo build --release`.
rustup target add x86_64-pc-windows-msvc >/dev/null
cargo test

if command -v cargo-xwin >/dev/null 2>&1 || cargo xwin --help >/dev/null 2>&1; then
  cargo xwin build --release --target x86_64-pc-windows-msvc
  exe="target/x86_64-pc-windows-msvc/release/dualshock-tools.exe"
else
  echo "cargo-xwin not found; install with: cargo install cargo-xwin" >&2
  exit 1
fi

mkdir -p dist
cp -f "$exe" dist/dualshock-tools.exe
ls -l dist/dualshock-tools.exe
file dist/dualshock-tools.exe

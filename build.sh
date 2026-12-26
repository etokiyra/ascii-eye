#!/usr/bin/env bash
# Build the single-file Rust binary and place it at ./ascii-eye.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

cargo build --release "$@"
cp -f target/release/ascii-eye ./ascii-eye
chmod +x ./ascii-eye
echo "built $(pwd)/ascii-eye ($(du -h ./ascii-eye | cut -f1))"

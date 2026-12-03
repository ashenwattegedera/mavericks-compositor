#!/usr/bin/env bash
set -euo pipefail

COMPOSITOR_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export PATH="$HOME/.cargo/bin:$PATH"

cd "$COMPOSITOR_DIR"
echo "==> Checking formatting in mavericks-compositor"
cargo fmt --all -- --check

echo "==> Running clippy in mavericks-compositor"
cargo clippy --workspace --all-targets "$@" -- -D warnings

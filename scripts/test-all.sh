#!/usr/bin/env bash
set -euo pipefail

COMPOSITOR_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export PATH="$HOME/.cargo/bin:$PATH"

cd "$COMPOSITOR_DIR"
echo "==> Running mavericks-compositor tests"
cargo test --workspace "$@"

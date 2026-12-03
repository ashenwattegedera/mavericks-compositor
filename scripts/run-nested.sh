#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
COMPOSITOR_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
export PATH="$HOME/.cargo/bin:$PATH"

cd "$COMPOSITOR_ROOT"
echo "==> Building mavericks-compositor"
cargo build -p mavericks-compositor

echo "==> Starting mavericks-compositor (nested winit + GLES)"
exec "$COMPOSITOR_ROOT/target/debug/mavericks-compositor" "$@"

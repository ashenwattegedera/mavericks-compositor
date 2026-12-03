#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
COMPOSITOR_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
RUNTIME_BASE="${XDG_RUNTIME_DIR:-/tmp}"
MAVERICKS_RUN_DIR="$RUNTIME_BASE/mavericks"
HANDOFF_FILE="$MAVERICKS_RUN_DIR/handoff.json"
GREETER_METRICS="$MAVERICKS_RUN_DIR/greeter_metrics.json"
SESSION_METRICS="$MAVERICKS_RUN_DIR/handoff_metrics.json"
export PATH="$HOME/.cargo/bin:$PATH"

mkdir -p "$MAVERICKS_RUN_DIR"
chmod 700 "$MAVERICKS_RUN_DIR" 2>/dev/null || true

cat >"$HANDOFF_FILE" <<'EOF'
{
  "schema_version": 1,
  "wallpaper_id": "mavericks-aurora",
  "wallpaper_hash": "phase3b-option-a-spike",
  "accent_color": "#3584e4",
  "theme": "indigo",
  "display_layout": [],
  "transition_style": "spring",
  "transition_duration_ms": 280
}
EOF
chmod 600 "$HANDOFF_FILE"

cd "$COMPOSITOR_ROOT"
echo "==> Building mavericks-compositor"
cargo build -p mavericks-compositor

echo "==> Running DRM hardware probe"
"$COMPOSITOR_ROOT/target/debug/mavericks-compositor" --probe-drm

echo "==> Phase 1/2: Greeter compositor first-frame spike"
"$COMPOSITOR_ROOT/target/debug/mavericks-compositor" \
  --greeter \
  --handoff-state "$HANDOFF_FILE" \
  --record-handoff-spike "$GREETER_METRICS" \
  --exit-after-first-frame

echo "==> Phase 2/2: Session compositor frame-1 continuity spike"
"$COMPOSITOR_ROOT/target/debug/mavericks-compositor" \
  --handoff-state "$HANDOFF_FILE" \
  --record-handoff-spike "$SESSION_METRICS" \
  --exit-after-first-frame

echo "==> Recorded Option A spike metrics:"
cat "$SESSION_METRICS"

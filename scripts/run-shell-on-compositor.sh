#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
COMPOSITOR_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
WORKSPACE_ROOT="$(cd "$COMPOSITOR_ROOT/.." && pwd)"
SHELL_ROOT="$WORKSPACE_ROOT/mavericks-shell"
SESSION_ROOT="$WORKSPACE_ROOT/mavericks-session"
export PATH="$HOME/.cargo/bin:$PATH"

WITH_LOCK=0
if [[ "${1:-}" == "--with-lock" ]]; then
  WITH_LOCK=1
  shift
fi

echo "==> Building mavericks-compositor"
(cd "$COMPOSITOR_ROOT" && cargo build -p mavericks-compositor)

if [[ ! -d "$SHELL_ROOT" ]]; then
  echo "ERROR: sibling repository $SHELL_ROOT not found" >&2
  exit 1
fi

echo "==> Building mavericks-shell (package shell-runtime)"
(cd "$SHELL_ROOT" && cargo build -p shell-runtime)

PRELOAD_PREFIX=""
if [[ -f /usr/lib64/libgtk4-layer-shell.so ]]; then
  PRELOAD_PREFIX="LD_PRELOAD=\"/usr/lib64/libgtk4-layer-shell.so${LD_PRELOAD:+:$LD_PRELOAD}\" "
fi

STARTUP_CMD="${PRELOAD_PREFIX}\"$SHELL_ROOT/target/debug/mavericks-shell\""
if [[ "$WITH_LOCK" -eq 1 ]]; then
  if [[ ! -d "$SESSION_ROOT" ]]; then
    echo "ERROR: sibling repository $SESSION_ROOT not found" >&2
    exit 1
  fi
  echo "==> Building mavericks-auth and mavericks-lock"
  (cd "$SESSION_ROOT" && cargo build -p mavericks-auth -p mavericks-lock)
  export MAVERICKS_AUTH_BIN="$SESSION_ROOT/target/debug/mavericks-auth"
  STARTUP_CMD="${PRELOAD_PREFIX}\"$SHELL_ROOT/target/debug/mavericks-shell\" & sleep 1 && ${PRELOAD_PREFIX}\"$SESSION_ROOT/target/debug/mavericks-lock\""
fi

echo "==> Launching mavericks-compositor with startup client"
exec "$COMPOSITOR_ROOT/target/debug/mavericks-compositor" --startup "$STARTUP_CMD" "$@"

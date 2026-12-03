# mavericks-compositor

Custom Smithay 0.7 Wayland compositor for the Mavericks Linux Desktop Environment.

## Architecture

- `crates/mavericks-wm`: Toolkit-free and Smithay-free floating window policy, 4-workspace manager, and Option A `HandoffState` backdrop loader.
- `crates/mavericks-compositor`: Smithay 0.7 Wayland compositor supporting nested `winit` + GLES rendering, `xdg-shell` floating window management, `wlr-layer-shell` (`mavericks-shell` panel/launcher/OSD), `ext-session-lock-v1` (`mavericks-lock` strict input/output isolation), Option A frame-1 backdrop continuity (`--handoff-state` / `--greeter`), and `--probe-drm` / `--record-handoff-spike` hardware spike harness.

## Quick Verification

```bash
./scripts/test-all.sh
./scripts/lint-all.sh
```

See [docs/README.md](docs/README.md) for architecture and protocol invariants.

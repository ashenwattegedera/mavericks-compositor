# mavericks-compositor Architecture & Security Notes

## Core Invariants

1. **Pure Policy Separation (`mavericks-wm`):** Window geometry rules, workspace state, and Option A `HandoffState` validation/backdrop color parsing live in `mavericks-wm` without Wayland, Smithay, or GL dependencies so they remain fast and unit-testable.
2. **Strict `ext-session-lock-v1` Isolation:** While `LockStatus` is `Locking` or `Locked`, the compositor renders only the active `LockSurface` (or a solid `#0f172a` security fallback if the lock client disconnects before unlocking) and routes all keyboard/pointer input exclusively to the lock surface, disabling WM keybindings. `locker.lock()` is acknowledged only after the locked frame is submitted.
3. **Option A Frame-1 Continuity (ADR-003):** Both the greeter compositor (`--greeter`) and session compositor read non-sensitive presentation `HandoffState` v1 from `mavericks-session-broker` (falling back to `DesignTokens::dark().colors.desktop_bg_start` `#0f172a`) so frame 1 renders with matching wallpaper/backdrop color and accent metadata.
4. **Shared Design & IPC Contracts:** Uses `mavericks-design`, `mavericks-ipc`, and `mavericks-session-broker` from sibling repositories without introducing GTK or PAM dependencies into the compositor.

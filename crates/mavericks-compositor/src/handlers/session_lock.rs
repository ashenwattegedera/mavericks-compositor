use smithay::delegate_session_lock;
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::utils::SERIAL_COUNTER;
use smithay::wayland::session_lock::{
    LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker,
};
use tracing::{info, warn};

use crate::state::{LockState, MavericksState, ensure_client_attached_output};

impl SessionLockHandler for MavericksState {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.session_lock_state
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        if matches!(
            self.lock_state,
            LockState::Locking { .. } | LockState::Locked { .. }
        ) {
            warn!("rejecting duplicate session lock request while already locked");
            drop(confirmation);
            return;
        }

        // Security invariant: immediately clear focus away from any normal desktop window or layer.
        self.set_keyboard_focus(None, SERIAL_COUNTER.next_serial());
        self.lock_state = LockState::Locking {
            locker: Some(confirmation),
            surface: None,
        };
        info!("session lock requested; hiding desktop layers and windows pending locked frame");
    }

    fn unlock(&mut self) {
        self.lock_state = LockState::Unlocked;
        let next_focus = self
            .active_space()
            .elements()
            .last()
            .and_then(|w| w.toplevel().map(|t| t.wl_surface().clone()));
        self.set_keyboard_focus(next_focus, SERIAL_COUNTER.next_serial());
        info!("session unlocked; restored active workspace visibility");
    }

    fn new_surface(&mut self, surface: LockSurface, _output: WlOutput) {
        ensure_client_attached_output(&self.output, surface.wl_surface());
        let width = u32::try_from(self.output_size.w).unwrap_or(1280);
        let height = u32::try_from(self.output_size.h).unwrap_or(800);
        surface.with_pending_state(|state| {
            state.size = Some((width, height).into());
        });
        surface.send_configure();

        match &mut self.lock_state {
            LockState::Locking { surface: slot, .. } => {
                *slot = Some(surface.clone());
            }
            LockState::Locked { surface: slot } => {
                *slot = surface.clone();
            }
            LockState::DeadLockClient => {
                self.lock_state = LockState::Locked {
                    surface: surface.clone(),
                };
            }
            LockState::Unlocked => {
                self.lock_state = LockState::Locked {
                    surface: surface.clone(),
                };
            }
        }

        self.set_keyboard_focus(
            Some(surface.wl_surface().clone()),
            SERIAL_COUNTER.next_serial(),
        );
        info!("attached ext-session-lock-v1 LockSurface and bound exclusive focus");
    }
}

delegate_session_lock!(MavericksState);

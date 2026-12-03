use smithay::delegate_layer_shell;
use smithay::desktop::{
    LayerSurface as DesktopLayerSurface, WindowSurfaceType, layer_map_for_output,
};
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::SERIAL_COUNTER;
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::wlr_layer::{
    KeyboardInteractivity, Layer, LayerSurface, LayerSurfaceData, WlrLayerShellHandler,
    WlrLayerShellState,
};
use smithay::wayland::shell::xdg::PopupSurface;
use tracing::{debug, warn};

use crate::state::{MavericksState, ensure_client_attached_output, new_wayland_popup_kind};

impl WlrLayerShellHandler for MavericksState {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell_state
    }

    fn new_layer_surface(
        &mut self,
        surface: LayerSurface,
        _output: Option<WlOutput>,
        layer: Layer,
        namespace: String,
    ) {
        ensure_client_attached_output(&self.output, surface.wl_surface());
        let desktop_layer = DesktopLayerSurface::new(surface.clone(), namespace.clone());

        {
            let mut layer_map = layer_map_for_output(&self.output);
            if let Err(err) = layer_map.map_layer(&desktop_layer) {
                warn!(?err, %namespace, "failed to map layer surface");
            }
            layer_map.arrange();
        }
        self.sync_exclusive_zones();

        let wants_keyboard = !self.lock_state.is_locked_or_locking()
            && matches!(
                desktop_layer.cached_state().keyboard_interactivity,
                KeyboardInteractivity::Exclusive
            );
        if wants_keyboard {
            self.set_keyboard_focus(
                Some(surface.wl_surface().clone()),
                SERIAL_COUNTER.next_serial(),
            );
        }

        surface.send_configure();
        debug!(%namespace, ?layer, "mapped wlr-layer-shell surface");
    }

    fn new_popup(&mut self, _parent: LayerSurface, popup: PopupSurface) {
        if let Err(err) = self
            .popup_manager
            .track_popup(new_wayland_popup_kind(popup))
        {
            warn!(?err, "failed to track layer popup");
        }
    }

    fn layer_destroyed(&mut self, surface: LayerSurface) {
        {
            let mut layer_map = layer_map_for_output(&self.output);
            if let Some(desktop_layer) = layer_map
                .layer_for_surface(surface.wl_surface(), WindowSurfaceType::TOPLEVEL)
                .cloned()
            {
                layer_map.unmap_layer(&desktop_layer);
                layer_map.arrange();
            }
        }
        self.sync_exclusive_zones();
    }
}

delegate_layer_shell!(MavericksState);

/// Rearranges `LayerMap` and updates exclusive zones when a layer surface commits.
pub fn handle_commit(state: &mut MavericksState, surface: &WlSurface) {
    let maybe_layer = {
        let layer_map = layer_map_for_output(&state.output);
        layer_map
            .layer_for_surface(surface, WindowSurfaceType::TOPLEVEL)
            .cloned()
    };

    if let Some(desktop_layer) = maybe_layer {
        let initial_configure_sent = with_states(surface, |states| {
            states
                .data_map
                .get::<LayerSurfaceData>()
                .is_some_and(|data| data.lock().unwrap().initial_configure_sent)
        });
        if !initial_configure_sent {
            desktop_layer.layer_surface().send_configure();
        }
        layer_map_for_output(&state.output).arrange();
        state.sync_exclusive_zones();

        if !state.lock_state.is_locked_or_locking()
            && matches!(
                desktop_layer.cached_state().keyboard_interactivity,
                KeyboardInteractivity::Exclusive
            )
        {
            state.set_keyboard_focus(Some(surface.clone()), SERIAL_COUNTER.next_serial());
        }
    }
}

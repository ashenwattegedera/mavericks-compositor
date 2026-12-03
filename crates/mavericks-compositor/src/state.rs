use std::collections::HashMap;
use std::time::Instant;

use mavericks_wm::{FloatingPolicy, OptionABackdrop, WorkspaceManager};
use smithay::backend::renderer::utils::on_commit_buffer_handler;
use smithay::desktop::{
    PopupKind, PopupManager, Space, Window, WindowSurfaceType, layer_map_for_output,
};
use smithay::input::{
    Seat, SeatState,
    keyboard::KeyboardHandle,
    pointer::{CursorImageStatus, PointerHandle},
};
use smithay::output::{Mode, Output, PhysicalProperties, Subpixel};
use smithay::reexports::wayland_server::{
    Display, DisplayHandle, Resource,
    backend::{ClientData, ClientId, DisconnectReason, ObjectId},
    protocol::wl_surface::WlSurface,
};
use smithay::utils::{Logical, Point, SERIAL_COUNTER, Size, Transform};
use smithay::wayland::{
    compositor::{CompositorClientState, CompositorState},
    output::OutputManagerState,
    selection::data_device::DataDeviceState,
    session_lock::{LockSurface, SessionLockManagerState, SessionLocker},
    shell::{
        wlr_layer::{Layer as WlrLayer, WlrLayerShellState},
        xdg::XdgShellState,
    },
    shm::ShmState,
};
use tracing::{info, warn};

/// Per-client Wayland state attached to each connected client.
#[derive(Debug, Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}

    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {}
}

/// Active `ext-session-lock-v1` enforcement state.
#[derive(Debug, Default)]
pub enum LockState {
    /// Session is unlocked; normal workspace windows and shell layers are active.
    #[default]
    Unlocked,
    /// Client requested lock; compositor has hidden all normal surfaces and is
    /// awaiting submission of the first locked frame before sending `locked`.
    Locking {
        locker: Option<SessionLocker>,
        surface: Option<LockSurface>,
    },
    /// First locked frame was submitted and acknowledged; only `surface` is shown.
    Locked { surface: LockSurface },
    /// Lock client disconnected without calling `unlock_and_destroy`; keep
    /// everything hidden behind a solid dark fallback until a new lock client unlocks.
    DeadLockClient,
}

impl LockState {
    /// Returns `true` whenever normal session surfaces and WM shortcuts must be hidden.
    pub fn is_locked_or_locking(&self) -> bool {
        !matches!(self, Self::Unlocked)
    }

    /// Returns the active [`LockSurface`], if any.
    pub fn surface(&self) -> Option<&LockSurface> {
        match self {
            Self::Locking { surface, .. } => surface.as_ref(),
            Self::Locked { surface } => Some(surface),
            Self::Unlocked | Self::DeadLockClient => None,
        }
    }

    /// Checks lock surface liveness so a crashing lock client never drops the lock shield.
    pub fn refresh_liveness(&mut self) {
        let dead = match self {
            Self::Locking {
                surface: Some(surface),
                ..
            } => !surface.alive(),
            Self::Locked { surface } => !surface.alive(),
            _ => false,
        };
        if dead {
            warn!("session lock client died while locked; retaining dark security shield");
            *self = Self::DeadLockClient;
        }
    }
}

/// Global compositor state shared across Wayland protocol handlers and the winit loop.
pub struct MavericksState {
    pub display_handle: DisplayHandle,
    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub layer_shell_state: WlrLayerShellState,
    pub session_lock_state: SessionLockManagerState,
    pub shm_state: ShmState,
    _output_manager_state: OutputManagerState,
    pub seat_state: SeatState<Self>,
    pub data_device_state: DataDeviceState,
    pub popup_manager: PopupManager,

    pub seat: Seat<Self>,
    pub pointer: PointerHandle<Self>,
    pub keyboard: KeyboardHandle<Self>,

    pub output: Output,
    pub output_size: Size<i32, Logical>,
    pub output_scale: f64,
    pub spaces: Vec<Space<Window>>,
    pub window_ids: HashMap<ObjectId, u64>,
    pub next_window_id: u64,

    pub floating_policy: FloatingPolicy,
    pub workspaces: WorkspaceManager,
    pub backdrop: OptionABackdrop,
    pub greeter_mode: bool,
    pub lock_state: LockState,
    pub cursor_status: CursorImageStatus,
    pub pointer_location: Point<f64, Logical>,

    pub start_time: Instant,
    pub first_frame_submitted: Option<Instant>,
    pub socket_name: String,
    pub should_exit: bool,
}

impl MavericksState {
    /// Initializes Wayland globals, workspace spaces, and Option A backdrop state.
    pub fn new(
        display: &Display<Self>,
        socket_name: String,
        backdrop: OptionABackdrop,
        greeter_mode: bool,
        initial_size: Size<i32, Logical>,
    ) -> Self {
        let display_handle = display.handle();
        let compositor_state = CompositorState::new::<Self>(&display_handle);
        let xdg_shell_state = XdgShellState::new::<Self>(&display_handle);
        let layer_shell_state = WlrLayerShellState::new::<Self>(&display_handle);
        let session_lock_state = SessionLockManagerState::new::<Self, _>(&display_handle, |_| true);
        let shm_state = ShmState::new::<Self>(&display_handle, vec![]);
        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(&display_handle);
        let data_device_state = DataDeviceState::new::<Self>(&display_handle);

        let mut seat_state = SeatState::new();
        let mut seat = seat_state.new_wl_seat(&display_handle, "seat-0");
        let keyboard = seat
            .add_keyboard(Default::default(), 200, 25)
            .expect("failed to initialize seat keyboard");
        let pointer = seat.add_pointer();

        let output = Output::new(
            "mavericks-nested-0".to_string(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "Mavericks".to_string(),
                model: "Nested Winit".to_string(),
            },
        );
        let mode = Mode {
            size: (initial_size.w, initial_size.h).into(),
            refresh: 60_000,
        };
        output.change_current_state(
            Some(mode),
            Some(Transform::Flipped180),
            Some(smithay::output::Scale::Fractional(1.0)),
            Some((0, 0).into()),
        );
        output.set_preferred(mode);
        output.create_global::<Self>(&display_handle);

        let workspaces = WorkspaceManager::default();
        let mut spaces = Vec::with_capacity(workspaces.count());
        for _ in 0..workspaces.count() {
            let mut space = Space::default();
            space.map_output(&output, (0, 0));
            spaces.push(space);
        }

        let floating_policy = FloatingPolicy::new(
            (initial_size.w, initial_size.h),
            mavericks_design::DesignTokens::dark().panel.height,
        );

        Self {
            display_handle,
            compositor_state,
            xdg_shell_state,
            layer_shell_state,
            session_lock_state,
            shm_state,
            _output_manager_state: output_manager_state,
            seat_state,
            data_device_state,
            popup_manager: PopupManager::default(),
            seat,
            pointer,
            keyboard,
            output,
            output_size: initial_size,
            output_scale: 1.0,
            spaces,
            window_ids: HashMap::new(),
            next_window_id: 1,
            floating_policy,
            workspaces,
            backdrop,
            greeter_mode,
            lock_state: LockState::Unlocked,
            cursor_status: CursorImageStatus::default_named(),
            pointer_location: (
                f64::from(initial_size.w) / 2.0,
                f64::from(initial_size.h) / 2.0,
            )
                .into(),
            start_time: Instant::now(),
            first_frame_submitted: None,
            socket_name,
            should_exit: false,
        }
    }

    /// Returns a reference to the currently visible workspace `Space`.
    pub fn active_space(&self) -> &Space<Window> {
        &self.spaces[self.workspaces.active_index()]
    }

    /// Returns a mutable reference to the currently visible workspace `Space`.
    pub fn active_space_mut(&mut self) -> &mut Space<Window> {
        let idx = self.workspaces.active_index();
        &mut self.spaces[idx]
    }

    /// Allocates and records a numeric WM ID for a newly created window.
    pub fn register_window(&mut self, window: &Window) -> Option<u64> {
        let surface_id = window.toplevel()?.wl_surface().id();
        if let Some(&existing) = self.window_ids.get(&surface_id) {
            return Some(existing);
        }
        let id = self.next_window_id;
        self.next_window_id = self.next_window_id.saturating_add(1);
        self.window_ids.insert(surface_id, id);
        self.workspaces.insert_on_active(id);
        Some(id)
    }

    /// Cleans up workspace and space state when a toplevel surface is destroyed.
    pub fn unregister_surface(&mut self, surface: &WlSurface) {
        if let Some(id) = self.window_ids.remove(&surface.id()) {
            self.workspaces.remove(id);
        }
        for space in &mut self.spaces {
            let matching: Option<Window> = space
                .elements()
                .find(|w| w.toplevel().is_some_and(|t| t.wl_surface() == surface))
                .cloned();
            if let Some(win) = matching {
                space.unmap_elem(&win);
            }
        }
    }

    /// Assigns seat keyboard focus without borrowing `self` across `KeyboardHandle`.
    pub fn set_keyboard_focus(
        &mut self,
        target: Option<WlSurface>,
        serial: smithay::utils::Serial,
    ) {
        let keyboard = self.keyboard.clone();
        keyboard.set_focus(self, target, serial);
    }

    /// Finds the topmost interactive [`WlSurface`] at `pos`, respecting `ext-session-lock-v1`.
    pub fn surface_under(
        &self,
        pos: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<i32, Logical>)> {
        if self.lock_state.is_locked_or_locking() {
            return self
                .lock_state
                .surface()
                .map(|s| (s.wl_surface().clone(), (0, 0).into()));
        }

        let layer_map = layer_map_for_output(&self.output);
        if let Some(layer) = layer_map
            .layer_under(WlrLayer::Overlay, pos)
            .or_else(|| layer_map.layer_under(WlrLayer::Top, pos))
            && let Some(layer_geo) = layer_map.layer_geometry(layer)
            && let Some((surface, loc)) =
                layer.surface_under(pos - layer_geo.loc.to_f64(), WindowSurfaceType::ALL)
        {
            return Some((surface, loc + layer_geo.loc));
        }
        drop(layer_map);

        if let Some((window, win_loc)) = self.active_space().element_under(pos)
            && let Some((surface, surf_loc)) =
                window.surface_under(pos - win_loc.to_f64(), WindowSurfaceType::ALL)
        {
            return Some((surface, surf_loc + win_loc));
        }

        let layer_map = layer_map_for_output(&self.output);
        if let Some(layer) = layer_map
            .layer_under(WlrLayer::Bottom, pos)
            .or_else(|| layer_map.layer_under(WlrLayer::Background, pos))
            && let Some(layer_geo) = layer_map.layer_geometry(layer)
            && let Some((surface, loc)) =
                layer.surface_under(pos - layer_geo.loc.to_f64(), WindowSurfaceType::ALL)
        {
            return Some((surface, loc + layer_geo.loc));
        }

        None
    }

    /// Raises and assigns keyboard focus for a pointer click at `pos`.
    pub fn focus_surface_at(&mut self, pos: Point<f64, Logical>, serial: smithay::utils::Serial) {
        if self.lock_state.is_locked_or_locking() {
            if let Some(lock_surface) = self.lock_state.surface().cloned() {
                self.set_keyboard_focus(Some(lock_surface.wl_surface().clone()), serial);
            }
            return;
        }

        let layer_hit = {
            let layer_map = layer_map_for_output(&self.output);
            layer_map
                .layer_under(WlrLayer::Overlay, pos)
                .or_else(|| layer_map.layer_under(WlrLayer::Top, pos))
                .or_else(|| layer_map.layer_under(WlrLayer::Bottom, pos))
                .or_else(|| layer_map.layer_under(WlrLayer::Background, pos))
                .cloned()
        };
        if let Some(layer) = layer_hit {
            if layer.can_receive_keyboard_focus() {
                self.set_keyboard_focus(Some(layer.wl_surface().clone()), serial);
            }
            return;
        }

        if let Some((window, _)) = self
            .active_space()
            .element_under(pos)
            .map(|(w, l)| (w.clone(), l))
        {
            self.active_space_mut().raise_element(&window, true);
            if let Some(toplevel) = window.toplevel() {
                if let Some(&id) = self.window_ids.get(&toplevel.wl_surface().id()) {
                    self.workspaces.raise(id);
                }
                self.set_keyboard_focus(Some(toplevel.wl_surface().clone()), serial);
            }
        } else {
            self.set_keyboard_focus(None, serial);
        }
    }

    /// Switches active workspace (when unlocked) and updates keyboard focus.
    pub fn switch_workspace(&mut self, index: usize) {
        if self.lock_state.is_locked_or_locking() {
            return;
        }
        if self.workspaces.switch_to(index).is_some() {
            info!(workspace = index + 1, "switched workspace");
            let next_focus = self
                .active_space()
                .elements()
                .last()
                .and_then(|w| w.toplevel().map(|t| t.wl_surface().clone()));
            self.set_keyboard_focus(next_focus, SERIAL_COUNTER.next_serial());
        }
    }

    /// Requests the currently focused `xdg_toplevel` window to close (when unlocked).
    pub fn close_focused_window(&mut self) {
        if self.lock_state.is_locked_or_locking() {
            return;
        }
        let Some(focused_surface) = self.keyboard.current_focus() else {
            return;
        };
        let toplevel = self
            .active_space()
            .elements()
            .find(|w| {
                w.toplevel()
                    .is_some_and(|t| t.wl_surface() == &focused_surface)
            })
            .and_then(|w| w.toplevel().cloned());
        if let Some(toplevel) = toplevel {
            toplevel.send_close();
        }
    }

    /// Synchronizes [`FloatingPolicy`] exclusive work area with `LayerMap::non_exclusive_zone`.
    pub fn sync_exclusive_zones(&mut self) {
        let non_exclusive = layer_map_for_output(&self.output).non_exclusive_zone();
        let top = non_exclusive.loc.y.max(0);
        let bottom = (self.output_size.h - (non_exclusive.loc.y + non_exclusive.size.h)).max(0);
        self.floating_policy.set_exclusive_zones(top, bottom);
    }

    /// Updates output mode, scale, layer layout, and floating constraints after winit resize.
    pub fn reconfigure_output(&mut self, width: i32, height: i32, scale_factor: f64) {
        let width = width.max(320);
        let height = height.max(240);
        self.output_size = (width, height).into();
        self.output_scale = scale_factor;

        let mode = Mode {
            size: (width, height).into(),
            refresh: 60_000,
        };
        self.output.change_current_state(
            Some(mode),
            Some(Transform::Flipped180),
            Some(smithay::output::Scale::Fractional(scale_factor)),
            Some((0, 0).into()),
        );
        self.output.set_preferred(mode);

        let logical_size = self
            .output
            .current_mode()
            .map(|m| {
                m.size
                    .to_f64()
                    .to_logical(self.output_scale)
                    .to_i32_round::<i32>()
            })
            .unwrap_or(self.output_size);

        self.floating_policy
            .set_output_size(logical_size.w, logical_size.h);

        layer_map_for_output(&self.output).arrange();
        self.sync_exclusive_zones();

        if let Some(lock_surface) = self.lock_state.surface().cloned() {
            lock_surface.with_pending_state(|state| {
                state.size = Some((logical_size.w as u32, logical_size.h as u32).into());
            });
            lock_surface.send_configure();
        }
    }

    /// Returns shared buffer/frame commit cleanup helper.
    pub fn handle_surface_commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
        self.popup_manager.commit(surface);

        crate::handlers::xdg::handle_commit(self, surface);
        crate::handlers::layer_shell::handle_commit(self, surface);
    }

    /// Marks that a frame was submitted to the nested output and confirms pending session locks.
    pub fn mark_frame_submitted(&mut self) {
        if self.first_frame_submitted.is_none() {
            let now = Instant::now();
            self.first_frame_submitted = Some(now);
            let elapsed_ms = now.duration_since(self.start_time).as_millis();
            info!(
                socket = %self.socket_name,
                seat = %self.seat.name(),
                greeter_mode = self.greeter_mode,
                first_frame_ms = elapsed_ms,
                "submitted frame 1"
            );
        }
        if let LockState::Locking { locker, surface } = &mut self.lock_state
            && let (Some(locker), Some(lock_surface)) = (locker.take(), surface.clone())
        {
            locker.lock();
            self.lock_state = LockState::Locked {
                surface: lock_surface,
            };
            info!("confirmed ext-session-lock-v1 after submitting locked frame");
        }
    }
}

pub fn new_wayland_popup_kind(popup: smithay::wayland::shell::xdg::PopupSurface) -> PopupKind {
    PopupKind::Xdg(popup)
}

pub fn ensure_client_attached_output(output: &Output, surface: &WlSurface) {
    output.enter(surface);
}

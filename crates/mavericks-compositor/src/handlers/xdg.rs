use smithay::delegate_xdg_shell;
use smithay::desktop::{PopupKind, Window, find_popup_root_surface, get_popup_toplevel_coords};
use smithay::input::pointer::{
    AxisFrame, ButtonEvent, Focus, GestureHoldBeginEvent, GestureHoldEndEvent,
    GesturePinchBeginEvent, GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent,
    GestureSwipeEndEvent, GestureSwipeUpdateEvent, GrabStartData as PointerGrabStartData,
    MotionEvent, PointerGrab, PointerInnerHandle, RelativeMotionEvent,
};
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel;
use smithay::reexports::wayland_server::protocol::wl_seat::WlSeat;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, Rectangle, Serial};
use smithay::wayland::compositor::with_states;
use smithay::wayland::seat::WaylandFocus;
use smithay::wayland::shell::xdg::{
    PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
    XdgToplevelSurfaceData,
};

use crate::state::{MavericksState, ensure_client_attached_output, new_wayland_popup_kind};

impl XdgShellHandler for MavericksState {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        let window = Window::new_wayland_window(surface.clone());
        let id = self.register_window(&window);

        let initial_size = (760, 520);
        let pos = self.floating_policy.next_initial_position(initial_size);
        let activate = !self.lock_state.is_locked_or_locking();

        ensure_client_attached_output(&self.output, surface.wl_surface());
        self.active_space_mut().map_element(window, pos, activate);
        if activate {
            self.set_keyboard_focus(Some(surface.wl_surface().clone()), Serial::from(0));
        }
        surface.send_configure();

        tracing::debug!(window_id = ?id, ?pos, "mapped new xdg_toplevel window");
    }

    fn new_popup(&mut self, surface: PopupSurface, positioner: PositionerState) {
        surface.with_pending_state(|state| {
            state.geometry = positioner.get_geometry();
        });
        if let Err(err) = self
            .popup_manager
            .track_popup(new_wayland_popup_kind(surface))
        {
            tracing::warn!(?err, "failed to track xdg popup");
        }
    }

    fn grab(&mut self, surface: PopupSurface, seat: WlSeat, serial: Serial) {
        let Some(seat) = smithay::input::Seat::<Self>::from_resource(&seat) else {
            return;
        };
        let popup_kind = new_wayland_popup_kind(surface);
        let Ok(root) = find_popup_root_surface(&popup_kind) else {
            return;
        };
        if let Ok(mut grab) = self
            .popup_manager
            .grab_popup(root, popup_kind, &seat, serial)
            && let Some(keyboard) = seat.get_keyboard()
            && let Some(pointer) = seat.get_pointer()
        {
            if keyboard.is_grabbed()
                && !(keyboard.has_grab(serial)
                    || keyboard.has_grab(grab.previous_serial().unwrap_or(serial)))
            {
                grab.ungrab(smithay::desktop::PopupUngrabStrategy::All);
                return;
            }
            pointer.set_grab(
                self,
                smithay::desktop::PopupPointerGrab::new(&grab),
                serial,
                Focus::Keep,
            );
            keyboard.set_grab(
                self,
                smithay::desktop::PopupKeyboardGrab::new(&grab),
                serial,
            );
        }
    }

    fn move_request(&mut self, surface: ToplevelSurface, seat: WlSeat, serial: Serial) {
        if self.lock_state.is_locked_or_locking() {
            return;
        }
        let Some(seat) = smithay::input::Seat::<Self>::from_resource(&seat) else {
            return;
        };
        let Some(pointer) = seat.get_pointer() else {
            return;
        };
        if !pointer.has_grab(serial) {
            return;
        }
        let Some(start_data) = pointer.grab_start_data() else {
            return;
        };
        let Some(window) = self
            .active_space()
            .elements()
            .find(|w| w.toplevel().is_some_and(|t| t == &surface))
            .cloned()
        else {
            return;
        };
        let Some(initial_window_location) = self.active_space().element_location(&window) else {
            return;
        };
        let grab = MoveSurfaceGrab {
            start_data,
            window,
            initial_window_location,
        };
        pointer.set_grab(self, grab, serial, Focus::Clear);
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        seat: WlSeat,
        serial: Serial,
        edges: xdg_toplevel::ResizeEdge,
    ) {
        if self.lock_state.is_locked_or_locking() {
            return;
        }
        let Some(seat) = smithay::input::Seat::<Self>::from_resource(&seat) else {
            return;
        };
        let Some(pointer) = seat.get_pointer() else {
            return;
        };
        if !pointer.has_grab(serial) {
            return;
        }
        let Some(start_data) = pointer.grab_start_data() else {
            return;
        };
        let Some(window) = self
            .active_space()
            .elements()
            .find(|w| w.toplevel().is_some_and(|t| t == &surface))
            .cloned()
        else {
            return;
        };
        let initial_rect = self
            .active_space()
            .element_geometry(&window)
            .unwrap_or_else(|| Rectangle::from_size((640, 480).into()));
        let grab = ResizeSurfaceGrab {
            start_data,
            window,
            edges,
            initial_rect,
        };
        pointer.set_grab(self, grab, serial, Focus::Clear);
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        surface.with_pending_state(|state| {
            state.geometry = positioner.get_geometry();
            state.positioner = positioner;
        });
        surface.send_repositioned(token);
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        self.unregister_surface(surface.wl_surface());
    }
}

delegate_xdg_shell!(MavericksState);

/// Dispatches initial configures and popup positioning on `wl_surface::commit`.
pub fn handle_commit(state: &mut MavericksState, surface: &WlSurface) {
    for space in &state.spaces {
        if let Some(window) = space
            .elements()
            .find(|w| w.wl_surface().as_deref() == Some(surface))
            .cloned()
        {
            let initial_configure_sent = with_states(surface, |states| {
                states
                    .data_map
                    .get::<XdgToplevelSurfaceData>()
                    .is_some_and(|data| data.lock().unwrap().initial_configure_sent)
            });
            if !initial_configure_sent && let Some(toplevel) = window.toplevel() {
                toplevel.send_configure();
            }
            window.on_commit();
            return;
        }
    }

    if let Some(popup) = state.popup_manager.find_popup(surface)
        && let PopupKind::Xdg(ref xdg_popup) = popup
        && !xdg_popup.is_initial_configure_sent()
    {
        let root = find_popup_root_surface(&popup).ok();
        let offset = root
            .and_then(|r| {
                state
                    .active_space()
                    .elements()
                    .find(|w| w.wl_surface().as_deref() == Some(&r))
                    .and_then(|w| state.active_space().element_location(w))
            })
            .unwrap_or_default();
        let _ = get_popup_toplevel_coords(&popup);
        let _ = offset;
        let _ = xdg_popup.send_configure();
    }
}

struct MoveSurfaceGrab {
    start_data: PointerGrabStartData<MavericksState>,
    window: Window,
    initial_window_location: Point<i32, Logical>,
}

impl PointerGrab<MavericksState> for MoveSurfaceGrab {
    fn motion(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        handle.motion(data, None, event);
        let delta = (event.location - self.start_data.location).to_i32_round::<i32>();
        let candidate = (
            self.initial_window_location.x + delta.x,
            self.initial_window_location.y + delta.y,
        );
        let win_size = self.window.geometry().size;
        let clamped = data
            .floating_policy
            .clamp_position(candidate, (win_size.w, win_size.h));
        data.active_space_mut()
            .map_element(self.window.clone(), clamped, true);
    }

    fn relative_motion(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &RelativeMotionEvent,
    ) {
        handle.relative_motion(data, focus, event);
    }

    fn button(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &ButtonEvent,
    ) {
        handle.button(data, event);
        if handle.current_pressed().is_empty() {
            handle.unset_grab(self, data, event.serial, event.time, true);
        }
    }

    fn axis(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        details: AxisFrame,
    ) {
        handle.axis(data, details);
    }

    fn frame(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
    ) {
        handle.frame(data);
    }

    fn gesture_swipe_begin(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &GestureSwipeBeginEvent,
    ) {
        handle.gesture_swipe_begin(data, event);
    }

    fn gesture_swipe_update(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &GestureSwipeUpdateEvent,
    ) {
        handle.gesture_swipe_update(data, event);
    }

    fn gesture_swipe_end(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &GestureSwipeEndEvent,
    ) {
        handle.gesture_swipe_end(data, event);
    }

    fn gesture_pinch_begin(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &GesturePinchBeginEvent,
    ) {
        handle.gesture_pinch_begin(data, event);
    }

    fn gesture_pinch_update(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &GesturePinchUpdateEvent,
    ) {
        handle.gesture_pinch_update(data, event);
    }

    fn gesture_pinch_end(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &GesturePinchEndEvent,
    ) {
        handle.gesture_pinch_end(data, event);
    }

    fn gesture_hold_begin(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &GestureHoldBeginEvent,
    ) {
        handle.gesture_hold_begin(data, event);
    }

    fn gesture_hold_end(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &GestureHoldEndEvent,
    ) {
        handle.gesture_hold_end(data, event);
    }

    fn start_data(&self) -> &PointerGrabStartData<MavericksState> {
        &self.start_data
    }

    fn unset(&mut self, _data: &mut MavericksState) {}
}

struct ResizeSurfaceGrab {
    start_data: PointerGrabStartData<MavericksState>,
    window: Window,
    edges: xdg_toplevel::ResizeEdge,
    initial_rect: Rectangle<i32, Logical>,
}

impl PointerGrab<MavericksState> for ResizeSurfaceGrab {
    fn motion(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        handle.motion(data, None, event);
        let delta = (event.location - self.start_data.location).to_i32_round::<i32>();

        let mut new_w = self.initial_rect.size.w;
        let mut new_h = self.initial_rect.size.h;
        if matches!(
            self.edges,
            xdg_toplevel::ResizeEdge::Right
                | xdg_toplevel::ResizeEdge::TopRight
                | xdg_toplevel::ResizeEdge::BottomRight
        ) {
            new_w += delta.x;
        }
        if matches!(
            self.edges,
            xdg_toplevel::ResizeEdge::Left
                | xdg_toplevel::ResizeEdge::TopLeft
                | xdg_toplevel::ResizeEdge::BottomLeft
        ) {
            new_w -= delta.x;
        }
        if matches!(
            self.edges,
            xdg_toplevel::ResizeEdge::Bottom
                | xdg_toplevel::ResizeEdge::BottomLeft
                | xdg_toplevel::ResizeEdge::BottomRight
        ) {
            new_h += delta.y;
        }
        if matches!(
            self.edges,
            xdg_toplevel::ResizeEdge::Top
                | xdg_toplevel::ResizeEdge::TopLeft
                | xdg_toplevel::ResizeEdge::TopRight
        ) {
            new_h -= delta.y;
        }

        let (clamped_w, clamped_h) = data.floating_policy.clamp_size((new_w, new_h));
        if let Some(toplevel) = self.window.toplevel() {
            toplevel.with_pending_state(|state| {
                state.size = Some((clamped_w, clamped_h).into());
            });
            toplevel.send_pending_configure();
        }
    }

    fn relative_motion(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &RelativeMotionEvent,
    ) {
        handle.relative_motion(data, focus, event);
    }

    fn button(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &ButtonEvent,
    ) {
        handle.button(data, event);
        if handle.current_pressed().is_empty() {
            handle.unset_grab(self, data, event.serial, event.time, true);
        }
    }

    fn axis(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        details: AxisFrame,
    ) {
        handle.axis(data, details);
    }

    fn frame(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
    ) {
        handle.frame(data);
    }

    fn gesture_swipe_begin(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &GestureSwipeBeginEvent,
    ) {
        handle.gesture_swipe_begin(data, event);
    }

    fn gesture_swipe_update(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &GestureSwipeUpdateEvent,
    ) {
        handle.gesture_swipe_update(data, event);
    }

    fn gesture_swipe_end(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &GestureSwipeEndEvent,
    ) {
        handle.gesture_swipe_end(data, event);
    }

    fn gesture_pinch_begin(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &GesturePinchBeginEvent,
    ) {
        handle.gesture_pinch_begin(data, event);
    }

    fn gesture_pinch_update(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &GesturePinchUpdateEvent,
    ) {
        handle.gesture_pinch_update(data, event);
    }

    fn gesture_pinch_end(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &GesturePinchEndEvent,
    ) {
        handle.gesture_pinch_end(data, event);
    }

    fn gesture_hold_begin(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &GestureHoldBeginEvent,
    ) {
        handle.gesture_hold_begin(data, event);
    }

    fn gesture_hold_end(
        &mut self,
        data: &mut MavericksState,
        handle: &mut PointerInnerHandle<'_, MavericksState>,
        event: &GestureHoldEndEvent,
    ) {
        handle.gesture_hold_end(data, event);
    }

    fn start_data(&self) -> &PointerGrabStartData<MavericksState> {
        &self.start_data
    }

    fn unset(&mut self, _data: &mut MavericksState) {}
}

use smithay::backend::input::{
    AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputEvent, KeyState,
    KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent,
};
use smithay::backend::winit::WinitInput;
use smithay::input::keyboard::{FilterResult, Keysym};
use smithay::input::pointer::{AxisFrame, ButtonEvent, MotionEvent};
use smithay::utils::{Point, SERIAL_COUNTER};

use crate::state::MavericksState;

/// Compositor actions triggered by unlocked keyboard shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WmAction {
    SwitchWorkspace(usize),
    CloseFocused,
    QuitCompositor,
}

/// Processes normalized `winit` input events into the Smithay seat and WM policy.
pub fn handle_winit_input(state: &mut MavericksState, event: InputEvent<WinitInput>) {
    match event {
        InputEvent::Keyboard { event } => handle_keyboard_event(state, event),
        InputEvent::PointerMotionAbsolute { event } => handle_pointer_motion_absolute(state, event),
        InputEvent::PointerButton { event } => handle_pointer_button(state, event),
        InputEvent::PointerAxis { event } => handle_pointer_axis(state, event),
        _ => {}
    }
}

fn handle_keyboard_event<E: KeyboardKeyEvent<WinitInput>>(state: &mut MavericksState, event: E) {
    let serial = SERIAL_COUNTER.next_serial();
    let time = Event::time_msec(&event);
    let keycode = event.key_code();
    let key_state = event.state();

    let keyboard = state.keyboard.clone();
    let action = keyboard.input::<WmAction, _>(
        state,
        keycode,
        key_state,
        serial,
        time,
        |data, modifiers, handle| {
            // Security invariant: never allow WM shortcuts while ext-session-lock-v1 is active.
            if data.lock_state.is_locked_or_locking() || key_state != KeyState::Pressed {
                return FilterResult::Forward;
            }

            let sym = handle.modified_sym();
            if modifiers.logo {
                match sym {
                    Keysym::_1 => return FilterResult::Intercept(WmAction::SwitchWorkspace(0)),
                    Keysym::_2 => return FilterResult::Intercept(WmAction::SwitchWorkspace(1)),
                    Keysym::_3 => return FilterResult::Intercept(WmAction::SwitchWorkspace(2)),
                    Keysym::_4 => return FilterResult::Intercept(WmAction::SwitchWorkspace(3)),
                    Keysym::q | Keysym::Q => {
                        return FilterResult::Intercept(WmAction::CloseFocused);
                    }
                    Keysym::Escape => return FilterResult::Intercept(WmAction::QuitCompositor),
                    _ => {}
                }
            } else if modifiers.alt && sym == Keysym::F4 {
                return FilterResult::Intercept(WmAction::CloseFocused);
            }

            FilterResult::Forward
        },
    );

    if let Some(action) = action {
        match action {
            WmAction::SwitchWorkspace(index) => state.switch_workspace(index),
            WmAction::CloseFocused => state.close_focused_window(),
            WmAction::QuitCompositor => state.should_exit = true,
        }
    }
}

fn handle_pointer_motion_absolute<E: AbsolutePositionEvent<WinitInput>>(
    state: &mut MavericksState,
    event: E,
) {
    let output_size = state.output_size;
    let pos: Point<f64, _> = event.position_transformed(output_size);
    state.pointer_location = pos;

    let serial = SERIAL_COUNTER.next_serial();
    let time = Event::time_msec(&event);
    let under = state
        .surface_under(pos)
        .map(|(surface, loc)| (surface, loc.to_f64()));

    let pointer = state.pointer.clone();
    pointer.motion(
        state,
        under,
        &MotionEvent {
            location: pos,
            serial,
            time,
        },
    );
    pointer.frame(state);
}

fn handle_pointer_button<E: PointerButtonEvent<WinitInput>>(state: &mut MavericksState, event: E) {
    let serial = SERIAL_COUNTER.next_serial();
    let time = Event::time_msec(&event);
    let button = event.button_code();
    let button_state = event.state();

    if button_state == ButtonState::Pressed && !state.pointer.is_grabbed() {
        let pos = state.pointer_location;
        state.focus_surface_at(pos, serial);
    }

    let pointer = state.pointer.clone();
    pointer.button(
        state,
        &ButtonEvent {
            button,
            state: button_state,
            serial,
            time,
        },
    );
    pointer.frame(state);
}

fn handle_pointer_axis<E: PointerAxisEvent<WinitInput>>(state: &mut MavericksState, event: E) {
    let time = Event::time_msec(&event);
    let source = event.source();

    let horizontal_amount = event.amount(Axis::Horizontal).unwrap_or_else(|| {
        event
            .amount_v120(Axis::Horizontal)
            .map(|v| v * 15.0 / 120.0)
            .unwrap_or(0.0)
    });
    let vertical_amount = event.amount(Axis::Vertical).unwrap_or_else(|| {
        event
            .amount_v120(Axis::Vertical)
            .map(|v| v * 15.0 / 120.0)
            .unwrap_or(0.0)
    });

    let mut frame = AxisFrame::new(time).source(source);
    if horizontal_amount != 0.0 {
        frame = frame.value(Axis::Horizontal, horizontal_amount);
        if source == AxisSource::Wheel
            && let Some(discrete) = event.amount_v120(Axis::Horizontal)
        {
            frame = frame.v120(Axis::Horizontal, discrete as i32);
        }
    }
    if vertical_amount != 0.0 {
        frame = frame.value(Axis::Vertical, vertical_amount);
        if source == AxisSource::Wheel
            && let Some(discrete) = event.amount_v120(Axis::Vertical)
        {
            frame = frame.v120(Axis::Vertical, discrete as i32);
        }
    }

    let pointer = state.pointer.clone();
    pointer.axis(state, frame);
    pointer.frame(state);
}

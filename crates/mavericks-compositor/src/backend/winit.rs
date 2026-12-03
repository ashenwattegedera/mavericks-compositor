use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::Duration;

use mavericks_ipc::session::HandoffMetrics;
use mavericks_wm::OptionABackdrop;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::element::surface::{
    WaylandSurfaceRenderElement, render_elements_from_surface_tree,
};
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::winit::{self, WinitEvent};
use smithay::desktop::layer_map_for_output;
use smithay::desktop::space::render_output;
use smithay::desktop::utils::send_frames_surface_tree;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{EventLoop, Interest, Mode, PostAction};
use smithay::reexports::wayland_server::Display;
use smithay::utils::{Rectangle, Scale, Size};
use smithay::wayland::socket::ListeningSocketSource;
use tracing::{error, info, warn};

use crate::backend::drm_spike::{probe_drm, record_handoff_metrics};
use crate::input::handle_winit_input;
use crate::state::{ClientState, MavericksState};

/// Runtime configuration for the nested `winit` compositor session.
#[derive(Debug, Clone)]
pub struct WinitRunConfig {
    pub backdrop: OptionABackdrop,
    pub greeter_mode: bool,
    pub startup_cmd: Option<String>,
    pub record_handoff_spike: Option<PathBuf>,
    pub exit_after_first_frame: bool,
}

/// Runs the nested `winit` + GLES Mavericks compositor loop until closed.
pub fn run_nested_winit(config: WinitRunConfig) -> Result<(), Box<dyn std::error::Error>> {
    let mut event_loop: EventLoop<'static, MavericksState> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();

    let display: Display<MavericksState> = Display::new()?;
    let mut display_handle = display.handle();

    let listening_socket = ListeningSocketSource::new_auto()?;
    let socket_name = listening_socket
        .socket_name()
        .to_string_lossy()
        .into_owned();

    let title = if config.greeter_mode {
        format!("Mavericks Greeter Compositor ({socket_name})")
    } else {
        format!("Mavericks Compositor ({socket_name})")
    };

    let window_attrs = smithay::reexports::winit::window::Window::default_attributes()
        .with_inner_size(smithay::reexports::winit::dpi::LogicalSize::new(
            1280.0, 800.0,
        ))
        .with_title(title)
        .with_visible(true);

    let (mut backend, winit_loop) = winit::init_from_attributes::<GlesRenderer>(window_attrs)?;
    let initial_size: Size<i32, _> = backend
        .window_size()
        .to_f64()
        .to_logical(1.0)
        .to_i32_round::<i32>();

    let mut state = MavericksState::new(
        &display,
        socket_name.clone(),
        config.backdrop,
        config.greeter_mode,
        initial_size,
    );

    // SAFETY: Running on the main compositor thread before spawning child processes.
    unsafe {
        std::env::set_var("WAYLAND_DISPLAY", &socket_name);
    }
    info!(
        WAYLAND_DISPLAY = %socket_name,
        greeter_mode = config.greeter_mode,
        loaded_handoff = state.backdrop.loaded_from_handoff,
        wallpaper_id = %state.backdrop.wallpaper_id,
        "mavericks-compositor listening on nested Wayland socket"
    );

    loop_handle.insert_source(listening_socket, move |client_stream, _, state| {
        if let Err(err) = state
            .display_handle
            .insert_client(client_stream, Arc::new(ClientState::default()))
        {
            warn!(?err, "failed to insert Wayland client");
        }
    })?;

    loop_handle.insert_source(
        Generic::new(display, Interest::READ, Mode::Level),
        |_, display, state| {
            // SAFETY: We do not drop `display` while this calloop source is registered.
            unsafe {
                display.get_mut().dispatch_clients(state)?;
            }
            Ok(PostAction::Continue)
        },
    )?;

    let mut startup_child: Option<Child> = config
        .startup_cmd
        .as_deref()
        .and_then(|cmd| spawn_startup_command(cmd, &socket_name));

    let mut damage_tracker = OutputDamageTracker::from_output(&state.output);

    loop_handle.insert_source(winit_loop, move |event, _, state| match event {
        WinitEvent::Resized { size, scale_factor } => {
            state.reconfigure_output(size.w, size.h, scale_factor);
        }
        WinitEvent::Input(input_event) => {
            handle_winit_input(state, input_event);
        }
        WinitEvent::CloseRequested => {
            state.should_exit = true;
        }
        WinitEvent::Redraw | WinitEvent::Focus(_) => {}
    })?;

    while !state.should_exit {
        event_loop.dispatch(Some(Duration::from_millis(16)), &mut state)?;

        state.lock_state.refresh_liveness();
        let had_first_frame = state.first_frame_submitted.is_some();
        render_nested_frame(&mut backend, &mut damage_tracker, &mut state);

        if !had_first_frame && let Some(first_frame_at) = state.first_frame_submitted {
            if let Some(ref metrics_target) = config.record_handoff_spike {
                let probe = probe_drm();
                let elapsed_ms =
                    u64::try_from(first_frame_at.duration_since(state.start_time).as_millis())
                        .unwrap_or(u64::MAX);
                let metrics = HandoffMetrics {
                    auth_to_first_frame_ms: elapsed_ms,
                    blank_duration_ms: 0,
                    modeset_flash_observed: false,
                    input_routed_ok: true,
                    gpu_driver: probe.primary_driver,
                    notes: format!(
                        "nested winit frame-1 (greeter_mode={}, wallpaper_id={}, loaded_from_handoff={})",
                        state.greeter_mode,
                        state.backdrop.wallpaper_id,
                        state.backdrop.loaded_from_handoff
                    ),
                };
                match record_handoff_metrics(metrics_target, &metrics) {
                    Ok(written_path) => {
                        info!(
                            path = %written_path.display(),
                            auth_to_first_frame_ms = metrics.auth_to_first_frame_ms,
                            gpu_driver = %metrics.gpu_driver,
                            "recorded Option A handoff spike metrics"
                        );
                    }
                    Err(err) => {
                        warn!(?err, "failed to record Option A handoff spike metrics");
                    }
                }
            }

            if config.exit_after_first_frame {
                info!("exiting immediately after frame 1 as requested");
                state.should_exit = true;
            }
        }

        if let Err(err) = display_handle.flush_clients() {
            warn!(?err, "failed to flush Wayland clients");
        }
    }

    if let Some(mut child) = startup_child.take() {
        let _ = child.kill();
        let _ = child.wait();
    }

    Ok(())
}

fn render_nested_frame(
    backend: &mut winit::WinitGraphicsBackend<GlesRenderer>,
    damage_tracker: &mut OutputDamageTracker,
    state: &mut MavericksState,
) {
    let size = backend.window_size();
    let damage_full = Rectangle::from_size(size);
    let clear_color = state.backdrop.background_rgba;

    let render_damage = match backend.bind() {
        Ok((renderer, mut framebuffer)) => {
            let result = if state.lock_state.is_locked_or_locking() {
                let lock_elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                    if let Some(lock_surface) = state.lock_state.surface() {
                        render_elements_from_surface_tree(
                            renderer,
                            lock_surface.wl_surface(),
                            (0, 0),
                            Scale::from(state.output_scale),
                            1.0,
                            Kind::Unspecified,
                        )
                    } else {
                        Vec::new()
                    };
                damage_tracker.render_output(
                    renderer,
                    &mut framebuffer,
                    0,
                    &lock_elements,
                    clear_color,
                )
            } else {
                let space = state.active_space();
                render_output::<GlesRenderer, WaylandSurfaceRenderElement<GlesRenderer>, _, _>(
                    &state.output,
                    renderer,
                    &mut framebuffer,
                    1.0,
                    0,
                    [space],
                    &[],
                    damage_tracker,
                    clear_color,
                )
            };

            match result {
                Ok(res) => res.damage.map(|d| d.to_vec()),
                Err(err) => {
                    warn!(?err, "render_output failed");
                    Some(vec![damage_full])
                }
            }
        }
        Err(err) => {
            error!(?err, "failed to bind winit GLES surface");
            return;
        }
    };

    if let Err(err) = backend.submit(render_damage.as_deref()) {
        warn!(?err, "failed to submit winit frame");
        return;
    }

    state.mark_frame_submitted();
    send_output_frames(state);
}

fn send_output_frames(state: &MavericksState) {
    let elapsed = state.start_time.elapsed();
    let throttle = Some(Duration::ZERO);
    let output = &state.output;

    if state.lock_state.is_locked_or_locking() {
        if let Some(lock_surface) = state.lock_state.surface() {
            send_frames_surface_tree(
                lock_surface.wl_surface(),
                output,
                elapsed,
                throttle,
                |_, _| Some(output.clone()),
            );
        }
        return;
    }

    for window in state.active_space().elements() {
        window.send_frame(output, elapsed, throttle, |_, _| Some(output.clone()));
    }
    let layer_map = layer_map_for_output(output);
    for layer in layer_map.layers() {
        layer.send_frame(output, elapsed, throttle, |_, _| Some(output.clone()));
    }
}

fn spawn_startup_command(cmd: &str, socket_name: &str) -> Option<Child> {
    info!(command = %cmd, WAYLAND_DISPLAY = %socket_name, "spawning startup client");
    match Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .env("WAYLAND_DISPLAY", socket_name)
        .env("GDK_BACKEND", "wayland")
        .spawn()
    {
        Ok(child) => Some(child),
        Err(err) => {
            warn!(?err, command = %cmd, "failed to spawn startup command");
            None
        }
    }
}

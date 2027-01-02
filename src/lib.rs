//! WASM boundary and module declarations for Galacto.

use wasm_bindgen::prelude::*;

mod app;
pub mod arrangement;
mod audio;
mod auto_replay;
mod camera;
mod controller;
mod core_signals;
mod error;
mod export_wav;
mod graphics;
// Hosted input arrives through the controller API, not DOM event listeners.
#[cfg_attr(feature = "performance-host", allow(dead_code, unused_imports))]
mod input;
pub mod mastering;
pub mod music;
#[cfg(feature = "performance-host")]
mod performance;
mod postprocess;
pub mod scenarios;
pub mod simulation;
pub mod units;
mod utils;
mod visual_pulse;

use app::{max_speed_for_count, AppState, MAX_SPEED};
#[cfg(feature = "performance-host")]
use audio::AudioEngine;
use export_wav::MAX_RECORD_SEC;
use std::cell::RefCell;
use std::rc::Rc;
use utils::{console_log, set_panic_hook};
#[cfg(not(feature = "performance-host"))]
use wasm_bindgen_futures::spawn_local;

thread_local! {
    static APP_STATE: RefCell<Option<Rc<RefCell<AppState>>>> = const { RefCell::new(None) };
    #[cfg(not(feature = "performance-host"))]
    static RENDER_HALTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn is_render_halted() -> bool {
    #[cfg(not(feature = "performance-host"))]
    {
        RENDER_HALTED.get()
    }
    #[cfg(feature = "performance-host")]
    {
        false
    }
}

fn app_state_handle() -> Option<Rc<RefCell<AppState>>> {
    if is_render_halted() {
        return None;
    }
    APP_STATE.with(|cell| cell.borrow().clone())
}

fn with_app<R>(default: R, f: impl FnOnce(&AppState) -> R) -> R {
    let Some(app) = app_state_handle() else {
        return default;
    };
    let app = app.borrow();
    f(&app)
}

fn with_app_mut<R>(default: R, f: impl FnOnce(&mut AppState) -> R) -> R {
    let Some(app) = app_state_handle() else {
        return default;
    };
    let mut app = app.borrow_mut();
    f(&mut app)
}

#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
    set_panic_hook();
    console_log!("Starting Galaxy Simulation...");

    #[cfg(not(feature = "performance-host"))]
    spawn_local(async {
        if let Err(e) = run().await {
            console_log!("Error running application: {:?}", e);
            show_init_error(&e);
        }
    });

    Ok(())
}

#[cfg(not(feature = "performance-host"))]
fn show_init_error(err: &JsValue) {
    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    if let Some(el) = document
        .get_element_by_id("loading")
        .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let _ = el.style().set_property("display", "none");
    }
    if let Some(el) = document
        .get_element_by_id("error")
        .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let _ = el.style().set_property("display", "block");
    }
    if let Some(details) = document.get_element_by_id("error-details") {
        let msg = err.as_string().unwrap_or_else(|| format!("{err:?}"));
        details.set_text_content(Some(&format!("Error: {msg}")));
    }
}

#[wasm_bindgen]
pub fn set_speed(speed: f32) {
    let speed = speed.clamp(0.0, MAX_SPEED);
    with_app_mut((), |app| {
        app.speed = speed.min(max_speed_for_count(app.particle_count));
    });
}

#[wasm_bindgen]
pub fn max_speed_for_particle_count(count: u32) -> f32 {
    max_speed_for_count(count)
}

#[wasm_bindgen]
pub fn set_disk_temperature(temp: f32) {
    with_app_mut((), |app| app.set_temperature(temp));
}

#[wasm_bindgen]
pub fn stage_gas_fraction(fraction: f32) {
    with_app_mut((), |app| app.stage_gas_fraction(fraction));
}

#[wasm_bindgen]
pub fn set_gas_fraction(fraction: f32) {
    with_app_mut((), |app| app.set_gas_fraction(fraction));
}

#[wasm_bindgen]
pub fn stage_bulge_fraction(fraction: f32) {
    with_app_mut((), |app| app.stage_bulge_fraction(fraction));
}

#[wasm_bindgen]
pub fn set_bulge_fraction(fraction: f32) {
    with_app_mut((), |app| app.set_bulge_fraction(fraction));
}

#[wasm_bindgen]
pub fn set_scenario(id: u32) {
    with_app_mut((), |app| app.set_scenario(id));
}

#[wasm_bindgen]
pub fn restart() {
    with_app_mut((), AppState::restart);
}

#[wasm_bindgen]
pub fn stage_particle_count(count: u32) {
    with_app_mut((), |app| app.stage_count_for_audio(count));
}

#[wasm_bindgen]
pub fn set_particle_count(count: u32) {
    with_app_mut((), |app| app.set_count(count));
}

#[wasm_bindgen]
pub fn set_gravity(gravity: f32) {
    let gravity = gravity.clamp(0.0, 10.0);
    with_app_mut((), |app| app.set_gravity(gravity));
}

#[wasm_bindgen]
pub fn set_halo(halo_v0: f32) {
    let halo_v0 = halo_v0.clamp(0.0, 400.0);
    with_app_mut((), |app| app.set_halo(halo_v0));
}

#[wasm_bindgen]
pub fn set_halo_concentration(scale: f32) {
    let scale = scale.clamp(0.1, 5.0);
    with_app_mut((), |app| app.set_halo_concentration(scale));
}

#[wasm_bindgen]
pub fn set_halo_profile(id: u32) {
    with_app_mut((), |app| app.set_halo_profile(id));
}

#[wasm_bindgen]
pub fn set_halo_visible(visible: bool) {
    with_app_mut((), |app| app.set_halo_visible(visible));
}

#[wasm_bindgen]
pub fn set_autopilot(on: bool) {
    with_app_mut((), |app| app.set_autopilot(on));
}

#[wasm_bindgen]
pub fn set_autopilot_speed(speed: f32) {
    with_app_mut((), |app| app.set_autopilot_speed(speed));
}

/// Enable or disable unattended auto-replay demo mode (fades and re-seeds
/// before the disk heats indefinitely).
#[wasm_bindgen]
pub fn set_auto_replay(on: bool) {
    with_app_mut((), |app| app.set_auto_replay(on));
}

#[wasm_bindgen]
pub fn rotation_curve(samples: u32) -> Vec<f32> {
    let n = samples.max(2);
    with_app(Vec::new(), |app| {
        let r_max = 260.0_f32;
        let mut out = Vec::with_capacity(n as usize * 5);
        for i in 0..n {
            let r = 1.0 + (r_max - 1.0) * (i as f32 / (n - 1) as f32);
            let [vb, vd, vh] = scenarios::rotation_components(
                r,
                app.gravity,
                app.halo_v0,
                app.halo_rc_scale,
                app.bulge_frac,
                app.halo_kind,
            );
            let vt = (vb * vb + vd * vd + vh * vh).sqrt();
            out.push(r * units::KPC_PER_UNIT);
            out.push(vb * units::KMS_PER_UNIT);
            out.push(vd * units::KMS_PER_UNIT);
            out.push(vh * units::KMS_PER_UNIT);
            out.push(vt * units::KMS_PER_UNIT);
        }
        out
    })
}

#[wasm_bindgen]
pub fn myr_per_unit_time() -> f32 {
    units::MYR_PER_UNIT
}

#[wasm_bindgen]
pub fn elapsed_myr() -> f32 {
    with_app(0.0, |app| app.sim_time * units::MYR_PER_UNIT)
}

#[wasm_bindgen]
pub fn set_sound_enabled(on: bool) {
    with_app_mut((), |app| app.set_sound(on));
}

#[wasm_bindgen]
pub fn resume_audio() {
    with_app((), AppState::resume_audio);
}

#[wasm_bindgen]
pub fn audio_running() -> bool {
    with_app(false, AppState::audio_running)
}

#[wasm_bindgen]
pub fn set_volume(volume: f32) {
    with_app_mut((), |app| app.set_volume(volume));
}

#[wasm_bindgen]
pub fn set_muted(muted: bool) {
    with_app_mut((), |app| app.set_muted(muted));
}

#[wasm_bindgen]
pub fn set_particle_size(size: f32) {
    let size = size.clamp(0.002, 0.06);
    with_app_mut((), |app| app.set_particle_size(size));
}

#[wasm_bindgen]
pub fn set_glow(glow: f32) {
    with_app_mut((), |app| app.set_glow(glow));
}

#[wasm_bindgen]
pub async fn generate_piece(
    duration_secs: f32,
    seed: u32,
    target_lufs: f32,
) -> Result<JsValue, JsValue> {
    let duration = (duration_secs as f64).clamp(20.0, MAX_RECORD_SEC);
    let scenario = with_app(None, |app| Some(app.scenario));
    let Some(scenario) = scenario else {
        return Err(JsValue::from_str("Audio is not ready yet."));
    };
    export_wav::generate_piece_wav(scenario, duration, seed, target_lufs).await
}

#[wasm_bindgen]
pub fn start_arrangement(duration_secs: f32, seed: u32) {
    let duration = (duration_secs as f64).clamp(20.0, MAX_RECORD_SEC);
    with_app_mut((), |app| app.start_arrangement(duration, seed));
}

#[wasm_bindgen]
pub fn stop_arrangement() {
    with_app_mut((), AppState::stop_arrangement);
}

#[wasm_bindgen]
pub fn arrangement_active() -> bool {
    with_app(false, |app| app.arrangement.is_some())
}

#[wasm_bindgen]
pub fn is_ready() -> bool {
    with_app(false, |_| true)
}

#[wasm_bindgen]
pub fn fps() -> f32 {
    with_app(0.0, |app| app.fps_ema)
}

#[cfg(not(feature = "performance-host"))]
fn canvas_physical_size(
    window: &web_sys::Window,
    canvas: &web_sys::HtmlCanvasElement,
) -> (u32, u32) {
    let dpr = window.device_pixel_ratio().max(1.0);
    let css_w = canvas.client_width();
    let css_h = canvas.client_height();
    let w = if css_w > 0 {
        (css_w as f64 * dpr).round() as u32
    } else {
        1024
    };
    let h = if css_h > 0 {
        (css_h as f64 * dpr).round() as u32
    } else {
        768
    };
    (w.max(1), h.max(1))
}

#[cfg(not(feature = "performance-host"))]
async fn run() -> Result<(), JsValue> {
    let window = web_sys::window().ok_or_else(|| JsValue::from_str("no window object"))?;
    let document = window
        .document()
        .ok_or_else(|| JsValue::from_str("no document object"))?;

    let canvas = document
        .get_element_by_id("gpu-canvas")
        .ok_or_else(|| JsValue::from_str("canvas element #gpu-canvas not found"))?
        .dyn_into::<web_sys::HtmlCanvasElement>()?;

    canvas.style().set_property("width", "100vw")?;
    canvas.style().set_property("height", "100vh")?;
    let (width, height) = canvas_physical_size(&window, &canvas);
    canvas.set_width(width);
    canvas.set_height(height);

    let app_state = AppState::new(canvas.clone()).await?;
    app_state
        .graphics
        .device
        .set_device_lost_callback(|reason, _| {
            if reason != wgpu::DeviceLostReason::Destroyed {
                if let (Some(window), Ok(event)) = (
                    web_sys::window(),
                    web_sys::Event::new("galacto-device-lost"),
                ) {
                    let _ = window.dispatch_event(&event);
                }
            }
        });
    app_state
        .graphics
        .device
        .on_uncaptured_error(std::sync::Arc::new(|err| {
            let fatal = matches!(err, wgpu::Error::OutOfMemory { .. });
            console_log!("WebGPU uncaptured error: {err}");
            if fatal {
                if let (Some(window), Ok(event)) = (
                    web_sys::window(),
                    web_sys::Event::new("galacto-device-lost"),
                ) {
                    let _ = window.dispatch_event(&event);
                }
            }
        }));
    let app_state_rc = Rc::new(RefCell::new(app_state));
    app_state_rc
        .borrow_mut()
        .input_handler
        .setup_event_listeners(canvas.clone())?;

    APP_STATE.with(|cell| {
        *cell.borrow_mut() = Some(app_state_rc.clone());
    });

    {
        let resize_canvas = canvas;
        let resize_window = window.clone();
        let closure = Closure::wrap(Box::new(move |_event: web_sys::Event| {
            let (w, h) = canvas_physical_size(&resize_window, &resize_canvas);
            resize_canvas.set_width(w);
            resize_canvas.set_height(h);
            with_app_mut((), |app| app.resize(w, h));
        }) as Box<dyn FnMut(web_sys::Event)>);
        window.add_event_listener_with_callback("resize", closure.as_ref().unchecked_ref())?;
        closure.forget();
    }

    window.dispatch_event(&web_sys::Event::new("galacto-render-ready")?)?;
    Ok(())
}

#[cfg(not(feature = "performance-host"))]
#[wasm_bindgen]
pub fn halt_rendering() {
    RENDER_HALTED.set(true);
}

#[cfg(not(feature = "performance-host"))]
#[wasm_bindgen]
pub fn animation_frame(time: f32) -> Result<(), JsValue> {
    with_app_mut(Ok(()), |app| {
        app.update(time);
        app.update_audio();
        app.render()
    })
}

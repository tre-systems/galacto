//! `AppState` composition root: frame loop (`update` → `update_audio` → `render`),
//! audio-state assembly, and count-aware substep scheduling.

mod controls;

use crate::audio::AudioEngine;
use crate::auto_replay::AutoReplay;
use crate::camera::Camera;
use crate::core_signals::{ease_slew, CoreSignals};
use crate::graphics::Graphics;
use crate::input::InputHandler;
use crate::postprocess::{self, PostProcess};
use crate::scenarios::{self, Scenario};
use crate::simulation::{self, HaloKind, Simulation};
use crate::utils::console_log;
use crate::visual_pulse::{PostMod, VisualPulse};
use crate::{arrangement, music};
use wasm_bindgen::JsValue;

/// Cap on simulation substeps run in a single default-count frame. Matches
/// `MAX_SPEED` at 60 fps so a slow frame cannot snowball into a multi-second
/// GPU watchdog stall.
const MAX_SUBSTEPS: u32 = 8;
/// Maximum speed multiplier the UI may request.
pub(crate) const MAX_SPEED: f32 = 8.0;

/// Page slider ranges used to normalise values for the soundscape (kept in sync
/// with `static/index.html`).
const UI_MIN_SPEED: f32 = 0.25;
pub(super) const UI_MIN_GRAVITY: f32 = 0.25;
pub(super) const UI_MAX_GRAVITY: f32 = 4.0;
pub(super) const UI_MAX_HALO_V0: f32 = simulation::HALO_V0 * 2.0;
const UI_MAX_GAS_FRACTION: f32 = 0.5;
const UI_MAX_BULGE_FRAC: f32 = 0.6;
const UI_MIN_DISK_TEMP: f32 = 0.5;
const UI_MAX_DISK_TEMP: f32 = 3.0;
pub(super) const UI_MIN_HALO_RC_SCALE: f32 = 0.4;
pub(super) const UI_MAX_HALO_RC_SCALE: f32 = 2.5;
pub(super) const UI_MIN_PARTICLE_SIZE: f32 = 0.006;
pub(super) const UI_MAX_PARTICLE_SIZE: f32 = 0.026;

/// Clamp for a single frame's elapsed time before it feeds the accumulator.
const MAX_FRAME_DT: f32 = 0.25;

/// Count-aware per-frame step cap (gravity cost scales as N²).
fn substep_cap_for_count(count: u32) -> u32 {
    let count = simulation::clamp_particle_count(count).max(1) as f32;
    let ratio = simulation::NUM_PARTICLES as f32 / count;
    ((MAX_SUBSTEPS as f32 * ratio * ratio).floor() as u32).clamp(1, MAX_SUBSTEPS)
}

/// UI-visible speed ceiling matching the scheduler cap.
pub(crate) fn max_speed_for_count(count: u32) -> f32 {
    (substep_cap_for_count(count) as f32).clamp(1.0, MAX_SPEED)
}

fn norm_range(value: f32, min: f32, max: f32) -> f32 {
    ((value - min) / (max - min)).clamp(0.0, 1.0)
}

pub struct AppState {
    pub(crate) graphics: Graphics,
    pub(super) simulation: Simulation,
    pub(crate) camera: Camera,
    pub(crate) input_handler: InputHandler,
    postprocess: PostProcess,
    pub(crate) paused: bool,
    pub(crate) last_time: f32,
    pub(crate) accumulator: f32,
    steps_this_frame: u32,
    pub(crate) sim_time: f32,
    pub(super) frame_dt: f32,
    pub(crate) fps_ema: f32,
    pub(crate) speed: f32,
    pub(crate) scenario: Scenario,
    pub(crate) disk_temp: f32,
    pub(crate) gas_fraction: f32,
    pub(crate) bulge_frac: f32,
    pub(crate) particle_count: u32,
    pub(super) audio_particle_count: u32,
    pub(crate) halo_kind: HaloKind,
    pub(super) halo_visible: bool,
    pub(crate) gravity: f32,
    pub(crate) halo_v0: f32,
    pub(crate) halo_rc_scale: f32,
    pub(crate) particle_size: f32,
    pub(crate) glow_extent: f32,
    pub(crate) audio: Option<AudioEngine>,
    pub(crate) sound_volume: f32,
    pub(crate) sound_muted: bool,
    prev_rotation: (f32, f32),
    motion: f32,
    camera_pan_s: f32,
    pub(crate) autopilot: bool,
    autopilot_t: f32,
    pub(crate) autopilot_speed: f32,
    pub(crate) arrangement: Option<arrangement::Arrangement>,
    pub(super) arrangement_t: f64,
    pub(super) core_signals: CoreSignals,
    visual_pulse: VisualPulse,
    post_mod: PostMod,
    pub(super) auto_replay: AutoReplay,
    pub(super) replay_fade: f32,
}

impl AppState {
    pub async fn new(canvas: web_sys::HtmlCanvasElement) -> Result<Self, JsValue> {
        console_log!("Initializing Galaxy Simulation...");

        let graphics = Graphics::new(canvas)
            .await
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        let postprocess = PostProcess::new(&graphics.device, graphics.config.format, graphics.size);
        let simulation = Simulation::new(&graphics.device, postprocess::HDR_FORMAT);
        let mut camera = Camera::new();
        camera.set_aspect_ratio(graphics.size.0 as f32 / graphics.size.1 as f32);
        let input_handler = InputHandler::new();

        Ok(Self {
            graphics,
            simulation,
            camera,
            input_handler,
            postprocess,
            paused: false,
            last_time: 0.0,
            accumulator: 0.0,
            steps_this_frame: 0,
            sim_time: 0.0,
            frame_dt: simulation::FIXED_DT,
            fps_ema: 60.0,
            speed: 1.0,
            scenario: Scenario::GrandDesign,
            disk_temp: scenarios::DEFAULT_TEMP,
            gas_fraction: scenarios::DEFAULT_GAS_FRACTION,
            bulge_frac: scenarios::DEFAULT_BULGE_FRAC,
            particle_count: simulation::NUM_PARTICLES,
            audio_particle_count: simulation::NUM_PARTICLES,
            halo_kind: HaloKind::Logarithmic,
            halo_visible: false,
            gravity: simulation::G,
            halo_v0: simulation::HALO_V0,
            halo_rc_scale: 1.0,
            particle_size: simulation::DEFAULT_PARTICLE_SIZE,
            glow_extent: 0.4,
            audio: None,
            sound_volume: 0.10,
            sound_muted: false,
            prev_rotation: (0.0, 0.0),
            motion: 0.0,
            camera_pan_s: 0.0,
            autopilot: true,
            autopilot_t: 0.0,
            autopilot_speed: 0.4,
            arrangement: None,
            arrangement_t: 0.0,
            core_signals: CoreSignals::default(),
            visual_pulse: VisualPulse::default(),
            post_mod: PostMod::default(),
            auto_replay: AutoReplay::default(),
            replay_fade: 1.0,
        })
    }

    pub fn update(&mut self, current_time: f32) {
        let frame_dt = if self.last_time > 0.0 {
            (current_time - self.last_time) / 1000.0
        } else {
            simulation::FIXED_DT
        };
        self.last_time = current_time;
        self.frame_dt = frame_dt.clamp(0.0, MAX_FRAME_DT);
        if frame_dt > 1e-4 {
            let inst = (1.0 / frame_dt).clamp(0.0, 240.0);
            self.fps_ema += 0.1 * (inst - self.fps_ema);
        }

        self.input_handler.update_camera(&mut self.camera);

        if self.arrangement.is_some() {
            self.advance_arrangement();
        } else if self.autopilot {
            self.autopilot_t += self.frame_dt * self.autopilot_speed;
            self.camera
                .autopilot_step(self.frame_dt, self.autopilot_t, self.autopilot_speed);
        }

        if self.input_handler.pause_toggled() {
            self.paused = !self.paused;
            console_log!(
                "Simulation {}",
                if self.paused { "paused" } else { "resumed" }
            );
        }

        let replay = self.auto_replay.tick(
            self.frame_dt,
            self.sim_time,
            self.paused,
            self.arrangement.is_some(),
        );
        self.replay_fade = replay.fade_gain;
        if replay.reseed {
            self.reseed();
        }

        if self.paused {
            self.steps_this_frame = 0;
            self.accumulator = 0.0;
            return;
        }
        self.accumulator += self.frame_dt * self.speed;
        let mut steps = (self.accumulator / simulation::FIXED_DT) as u32;
        let step_cap = substep_cap_for_count(self.particle_count);
        if steps > step_cap {
            steps = step_cap;
            self.accumulator = 0.0;
        } else {
            self.accumulator -= steps as f32 * simulation::FIXED_DT;
        }
        self.steps_this_frame = steps;
        self.sim_time += steps as f32 * simulation::FIXED_DT;
    }

    pub fn render(&mut self) -> Result<(), JsValue> {
        let frame = match self.graphics.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.graphics.reconfigure();
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err(JsValue::from_str("surface validation error"));
            }
        };

        // Submit each all-pairs simulation step in its own command buffer so
        // multi-step frames never pile into one monolithic GPU submission.
        for _ in 0..self.steps_this_frame {
            let mut step_encoder =
                self.graphics
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("Simulation Step Encoder"),
                    });
            self.simulation.compute_pass(&mut step_encoder);
            self.graphics
                .queue
                .submit(std::iter::once(step_encoder.finish()));
        }

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder =
            self.graphics
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("Render Encoder"),
                });

        let did_reduce = if self
            .audio
            .as_ref()
            .is_some_and(AudioEngine::wants_core_stats)
            && !self.paused
        {
            self.simulation.record_core_reduction(&mut encoder)
        } else {
            false
        };

        let size_scale = (simulation::NUM_PARTICLES as f32 / self.particle_count.max(1) as f32)
            .sqrt()
            .clamp(0.3, 1.0);
        self.simulation.update_camera(
            &self.graphics.queue,
            &self.camera,
            self.scenario,
            self.particle_size * size_scale,
            self.glow_extent,
        );
        if self.halo_visible {
            let (right, up) = self.camera.billboard_basis();
            let radius = match self.halo_kind {
                HaloKind::Logarithmic => simulation::HALO_RC,
                HaloKind::Nfw => simulation::NFW_RS,
            } * 3.5
                * self.halo_rc_scale;
            self.simulation.update_halo_view(
                &self.graphics.queue,
                right,
                up,
                radius,
                [0.55, 0.30, 1.0],
                0.6,
            );
        }
        {
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Particle Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: self.postprocess.scene_view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if self.halo_visible {
                self.simulation.render_halo(&mut render_pass);
            }
            self.simulation.render_pass(&mut render_pass);
        }

        let exposure =
            postprocess::DEFAULT_EXPOSURE * self.post_mod.exposure_mul * self.replay_fade;
        let bloom_strength = postprocess::DEFAULT_BLOOM_STRENGTH * self.post_mod.bloom_mul;
        self.postprocess
            .set_params(&self.graphics.queue, exposure, bloom_strength);
        self.postprocess.run(&mut encoder, &view);

        self.graphics
            .queue
            .submit(std::iter::once(encoder.finish()));
        frame.present();

        if did_reduce {
            self.simulation.map_core_readback();
        }
        Ok(())
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if !self.graphics.resize(width, height) {
            return;
        }
        let size = self.graphics.size;
        self.postprocess.resize(&self.graphics.device, size);
        self.camera.set_aspect_ratio(size.0 as f32 / size.1 as f32);
    }

    fn galaxy_state(&mut self) -> music::GalaxyState {
        let (lo, hi) = (0.001_f32.ln(), 5.0_f32.ln());
        let zoom = ((self.camera.scale.ln() - lo) / (hi - lo)).clamp(0.0, 1.0);

        let (rx, ry) = (self.camera.rotation_x, self.camera.rotation_y);
        let delta =
            ((rx - self.prev_rotation.0).powi(2) + (ry - self.prev_rotation.1).powi(2)).sqrt();
        self.prev_rotation = (rx, ry);
        let raw_motion = (delta / 0.06).clamp(0.0, 1.0);
        self.motion = self.motion * 0.85 + raw_motion * 0.15;
        self.camera_pan_s = ease_slew(self.camera_pan_s, ry.sin(), self.frame_dt, 0.3, 2.5);

        let core = self
            .core_signals
            .update(self.simulation.core_stats(), self.frame_dt);

        music::GalaxyState {
            scenario: self.scenario,
            zoom,
            motion: self.motion,
            speed: norm_range(self.speed, UI_MIN_SPEED, MAX_SPEED),
            intensity: (self.steps_this_frame as f32 / 8.0).clamp(0.0, 1.0),
            gravity: norm_range(self.gravity, UI_MIN_GRAVITY, UI_MAX_GRAVITY),
            halo: (self.halo_v0 / UI_MAX_HALO_V0).clamp(0.0, 1.0),
            glow: self.glow_extent.clamp(0.0, 1.0),
            star_size: norm_range(
                self.particle_size,
                UI_MIN_PARTICLE_SIZE,
                UI_MAX_PARTICLE_SIZE,
            ),
            core_mass: core.mass,
            core_flux: core.flux,
            core_activity: core.activity,
            core_spin: core.spin,
            gas: (self.gas_fraction / UI_MAX_GAS_FRACTION).clamp(0.0, 1.0),
            bulge: (self.bulge_frac / UI_MAX_BULGE_FRAC).clamp(0.0, 1.0),
            richness: (self.audio_particle_count as f32 / simulation::MAX_PARTICLES as f32)
                .clamp(0.0, 1.0),
            stability: norm_range(self.disk_temp, UI_MIN_DISK_TEMP, UI_MAX_DISK_TEMP),
            halo_size: norm_range(
                self.halo_rc_scale,
                UI_MIN_HALO_RC_SCALE,
                UI_MAX_HALO_RC_SCALE,
            ),
            camera_pan: self.camera_pan_s,
            coherence: core.coherence,
            paused: self.paused,
        }
    }

    pub fn update_audio(&mut self) {
        let (onset, pad_energy) = if self.audio.is_some() {
            let state = self.galaxy_state();
            if let Some(audio) = &mut self.audio {
                audio.update(&state);
                audio.take_visual_pulse()
            } else {
                (0.0, 0.0)
            }
        } else {
            (0.0, 0.0)
        };
        self.post_mod = self.visual_pulse.step(self.frame_dt, onset, pad_energy);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substep_and_speed_caps_scale_with_body_count() {
        assert_eq!(
            substep_cap_for_count(simulation::NUM_PARTICLES),
            MAX_SUBSTEPS
        );
        assert_eq!(max_speed_for_count(simulation::NUM_PARTICLES), MAX_SPEED);
        assert_eq!(substep_cap_for_count(simulation::NUM_PARTICLES * 2), 2);
        assert_eq!(max_speed_for_count(simulation::NUM_PARTICLES * 2), 2.0);
        assert_eq!(substep_cap_for_count(simulation::MAX_PARTICLES), 1);
        assert_eq!(max_speed_for_count(simulation::MAX_PARTICLES), 1.0);
    }
}

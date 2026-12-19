//! Live/staged simulation controls, arrangement playback, and audio setters on [`AppState`].

use super::{
    max_speed_for_count, AppState, UI_MAX_GRAVITY, UI_MAX_HALO_RC_SCALE, UI_MAX_HALO_V0,
    UI_MAX_PARTICLE_SIZE, UI_MIN_GRAVITY, UI_MIN_HALO_RC_SCALE, UI_MIN_PARTICLE_SIZE,
};
use crate::arrangement;
use crate::audio::AudioEngine;
use crate::scenarios::Scenario;
use crate::simulation::{self, HaloKind, Reseed};
use crate::utils::console_log;

/// Composed-piece simulation speed and disk parameters.
const FLYBY_SIM_SPEED: f32 = 0.18;
const COMPOSED_DISK_TEMP: f32 = 1.0;
const COMPOSED_GAS_FRACTION: f32 = 0.45;

impl AppState {
    pub fn set_temperature(&mut self, temp: f32) {
        self.disk_temp = temp;
    }

    pub fn stage_gas_fraction(&mut self, fraction: f32) {
        self.gas_fraction = fraction.clamp(0.0, 1.0);
    }

    pub fn set_gas_fraction(&mut self, fraction: f32) {
        self.stage_gas_fraction(fraction);
        self.reseed();
    }

    pub fn stage_bulge_fraction(&mut self, fraction: f32) {
        self.bulge_frac = fraction.clamp(0.0, 0.8);
    }

    pub fn set_bulge_fraction(&mut self, fraction: f32) {
        self.stage_bulge_fraction(fraction);
        self.reseed();
    }

    pub fn set_scenario(&mut self, id: u32) {
        self.scenario = Scenario::from_id(id);
        self.reseed();
    }

    pub fn restart(&mut self) {
        self.reseed();
    }

    pub(super) fn reseed(&mut self) {
        self.sim_time = 0.0;
        self.core_signals.reset();
        self.auto_replay.reset_cycle();
        self.simulation.reseed(
            &self.graphics.queue,
            Reseed {
                scenario: self.scenario,
                temp: self.disk_temp,
                gas_fraction: self.gas_fraction,
                bulge_frac: self.bulge_frac,
                count: self.particle_count,
                gravity: self.gravity,
                halo_v0: self.halo_v0,
                halo_rc_scale: self.halo_rc_scale,
                halo_kind: self.halo_kind,
                duration_secs: self
                    .arrangement
                    .as_ref()
                    .map_or(600.0, |a| a.duration as f32),
            },
        );
    }

    pub fn stage_count_for_audio(&mut self, count: u32) {
        self.audio_particle_count = simulation::clamp_particle_count(count);
    }

    pub fn set_count(&mut self, count: u32) {
        self.particle_count = simulation::clamp_particle_count(count);
        self.audio_particle_count = self.particle_count;
        self.speed = self.speed.min(max_speed_for_count(self.particle_count));
        self.reseed();
    }

    pub fn set_gravity(&mut self, gravity: f32) {
        self.gravity = gravity;
        self.push_physics();
    }

    pub fn set_halo(&mut self, halo_v0: f32) {
        self.halo_v0 = halo_v0;
        self.push_physics();
    }

    pub fn set_halo_concentration(&mut self, scale: f32) {
        self.halo_rc_scale = scale.clamp(0.1, 5.0);
        self.push_physics();
    }

    fn push_physics(&self) {
        self.simulation.set_physics(
            &self.graphics.queue,
            self.scenario.softening(),
            self.gravity,
            self.halo_v0,
            self.halo_rc_scale,
            self.halo_kind,
        );
    }

    pub fn set_halo_profile(&mut self, id: u32) {
        self.halo_kind = HaloKind::from_id(id);
        self.reseed();
    }

    pub fn set_halo_visible(&mut self, visible: bool) {
        self.halo_visible = visible;
    }

    pub fn set_particle_size(&mut self, size: f32) {
        self.particle_size = size;
    }

    pub fn set_glow(&mut self, glow: f32) {
        self.glow_extent = glow.clamp(0.0, 1.0);
    }

    pub fn set_autopilot(&mut self, on: bool) {
        self.autopilot = on;
    }

    pub fn set_autopilot_speed(&mut self, speed: f32) {
        self.autopilot_speed = speed.clamp(0.0, 4.0);
    }

    pub fn set_auto_replay(&mut self, on: bool) {
        self.auto_replay.set_enabled(on);
        if !on {
            self.replay_fade = 1.0;
        }
    }

    pub fn start_arrangement(&mut self, duration: f64, seed: u32) {
        self.autopilot = false;
        self.scenario = Scenario::GrandDesign;
        self.disk_temp = COMPOSED_DISK_TEMP;
        self.gas_fraction = COMPOSED_GAS_FRACTION;
        self.speed = FLYBY_SIM_SPEED;
        self.arrangement = Some(arrangement::Arrangement::new(duration, seed, self.scenario));
        self.arrangement_t = 0.0;
        self.reseed();
    }

    pub fn stop_arrangement(&mut self) {
        self.arrangement = None;
    }

    pub(super) fn advance_arrangement(&mut self) {
        let Some(arr) = self.arrangement else {
            return;
        };
        self.arrangement_t += self.frame_dt as f64;
        let pose = arr.camera(self.arrangement_t);
        self.camera.scale = pose.scale.clamp(0.001, 5.0);
        self.camera.rotation_x = pose.rot_x.clamp(-1.5, 1.5);
        self.camera.rotation_y = pose.rot_y;
        let p = arr.physics(self.arrangement_t);
        let denorm = |n: f32, lo: f32, hi: f32| lo + n.clamp(0.0, 1.0) * (hi - lo);
        self.gravity = denorm(p.gravity, UI_MIN_GRAVITY, UI_MAX_GRAVITY);
        self.halo_v0 = (p.halo.clamp(0.0, 1.0) * UI_MAX_HALO_V0).max(0.0);
        self.halo_rc_scale = denorm(p.halo_size, UI_MIN_HALO_RC_SCALE, UI_MAX_HALO_RC_SCALE);
        self.glow_extent = p.glow.clamp(0.0, 1.0);
        self.particle_size = denorm(p.star_size, UI_MIN_PARTICLE_SIZE, UI_MAX_PARTICLE_SIZE);
        self.push_physics();
        if self.arrangement_t >= arr.duration {
            self.arrangement = None;
        }
    }

    pub fn resume_audio(&self) {
        if let Some(audio) = &self.audio {
            audio.resume();
        }
    }

    pub fn audio_running(&self) -> bool {
        self.audio.as_ref().is_some_and(AudioEngine::is_running)
    }

    pub fn set_sound(&mut self, on: bool) {
        if on && self.audio.is_none() {
            self.audio = AudioEngine::new();
            match &mut self.audio {
                Some(audio) => {
                    audio.set_volume(self.sound_volume);
                    audio.set_muted(self.sound_muted);
                }
                None => {
                    console_log!("Audio unavailable in this browser/context.");
                }
            }
        }
        if let Some(audio) = &mut self.audio {
            audio.set_enabled(on);
        }
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.sound_volume = volume.clamp(0.0, 1.0);
        if let Some(audio) = &mut self.audio {
            audio.set_volume(self.sound_volume);
        }
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.sound_muted = muted;
        if let Some(audio) = &mut self.audio {
            audio.set_muted(muted);
        }
    }
}

//! Generative, visuals-driven music engine for the galaxy soundscape.
//!
//! Pure CPU logic with no web/audio dependencies, so it unit-tests natively
//! (like `scenarios`). It turns a per-frame [`GalaxyState`] — the camera,
//! live sim knobs, and the galaxy's own four-lane GPU core dynamics — into a
//! [`DroneTarget`], a [`TextureTarget`], and a stream of [`NoteEvent`]s.

mod harmony;
#[cfg(test)]
mod tests;

use crate::scenarios::Scenario;
use harmony::character;
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

pub use harmony::midi_to_hz;

/// Number of sustained drone-pad voices. `audio` keeps exactly this many
/// oscillators running and retunes them each frame from [`DroneTarget::freqs`].
pub const DRONE_VOICES: usize = 3;

/// The pad sits two octaves below the scenario's root — a deep, warm foundation.
const PAD_OCTAVE_DOWN: f32 = 24.0;

/// A soft oscillator shape (no harsh saws against the calm visuals).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waveform {
    Sine,
    Triangle,
}

/// One scheduled note. `audio` spins up a fresh oscillator + envelope + panner.
#[derive(Clone, Copy, Debug)]
pub struct NoteEvent {
    pub freq: f32,
    pub velocity: f32,
    pub duration: f32,
    pub waveform: Waveform,
    pub pan: f32,
}

/// The sustained pad's target state for a frame.
#[derive(Clone, Copy, Debug)]
pub struct DroneTarget {
    pub freqs: [f32; DRONE_VOICES],
    pub cutoff_hz: f32,
    pub gain: f32,
    pub detune_cents: f32,
    pub sub_gain: f32,
}

/// Ambient texture targets for a frame (starfield, shimmer, space buses, pan).
#[derive(Clone, Copy, Debug)]
pub struct TextureTarget {
    pub star_gain: f32,
    pub star_cutoff_hz: f32,
    pub shimmer_gain: f32,
    pub field_pan: f32,
    pub noise_gain: f32,
    pub reverb_wet: f32,
    pub delay_wet: f32,
    pub delay_feedback: f32,
    pub pad_resonance: f32,
}

/// Per-frame snapshot of the visuals, normalised for musical mapping.
#[derive(Clone, Copy, Debug)]
pub struct GalaxyState {
    pub scenario: Scenario,
    pub zoom: f32,
    pub motion: f32,
    pub speed: f32,
    pub intensity: f32,
    pub gravity: f32,
    pub halo: f32,
    pub glow: f32,
    pub star_size: f32,
    pub core_mass: f32,
    pub core_flux: f32,
    pub core_activity: f32,
    /// Net core z-axis angular momentum (-1 retrograde .. +1 prograde) from
    /// `reduce_core`'s fourth aggregate lane.
    pub core_spin: f32,
    pub gas: f32,
    pub bulge: f32,
    pub richness: f32,
    pub stability: f32,
    pub halo_size: f32,
    pub camera_pan: f32,
    pub coherence: f32,
    pub paused: bool,
}

/// Deterministic generative engine: slow scale-degree random walk + pad/texture mapping.
pub struct MusicEngine {
    rng: StdRng,
    step: u64,
    degree_walk: i32,
}

impl MusicEngine {
    pub fn new(seed: u64) -> Self {
        Self {
            rng: StdRng::seed_from_u64(seed),
            step: 0,
            degree_walk: 0,
        }
    }

    /// Compute the sustained pad's target for this frame.
    pub fn drone(&self, state: &GalaxyState) -> DroneTarget {
        let c = character(state.scenario);
        let inflow = (-state.core_flux).max(0.0);
        let bend = (state.gravity - 0.5) * 4.5 + (state.halo - 0.5) * 1.2 - 3.4 * state.core_flux;
        let mut freqs = [0.0_f32; DRONE_VOICES];
        for (f, interval) in freqs.iter_mut().zip(c.drone.iter()) {
            *f = midi_to_hz(c.root_midi - PAD_OCTAVE_DOWN + interval + bend);
        }

        let swirl = state.core_spin.abs().clamp(0.0, 1.0);
        let octaves = c.brightness
            + state.zoom
            + state.glow * 0.65
            + state.star_size * 0.22
            + state.gas * 0.50
            + state.core_activity * 0.65
            + (1.0 - state.stability) * 0.18
            + inflow * 0.45
            + swirl * 0.18;
        let cutoff_hz = (200.0 * 2.0_f32.powf(octaves)).clamp(150.0, 5000.0);

        let gain = if state.paused {
            0.12
        } else {
            (0.18
                + 0.17 * state.core_mass
                + 0.10 * state.halo
                + 0.14 * state.bulge
                + 0.05 * state.star_size)
                .clamp(0.0, 0.70)
        };

        let churn_detune = state.core_activity * (6.0 + 12.0 * (1.0 - state.coherence));
        let detune_cents = 3.0
            + churn_detune
            + 8.0 * state.motion
            + 13.0 * (1.0 - state.stability)
            + 4.0 * state.gas
            + 3.0 * state.glow;

        let sub_gain = if state.paused {
            0.05
        } else {
            (0.08
                + 0.11 * state.core_mass
                + 0.10 * state.halo
                + 0.10 * state.bulge
                + 0.04 * state.star_size)
                .clamp(0.0, 0.42)
        };

        DroneTarget {
            freqs,
            cutoff_hz,
            gain,
            detune_cents,
            sub_gain,
        }
    }

    /// Compute the ambient texture targets (starfield, shimmer, space buses, pan).
    pub fn texture(&self, state: &GalaxyState, lfo_a: f32, lfo_b: f32) -> TextureTarget {
        let inflow = (-state.core_flux).max(0.0);
        let swirl = state.core_spin.abs().clamp(0.0, 1.0);
        let silent = state.paused;

        let star_gain = if silent {
            0.0
        } else {
            (0.008
                + 0.07 * state.richness
                + 0.035 * state.glow
                + 0.025 * state.zoom
                + 0.02 * state.gas
                + 0.015 * lfo_a)
                .clamp(0.0, 0.14)
        };
        let star_cutoff_hz = (900.0
            * 2.0_f32.powf(0.8 * state.zoom + 0.5 * state.glow + 0.4 * state.gas))
        .clamp(550.0, 2200.0);

        let shimmer_gain = (0.015
            + 0.105 * state.glow
            + 0.045 * state.gas
            + 0.035 * state.zoom
            + 0.045 * inflow
            + 0.025 * swirl
            + 0.015 * lfo_b)
            .clamp(0.0, 0.17);

        let field_pan = (state.camera_pan * 0.6).clamp(-0.85, 0.85);

        let reverb_wet = (0.48
            + 0.26 * (1.0 - state.zoom)
            + 0.18 * state.core_activity
            + 0.18 * lfo_b
            + 0.06 * state.motion
            + 0.42 * state.halo_size
            + 0.10 * state.halo)
            .clamp(0.0, 1.45);
        let delay_wet =
            (0.15 + 0.22 * state.motion + 0.12 * state.speed + 0.07 * state.glow + 0.06 * lfo_a)
                .clamp(0.0, 0.62);
        let delay_feedback =
            (0.38 + 0.22 * state.motion + 0.08 * state.halo + 0.05 * state.speed + 0.07 * swirl)
                .clamp(0.0, 0.74);

        let noise_gain = (0.028
            + 0.04 * state.core_activity
            + 0.014 * lfo_b
            + 0.07 * state.gas
            + 0.024 * state.glow
            + 0.012 * state.star_size)
            .clamp(0.0, 0.16);

        let pad_resonance =
            (0.7 + 1.8 * lfo_a + 1.35 * inflow + 1.0 * (1.0 - state.stability) + 0.45 * state.gas)
                .clamp(0.7, 3.2);

        TextureTarget {
            star_gain,
            star_cutoff_hz,
            shimmer_gain,
            field_pan,
            noise_gain,
            reverb_wet,
            delay_wet,
            delay_feedback,
            pad_resonance,
        }
    }

    /// Seconds between note-grid steps (~50–85 steps/min — calm, never frantic).
    pub fn step_seconds(&self, state: &GalaxyState) -> f64 {
        (1.3 - 0.6 * state.speed.clamp(0.0, 1.0)).max(0.7) as f64
    }

    /// Generate at most one note or sparkle for the current grid step.
    pub fn generate_step(&mut self, state: &GalaxyState, out: &mut Vec<NoteEvent>) {
        self.step = self.step.wrapping_add(1);
        if state.paused {
            return;
        }
        let c = character(state.scenario);
        let energy = (0.04
            + 0.30 * state.core_activity
            + 0.12 * state.core_mass
            + 0.11 * state.richness
            + 0.08 * state.intensity
            + 0.05 * state.motion
            + 0.05 * state.gas
            + 0.04 * state.glow
            + 0.04 * (1.0 - state.stability)
            + 0.03 * state.halo)
            * c.activity;
        if self.rng.random_range(0.0_f32..1.0) >= energy.clamp(0.0, 0.58) {
            return;
        }

        let len = c.scale.len() as i32;
        self.degree_walk += self.rng.random_range(-2..3);
        self.degree_walk = self.degree_walk.clamp(-3 * len, 3 * len);
        let within = self.degree_walk.rem_euclid(len) as usize;
        let octave = self.degree_walk.div_euclid(len);

        let register =
            (24.0 * state.zoom - 8.0 + 4.0 * state.glow + 3.0 * state.star_size).round() as i32;
        let mut midi = (c.root_midi + (c.scale[within] + 12 * octave + register) as f32)
            .clamp(c.root_midi - 18.0, c.root_midi + 42.0);

        let mut velocity = (0.12
            + 0.38 * state.core_activity
            + 0.16 * state.core_mass
            + 0.09 * state.glow
            + 0.07 * state.gas
            + 0.05 * state.halo
            + 0.12 * self.rng.random_range(0.0_f32..1.0))
        .clamp(0.05, 0.85);
        let mut duration = 2.6 + 3.2 * (1.0 - state.speed) + self.rng.random_range(0.0_f32..1.6);
        let mut pan = (self.rng.random_range(-1.0_f32..1.0) * (0.35 + 0.5 * state.motion)
            + 0.15 * state.core_spin.clamp(-1.0, 1.0))
        .clamp(-0.9, 0.9);
        let waveform = if self.step.is_multiple_of(4) {
            Waveform::Triangle
        } else {
            Waveform::Sine
        };

        let sparkle =
            (0.04 + 0.24 * state.glow + 0.16 * state.gas + 0.07 * state.star_size).clamp(0.0, 0.48);
        if self.rng.random_range(0.0_f32..1.0) < sparkle {
            midi = (midi + 12.0).min(c.root_midi + 48.0);
            velocity *= 0.55;
            duration *= 0.65;
            pan = -pan;
        }

        out.push(NoteEvent {
            freq: midi_to_hz(midi),
            velocity,
            duration,
            waveform,
            pan,
        });
    }
}

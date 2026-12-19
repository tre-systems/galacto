//! Restrained audio-reactive bloom/exposure pulse — pure and native-testable.
//!
//! Strictly subordinate to the simulation: small luminous breath from pad energy
//! and soft note onsets, never flashing or altering geometry.

use crate::core_signals::ease_slew;

/// Multiplicative modulation applied to the post-processing composite uniform.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PostMod {
    pub exposure_mul: f32,
    pub bloom_mul: f32,
}

impl Default for PostMod {
    fn default() -> Self {
        Self {
            exposure_mul: 1.0,
            bloom_mul: 1.0,
        }
    }
}

/// Smoothed onset + pad-energy envelope producing a calm, bounded visual pulse.
#[derive(Default)]
pub struct VisualPulse {
    onset_target: f32,
    onset_env: f32,
    pad_env: f32,
}

impl VisualPulse {
    /// Advance envelopes by `dt` real seconds using the latest note-onset impulse
    /// (`0..1`) and active pad energy (`0..1`).
    pub fn step(&mut self, dt: f32, note_onset: f32, pad_energy: f32) -> PostMod {
        let dt = dt.clamp(0.0, 0.25);
        let onset_in = note_onset.clamp(0.0, 1.0);
        let pad_in = pad_energy.clamp(0.0, 1.0);

        // Soft decay on the onset target so even rapid note triggers swell calmly.
        let decay = (-dt / 1.4).exp();
        self.onset_target = (self.onset_target * decay).max(onset_in);

        let onset_tau = if self.onset_target > self.onset_env {
            0.18
        } else {
            0.9
        };
        self.onset_env = ease_slew(self.onset_env, self.onset_target, dt, onset_tau, 1.8);
        self.pad_env = ease_slew(self.pad_env, pad_in, dt, 0.65, 0.8);

        let exposure_mul = (1.0 + 0.045 * self.pad_env + 0.065 * self.onset_env).clamp(1.0, 1.12);
        let bloom_mul = (1.0 + 0.08 * self.pad_env + 0.14 * self.onset_env).clamp(1.0, 1.24);
        PostMod {
            exposure_mul,
            bloom_mul,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silent_input_stays_at_unity() {
        let mut pulse = VisualPulse::default();
        for _ in 0..60 {
            let m = pulse.step(1.0 / 60.0, 0.0, 0.0);
            assert_eq!(m.exposure_mul, 1.0);
            assert_eq!(m.bloom_mul, 1.0);
        }
    }

    #[test]
    fn extreme_audio_stays_subtle_and_bounded() {
        let mut pulse = VisualPulse::default();
        let mut peak_exp = 1.0_f32;
        let mut peak_bloom = 1.0_f32;
        for _ in 0..300 {
            let m = pulse.step(1.0 / 60.0, 1.0, 1.0);
            assert!((1.0..=1.12).contains(&m.exposure_mul));
            assert!((1.0..=1.24).contains(&m.bloom_mul));
            peak_exp = peak_exp.max(m.exposure_mul);
            peak_bloom = peak_bloom.max(m.bloom_mul);
        }
        assert!(peak_exp > 1.05, "pulse should produce a gentle lift");
        assert!(peak_bloom > 1.10, "bloom should softly swell");
    }

    #[test]
    fn onset_rises_gently_and_decays_cleanly() {
        let mut pulse = VisualPulse::default();
        let first = pulse.step(1.0 / 60.0, 0.9, 0.0);
        assert!(
            first.exposure_mul < 1.02,
            "single frame should not snap abruptly: {}",
            first.exposure_mul
        );
        for _ in 0..20 {
            pulse.step(1.0 / 60.0, 0.0, 0.0);
        }
        let peak = pulse.step(1.0 / 60.0, 0.0, 0.0);
        assert!(peak.bloom_mul > 1.01);
        for _ in 0..480 {
            pulse.step(1.0 / 60.0, 0.0, 0.0);
        }
        let settled = pulse.step(1.0 / 60.0, 0.0, 0.0);
        assert!(settled.exposure_mul < 1.002);
        assert!(settled.bloom_mul < 1.004);
    }
}

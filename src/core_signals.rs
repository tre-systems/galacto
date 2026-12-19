//! Pure, slew-limited core-dynamics signal conditioning derived from `reduce_core`.
//!
//! Keeps smoothing and normalisation native-testable and isolated from WebGPU/DOM.

use crate::simulation::{CoreStats, CORE_R};

/// Characteristic radial speed (sim units) normalizing core flux/activity to ~0..1.
const CORE_V_SCALE: f32 = 110.0;
/// Characteristic specific z-angular momentum (sim units²) normalizing core spin to -1..1.
const CORE_ANG_SCALE: f32 = CORE_R * CORE_V_SCALE * 0.7;

/// Frame-rate-independent eased follow with a hard slew cap: the value glides
/// toward `target` (exponential time-constant `tau`) at no more than `max_rate`/s.
pub fn ease_slew(current: f32, target: f32, dt: f32, tau: f32, max_rate: f32) -> f32 {
    let alpha = 1.0 - (-dt / tau.max(1e-3)).exp();
    let eased = current + (target - current) * alpha;
    let max_step = max_rate * dt;
    current + (eased - current).clamp(-max_step, max_step)
}

/// Smoothed, normalised core signals fed into `music::GalaxyState`.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct CoreReadings {
    pub mass: f32,
    pub flux: f32,
    pub activity: f32,
    pub coherence: f32,
    pub spin: f32,
}

/// Tracks adaptive baselines and slew-limited audio signals from `CoreStats`.
#[derive(Default)]
pub struct CoreSignals {
    initialized: bool,
    mass_ref: f32,
    mass_dev: f32,
    mass_s: f32,
    flux_s: f32,
    activity_s: f32,
    coherence_s: f32,
    spin_s: f32,
}

impl CoreSignals {
    /// Reset baselines on re-seed so a fresh scenario establishes a clean reference.
    pub fn reset(&mut self) {
        self.initialized = false;
    }

    pub fn update(&mut self, stats: CoreStats, dt: f32) -> CoreReadings {
        if !self.initialized {
            self.mass_ref = stats.mass;
            self.mass_dev = stats.mass.abs().max(1.0) * 0.1;
            self.initialized = true;
        }
        let ref_alpha = 1.0 - (-dt / 4.0).exp();
        self.mass_ref += (stats.mass - self.mass_ref) * ref_alpha;
        self.mass_dev += ((stats.mass - self.mass_ref).abs() - self.mass_dev) * ref_alpha;

        let concentration = (0.5
            + 0.5 * (stats.mass - self.mass_ref) / (3.0 * self.mass_dev + 1.0))
            .clamp(0.0, 1.0);
        let inv_mass = 1.0 / stats.mass.max(1.0);
        let flux = (stats.flux * inv_mass / CORE_V_SCALE).clamp(-1.0, 1.0);
        let activity = (stats.activity * inv_mass / CORE_V_SCALE).clamp(0.0, 1.0);
        let coherence = (stats.flux.abs() / stats.activity.max(1e-3)).clamp(0.0, 1.0);
        let spin = (stats.ang_mom * inv_mass / CORE_ANG_SCALE).clamp(-1.0, 1.0);

        // Glide with hard slew caps so sudden collision spikes ease in cinematically.
        self.mass_s = ease_slew(self.mass_s, concentration, dt, 0.7, 0.5);
        self.activity_s = ease_slew(self.activity_s, activity, dt, 0.7, 0.5);
        self.flux_s = ease_slew(self.flux_s, flux, dt, 0.9, 0.6);
        self.coherence_s = ease_slew(self.coherence_s, coherence, dt, 0.8, 0.6);
        self.spin_s = ease_slew(self.spin_s, spin, dt, 1.0, 0.45);

        CoreReadings {
            mass: self.mass_s,
            flux: self.flux_s,
            activity: self.activity_s,
            coherence: self.coherence_s,
            spin: self.spin_s,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ease_slew_caps_rate_of_change() {
        let next = ease_slew(0.0, 1.0, 0.1, 0.01, 0.5);
        assert!(next <= 0.05 + 1e-6, "step {next} exceeded max_rate * dt");
        assert!(next > 0.0);
    }

    #[test]
    fn core_signals_track_signed_spin_within_bounds() {
        let mut tracker = CoreSignals::default();
        let prograde = CoreStats {
            mass: 100.0,
            flux: -2000.0,
            activity: 4000.0,
            ang_mom: 100.0 * CORE_ANG_SCALE * 0.8,
        };
        let mut out = CoreReadings::default();
        for _ in 0..240 {
            out = tracker.update(prograde, 1.0 / 60.0);
        }
        assert!(out.spin > 0.5 && out.spin <= 1.0, "spin = {}", out.spin);
        assert!(out.flux < 0.0);
        assert!((0.0..=1.0).contains(&out.coherence));

        let retrograde = CoreStats {
            ang_mom: -100.0 * CORE_ANG_SCALE * 5.0,
            ..prograde
        };
        for _ in 0..600 {
            out = tracker.update(retrograde, 1.0 / 60.0);
        }
        assert!(out.spin < -0.5 && out.spin >= -1.0, "spin = {}", out.spin);
    }

    #[test]
    fn reset_reinitializes_mass_baseline() {
        let mut tracker = CoreSignals::default();
        let mut a = CoreReadings::default();
        for _ in 0..180 {
            a = tracker.update(
                CoreStats {
                    mass: 500.0,
                    ..Default::default()
                },
                1.0 / 60.0,
            );
        }
        assert!((a.mass - 0.5).abs() < 0.05, "expected ~0.5, got {}", a.mass);
        tracker.reset();
        // After reset, 5.0 becomes the fresh baseline (target 0.5), not a collapse
        // relative to 500.0 (which would drive concentration toward 0.0).
        let mut b = a;
        for _ in 0..180 {
            b = tracker.update(
                CoreStats {
                    mass: 5.0,
                    ..Default::default()
                },
                1.0 / 60.0,
            );
        }
        assert!((b.mass - 0.5).abs() < 0.05, "expected ~0.5, got {}", b.mass);
    }
}

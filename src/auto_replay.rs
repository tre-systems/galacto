//! Auto-replay demo mode state machine for unattended displays.
//!
//! When enabled, smoothly fades exposure down before a galaxy disk heats and fades
//! indefinitely, triggers a single clean re-seed at black, and fades back in.

/// Simulated time (sim units; ~3 Gyr at default calibration) before auto-replay
/// cycles back to fresh initial conditions.
pub const DEFAULT_REPLAY_SIM_TIME: f32 = 90.0;
/// Real seconds for the fade-out before re-seeding and fade-in afterward.
const FADE_SECS: f32 = 1.6;

fn smoother(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    (x * x * x * (x * (x * 6.0 - 15.0) + 10.0)).clamp(0.0, 1.0)
}

#[derive(Copy, Clone, Debug, PartialEq)]
enum Phase {
    Idle,
    FadingOut(f32),
    FadingIn(f32),
}

/// Pure result of stepping [`AutoReplay`] for one frame.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ReplayTick {
    pub reseed: bool,
    pub fade_gain: f32,
}

pub struct AutoReplay {
    enabled: bool,
    cycle_sim_time: f32,
    phase: Phase,
}

impl Default for AutoReplay {
    fn default() -> Self {
        Self {
            enabled: false,
            cycle_sim_time: DEFAULT_REPLAY_SIM_TIME,
            phase: Phase::Idle,
        }
    }
}

impl AutoReplay {
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.phase = Phase::Idle;
        }
    }

    #[cfg(test)]
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Reset the fade phase after a manual re-seed or scenario switch.
    pub fn reset_cycle(&mut self) {
        self.phase = match self.phase {
            Phase::FadingIn(t) => Phase::FadingIn(t),
            _ => Phase::Idle,
        };
    }

    /// Advance the auto-replay controller by `real_dt` seconds.
    pub fn tick(
        &mut self,
        real_dt: f32,
        sim_time: f32,
        paused: bool,
        arrangement_active: bool,
    ) -> ReplayTick {
        if !self.enabled || arrangement_active {
            self.phase = Phase::Idle;
            return ReplayTick {
                reseed: false,
                fade_gain: 1.0,
            };
        }

        let dt = real_dt.clamp(0.0, 0.25);
        match self.phase {
            Phase::Idle => {
                if !paused && sim_time >= self.cycle_sim_time {
                    self.phase = Phase::FadingOut(0.0);
                }
                ReplayTick {
                    reseed: false,
                    fade_gain: 1.0,
                }
            }
            Phase::FadingOut(elapsed) => {
                let next = elapsed + dt;
                if next >= FADE_SECS {
                    self.phase = Phase::FadingIn(0.0);
                    ReplayTick {
                        reseed: true,
                        fade_gain: 0.0,
                    }
                } else {
                    self.phase = Phase::FadingOut(next);
                    ReplayTick {
                        reseed: false,
                        fade_gain: 1.0 - smoother(next / FADE_SECS),
                    }
                }
            }
            Phase::FadingIn(elapsed) => {
                let next = elapsed + dt;
                if next >= FADE_SECS {
                    self.phase = Phase::Idle;
                    ReplayTick {
                        reseed: false,
                        fade_gain: 1.0,
                    }
                } else {
                    self.phase = Phase::FadingIn(next);
                    ReplayTick {
                        reseed: false,
                        fade_gain: smoother(next / FADE_SECS),
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_never_fades_or_reseeds() {
        let mut r = AutoReplay::default();
        for _ in 0..100 {
            let t = r.tick(0.1, 999.0, false, false);
            assert!(!t.reseed);
            assert_eq!(t.fade_gain, 1.0);
        }
    }

    #[test]
    fn enabled_cycles_smoothly_and_reseeds_once() {
        let mut r = AutoReplay::default();
        r.set_enabled(true);
        assert!(r.is_enabled());

        let mut reseed_count = 0;
        let mut saw_mid_fade = false;
        let mut sim_time = DEFAULT_REPLAY_SIM_TIME;
        for _ in 0..400 {
            let t = r.tick(0.02, sim_time, false, false);
            assert!((0.0..=1.0).contains(&t.fade_gain));
            if t.fade_gain > 0.1 && t.fade_gain < 0.9 {
                saw_mid_fade = true;
            }
            if t.reseed {
                reseed_count += 1;
                sim_time = 0.0;
                r.reset_cycle();
            }
        }
        assert_eq!(reseed_count, 1);
        assert!(saw_mid_fade);
        assert_eq!(r.tick(0.02, 1.0, false, false).fade_gain, 1.0);
    }

    #[test]
    fn arrangement_and_pause_suppress_replay() {
        let mut r = AutoReplay::default();
        r.set_enabled(true);
        assert!(!r.tick(0.1, 999.0, false, true).reseed);
        assert!(!r.tick(0.1, 999.0, true, false).reseed);
        assert_eq!(r.tick(0.1, 999.0, false, true).fade_gain, 1.0);
    }
}

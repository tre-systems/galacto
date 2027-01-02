//! Throttled async core-statistics readback bookkeeping and partial-sum helper.

use super::types::CoreStats;

/// Async-readback bookkeeping. `in_flight` is true while the staging buffer is
/// mapped, so we never copy into it or re-map until the previous read completes —
/// which naturally throttles readbacks to roughly the GPU round-trip rate.
/// Consecutive map failures back off exponentially so a stressed or dying GPU
/// is not hammered at 60 Hz.
#[derive(Default)]
pub(super) struct ReduceState {
    pub(super) in_flight: bool,
    pub(super) stats: CoreStats,
    #[cfg(any(target_arch = "wasm32", test))]
    consecutive_failures: u32,
    cooldown_frames: u32,
}

impl ReduceState {
    pub(super) fn should_record(&mut self) -> bool {
        if self.in_flight {
            return false;
        }
        if self.cooldown_frames > 0 {
            self.cooldown_frames -= 1;
            return false;
        }
        true
    }
}

#[cfg(any(target_arch = "wasm32", test))]
impl ReduceState {
    pub(super) fn begin(&mut self) -> bool {
        if self.in_flight {
            return false;
        }
        self.in_flight = true;
        true
    }

    pub(super) fn complete(&mut self, stats: Option<CoreStats>, unmap: impl FnOnce()) {
        // wgpu reserves its mapped range before the browser resolves mapAsync.
        // Even a rejected map must release that range before another attempt.
        unmap();
        if let Some(stats) = stats {
            self.stats = stats;
            self.consecutive_failures = 0;
            self.cooldown_frames = 0;
        } else {
            self.consecutive_failures = self.consecutive_failures.saturating_add(1);
            self.cooldown_frames = 1u32 << self.consecutive_failures.min(6);
        }
        self.in_flight = false;
    }
}

/// Sum the per-workgroup `vec4<f32>` partial sums produced by `reduce_core`.
#[cfg(any(target_arch = "wasm32", test))]
pub(super) fn sum_reduction_partials(data: &[u8]) -> CoreStats {
    let (mut mass, mut flux, mut activity, mut ang_mom) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
    for p in bytemuck::cast_slice::<u8, f32>(data).as_chunks::<4>().0 {
        mass += p[0];
        flux += p[1];
        activity += p[2];
        ang_mom += p[3];
    }
    CoreStats {
        mass,
        flux,
        activity,
        ang_mom,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_readback_unmaps_before_retry_and_preserves_stats() {
        let mut state = ReduceState {
            stats: CoreStats {
                mass: 42.0,
                flux: 3.0,
                activity: 2.0,
                ang_mom: 11.0,
            },
            ..Default::default()
        };
        let mapped = std::cell::Cell::new(false);
        for _ in 0..2 {
            assert!(state.begin());
            assert!(!state.begin(), "overlapping map must be skipped");
            assert!(!mapped.replace(true), "Buffer is already mapped");
            state.complete(None, || mapped.set(false));
            assert!(!state.in_flight);
            assert!(!mapped.get());
            assert_eq!(state.stats.mass, 42.0);
            assert_eq!(state.stats.flux, 3.0);
            assert_eq!(state.stats.activity, 2.0);
            assert_eq!(state.stats.ang_mom, 11.0);
        }
        assert!(state.begin());
        assert!(!mapped.replace(true));
        state.complete(
            Some(CoreStats {
                mass: 7.0,
                ..Default::default()
            }),
            || mapped.set(false),
        );
        assert_eq!(state.stats.mass, 7.0);
        assert!(!mapped.get());
        assert!(!state.in_flight);
    }

    #[test]
    fn cleanup_must_finish_before_readback_becomes_idle() {
        let mut state = ReduceState::default();
        assert!(state.begin());
        let cleanup = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            state.complete(None, || panic!("cleanup failed"));
        }));
        assert!(cleanup.is_err());
        assert!(state.in_flight);
        assert!(!state.begin());
    }

    #[test]
    fn sums_all_four_reduction_lanes() {
        let partials: [f32; 8] = [1.0, -2.0, 3.0, 4.0, 5.0, 6.0, 7.0, -1.5];
        let stats = sum_reduction_partials(bytemuck::cast_slice(&partials));
        assert_eq!(stats.mass, 6.0);
        assert_eq!(stats.flux, 4.0);
        assert_eq!(stats.activity, 10.0);
        assert_eq!(stats.ang_mom, 2.5);
    }

    #[test]
    fn rejected_readback_backs_off_and_resets_on_success() {
        let mut state = ReduceState::default();
        assert!(state.should_record());
        assert!(state.begin());
        assert!(!state.should_record());
        state.complete(None, || {});

        // First failure cools down for 2 frames before allowing a retry.
        assert!(!state.should_record());
        assert!(!state.should_record());
        assert!(state.should_record());

        // Second consecutive failure doubles cooldown to 4 frames.
        assert!(state.begin());
        state.complete(None, || {});
        for _ in 0..4 {
            assert!(!state.should_record());
        }
        assert!(state.should_record());

        // A successful readback clears the backoff immediately.
        assert!(state.begin());
        state.complete(Some(CoreStats::default()), || {});
        assert!(state.should_record());
    }
}

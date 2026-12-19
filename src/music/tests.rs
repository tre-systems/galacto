use super::*;

fn state(intensity: f32, motion: f32, paused: bool) -> GalaxyState {
    GalaxyState {
        scenario: Scenario::Spiral,
        zoom: 0.5,
        motion,
        speed: 0.5,
        intensity,
        gravity: 0.5,
        halo: 0.5,
        glow: 0.5,
        star_size: 0.5,
        core_mass: 0.5,
        core_flux: 0.0,
        core_activity: intensity,
        core_spin: 0.0,
        gas: 0.3,
        bulge: 0.2,
        richness: 0.3,
        stability: 0.5,
        halo_size: 0.2,
        camera_pan: 0.0,
        coherence: 0.5,
        paused,
    }
}

#[test]
fn midi_to_hz_anchors_and_octaves() {
    assert!((midi_to_hz(69.0) - 440.0).abs() < 1e-3);
    assert!((midi_to_hz(81.0) - 880.0).abs() < 1e-2);
    assert!((midi_to_hz(57.0) - 220.0).abs() < 1e-2);
}

#[test]
fn paused_emits_no_notes() {
    let mut eng = MusicEngine::new(1);
    let mut out = Vec::new();
    for _ in 0..200 {
        eng.generate_step(&state(1.0, 1.0, true), &mut out);
    }
    assert!(
        out.is_empty(),
        "a paused sim should be silent but for the drone"
    );
}

#[test]
fn busier_visuals_trigger_more_notes() {
    let count = |intensity, motion| {
        let mut eng = MusicEngine::new(7);
        let mut out = Vec::new();
        for _ in 0..500 {
            eng.generate_step(&state(intensity, motion, false), &mut out);
        }
        out.len()
    };
    assert!(count(1.0, 1.0) > count(0.0, 0.0));
}

#[test]
fn notes_are_well_formed() {
    let mut eng = MusicEngine::new(3);
    let mut out = Vec::new();
    for s in [Scenario::Spiral, Scenario::HeadOn, Scenario::Merger] {
        for _ in 0..400 {
            let mut gs = state(0.8, 0.6, false);
            gs.scenario = s;
            eng.generate_step(&gs, &mut out);
        }
    }
    assert!(!out.is_empty());
    for ev in &out {
        assert!(
            ev.freq.is_finite() && ev.freq > 0.0,
            "freq {} invalid",
            ev.freq
        );
        assert!(
            (0.0..=1.0).contains(&ev.velocity),
            "velocity {} out of range",
            ev.velocity
        );
        assert!(ev.duration > 0.0, "duration {} invalid", ev.duration);
        assert!(
            (-1.0..=1.0).contains(&ev.pan),
            "pan {} out of range",
            ev.pan
        );
    }
}

#[test]
fn each_grid_step_emits_at_most_one_note() {
    let mut eng = MusicEngine::new(11);
    let mut hot = state(1.0, 1.0, false);
    hot.scenario = Scenario::HeadOn;
    hot.speed = 1.0;
    hot.core_mass = 1.0;
    hot.richness = 1.0;
    hot.gas = 1.0;
    hot.glow = 1.0;
    hot.stability = 0.0;
    hot.halo = 1.0;
    hot.star_size = 1.0;

    for _ in 0..1_000 {
        let mut out = Vec::new();
        eng.generate_step(&hot, &mut out);
        assert!(
            out.len() <= 1,
            "a slow grid step should never stack multiple note events"
        );
    }
}

#[test]
fn drone_is_well_formed_for_every_scenario() {
    let eng = MusicEngine::new(0);
    for s in Scenario::ALL {
        let mut gs = state(0.5, 0.5, false);
        gs.scenario = s;
        let d = eng.drone(&gs);
        for f in d.freqs {
            assert!(f.is_finite() && f > 0.0, "drone freq {f} invalid for {s:?}");
        }
        assert!(
            (150.0..=8000.0).contains(&d.cutoff_hz),
            "cutoff out of range"
        );
        assert!(d.gain > 0.0 && d.gain <= 1.0);
    }
}

#[test]
fn collapse_lifts_the_pad_above_dispersal() {
    let eng = MusicEngine::new(0);
    let mut inflow = state(0.5, 0.0, false);
    inflow.core_flux = -1.0;
    let mut outflow = state(0.5, 0.0, false);
    outflow.core_flux = 1.0;
    assert!(
        eng.drone(&inflow).freqs[0] > eng.drone(&outflow).freqs[0],
        "a collapse should lift the pad into tension above a dispersal"
    );
}

#[test]
fn slider_extremes_move_drone_targets() {
    let eng = MusicEngine::new(0);
    let mut low = state(0.2, 0.0, false);
    low.zoom = 0.3;
    low.gravity = 0.0;
    low.halo = 0.0;
    low.glow = 0.0;
    low.star_size = 0.0;
    low.gas = 0.0;
    low.bulge = 0.0;
    low.stability = 1.0;

    let mut high = low;
    high.gravity = 1.0;
    high.halo = 1.0;
    high.glow = 1.0;
    high.star_size = 1.0;
    high.gas = 1.0;
    high.bulge = 1.0;
    high.stability = 0.0;

    let quiet = eng.drone(&low);
    let bright = eng.drone(&high);
    assert!(bright.freqs[0] > quiet.freqs[0] * 1.25);
    assert!(bright.cutoff_hz > quiet.cutoff_hz * 2.5);
    assert!(bright.gain > quiet.gain + 0.25);
    assert!(bright.detune_cents > quiet.detune_cents + 15.0);
}

#[test]
fn texture_is_well_formed_for_every_scenario() {
    let eng = MusicEngine::new(0);
    for s in Scenario::ALL {
        for &paused in &[false, true] {
            let mut gs = state(0.6, 0.4, paused);
            gs.scenario = s;
            for &(a, b) in &[(0.0, 0.0), (0.5, 0.5), (1.0, 1.0)] {
                let tx = eng.texture(&gs, a, b);
                for v in [
                    tx.star_gain,
                    tx.shimmer_gain,
                    tx.noise_gain,
                    tx.reverb_wet,
                    tx.delay_wet,
                    tx.delay_feedback,
                    tx.pad_resonance,
                    tx.star_cutoff_hz,
                ] {
                    assert!(v.is_finite() && v >= 0.0, "texture value {v} invalid");
                }
                assert!((-1.0..=1.0).contains(&tx.field_pan));
                assert!((500.0..=3000.0).contains(&tx.star_cutoff_hz));
            }
        }
    }
}

#[test]
fn texture_sliders_have_distinct_effects() {
    let eng = MusicEngine::new(0);
    let base = state(0.4, 0.2, false);
    let tx = |f: &dyn Fn(&mut GalaxyState)| {
        let mut gs = base;
        f(&mut gs);
        eng.texture(&gs, 0.5, 0.5)
    };
    let lo = eng.texture(&base, 0.5, 0.5);
    assert!(tx(&|g| g.richness = 1.0).star_gain > lo.star_gain + 0.04);
    assert!(tx(&|g| g.glow = 1.0).shimmer_gain > lo.shimmer_gain + 0.05);
    assert!(tx(&|g| g.halo_size = 1.0).reverb_wet > lo.reverb_wet + 0.2);
    assert!(tx(&|g| g.gas = 1.0).noise_gain > lo.noise_gain + 0.04);
}

#[test]
fn camera_orbit_pans_the_field() {
    let eng = MusicEngine::new(0);
    let mut left = state(0.4, 0.2, false);
    left.camera_pan = -1.0;
    let mut right = state(0.4, 0.2, false);
    right.camera_pan = 1.0;
    assert!(eng.texture(&left, 0.5, 0.5).field_pan < -0.3);
    assert!(eng.texture(&right, 0.5, 0.5).field_pan > 0.3);
}

#[test]
fn incoherent_churn_detunes_more_than_coherent() {
    let eng = MusicEngine::new(0);
    let mut chaos = state(0.9, 0.0, false);
    chaos.coherence = 0.05;
    let mut order = state(0.9, 0.0, false);
    order.coherence = 0.95;
    assert!(eng.drone(&chaos).detune_cents > eng.drone(&order).detune_cents + 6.0);
}

#[test]
fn sub_swells_with_central_mass_and_hushes_when_paused() {
    let eng = MusicEngine::new(0);
    let mut light = state(0.4, 0.0, false);
    light.core_mass = 0.0;
    light.halo = 0.0;
    light.bulge = 0.0;
    let mut heavy = light;
    heavy.core_mass = 1.0;
    heavy.bulge = 1.0;
    assert!(eng.drone(&heavy).sub_gain > eng.drone(&light).sub_gain + 0.1);
    let paused = state(1.0, 0.0, true);
    assert!(eng.drone(&paused).sub_gain > 0.0);
    assert_eq!(eng.texture(&paused, 0.5, 0.5).star_gain, 0.0);
}

#[test]
fn step_seconds_stays_in_a_calm_tempo_range() {
    let eng = MusicEngine::new(0);
    for speed in [0.0_f32, 0.5, 1.0] {
        let mut s = state(0.5, 0.0, false);
        s.speed = speed;
        let dt = eng.step_seconds(&s);
        assert!(
            (0.69..=1.31).contains(&dt),
            "step {dt} out of the calm range at speed {speed}"
        );
    }
}

#[test]
fn core_spin_subtly_shapes_swirl_texture_and_brightness() {
    let eng = MusicEngine::new(0);
    let mut calm = state(0.4, 0.0, false);
    calm.core_spin = 0.0;
    let mut spinning = calm;
    spinning.core_spin = 0.9;
    let mut retro = calm;
    retro.core_spin = -0.9;

    assert!(eng.drone(&spinning).cutoff_hz > eng.drone(&calm).cutoff_hz);
    assert!(
        eng.texture(&spinning, 0.5, 0.5).shimmer_gain > eng.texture(&calm, 0.5, 0.5).shimmer_gain
    );
    assert!(
        eng.texture(&spinning, 0.5, 0.5).delay_feedback
            > eng.texture(&calm, 0.5, 0.5).delay_feedback
    );
    assert!((eng.drone(&spinning).cutoff_hz - eng.drone(&retro).cutoff_hz).abs() < 1e-3);
}

#[test]
fn generation_is_deterministic_for_a_seed() {
    let run = || {
        let mut eng = MusicEngine::new(42);
        let mut out = Vec::new();
        for _ in 0..300 {
            eng.generate_step(&state(0.7, 0.3, false), &mut out);
        }
        out.iter().map(|e| e.freq).collect::<Vec<_>>()
    };
    assert_eq!(run(), run());
}

use super::disk::{circular_velocity, reference_galaxy_mass, DiskMass, DISK_RMAX, STAR_MASS};
use super::*;

#[test]
fn from_id_maps_known_ids_and_defaults() {
    assert_eq!(Scenario::from_id(0), Scenario::Spiral);
    assert_eq!(Scenario::from_id(1), Scenario::Merger);
    assert_eq!(Scenario::from_id(2), Scenario::HeadOn);
    assert_eq!(Scenario::from_id(3), Scenario::Retrograde);
    assert_eq!(Scenario::from_id(4), Scenario::MinorMerger);
    assert_eq!(Scenario::from_id(5), Scenario::Group);
    assert_eq!(Scenario::from_id(6), Scenario::GrandDesign);
    assert_eq!(Scenario::from_id(7), Scenario::Flyby);
    assert_eq!(Scenario::from_id(8), Scenario::RetrogradeFlyby);
    assert_eq!(Scenario::from_id(9), Scenario::PolarFlyby);
    assert_eq!(Scenario::from_id(10), Scenario::TwinFlyby);
    assert_eq!(Scenario::from_id(99), Scenario::Spiral);
}

#[test]
fn from_name_roundtrips_all_slugs() {
    for s in Scenario::ALL {
        assert_eq!(Scenario::from_name(s.slug()), Some(s));
    }
    assert_eq!(Scenario::from_name("m51"), Some(Scenario::GrandDesign));
    assert_eq!(Scenario::from_name("nonexistent"), None);
}

#[test]
fn merger_softens_more_than_spiral() {
    assert!(Scenario::Spiral.softening() > 0.0);
    assert!(Scenario::Merger.softening() > Scenario::Spiral.softening());
    for flyby in [
        Scenario::GrandDesign,
        Scenario::RetrogradeFlyby,
        Scenario::PolarFlyby,
        Scenario::TwinFlyby,
    ] {
        assert_eq!(flyby.softening(), Scenario::Spiral.softening());
        assert!(flyby.has_gas());
        assert!(flyby.uses_radius_color());
    }
    assert!(!Scenario::Merger.uses_radius_color());
}

#[test]
fn circular_velocity_is_positive_and_finite() {
    for halo in [HaloKind::Logarithmic, HaloKind::Nfw] {
        for r in [0.0, 1.0, 10.0, 35.0, 100.0, 170.0, 500.0] {
            let v = circular_velocity(r, DEFAULT_BULGE_FRAC, halo);
            assert!(v.is_finite(), "v({r}) for {halo:?} should be finite");
            assert!(v > 0.0, "v({r}) for {halo:?} should be positive");
        }
    }
}

fn assert_valid_bodies(particles: &[Particle]) {
    assert_eq!(particles.len(), NUM_PARTICLES as usize);
    for p in particles {
        assert!(p.pos_mass[3] > 0.0, "every body has positive mass");
        for c in p.pos_mass.iter().chain(p.vel.iter()) {
            assert!(c.is_finite(), "every component is finite");
        }
        let tint = p.vel[3];
        assert!((0.0..=1.0).contains(&tint), "tint {tint} is in [0, 1]");
    }
}

#[test]
fn spiral_seeds_valid_bodies() {
    assert_valid_bodies(&Scenario::Spiral.generate(
        NUM_PARTICLES,
        DEFAULT_TEMP,
        HaloKind::Logarithmic,
    ));
    assert_valid_bodies(&Scenario::Spiral.generate(NUM_PARTICLES, DEFAULT_TEMP, HaloKind::Nfw));
}

#[test]
fn all_scenarios_seed_valid_bodies() {
    for s in Scenario::ALL {
        for halo in [HaloKind::Logarithmic, HaloKind::Nfw] {
            assert_valid_bodies(&s.generate(NUM_PARTICLES, DEFAULT_TEMP, halo));
        }
    }
}

#[test]
fn every_scenario_seeds_the_requested_count() {
    for s in Scenario::ALL {
        for count in [256, 2048, NUM_PARTICLES, 32_768, NUM_PARTICLES * 10] {
            let bodies = s.generate(count, DEFAULT_TEMP, HaloKind::Logarithmic);
            assert_eq!(bodies.len(), count as usize, "{s:?} at count {count}");
        }
    }
}

#[test]
fn count_scales_per_body_mass_inversely() {
    let total = |count| {
        Scenario::Spiral
            .generate(count, DEFAULT_TEMP, HaloKind::Logarithmic)
            .iter()
            .map(|p| p.pos_mass[3] as f64)
            .sum::<f64>()
    };
    let (base, dense) = (total(NUM_PARTICLES), total(NUM_PARTICLES * 4));
    assert!(
        (dense - base).abs() / base < 0.001,
        "total mass should stay ~constant: {base} vs {dense}"
    );
}

#[test]
fn grand_design_main_disk_uses_its_allocated_mass() {
    let count = NUM_PARTICLES;
    let star_mass = STAR_MASS * NUM_PARTICLES as f32 / count as f32;
    let companion = count / 8;
    let main_mass = DiskMass::for_seeded_bodies(count - companion, star_mass);
    let ratio = main_mass.total / reference_galaxy_mass();
    assert!(
        (ratio - 0.875).abs() < 1e-6,
        "M51 main disk should be seeded against its 7/8 body allocation, got {ratio}"
    );
}

#[test]
fn flyby_presets_have_distinct_angular_momentum_signatures() {
    let net_lz = |scenario: Scenario| -> f64 {
        scenario
            .generate(2048, DEFAULT_TEMP, HaloKind::Logarithmic)
            .iter()
            .map(|p| {
                let m = p.pos_mass[3] as f64;
                m * (p.pos_mass[0] as f64 * p.vel[1] as f64
                    - p.pos_mass[1] as f64 * p.vel[0] as f64)
            })
            .sum()
    };
    let prograde = net_lz(Scenario::GrandDesign);
    let retrograde = net_lz(Scenario::RetrogradeFlyby);
    assert!(
        prograde > retrograde,
        "prograde flyby Lz ({prograde}) should exceed retrograde flyby Lz ({retrograde})"
    );
    let polar_lz_abs = Scenario::PolarFlyby
        .generate(2048, DEFAULT_TEMP, HaloKind::Logarithmic)
        .iter()
        .map(|p| (p.pos_mass[3] as f64) * (p.pos_mass[2] as f64).abs())
        .sum::<f64>();
    let spiral_z_abs = Scenario::Spiral
        .generate(2048, DEFAULT_TEMP, HaloKind::Logarithmic)
        .iter()
        .map(|p| (p.pos_mass[3] as f64) * (p.pos_mass[2] as f64).abs())
        .sum::<f64>();
    assert!(
        polar_lz_abs > spiral_z_abs * 5.0,
        "polar flyby should introduce substantial out-of-plane mass"
    );
}

#[test]
fn spiral_disk_radii_stay_within_bounds() {
    let bodies = Scenario::Spiral.generate(NUM_PARTICLES, DEFAULT_TEMP, HaloKind::Logarithmic);
    for b in &bodies {
        let r = (b.pos_mass[0] * b.pos_mass[0] + b.pos_mass[1] * b.pos_mass[1]).sqrt();
        assert!(r <= DISK_RMAX + 1e-3, "radius {r} exceeds DISK_RMAX");
    }
}

#[test]
fn seeding_is_deterministic() {
    let a = Scenario::Spiral.generate(NUM_PARTICLES, 1.0, HaloKind::Nfw);
    let b = Scenario::Spiral.generate(NUM_PARTICLES, 1.0, HaloKind::Nfw);
    assert_eq!(
        bytemuck::cast_slice::<_, u8>(&a),
        bytemuck::cast_slice::<_, u8>(&b)
    );
}

#[test]
fn hotter_disk_has_more_vertical_motion() {
    let mean_abs_vz = |temp| {
        let bodies = Scenario::Spiral.generate(NUM_PARTICLES, temp, HaloKind::Logarithmic);
        let disk: Vec<_> = bodies
            .iter()
            .filter(|b| {
                let r2 = b.pos_mass[0] * b.pos_mass[0] + b.pos_mass[1] * b.pos_mass[1];
                (50.0..150.0).contains(&r2.sqrt())
            })
            .collect();
        disk.iter().map(|b| b.vel[2].abs()).sum::<f32>() / disk.len() as f32
    };
    assert!(mean_abs_vz(2.0) > mean_abs_vz(0.05) * 3.0);
}

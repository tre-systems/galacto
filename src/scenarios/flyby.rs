//! M51-style tidal flyby presets and the composed-piece encounter.
//!
//! Every preset seeds a halo-supported exponential spiral disk at the origin via
//! `seed_spiral_disk` and adds one or two compact self-bound companions via
//! `seed_galaxy`, keeping `SPIRAL_SOFTENING` so the main disk swing-amplifies.

use super::disk::seed_spiral_disk;
use super::galaxies::{dispersion, seed_galaxy, Galaxy};
use crate::simulation::{HaloKind, Particle};
use rand::rngs::StdRng;
use rand::SeedableRng;

// Grand-design (M51) prograde companion.
const FLYBY_COMPANION_MASS: f32 = 90_000.0;
const FLYBY_COMPANION_RADIUS: f32 = 36.0;
const FLYBY_COMPANION_CENTER: [f32; 3] = [210.0, 150.0, 25.0];
const FLYBY_COMPANION_BULK: [f32; 3] = [-30.0, 12.0, -4.0];

// Retrograde flyby: opposite orbital sense and spin produce a fast, crisp sweep
// with weaker/tighter tidal arms than the prograde M51 resonance.
const RETRO_COMPANION_MASS: f32 = 105_000.0;
const RETRO_COMPANION_RADIUS: f32 = 38.0;
const RETRO_COMPANION_CENTER: [f32; 3] = [205.0, -145.0, -20.0];
const RETRO_COMPANION_BULK: [f32; 3] = [-32.0, -14.0, 4.0];

// Polar/inclined flyby: a companion plunging steeply out of the disk plane from
// +Z to -Z, driving vertical warps and expanding outer ring ripples.
const POLAR_COMPANION_MASS: f32 = 95_000.0;
const POLAR_COMPANION_RADIUS: f32 = 34.0;
const POLAR_COMPANION_CENTER: [f32; 3] = [145.0, 40.0, 220.0];
const POLAR_COMPANION_BULK: [f32; 3] = [-16.0, -4.0, -34.0];

// Twin flyby: two smaller satellites making symmetric grazing prograde passes
// on opposite flanks of the main disk, reinforcing a two-arm tidal pattern.
const TWIN_COMPANION_MASS: f32 = 55_000.0;
const TWIN_COMPANION_RADIUS: f32 = 28.0;
const TWIN_A_CENTER: [f32; 3] = [210.0, 140.0, 20.0];
const TWIN_A_BULK: [f32; 3] = [-28.0, 14.0, -3.0];
const TWIN_B_CENTER: [f32; 3] = [-210.0, -140.0, -20.0];
const TWIN_B_BULK: [f32; 3] = [28.0, -14.0, 3.0];

// Composed-piece secondary intruder (grazing diagonal approach).
const FLYBY_DISTANCE_FACTOR: f32 = 1.8;
const FLYBY_INTRUDER_MASS: f32 = 180_000.0;
const FLYBY_INTRUDER_RADIUS: f32 = 95.0;
const FLYBY_INTRUDER_DIR: [f32; 3] = [0.7, 0.1, -0.7];
const FLYBY_INTRUDER_SPEED: f32 = 10.0;
const FLYBY_INTRUDER_IMPACT: f32 = 110.0;

struct CompanionSpec {
    center: [f32; 3],
    bulk: [f32; 3],
    core_mass: f32,
    radius: f32,
    count: u32,
    spin: f32,
}

#[allow(clippy::too_many_arguments)]
fn generate_with_companions(
    count: u32,
    temp: f32,
    gas_fraction: f32,
    bulge_frac: f32,
    halo_kind: HaloKind,
    star_mass: f32,
    companions: &[CompanionSpec],
) -> Vec<Particle> {
    let mut rng = StdRng::seed_from_u64(42);
    let mut particles = Vec::with_capacity(count as usize);
    let companion_total: u32 = companions.iter().map(|c| c.count).sum();
    seed_spiral_disk(
        &mut particles,
        count - companion_total,
        temp,
        gas_fraction,
        bulge_frac,
        halo_kind,
        star_mass,
        &mut rng,
    );
    let disp = dispersion(temp);
    for c in companions {
        seed_galaxy(
            &mut particles,
            &Galaxy {
                center: c.center,
                bulk: c.bulk,
                core_mass: c.core_mass,
                radius: c.radius,
                count: c.count,
                spin: c.spin,
                tint: 1.0,
            },
            disp,
            star_mass,
            &mut rng,
        );
    }
    debug_assert_eq!(particles.len(), count as usize);
    particles
}

/// Grand-design (M51) prograde flyby: main spiral disk + compact companion.
pub(super) fn generate_grand_design(
    count: u32,
    temp: f32,
    gas_fraction: f32,
    bulge_frac: f32,
    halo_kind: HaloKind,
    star_mass: f32,
) -> Vec<Particle> {
    generate_with_companions(
        count,
        temp,
        gas_fraction,
        bulge_frac,
        halo_kind,
        star_mass,
        &[CompanionSpec {
            center: FLYBY_COMPANION_CENTER,
            bulk: FLYBY_COMPANION_BULK,
            core_mass: FLYBY_COMPANION_MASS,
            radius: FLYBY_COMPANION_RADIUS,
            count: count / 8,
            spin: 1.0,
        }],
    )
}

/// Retrograde M51-style flyby: counter-orbiting, counter-spinning companion.
pub(super) fn generate_retrograde_flyby(
    count: u32,
    temp: f32,
    gas_fraction: f32,
    bulge_frac: f32,
    halo_kind: HaloKind,
    star_mass: f32,
) -> Vec<Particle> {
    generate_with_companions(
        count,
        temp,
        gas_fraction,
        bulge_frac,
        halo_kind,
        star_mass,
        &[CompanionSpec {
            center: RETRO_COMPANION_CENTER,
            bulk: RETRO_COMPANION_BULK,
            core_mass: RETRO_COMPANION_MASS,
            radius: RETRO_COMPANION_RADIUS,
            count: count / 8,
            spin: -1.0,
        }],
    )
}

/// Inclined/polar flyby: companion plunging obliquely across the disk plane.
pub(super) fn generate_polar_flyby(
    count: u32,
    temp: f32,
    gas_fraction: f32,
    bulge_frac: f32,
    halo_kind: HaloKind,
    star_mass: f32,
) -> Vec<Particle> {
    generate_with_companions(
        count,
        temp,
        gas_fraction,
        bulge_frac,
        halo_kind,
        star_mass,
        &[CompanionSpec {
            center: POLAR_COMPANION_CENTER,
            bulk: POLAR_COMPANION_BULK,
            core_mass: POLAR_COMPANION_MASS,
            radius: POLAR_COMPANION_RADIUS,
            count: count / 8,
            spin: 1.0,
        }],
    )
}

/// Twin flyby: two smaller satellites making symmetric prograde passes.
pub(super) fn generate_twin_flyby(
    count: u32,
    temp: f32,
    gas_fraction: f32,
    bulge_frac: f32,
    halo_kind: HaloKind,
    star_mass: f32,
) -> Vec<Particle> {
    let each = count / 12;
    generate_with_companions(
        count,
        temp,
        gas_fraction,
        bulge_frac,
        halo_kind,
        star_mass,
        &[
            CompanionSpec {
                center: TWIN_A_CENTER,
                bulk: TWIN_A_BULK,
                core_mass: TWIN_COMPANION_MASS,
                radius: TWIN_COMPANION_RADIUS,
                count: each,
                spin: 1.0,
            },
            CompanionSpec {
                center: TWIN_B_CENTER,
                bulk: TWIN_B_BULK,
                core_mass: TWIN_COMPANION_MASS,
                radius: TWIN_COMPANION_RADIUS,
                count: each,
                spin: 1.0,
            },
        ],
    )
}

/// Composed-piece scenario: opening M51-style companion plus a distant grazing
/// intruder timed for the middle of the piece.
pub(super) fn generate_flyby(
    count: u32,
    temp: f32,
    gas_fraction: f32,
    bulge_frac: f32,
    halo_kind: HaloKind,
    star_mass: f32,
    duration_secs: f32,
) -> Vec<Particle> {
    let d0 = FLYBY_DISTANCE_FACTOR * duration_secs.max(1.0);
    let dir = FLYBY_INTRUDER_DIR;
    let start = [dir[0] * d0, dir[1] * d0, dir[2] * d0];
    let target = [0.0, FLYBY_INTRUDER_IMPACT, 0.0];
    let to = [
        target[0] - start[0],
        target[1] - start[1],
        target[2] - start[2],
    ];
    let inv = FLYBY_INTRUDER_SPEED
        / (to[0] * to[0] + to[1] * to[1] + to[2] * to[2])
            .sqrt()
            .max(1e-3);

    generate_with_companions(
        count,
        temp,
        gas_fraction,
        bulge_frac,
        halo_kind,
        star_mass,
        &[
            CompanionSpec {
                center: FLYBY_COMPANION_CENTER,
                bulk: FLYBY_COMPANION_BULK,
                core_mass: FLYBY_COMPANION_MASS,
                radius: FLYBY_COMPANION_RADIUS,
                count: count / 8,
                spin: 1.0,
            },
            CompanionSpec {
                center: start,
                bulk: [to[0] * inv, to[1] * inv, to[2] * inv],
                core_mass: FLYBY_INTRUDER_MASS,
                radius: FLYBY_INTRUDER_RADIUS,
                count: count / 3,
                spin: 1.0,
            },
        ],
    )
}

//! Compact self-bound galaxy seeding and the multi-galaxy collision scenarios.

use super::disk::{push_disk_star, DiskStar};
use crate::simulation::{Particle, G, NUM_PARTICLES};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use std::f32::consts::TAU;

// Merger constants: two galaxies, each a heavy central body + a disk, on a bound
// approach so self-gravity and dynamical friction merge them into one remnant.
const CENTER_MASS: f32 = 300_000.0;
/// Larger softening so the two heavy nuclei coalesce cleanly on contact.
pub(super) const MERGER_SOFTENING: f32 = 25.0;
const MERGER_SEP: f32 = 120.0;
const MERGER_APPROACH: f32 = 20.0;
const MERGER_DISK_RMIN: f32 = 4.0;
const MERGER_DISK_RMAX: f32 = 120.0;
const MERGER_DISK_EXP: f32 = 1.7;
const MERGER_THICKNESS: f32 = 4.0;
const HEADON_SPEED: f32 = 26.0;

/// Merger-disk velocity dispersion as a fraction of local circular speed per unit Q.
const DISP_FRAC: f32 = 0.0277;

pub(super) fn dispersion(q: f32) -> f32 {
    DISP_FRAC * q.max(0.0)
}

/// One galaxy in a multi-galaxy or flyby companion setup: a heavy core plus a
/// centrally-concentrated disk in its own rest frame `bulk`, spinning prograde
/// (`spin = 1`) or retrograde (`spin = -1`).
pub(super) struct Galaxy {
    pub(super) center: [f32; 3],
    pub(super) bulk: [f32; 3],
    pub(super) core_mass: f32,
    pub(super) radius: f32,
    pub(super) count: u32,
    pub(super) spin: f32,
    pub(super) tint: f32,
}

impl Default for Galaxy {
    fn default() -> Self {
        Self {
            center: [0.0, 0.0, 0.0],
            bulk: [0.0, 0.0, 0.0],
            core_mass: CENTER_MASS,
            radius: MERGER_DISK_RMAX,
            count: NUM_PARTICLES / 2,
            spin: 1.0,
            tint: 0.0,
        }
    }
}

/// Seed one self-bound `Galaxy` — a heavy core plus a disk on near-circular orbits
/// in the core's softened point potential — into `out`.
pub(super) fn seed_galaxy(
    out: &mut Vec<Particle>,
    g: &Galaxy,
    disp: f32,
    star_mass: f32,
    rng: &mut StdRng,
) {
    out.push(Particle {
        pos_mass: [g.center[0], g.center[1], g.center[2], g.core_mass],
        vel: [g.bulk[0], g.bulk[1], g.bulk[2], g.tint],
    });
    let sqrt_gm = (G * g.core_mass).sqrt();
    for _ in 1..g.count {
        let t: f32 = rng.random_range(0.0_f32..1.0);
        let r = MERGER_DISK_RMIN + (g.radius - MERGER_DISK_RMIN) * t.powf(MERGER_DISK_EXP);
        let theta = rng.random_range(0.0_f32..TAU);
        let z = rng.random_range(-MERGER_THICKNESS..MERGER_THICKNESS);
        let vc = g.spin * sqrt_gm * r / (r * r + MERGER_SOFTENING * MERGER_SOFTENING).powf(0.75);
        push_disk_star(
            out,
            &DiskStar {
                center: g.center,
                bulk: g.bulk,
                r,
                theta,
                z,
                vc,
                sigma: disp * vc.abs(),
                tint: g.tint,
            },
            star_mass,
            rng,
        );
    }
}

fn generate_galaxies(galaxies: &[Galaxy], count: u32, temp: f32, star_mass: f32) -> Vec<Particle> {
    let mut rng = StdRng::seed_from_u64(42);
    let mut particles = Vec::with_capacity(count as usize);
    let disp = dispersion(temp);
    for g in galaxies {
        seed_galaxy(&mut particles, g, disp, star_mass, &mut rng);
    }
    debug_assert_eq!(particles.len(), count as usize);
    particles
}

/// Two equal galaxies on a bound, prograde approach about the origin.
pub(super) fn generate_merger(count: u32, temp: f32, star_mass: f32) -> Vec<Particle> {
    generate_galaxies(
        &[
            Galaxy {
                center: [-MERGER_SEP, 0.0, 0.0],
                bulk: [0.0, -MERGER_APPROACH, 0.0],
                count: count / 2,
                ..Default::default()
            },
            Galaxy {
                center: [MERGER_SEP, 0.0, 0.0],
                bulk: [0.0, MERGER_APPROACH, 0.0],
                count: count - count / 2,
                tint: 1.0,
                ..Default::default()
            },
        ],
        count,
        temp,
        star_mass,
    )
}

/// Two equal galaxies aimed straight at each other (no orbital angular momentum).
pub(super) fn generate_head_on(count: u32, temp: f32, star_mass: f32) -> Vec<Particle> {
    generate_galaxies(
        &[
            Galaxy {
                center: [-MERGER_SEP, 0.0, 0.0],
                bulk: [HEADON_SPEED, 0.0, 0.0],
                count: count / 2,
                ..Default::default()
            },
            Galaxy {
                center: [MERGER_SEP, 0.0, 0.0],
                bulk: [-HEADON_SPEED, 0.0, 0.0],
                count: count - count / 2,
                tint: 1.0,
                ..Default::default()
            },
        ],
        count,
        temp,
        star_mass,
    )
}

/// Like the merger, but the second disk spins retrograde.
pub(super) fn generate_retrograde(count: u32, temp: f32, star_mass: f32) -> Vec<Particle> {
    generate_galaxies(
        &[
            Galaxy {
                center: [-MERGER_SEP, 0.0, 0.0],
                bulk: [0.0, -MERGER_APPROACH, 0.0],
                count: count / 2,
                ..Default::default()
            },
            Galaxy {
                center: [MERGER_SEP, 0.0, 0.0],
                bulk: [0.0, MERGER_APPROACH, 0.0],
                count: count - count / 2,
                spin: -1.0,
                tint: 1.0,
                ..Default::default()
            },
        ],
        count,
        temp,
        star_mass,
    )
}

/// A massive primary shredding an infalling quarter-mass satellite.
pub(super) fn generate_minor(count: u32, temp: f32, star_mass: f32) -> Vec<Particle> {
    let satellite = count / 4;
    generate_galaxies(
        &[
            Galaxy {
                center: [-30.0, 0.0, 0.0],
                bulk: [0.0, -8.0, 0.0],
                count: count - satellite,
                ..Default::default()
            },
            Galaxy {
                center: [130.0, 0.0, 0.0],
                bulk: [0.0, 34.0, 0.0],
                core_mass: CENTER_MASS / 4.0,
                radius: 45.0,
                count: satellite,
                tint: 1.0,
                ..Default::default()
            },
        ],
        count,
        temp,
        star_mass,
    )
}

/// A small group of three equal galaxies orbiting their common centre.
pub(super) fn generate_group(count: u32, temp: f32, star_mass: f32) -> Vec<Particle> {
    let a = count / 3;
    generate_galaxies(
        &[
            Galaxy {
                center: [0.0, 105.0, 0.0],
                bulk: [-14.0, 0.0, 0.0],
                radius: 70.0,
                count: a,
                ..Default::default()
            },
            Galaxy {
                center: [-91.0, -52.0, 0.0],
                bulk: [7.0, -12.0, 0.0],
                radius: 70.0,
                count: a,
                tint: 0.5,
                ..Default::default()
            },
            Galaxy {
                center: [91.0, -52.0, 0.0],
                bulk: [7.0, 12.0, 0.0],
                radius: 70.0,
                count: count - 2 * a,
                tint: 1.0,
                ..Default::default()
            },
        ],
        count,
        temp,
        star_mass,
    )
}

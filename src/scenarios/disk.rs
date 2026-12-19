//! Exponential spiral-disk construction, bulge spheroid, halo circular velocities,
//! and Toomre Q velocity-dispersion calibration.

use crate::simulation::{
    HaloKind, Particle, G, HALO_RC, HALO_V0, NFW_G_MAX, NFW_RS, NUM_PARTICLES,
};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use std::f32::consts::TAU;

// Spiral-disk constants: a compact bulge spheroid + a self-gravitating exponential
// disk whose own mass dominates its region (a "maximal disk"), which is spiral-prone.
pub(super) const STAR_MASS: f32 = 21.0;
pub(super) const DISK_RD: f32 = 35.0; // exponential scale length
pub(super) const DISK_RMAX: f32 = 170.0; // clamp on the sampled disk radius
const DISK_THICKNESS: f32 = 4.0; // initial vertical scale
/// Softening for the spiral disk: small relative to the disk so self-gravity
/// stays "sharp" enough for spiral structure, but large enough to damp noise.
pub(super) const SPIRAL_SOFTENING: f32 = 12.0;

pub const DEFAULT_TEMP: f32 = 1.3; // default Toomre Q — the spiral sweet spot

/// Default fraction of the spiral disk seeded as dissipative gas (tagged via
/// `vel.w`). The gas cools onto the plane and concentrates in the spiral arms.
pub const DEFAULT_GAS_FRACTION: f32 = 0.24;
/// No gas inside this radius: the bulge-dominated centre stays warm gold.
const GAS_R_MIN: f32 = 22.0;

/// Default bulge fraction (bulge mass / total) — ~10%, a Milky-Way-like disk.
pub const DEFAULT_BULGE_FRAC: f32 = 0.104;

/// Spatial scale of the central bulge spheroid (sim units; ≈ 1.2 kpc).
const BULGE_SCALE: f32 = 12.0;

/// Softening + thickness + finite-N stability correction. Calibrated so Q ≈ 1.3
/// sits in the spiral sweet spot.
const TOOMRE_SOFT: f32 = 11.0;

/// The galaxy's total baryonic mass (bulge + disk), held constant as the bulge
/// fraction redistributes it.
pub(super) fn reference_galaxy_mass() -> f32 {
    NUM_PARTICLES as f32 * STAR_MASS
}

#[derive(Copy, Clone)]
pub(super) struct DiskMass {
    pub(super) total: f32,
}

impl DiskMass {
    fn reference() -> Self {
        Self {
            total: reference_galaxy_mass(),
        }
    }

    pub(super) fn for_seeded_bodies(count: u32, star_mass: f32) -> Self {
        Self {
            total: count as f32 * star_mass,
        }
    }

    fn bulge(self, bulge_frac: f32) -> f32 {
        self.total * bulge_frac.clamp(0.0, 0.95)
    }

    fn disk(self, bulge_frac: f32) -> f32 {
        self.total * (1.0 - bulge_frac.clamp(0.0, 0.95))
    }
}

fn bulge_mass(bulge_frac: f32) -> f32 {
    DiskMass::reference().bulge(bulge_frac)
}

fn disk_mass(bulge_frac: f32) -> f32 {
    DiskMass::reference().disk(bulge_frac)
}

/// Radial velocity dispersion (sim units) for a spiral-disk star at radius `r`,
/// set from a target Toomre parameter `q`.
fn toomre_sigma(r: f32, q: f32, bulge_frac: f32, halo_kind: HaloKind, mass: DiskMass) -> f32 {
    let r = r.max(1.0);
    let sigma0 = mass.disk(bulge_frac) / (TAU * DISK_RD * DISK_RD);
    let surface = sigma0 * (-r / DISK_RD).exp();
    let dr = 0.5;
    let vc = circular_velocity_with_mass(r, bulge_frac, halo_kind, mass);
    let dvdr = (circular_velocity_with_mass(r + dr, bulge_frac, halo_kind, mass) - vc) / dr;
    let omega = vc / r;
    let kappa = (2.0 * omega * (omega + dvdr)).max(1e-4).sqrt();
    (q.max(0.0) * 3.36 * G * surface / (kappa * TOOMRE_SOFT)).max(0.0)
}

/// One disk star, ready for [`push_disk_star`].
pub(super) struct DiskStar {
    pub(super) center: [f32; 3],
    pub(super) bulk: [f32; 3],
    pub(super) r: f32,
    pub(super) theta: f32,
    pub(super) z: f32,
    pub(super) vc: f32,
    pub(super) sigma: f32,
    pub(super) tint: f32,
}

#[cfg(test)]
pub(super) fn circular_velocity(r: f32, bulge_frac: f32, halo_kind: HaloKind) -> f32 {
    circular_velocity_with_mass(r, bulge_frac, halo_kind, DiskMass::reference())
}

pub(super) fn circular_velocity_with_mass(
    r: f32,
    bulge_frac: f32,
    halo_kind: HaloKind,
    mass: DiskMass,
) -> f32 {
    let r = r.max(1.0);
    let r2 = r * r;
    let eps2 = SPIRAL_SOFTENING * SPIRAL_SOFTENING;
    let v_bulge2 = G * mass.bulge(bulge_frac) * r2 / (r2 + eps2).powf(1.5);
    let x = r / DISK_RD;
    let m_enc = mass.disk(bulge_frac) * (1.0 - (1.0 + x) * (-x).exp());
    let v_disk2 = G * m_enc / r;
    (v_bulge2 + v_disk2 + halo_velocity_sq(r, halo_kind)).sqrt()
}

fn halo_velocity_sq(r: f32, halo_kind: HaloKind) -> f32 {
    halo_velocity_sq_at(r, HALO_V0, 1.0, halo_kind)
}

/// Halo circular velocity squared at `r` for an arbitrary characteristic speed
/// `halo_v0` and scale-radius multiplier `rc_scale`. Matches `update.wgsl`.
pub fn halo_velocity_sq_at(r: f32, halo_v0: f32, rc_scale: f32, halo_kind: HaloKind) -> f32 {
    match halo_kind {
        HaloKind::Logarithmic => {
            let rc = HALO_RC * rc_scale;
            halo_v0 * halo_v0 * r * r / (r * r + rc * rc)
        }
        HaloKind::Nfw => {
            let x = r / (NFW_RS * rc_scale);
            let mass_factor = (1.0 + x).ln() - x / (1.0 + x);
            halo_v0 * halo_v0 * mass_factor / (x * NFW_G_MAX)
        }
    }
}

/// Decompose the disk circular velocity at radius `r` into its `[bulge, disk, halo]`
/// components under the live gravity and halo strength. Drives the rotation-curve overlay.
pub fn rotation_components(
    r: f32,
    gravity: f32,
    halo_v0: f32,
    rc_scale: f32,
    bulge_frac: f32,
    halo_kind: HaloKind,
) -> [f32; 3] {
    let r = r.max(1.0);
    let r2 = r * r;
    let eps2 = SPIRAL_SOFTENING * SPIRAL_SOFTENING;
    let v_bulge2 = gravity * bulge_mass(bulge_frac) * r2 / (r2 + eps2).powf(1.5);
    let x = r / DISK_RD;
    let m_enc = disk_mass(bulge_frac) * (1.0 - (1.0 + x) * (-x).exp());
    let v_disk2 = gravity * m_enc / r;
    let v_halo2 = halo_velocity_sq_at(r, halo_v0, rc_scale, halo_kind);
    [v_bulge2.sqrt(), v_disk2.sqrt(), v_halo2.sqrt()]
}

/// Standard-normal sample (Box–Muller).
fn gaussian(rng: &mut StdRng) -> f32 {
    let u1: f32 = rng.random_range(1e-6_f32..1.0);
    let u2: f32 = rng.random_range(0.0_f32..1.0);
    (-2.0 * u1.ln()).sqrt() * (TAU * u2).cos()
}

/// Push one disk star into `out` with per-body mass `star_mass`.
pub(super) fn push_disk_star(
    out: &mut Vec<Particle>,
    s: &DiskStar,
    star_mass: f32,
    rng: &mut StdRng,
) {
    let (st, ct) = (s.theta.sin(), s.theta.cos());
    out.push(Particle {
        pos_mass: [
            s.center[0] + s.r * ct,
            s.center[1] + s.r * st,
            s.center[2] + s.z,
            star_mass,
        ],
        vel: [
            s.bulk[0] - s.vc * st + gaussian(rng) * s.sigma,
            s.bulk[1] + s.vc * ct + gaussian(rng) * s.sigma,
            s.bulk[2] + gaussian(rng) * s.sigma * 0.4,
            s.tint,
        ],
    });
}

/// The spiral-disk scenario: one self-gravitating exponential disk at the origin.
pub(super) fn generate_disk(
    count: u32,
    temp: f32,
    gas_fraction: f32,
    bulge_frac: f32,
    halo_kind: HaloKind,
    star_mass: f32,
) -> Vec<Particle> {
    let mut rng = StdRng::seed_from_u64(42);
    let mut particles = Vec::with_capacity(count as usize);
    seed_spiral_disk(
        &mut particles,
        count,
        temp,
        gas_fraction,
        bulge_frac,
        halo_kind,
        star_mass,
        &mut rng,
    );
    particles
}

/// Seed a dispersion-supported central bulge spheroid.
fn seed_bulge(
    out: &mut Vec<Particle>,
    n: u32,
    bulge_frac: f32,
    halo_kind: HaloKind,
    mass: DiskMass,
    star_mass: f32,
    rng: &mut StdRng,
) {
    let r_max = 4.0 * BULGE_SCALE;
    for _ in 0..n {
        let mut x = gaussian(rng) * BULGE_SCALE;
        let mut y = gaussian(rng) * BULGE_SCALE;
        let mut z = gaussian(rng) * BULGE_SCALE * 0.7;
        let r0 = (x * x + y * y + z * z).sqrt();
        if r0 > r_max {
            let s = r_max / r0;
            x *= s;
            y *= s;
            z *= s;
        }
        let r = (x * x + y * y + z * z).sqrt().max(1.0);
        let sigma = circular_velocity_with_mass(r, bulge_frac, halo_kind, mass) * 0.7;
        out.push(Particle {
            pos_mass: [x, y, z, star_mass],
            vel: [
                gaussian(rng) * sigma,
                gaussian(rng) * sigma,
                gaussian(rng) * sigma,
                0.0,
            ],
        });
    }
}

/// Seed a halo-supported exponential spiral disk into `out`: central bulge +
/// prograde disk stars with Toomre-Q dispersion and gas tagging (`vel.w = 1`).
#[allow(clippy::too_many_arguments)]
pub(super) fn seed_spiral_disk(
    out: &mut Vec<Particle>,
    count: u32,
    temp: f32,
    gas_fraction: f32,
    bulge_frac: f32,
    halo_kind: HaloKind,
    star_mass: f32,
    rng: &mut StdRng,
) {
    let mass = DiskMass::for_seeded_bodies(count, star_mass);
    let bulge_count = ((count as f32) * bulge_frac.clamp(0.0, 0.95)).round() as u32;
    seed_bulge(
        out,
        bulge_count,
        bulge_frac,
        halo_kind,
        mass,
        star_mass,
        rng,
    );

    for _ in 0..count.saturating_sub(bulge_count) {
        let u1: f32 = rng.random_range(1e-4_f32..1.0);
        let u2: f32 = rng.random_range(1e-4_f32..1.0);
        let r = (-DISK_RD * (u1 * u2).ln()).min(DISK_RMAX);
        let theta = rng.random_range(0.0_f32..TAU);
        let z = gaussian(rng) * DISK_THICKNESS;
        let vc = circular_velocity_with_mass(r, bulge_frac, halo_kind, mass);
        let is_gas = r > GAS_R_MIN && rng.random_range(0.0_f32..1.0) < gas_fraction;
        push_disk_star(
            out,
            &DiskStar {
                center: [0.0, 0.0, 0.0],
                bulk: [0.0, 0.0, 0.0],
                r,
                theta,
                z,
                vc,
                sigma: toomre_sigma(r, temp, bulge_frac, halo_kind, mass),
                tint: if is_gas { 1.0 } else { 0.0 },
            },
            star_mass,
            rng,
        );
    }
}

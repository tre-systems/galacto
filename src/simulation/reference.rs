//! Native CPU reference mirror of `src/shaders/update.wgsl` for validation,
//! regression testing, and profiling. Never compiled into the browser WASM build.
//!
//! Keep the force, halo, dynamical-friction, gas-damping, and `reduce_core`
//! math synchronized with `src/shaders/update.wgsl`.

use super::types::{CoreStats, Particle, SimulationParams, CORE_R, NFW_G_MAX};
use std::f32::consts::PI;

const LN_LAMBDA: f32 = 3.0;
const SQRT_PI: f32 = 1.772_453_9;
const GAS_DAMP: f32 = 0.99;

/// Halo circular velocity squared at radius `r` (mirrors `halo_vc_sq` in `update.wgsl`).
pub fn halo_vc_sq(r: f32, params: &SimulationParams) -> f32 {
    if params.halo_kind == 0 {
        params.halo_v0_sq * r * r / (r * r + params.halo_rc2)
    } else {
        let rs = params.halo_rc2.sqrt();
        let x = (r / rs).max(1e-4);
        let mass_factor = (1.0 + x).ln() - x / (1.0 + x);
        params.halo_v0_sq * mass_factor / (x * NFW_G_MAX)
    }
}

/// Abramowitz & Stegun 7.1.26 error function approximation (mirrors `erf_approx`).
pub fn erf_approx(x: f32) -> f32 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let y = 1.0
        - (((((1.061_405_4 * t - 1.453_152) * t) + 1.421_413_7) * t - 0.284_496_74) * t
            + 0.254_829_6)
            * t
            * (-x * x).exp();
    x.signum() * y
}

/// Leapfrog part 1 — half-step position drift (mirrors `drift_half`).
pub fn drift_half(particles: &mut [Particle], params: &SimulationParams) {
    let n = (params.particle_count as usize).min(particles.len());
    let half_dt = 0.5 * params.dt;
    for p in &mut particles[..n] {
        p.pos_mass[0] += p.vel[0] * half_dt;
        p.pos_mass[1] += p.vel[1] * half_dt;
        p.pos_mass[2] += p.vel[2] * half_dt;
    }
}

/// All-pairs Plummer-softened gravity + static halo + Chandrasekhar dynamical
/// friction (mirrors `compute_accel`).
pub fn compute_accel(particles: &[Particle], accel: &mut [[f32; 4]], params: &SimulationParams) {
    let n = (params.particle_count as usize).min(particles.len());
    debug_assert!(accel.len() >= n);
    let soft2 = params.softening * params.softening;
    let halo_v0 = params.halo_v0_sq.sqrt().max(1e-3);
    let rs = params.halo_rc2.sqrt();

    for i in 0..n {
        let pi = particles[i].pos_mass;
        let (px, py, pz, m_self) = (pi[0], pi[1], pi[2], pi[3]);
        let (mut ax, mut ay, mut az) = (0.0_f32, 0.0_f32, 0.0_f32);

        for body in &particles[..n] {
            let pj = body.pos_mass;
            let dx = pj[0] - px;
            let dy = pj[1] - py;
            let dz = pj[2] - pz;
            let r2 = dx * dx + dy * dy + dz * dz + soft2;
            let inv = 1.0 / r2.sqrt();
            let s = params.g * pj[3] * inv * inv * inv;
            ax += dx * s;
            ay += dy * s;
            az += dz * s;
        }

        let r2_pos = px * px + py * py + pz * pz;
        let r_pos = r2_pos.sqrt();
        if params.halo_kind == 0 {
            let factor = params.halo_v0_sq / (r2_pos + params.halo_rc2);
            ax -= factor * px;
            ay -= factor * py;
            az -= factor * pz;
        } else {
            let x = r_pos / rs;
            let mass_factor = (1.0 + x).ln() - x / (1.0 + x);
            let r3 = (r2_pos * r_pos).max(1e-3);
            let factor = params.halo_v0_sq * rs * mass_factor / (NFW_G_MAX * r3);
            ax -= factor * px;
            ay -= factor * py;
            az -= factor * pz;
        }

        let v = particles[i].vel;
        let speed = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if speed > 1e-3 && params.g > 1e-6 {
            let r = r_pos.max(1.0);
            let d = (0.05 * r).max(1.0);
            let r_in = (r - d).max(0.1);
            let rho = (((r + d) * halo_vc_sq(r + d, params) - r_in * halo_vc_sq(r_in, params))
                / (params.g * 8.0 * PI * r * r * d))
                .max(0.0);
            let x = speed / halo_v0;
            let f_x = (erf_approx(x) - 2.0 * x / SQRT_PI * (-x * x).exp()).max(0.0);
            let coeff = 4.0 * PI * LN_LAMBDA * params.g * params.g * rho * m_self * f_x
                / (speed * speed * speed);
            ax -= coeff * v[0];
            ay -= coeff * v[1];
            az -= coeff * v[2];
        }

        accel[i] = [ax, ay, az, 0.0];
    }
}

/// Leapfrog part 2 — full kick, optional gas damping, and second half-drift
/// (mirrors `kick_drift_half`).
pub fn kick_drift_half(particles: &mut [Particle], accel: &[[f32; 4]], params: &SimulationParams) {
    let n = (params.particle_count as usize).min(particles.len());
    let half_dt = 0.5 * params.dt;
    for i in 0..n {
        let p = &mut particles[i];
        let a = accel[i];
        let mut vx = p.vel[0] + a[0] * params.dt;
        let mut vy = p.vel[1] + a[1] * params.dt;
        let mut vz = p.vel[2] + a[2] * params.dt;

        if params.has_gas == 1 && p.vel[3] > 0.5 {
            let rxy = (p.pos_mass[0] * p.pos_mass[0] + p.pos_mass[1] * p.pos_mass[1])
                .sqrt()
                .max(1e-3);
            let rx = p.pos_mass[0] / rxy;
            let ry = p.pos_mass[1] / rxy;
            let v_rad = vx * rx + vy * ry;
            let v_tan_x = vx - v_rad * rx;
            let v_tan_y = vy - v_rad * ry;
            vx = v_tan_x + (v_rad * GAS_DAMP) * rx;
            vy = v_tan_y + (v_rad * GAS_DAMP) * ry;
            vz *= GAS_DAMP;
        }

        p.pos_mass[0] += vx * half_dt;
        p.pos_mass[1] += vy * half_dt;
        p.pos_mass[2] += vz * half_dt;
        p.vel[0] = vx;
        p.vel[1] = vy;
        p.vel[2] = vz;
    }
}

/// Execute one full drift–kick–drift leapfrog step.
pub fn step_leapfrog(
    particles: &mut [Particle],
    accel: &mut [[f32; 4]],
    params: &SimulationParams,
) {
    drift_half(particles, params);
    compute_accel(particles, accel, params);
    kick_drift_half(particles, accel, params);
}

/// Exact CPU equivalent of `reduce_core` over all four aggregate lanes.
pub fn reduce_core(particles: &[Particle]) -> CoreStats {
    let denom = 2.0 * CORE_R * CORE_R;
    let (mut mass, mut flux, mut activity, mut ang_mom) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    for p in particles {
        let (x, y, z, m) = (
            p.pos_mass[0] as f64,
            p.pos_mass[1] as f64,
            p.pos_mass[2] as f64,
            p.pos_mass[3] as f64,
        );
        let (vx, vy, vz) = (p.vel[0] as f64, p.vel[1] as f64, p.vel[2] as f64);
        let r2 = x * x + y * y + z * z;
        let r = r2.sqrt();
        let w = (-r2 / denom as f64).exp();
        let vr = (vx * x + vy * y + vz * z) / r.max(1e-3);
        let lz = x * vy - y * vx;
        mass += w * m;
        flux += w * m * vr;
        activity += w * m * vr.abs();
        ang_mom += w * m * lz;
    }
    CoreStats {
        mass: mass as f32,
        flux: flux as f32,
        activity: activity as f32,
        ang_mom: ang_mom as f32,
    }
}

/// Double-precision conservation and structure diagnostics for a snapshot.
#[derive(Copy, Clone, Debug)]
pub struct Diagnostics {
    pub total_mass: f64,
    pub kinetic_energy: f64,
    pub self_potential_energy: f64,
    pub halo_potential_energy: f64,
    pub total_energy: f64,
    pub angular_momentum: [f64; 3],
    pub center_of_mass: [f64; 3],
    pub mean_radius: f64,
    pub half_mass_radius: f64,
    pub max_radius: f64,
    pub velocity_dispersion: f64,
    pub non_finite_count: usize,
    pub core_stats: CoreStats,
}

/// Compute exact energy, angular-momentum, radius, and core-stat diagnostics.
pub fn measure(particles: &[Particle], params: &SimulationParams) -> Diagnostics {
    let n = (params.particle_count as usize).min(particles.len());
    let g = params.g as f64;
    let soft2 = (params.softening as f64) * (params.softening as f64);
    let v0_sq = params.halo_v0_sq as f64;
    let rc2 = params.halo_rc2 as f64;
    let rs = rc2.sqrt();

    let mut total_mass = 0.0_f64;
    let mut ke = 0.0_f64;
    let mut pe_self = 0.0_f64;
    let mut pe_halo = 0.0_f64;
    let mut ang = [0.0_f64; 3];
    let mut com = [0.0_f64; 3];
    let mut weighted_r = 0.0_f64;
    let mut max_r = 0.0_f64;
    let mut non_finite = 0usize;
    let mut radii = Vec::with_capacity(n);

    for i in 0..n {
        let p = &particles[i];
        if p.pos_mass
            .iter()
            .chain(p.vel.iter())
            .any(|c| !c.is_finite())
        {
            non_finite += 1;
            continue;
        }
        let (x, y, z, m) = (
            p.pos_mass[0] as f64,
            p.pos_mass[1] as f64,
            p.pos_mass[2] as f64,
            p.pos_mass[3] as f64,
        );
        let (vx, vy, vz) = (p.vel[0] as f64, p.vel[1] as f64, p.vel[2] as f64);
        let r2 = x * x + y * y + z * z;
        let r = r2.sqrt();
        let v2 = vx * vx + vy * vy + vz * vz;

        total_mass += m;
        ke += 0.5 * m * v2;
        ang[0] += m * (y * vz - z * vy);
        ang[1] += m * (z * vx - x * vz);
        ang[2] += m * (x * vy - y * vx);
        com[0] += m * x;
        com[1] += m * y;
        com[2] += m * z;
        weighted_r += m * r;
        max_r = max_r.max(r);
        radii.push((r, m));

        if v0_sq > 0.0 {
            let phi = if params.halo_kind == 0 {
                0.5 * v0_sq * (r2 + rc2).ln()
            } else if r < 1e-6 {
                -v0_sq / NFW_G_MAX as f64
            } else {
                -v0_sq * rs * (1.0 + r / rs).ln() / (r * NFW_G_MAX as f64)
            };
            pe_halo += m * phi;
        }

        for body in &particles[(i + 1)..n] {
            let dx = body.pos_mass[0] as f64 - x;
            let dy = body.pos_mass[1] as f64 - y;
            let dz = body.pos_mass[2] as f64 - z;
            let dist = (dx * dx + dy * dy + dz * dz + soft2).sqrt();
            pe_self -= g * m * (body.pos_mass[3] as f64) / dist;
        }
    }

    let inv_m = if total_mass > 0.0 {
        1.0 / total_mass
    } else {
        0.0
    };
    com[0] *= inv_m;
    com[1] *= inv_m;
    com[2] *= inv_m;

    radii.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut accum = 0.0;
    let mut half_mass_r = 0.0;
    for (r, m) in radii {
        accum += m;
        if accum >= 0.5 * total_mass {
            half_mass_r = r;
            break;
        }
    }

    Diagnostics {
        total_mass,
        kinetic_energy: ke,
        self_potential_energy: pe_self,
        halo_potential_energy: pe_halo,
        total_energy: ke + pe_self + pe_halo,
        angular_momentum: ang,
        center_of_mass: com,
        mean_radius: weighted_r * inv_m,
        half_mass_radius: half_mass_r,
        max_radius: max_r,
        velocity_dispersion: (2.0 * ke * inv_m).sqrt(),
        non_finite_count: non_finite,
        core_stats: reduce_core(&particles[..n]),
    }
}

/// Difference metrics comparing two particle snapshots (e.g., GPU vs CPU reference).
#[derive(Copy, Clone, Debug)]
pub struct CompareReport {
    pub max_pos_err: f64,
    pub rms_pos_err: f64,
    pub max_vel_err: f64,
    pub rms_vel_err: f64,
}

pub fn compare_states(a: &[Particle], b: &[Particle]) -> CompareReport {
    let n = a.len().min(b.len());
    let (mut max_p, mut sum_p2, mut max_v, mut sum_v2) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    for (pa, pb) in a[..n].iter().zip(&b[..n]) {
        let dp2 = (0..3)
            .map(|k| {
                let d = pa.pos_mass[k] as f64 - pb.pos_mass[k] as f64;
                d * d
            })
            .sum::<f64>();
        let dv2 = (0..3)
            .map(|k| {
                let d = pa.vel[k] as f64 - pb.vel[k] as f64;
                d * d
            })
            .sum::<f64>();
        max_p = max_p.max(dp2.sqrt());
        sum_p2 += dp2;
        max_v = max_v.max(dv2.sqrt());
        sum_v2 += dv2;
    }
    let inv_n = if n > 0 { 1.0 / n as f64 } else { 0.0 };
    CompareReport {
        max_pos_err: max_p,
        rms_pos_err: (sum_p2 * inv_n).sqrt(),
        max_vel_err: max_v,
        rms_vel_err: (sum_v2 * inv_n).sqrt(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenarios::{halo_velocity_sq_at, Scenario, DEFAULT_TEMP};
    use crate::simulation::{build_params, HaloKind, FIXED_DT, G, HALO_V0};

    #[test]
    fn erf_approx_matches_known_values() {
        assert!((erf_approx(0.0) - 0.0).abs() < 1e-6);
        assert!((erf_approx(0.5) - 0.520_499_9).abs() < 1e-5);
        assert!((erf_approx(1.0) - 0.842_700_8).abs() < 1e-5);
        assert!((erf_approx(2.0) - 0.995_322_3).abs() < 1e-5);
        assert!((erf_approx(-1.0) + erf_approx(1.0)).abs() < 1e-6);
    }

    #[test]
    fn halo_vc_sq_matches_scenario_seeding() {
        for kind in [HaloKind::Logarithmic, HaloKind::Nfw] {
            let params = build_params(12.0, G, HALO_V0, 1.2, kind, 256, false);
            for r in [1.0, 15.0, 50.0, 120.0, 260.0] {
                let ref_v2 = halo_vc_sq(r, &params);
                let seed_v2 = halo_velocity_sq_at(r, HALO_V0, 1.2, kind);
                assert!(
                    (ref_v2 - seed_v2).abs() < 1e-2,
                    "{kind:?} r={r}: {ref_v2} vs {seed_v2}"
                );
            }
        }
    }

    #[test]
    fn collisionless_leapfrog_conserves_energy_and_angular_momentum() {
        let count = 256;
        let mut particles = Scenario::Spiral.generate_with(
            count,
            DEFAULT_TEMP,
            0.0,
            0.1,
            HaloKind::Logarithmic,
            600.0,
        );
        // Disable halo and gas so the system is purely Hamiltonian all-pairs gravity.
        let params = build_params(12.0, G, 0.0, 1.0, HaloKind::Logarithmic, count, false);
        let mut accel = vec![[0.0; 4]; count as usize];
        let start = measure(&particles, &params);
        for _ in 0..120 {
            step_leapfrog(&mut particles, &mut accel, &params);
        }
        let end = measure(&particles, &params);

        assert_eq!(end.non_finite_count, 0);
        let mass_err = (end.total_mass - start.total_mass).abs() / start.total_mass;
        let energy_err =
            (end.total_energy - start.total_energy).abs() / start.total_energy.abs().max(1.0);
        let l_start = start.angular_momentum;
        let l_end = end.angular_momentum;
        let l_norm = (l_start[0] * l_start[0] + l_start[1] * l_start[1] + l_start[2] * l_start[2])
            .sqrt()
            .max(1.0);
        let l_err = ((l_end[0] - l_start[0]).powi(2)
            + (l_end[1] - l_start[1]).powi(2)
            + (l_end[2] - l_start[2]).powi(2))
        .sqrt()
            / l_norm;

        assert!(mass_err < 1e-6, "mass drifted: {mass_err}");
        assert!(energy_err < 2e-3, "energy drifted: {energy_err}");
        assert!(l_err < 1e-4, "angular momentum drifted: {l_err}");
    }

    #[test]
    fn gas_damping_cools_only_tagged_gas_particles() {
        let mut particles = vec![
            Particle {
                pos_mass: [50.0, 0.0, 0.0, 1.0],
                vel: [20.0, 30.0, 10.0, 1.0], // gas
            },
            Particle {
                pos_mass: [50.0, 0.0, 0.0, 1.0],
                vel: [20.0, 30.0, 10.0, 0.0], // star
            },
        ];
        let params = SimulationParams {
            dt: FIXED_DT,
            g: 0.0,
            softening: 12.0,
            particle_count: 2,
            halo_v0_sq: 0.0,
            halo_rc2: 100.0,
            halo_kind: 0,
            has_gas: 1,
        };
        let accel = [[0.0; 4]; 2];
        kick_drift_half(&mut particles, &accel, &params);
        assert!((particles[0].vel[0] - 20.0 * GAS_DAMP).abs() < 1e-4);
        assert!((particles[0].vel[2] - 10.0 * GAS_DAMP).abs() < 1e-4);
        assert!((particles[0].vel[1] - 30.0).abs() < 1e-4);
        assert_eq!(particles[1].vel[0], 20.0);
        assert_eq!(particles[1].vel[2], 10.0);
    }

    #[test]
    fn dynamical_friction_drags_heavy_cores_more_than_stars() {
        let particles = vec![
            Particle {
                pos_mass: [60.0, 0.0, 0.0, 300_000.0],
                vel: [0.0, 60.0, 0.0, 0.0],
            },
            Particle {
                pos_mass: [60.0, 0.0, 0.0, 21.0],
                vel: [0.0, 60.0, 0.0, 0.0],
            },
        ];
        let params = build_params(25.0, G, HALO_V0, 1.0, HaloKind::Logarithmic, 2, false);
        let mut accel = [[0.0; 4]; 2];
        compute_accel(&particles, &mut accel, &params);
        // Drag acts against +vy, so heavy core experiences stronger negative ay.
        assert!(
            accel[0][1] < accel[1][1] - 1e-3,
            "heavy core ay ({}) should be more negative than star ay ({})",
            accel[0][1],
            accel[1][1]
        );
    }

    #[test]
    fn reduce_core_distinguishes_spinning_disk_from_head_on() {
        let spiral = Scenario::Spiral.generate(512, DEFAULT_TEMP, HaloKind::Logarithmic);
        let head_on = Scenario::HeadOn.generate(512, DEFAULT_TEMP, HaloKind::Logarithmic);
        let s_stats = reduce_core(&spiral);
        let h_stats = reduce_core(&head_on);
        assert!(s_stats.mass > 0.0 && s_stats.activity > 0.0);
        assert!(
            s_stats.ang_mom / s_stats.mass > 500.0,
            "prograde disk should have positive core Lz"
        );
        assert!(
            h_stats.ang_mom.abs() / h_stats.mass.max(1.0)
                < (s_stats.ang_mom / s_stats.mass).abs() * 0.25,
            "head-on core Lz should be much smaller than spiral disk Lz"
        );
    }

    #[test]
    fn spiral_short_evolution_stays_stable_and_finite() {
        let count = 256;
        let mut particles = Scenario::Spiral.generate(count, DEFAULT_TEMP, HaloKind::Logarithmic);
        let params = build_params(12.0, G, HALO_V0, 1.0, HaloKind::Logarithmic, count, true);
        let mut accel = vec![[0.0; 4]; count as usize];
        let start = measure(&particles, &params);
        for _ in 0..30 {
            step_leapfrog(&mut particles, &mut accel, &params);
        }
        let end = measure(&particles, &params);
        assert_eq!(end.non_finite_count, 0);
        assert!((end.mean_radius - start.mean_radius).abs() / start.mean_radius < 0.2);
    }
}

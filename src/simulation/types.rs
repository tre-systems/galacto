//! Solver constants, POD Rust↔WGSL buffer structs, and public simulation types.

use crate::scenarios::Scenario;
use bytemuck::{Pod, Zeroable};

/// Default body count, and the reference total against which per-body mass is
/// scaled in `scenarios` (so changing the count refines the same galaxy rather
/// than changing its total mass). Self-gravity is all-pairs (O(N²)), so this is
/// far smaller than a test-particle sim would allow. Must be a multiple of
/// `WORKGROUP_SIZE` so the tiled gravity kernel never reads out of bounds.
pub const NUM_PARTICLES: u32 = 16384;
/// Upper bound for the body-count slider (10× the default). The GPU buffers are
/// allocated at this size once, so the count can grow live without reallocating
/// them or the bind groups — only the active `count` is ever dispatched or drawn.
pub const MAX_PARTICLES: u32 = NUM_PARTICLES * 10;
/// Compute workgroup size, equal to `TILE` in `update.wgsl`. The active body count
/// must stay a multiple of this so the tiled gravity kernel tiles evenly.
pub const WORKGROUP_SIZE: u32 = 256;
/// Workgroups at the maximum body count — sizes the core-statistics buffers.
pub(crate) const MAX_WORKGROUPS: u32 = MAX_PARTICLES / WORKGROUP_SIZE;
/// Most bytes a core-statistics readback can produce: one `vec4<f32>` per
/// workgroup at the maximum body count.
pub(crate) const MAX_REDUCTION_BYTES: u64 = MAX_WORKGROUPS as u64 * 16;

/// Soft window (Gaussian) radius defining "the centre" for the audio reduction;
/// mirrored as `CORE_R` in `src/shaders/update.wgsl`.
pub const CORE_R: f32 = 60.0;

/// Round a requested body count to a value the solver accepts: a multiple of the
/// tile size, at least one tile and at most [`MAX_PARTICLES`]. The body-count
/// slider passes already-stepped values; this is the authoritative guard.
pub fn clamp_particle_count(requested: u32) -> u32 {
    // Bound first so the round-to-nearest add can't overflow on a huge request.
    let requested = requested.min(MAX_PARTICLES);
    let tiles = ((requested + WORKGROUP_SIZE / 2) / WORKGROUP_SIZE).max(1);
    (tiles * WORKGROUP_SIZE).min(MAX_PARTICLES)
}

/// Fixed simulation timestep (seconds). Physics advances in whole steps of this
/// size regardless of display refresh rate; see the accumulator in `app.rs`.
pub const FIXED_DT: f32 = 1.0 / 60.0;

/// Gravitational constant for the sim's arbitrary unit system. Used both in the
/// params uniform and by the scenario seeding (`scenarios`) for disk balance.
pub const G: f32 = 1.0;

/// Static dark-matter halo centred at the origin. `HALO_V0` is its characteristic
/// circular speed — the logarithmic halo's asymptote, or the NFW halo's peak. It
/// anchors each disk's rotation curve and, for the logarithmic profile, confines
/// the system. Set `HALO_V0 = 0` to disable. Fed to the kernel via the params
/// uniform and used by the scenario seeding to set each disk's circular velocity.
pub const HALO_V0: f32 = 75.0;
/// Logarithmic-halo core radius (the rotation curve flattens beyond it).
pub const HALO_RC: f32 = 150.0;
/// NFW scale radius — deliberately smaller than `HALO_RC` so the NFW peak (at
/// `r ≈ 2.16·rs`) and its subsequent decline fall inside the disk / merger field
/// of view, and so the outer potential is shallow enough that fast merger debris
/// escapes (the visible contrast with the confining logarithmic halo).
pub const NFW_RS: f32 = 70.0;

/// The NFW circular-velocity shape `[ln(1+x) − x/(1+x)] / x` peaks at this value
/// (near `x = r/rs ≈ 2.16`). Dividing by it normalises the NFW halo so `HALO_V0`
/// is its *peak* circular speed, directly comparable to the logarithmic halo's
/// asymptote. Mirrored as a literal in `update.wgsl`'s NFW branch.
pub const NFW_G_MAX: f32 = 0.2162;

/// Default billboard half-extent for each particle, in NDC.y (screen-constant, so
/// it is independent of zoom and depth). The star-size slider overrides it live.
pub const DEFAULT_PARTICLE_SIZE: f32 = 0.016;

/// Dark-matter halo radial profile. Both are static background forces; they differ
/// in the rotation curve they impose. Selected live from the page's halo dropdown.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum HaloKind {
    /// Logarithmic potential: a flat outer rotation curve, and a potential that
    /// grows without bound, so the system stays bound — debris always orbits back.
    Logarithmic,
    /// Navarro–Frenk–White, the cold-dark-matter profile: a rotation curve that
    /// rises to a peak then declines. Its potential is finite, so fast debris can
    /// escape — tidal tails fly off instead of returning.
    Nfw,
}

impl HaloKind {
    /// Map the dropdown's value (0 = logarithmic, 1 = NFW; default logarithmic).
    pub fn from_id(id: u32) -> Self {
        match id {
            1 => HaloKind::Nfw,
            _ => HaloKind::Logarithmic,
        }
    }

    /// The discriminant written into the params uniform for the shader's branch.
    pub fn as_u32(self) -> u32 {
        match self {
            HaloKind::Logarithmic => 0,
            HaloKind::Nfw => 1,
        }
    }
}

/// One body. `pos_mass` packs position in xyz and mass in w; `vel` packs velocity
/// in xyz and a 0..1 colour tint in w (read by the render shader). Packing as two
/// vec4s (not vec3) sidesteps WGSL's 16-byte vec3 stride, keeping the layout
/// unambiguous.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct Particle {
    pub pos_mass: [f32; 4],
    pub vel: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct SimulationParams {
    pub dt: f32,
    pub g: f32,         // gravitational constant
    pub softening: f32, // Plummer softening length
    pub particle_count: u32,
    pub halo_v0_sq: f32, // dark-matter halo: squared characteristic circular speed
    pub halo_rc2: f32,   // dark-matter halo: squared core / scale radius
    pub halo_kind: u32,  // dark-matter halo profile: 0 = logarithmic, 1 = NFW
    pub has_gas: u32,    // 1 if this scenario has a dissipative gas population
}

/// Uniform for the dark-matter halo overlay shader (`halo.wgsl`). `right`/`up` are
/// the camera's world axes (for billboarding); `color` packs the halo colour in
/// rgb and the on/off intensity in a; `radius` is the quad's world half-extent.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct HaloVizParams {
    pub right: [f32; 4],
    pub up: [f32; 4],
    pub color: [f32; 4],
    pub radius: f32,
    pub _pad: [f32; 3],
}

/// Aggregate core statistics read back from the GPU on a throttled, async cadence
/// to drive the audio (`src/audio`) — never consumed by the simulation itself.
/// `mass` is window-weighted mass near the origin (how much sits at the centre);
/// `flux` is window-weighted mass × signed radial velocity (+ outward, so the sign
/// is matter moving out of vs into the centre); `activity` uses |radial velocity|
/// (core churn); `ang_mom` is window-weighted mass × z-axis specific angular
/// momentum (`x·vy - y·vx`, prograde swirl vs counter-rotation).
#[derive(Copy, Clone, Debug, Default)]
pub struct CoreStats {
    pub mass: f32,
    pub flux: f32,
    pub activity: f32,
    pub ang_mom: f32,
}

/// Inputs to [`super::Simulation::reseed`]: what to seed (scenario, disk temperature,
/// body count) plus the live physics the fresh bodies must be balanced against
/// (gravity and halo). Bundled so the call site reads as named fields rather than a
/// long positional argument list.
pub struct Reseed {
    pub scenario: Scenario,
    pub temp: f32,
    pub gas_fraction: f32,
    pub bulge_frac: f32,
    pub count: u32,
    pub gravity: f32,
    pub halo_v0: f32,
    pub halo_rc_scale: f32,
    pub halo_kind: HaloKind,
    /// Composed-piece length (s) — places the `Flyby` intruder for a mid-piece hit.
    pub duration_secs: f32,
}

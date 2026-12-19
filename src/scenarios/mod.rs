//! Initial-condition scenarios: the bodies each setup seeds, plus the shared
//! galaxy/disk construction they have in common. The GPU solver in `simulation`
//! is identical for every scenario — only these initial conditions differ.

mod disk;
mod flyby;
mod galaxies;

#[cfg(test)]
mod tests;

use crate::simulation::{HaloKind, Particle, NUM_PARTICLES};

pub use disk::{
    halo_velocity_sq_at, rotation_components, DEFAULT_BULGE_FRAC, DEFAULT_GAS_FRACTION,
    DEFAULT_TEMP,
};

/// Default piece length (s) used when seeding outside a composed run.
const DEFAULT_PIECE_SECS: f32 = 600.0;

/// Which initial-condition scenario to seed. Chosen from the page's dropdown.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Scenario {
    /// A single self-gravitating disk that grows spiral arms.
    Spiral,
    /// Two equal galaxies on a bound prograde approach that merge.
    Merger,
    /// Two equal galaxies aimed straight at each other (no orbital spin).
    HeadOn,
    /// A merger whose second disk spins retrograde.
    Retrograde,
    /// A massive primary shredding an infalling quarter-mass satellite.
    MinorMerger,
    /// A small group of three galaxies that fall together.
    Group,
    /// A cold spiral disk perturbed by a companion on a close prograde flyby
    /// (M51-like), driving a tidal grand-design two-arm pattern.
    GrandDesign,
    /// A main spiral disk with a second, substantial galaxy falling in from afar
    /// to collide near the middle of the composed piece.
    Flyby,
    /// A cold spiral disk grazed by a counter-orbiting, counter-spinning companion.
    RetrogradeFlyby,
    /// A cold spiral disk pierced obliquely by a polar/inclined companion.
    PolarFlyby,
    /// A cold spiral disk flanked by two symmetric prograde tidal satellites.
    TwinFlyby,
}

impl Scenario {
    pub const ALL: [Scenario; 11] = [
        Scenario::Spiral,
        Scenario::Merger,
        Scenario::HeadOn,
        Scenario::Retrograde,
        Scenario::MinorMerger,
        Scenario::Group,
        Scenario::GrandDesign,
        Scenario::Flyby,
        Scenario::RetrogradeFlyby,
        Scenario::PolarFlyby,
        Scenario::TwinFlyby,
    ];

    pub fn from_id(id: u32) -> Self {
        match id {
            1 => Scenario::Merger,
            2 => Scenario::HeadOn,
            3 => Scenario::Retrograde,
            4 => Scenario::MinorMerger,
            5 => Scenario::Group,
            6 => Scenario::GrandDesign,
            7 => Scenario::Flyby,
            8 => Scenario::RetrogradeFlyby,
            9 => Scenario::PolarFlyby,
            10 => Scenario::TwinFlyby,
            _ => Scenario::Spiral,
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "0" | "spiral" => Some(Scenario::Spiral),
            "1" | "merger" => Some(Scenario::Merger),
            "2" | "head-on" | "head_on" | "headon" => Some(Scenario::HeadOn),
            "3" | "retrograde" => Some(Scenario::Retrograde),
            "4" | "minor" | "minor-merger" | "minor_merger" => Some(Scenario::MinorMerger),
            "5" | "group" => Some(Scenario::Group),
            "6" | "grand-design" | "grand_design" | "m51" => Some(Scenario::GrandDesign),
            "7" | "flyby" => Some(Scenario::Flyby),
            "8" | "retrograde-flyby" | "retrograde_flyby" => Some(Scenario::RetrogradeFlyby),
            "9" | "polar-flyby" | "polar_flyby" => Some(Scenario::PolarFlyby),
            "10" | "twin-flyby" | "twin_flyby" => Some(Scenario::TwinFlyby),
            _ => None,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Scenario::Spiral => "spiral",
            Scenario::Merger => "merger",
            Scenario::HeadOn => "head-on",
            Scenario::Retrograde => "retrograde",
            Scenario::MinorMerger => "minor-merger",
            Scenario::Group => "group",
            Scenario::GrandDesign => "grand-design",
            Scenario::Flyby => "flyby",
            Scenario::RetrogradeFlyby => "retrograde-flyby",
            Scenario::PolarFlyby => "polar-flyby",
            Scenario::TwinFlyby => "twin-flyby",
        }
    }

    /// Plummer softening length for this scenario. Disk and flyby setups keep the
    /// sharper spiral softening so the main disk still swing-amplifies.
    pub fn softening(self) -> f32 {
        if self.is_disk_family() {
            disk::SPIRAL_SOFTENING
        } else {
            galaxies::MERGER_SOFTENING
        }
    }

    /// Whether this scenario seeds a dissipative gas population.
    pub fn has_gas(self) -> bool {
        self.is_disk_family()
    }

    /// Whether the renderer colours stars by live galactocentric radius (true)
    /// rather than per-body galaxy-of-origin tint (false).
    pub fn uses_radius_color(self) -> bool {
        self.is_disk_family()
    }

    fn is_disk_family(self) -> bool {
        matches!(
            self,
            Scenario::Spiral
                | Scenario::GrandDesign
                | Scenario::Flyby
                | Scenario::RetrogradeFlyby
                | Scenario::PolarFlyby
                | Scenario::TwinFlyby
        )
    }

    /// Generate `count` initial bodies using default gas and bulge fractions.
    pub fn generate(self, count: u32, temp: f32, halo_kind: HaloKind) -> Vec<Particle> {
        self.generate_with(
            count,
            temp,
            DEFAULT_GAS_FRACTION,
            DEFAULT_BULGE_FRAC,
            halo_kind,
            DEFAULT_PIECE_SECS,
        )
    }

    /// As [`Self::generate`], with explicit gas/bulge fractions and composed-piece length.
    pub fn generate_with(
        self,
        count: u32,
        temp: f32,
        gas_fraction: f32,
        bulge_frac: f32,
        halo_kind: HaloKind,
        duration_secs: f32,
    ) -> Vec<Particle> {
        let star_mass = disk::STAR_MASS * NUM_PARTICLES as f32 / count as f32;
        match self {
            Scenario::Spiral => {
                disk::generate_disk(count, temp, gas_fraction, bulge_frac, halo_kind, star_mass)
            }
            Scenario::Merger => galaxies::generate_merger(count, temp, star_mass),
            Scenario::HeadOn => galaxies::generate_head_on(count, temp, star_mass),
            Scenario::Retrograde => galaxies::generate_retrograde(count, temp, star_mass),
            Scenario::MinorMerger => galaxies::generate_minor(count, temp, star_mass),
            Scenario::Group => galaxies::generate_group(count, temp, star_mass),
            Scenario::GrandDesign => flyby::generate_grand_design(
                count,
                temp,
                gas_fraction,
                bulge_frac,
                halo_kind,
                star_mass,
            ),
            Scenario::Flyby => flyby::generate_flyby(
                count,
                temp,
                gas_fraction,
                bulge_frac,
                halo_kind,
                star_mass,
                duration_secs,
            ),
            Scenario::RetrogradeFlyby => flyby::generate_retrograde_flyby(
                count,
                temp,
                gas_fraction,
                bulge_frac,
                halo_kind,
                star_mass,
            ),
            Scenario::PolarFlyby => flyby::generate_polar_flyby(
                count,
                temp,
                gas_fraction,
                bulge_frac,
                halo_kind,
                star_mass,
            ),
            Scenario::TwinFlyby => flyby::generate_twin_flyby(
                count,
                temp,
                gas_fraction,
                bulge_frac,
                halo_kind,
                star_mass,
            ),
        }
    }
}

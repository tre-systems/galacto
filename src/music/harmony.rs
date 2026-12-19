//! Musical scales, concert-pitch conversion, and per-scenario modal character.

use super::DRONE_VOICES;
use crate::scenarios::Scenario;

/// A4 (MIDI 69) = 440 Hz, the standard MIDI/concert-pitch anchor.
const A4_HZ: f32 = 440.0;

/// Monotonic MIDI-to-Hz conversion, with +12 semitones doubling the frequency.
pub fn midi_to_hz(midi: f32) -> f32 {
    A4_HZ * 2.0_f32.powf((midi - 69.0) / 12.0)
}

// Scale degrees as semitone offsets within one octave.
const PENTATONIC_MAJOR: &[i32] = &[0, 2, 4, 7, 9];
const LYDIAN: &[i32] = &[0, 2, 4, 6, 7, 9, 11];
const DORIAN: &[i32] = &[0, 2, 3, 5, 7, 9, 10];
const PHRYGIAN: &[i32] = &[0, 1, 3, 5, 7, 8, 10];
const AEOLIAN: &[i32] = &[0, 2, 3, 5, 7, 8, 10];

/// The musical character a scenario maps to: scale, tonal centre, pad chord
/// intervals above the root, base activity multiplier, and base brightness.
pub(super) struct Character {
    pub(super) scale: &'static [i32],
    pub(super) root_midi: f32,
    pub(super) drone: [f32; DRONE_VOICES],
    pub(super) activity: f32,
    pub(super) brightness: f32,
}

pub(super) fn character(scenario: Scenario) -> Character {
    match scenario {
        Scenario::Spiral => Character {
            scale: PENTATONIC_MAJOR,
            root_midi: 50.0,
            drone: [0.0, 7.0, 12.0],
            activity: 0.7,
            brightness: 0.72,
        },
        Scenario::GrandDesign | Scenario::Flyby => Character {
            scale: LYDIAN,
            root_midi: 50.0,
            drone: [0.0, 7.0, 16.0],
            activity: 0.8,
            brightness: 0.82,
        },
        Scenario::RetrogradeFlyby => Character {
            scale: DORIAN,
            root_midi: 49.0,
            drone: [0.0, 7.0, 14.0],
            activity: 0.85,
            brightness: 0.68,
        },
        Scenario::PolarFlyby => Character {
            scale: LYDIAN,
            root_midi: 52.0,
            drone: [0.0, 7.0, 14.0],
            activity: 0.82,
            brightness: 0.86,
        },
        Scenario::TwinFlyby => Character {
            scale: PENTATONIC_MAJOR,
            root_midi: 52.0,
            drone: [0.0, 7.0, 16.0],
            activity: 0.84,
            brightness: 0.88,
        },
        Scenario::Merger | Scenario::Group => Character {
            scale: DORIAN,
            root_midi: 48.0,
            drone: [0.0, 7.0, 15.0],
            activity: 1.0,
            brightness: 0.5,
        },
        Scenario::Retrograde => Character {
            scale: DORIAN,
            root_midi: 47.0,
            drone: [0.0, 7.0, 14.0],
            activity: 1.0,
            brightness: 0.45,
        },
        Scenario::MinorMerger => Character {
            scale: AEOLIAN,
            root_midi: 46.0,
            drone: [0.0, 7.0, 15.0],
            activity: 0.9,
            brightness: 0.42,
        },
        Scenario::HeadOn => Character {
            scale: PHRYGIAN,
            root_midi: 45.0,
            drone: [0.0, 6.0, 13.0],
            activity: 1.2,
            brightness: 0.34,
        },
    }
}

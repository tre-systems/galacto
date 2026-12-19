//! Web Audio rendering for the generative galaxy soundscape.
//!
//! Everything is synthesized — no sample files or external sources. The pure
//! [`MusicEngine`] decides *what* to play from [`GalaxyState`]; this module owns
//! the shared [`Graph`] (live `AudioEngine` and offline `render_offline`) and
//! look-ahead note scheduling.

mod dsp;
mod graph;

use crate::music::{GalaxyState, MusicEngine};
use crate::utils::console_log;
use dsp::lfo;
use graph::Graph;
use wasm_bindgen::JsCast;
use web_sys::{AudioBuffer, AudioContext, BaseAudioContext, OfflineAudioContext};

/// Look-ahead window (seconds) for sample-accurate scheduling ahead of the clock.
const LOOKAHEAD_SEC: f64 = 0.25;
/// Cap on grid steps scheduled in one frame, bounding catch-up after a stall.
const MAX_STEPS_PER_FRAME: u32 = 12;
/// Master level at full volume.
pub const MASTER_LEVEL: f32 = 0.32;
/// Generative engine seed — fixed so a given visual sequence sounds reproducible.
pub const ENGINE_SEED: u64 = 0x6A1AC701;
/// Extra seconds rendered past the recorded timeline for reverb/echo tails.
const EXPORT_TAIL_SEC: f64 = 6.0;

/// Owns the real-time AudioContext, the node graph, and the generative engine.
pub struct AudioEngine {
    ctx: AudioContext,
    graph: Graph,
    engine: MusicEngine,
    next_note_time: f64,
    enabled: bool,
    fade_until: Option<f64>,
    volume: f32,
    muted: bool,
    /// Read-only pulse telemetry surfaced back to `VisualPulse` (strictly subordinate
    /// and never feeding the simulation).
    pad_energy: f32,
    pending_note_onset: f32,
}

impl AudioEngine {
    /// Build the audio graph and start the (silent) drone. Must be called inside
    /// a user gesture.
    pub fn new() -> Option<Self> {
        Self::with_context(AudioContext::new().ok()?, None)
    }

    #[cfg(feature = "performance-host")]
    pub fn hosted(ctx: AudioContext, output: &web_sys::AudioNode) -> Option<Self> {
        Self::with_context(ctx, Some(output))
    }

    fn with_context(ctx: AudioContext, output: Option<&web_sys::AudioNode>) -> Option<Self> {
        let _ = ctx.resume();
        let graph = Graph::build(&ctx)?;
        if let Some(output) = output {
            graph.breath_gain.disconnect().ok()?;
            graph.breath_gain.connect_with_audio_node(output).ok()?;
        }
        let next_note_time = ctx.current_time();
        console_log!("🔊 Audio engine ready.");
        Some(Self {
            ctx,
            graph,
            engine: MusicEngine::new(ENGINE_SEED),
            next_note_time,
            enabled: false,
            fade_until: None,
            volume: 1.0,
            muted: false,
            pad_energy: 0.0,
            pending_note_onset: 0.0,
        })
    }

    fn target_level(&self) -> f32 {
        if self.enabled && !self.muted {
            MASTER_LEVEL * self.volume
        } else {
            0.0
        }
    }

    pub fn resume(&self) {
        let _ = self.ctx.resume();
    }

    pub fn is_running(&self) -> bool {
        self.ctx.state() == web_sys::AudioContextState::Running
    }

    pub fn set_enabled(&mut self, on: bool) {
        if self.fade_until.is_some() && on {
            return;
        }
        self.fade_until = None;
        self.enabled = on;
        let now = self.ctx.current_time();
        if on {
            let _ = self.ctx.resume();
        }
        let _ = self
            .graph
            .master_gain
            .gain()
            .set_target_at_time(self.target_level(), now, 0.8);
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        if self.fade_until.is_some() {
            return;
        }
        let now = self.ctx.current_time();
        let _ = self
            .graph
            .master_gain
            .gain()
            .set_target_at_time(self.target_level(), now, 0.1);
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        if self.fade_until.is_some() {
            if muted {
                let gain = self.graph.master_gain.gain();
                let now = self.ctx.current_time();
                let _ = gain.cancel_scheduled_values(now);
                let _ = gain.set_target_at_time(0.0, now, 0.1);
            }
            return;
        }
        let now = self.ctx.current_time();
        let _ = self
            .graph
            .master_gain
            .gain()
            .set_target_at_time(self.target_level(), now, 0.1);
    }

    /// Controller transport fade using the existing master gain.
    pub fn fade_out(&mut self) {
        if !self.enabled || self.fade_until.is_some() {
            return;
        }
        let now = self.ctx.current_time();
        let gain = self.graph.master_gain.gain();
        let value = gain.value();
        let _ = gain.cancel_scheduled_values(now);
        let _ = gain.set_value_at_time(value, now);
        let _ = gain.linear_ramp_to_value_at_time(0.0, now + 8.0);
        self.fade_until = Some(now + 8.0);
    }

    pub fn transport(&self) -> [f64; 4] {
        [
            f64::from(self.enabled),
            f64::from(self.fade_until.is_some()),
            f64::from(self.is_running()),
            f64::from(self.graph.master_gain.gain().value()),
        ]
    }

    pub fn wants_core_stats(&self) -> bool {
        self.enabled && !self.muted
    }

    /// Drain the latest note-onset impulse and read current pad energy (0..1) for
    /// the subtle audio-reactive bloom/exposure pulse. Both are zero when silent.
    pub fn take_visual_pulse(&mut self) -> (f32, f32) {
        let onset = self.pending_note_onset;
        self.pending_note_onset = 0.0;
        if self.enabled && !self.muted && self.is_running() {
            let level = self.volume.clamp(0.0, 1.0).sqrt();
            (onset * level, self.pad_energy * level)
        } else {
            (0.0, 0.0)
        }
    }

    /// Apply this frame's visual state: glide drone/texture and schedule due notes.
    pub fn update(&mut self, state: &GalaxyState) {
        let now = self.ctx.current_time();
        if self.fade_until.is_some_and(|end| now >= end) {
            self.fade_until = None;
            self.enabled = false;
            let gain = self.graph.master_gain.gain();
            let _ = gain.cancel_scheduled_values(now);
            let _ = gain.set_value_at_time(0.0, now);
        }
        let t = now as f32;
        let lfo_a = lfo(t, 0.085, 0.0); // ~74 s period
        let lfo_b = lfo(t, 0.047, 1.7); // ~134 s period, offset

        let d = self.engine.drone(state);
        self.pad_energy = self.graph.apply_drone(&d, self.enabled, now);
        let tx = self.engine.texture(state, lfo_a, lfo_b);
        self.graph.apply_texture(&d, &tx, self.enabled, now);
        self.graph.apply_master_brightness(d.cutoff_hz, now);

        if self.enabled && !state.paused {
            self.schedule_ahead(now, state);
        } else if self.next_note_time < now {
            self.next_note_time = now + 0.1;
        }
    }

    fn schedule_ahead(&mut self, now: f64, state: &GalaxyState) {
        if self.next_note_time < now {
            self.next_note_time = now + 0.05;
        }
        let horizon = now + LOOKAHEAD_SEC;
        let mut notes = Vec::new();
        let mut steps = 0;
        while self.next_note_time < horizon && steps < MAX_STEPS_PER_FRAME {
            let t = self.next_note_time;
            notes.clear();
            self.engine.generate_step(state, &mut notes);
            for ev in &notes {
                self.graph.trigger(&self.ctx, ev, t);
                self.pending_note_onset = self.pending_note_onset.max(ev.velocity).min(1.0);
            }
            self.next_note_time = t + self.engine.step_seconds(state);
            steps += 1;
        }
    }
}

/// Render a composed-piece automation timeline to stereo `f32` offline via the
/// shared [`Graph`].
pub async fn render_offline(
    timeline: &[(f64, GalaxyState)],
    sample_rate: u32,
    render_level: f32,
    note_seed: u64,
) -> Option<(Vec<f32>, Vec<f32>)> {
    if timeline.len() < 2 {
        return None;
    }
    let duration = timeline[timeline.len() - 1].0;
    let length = ((duration + EXPORT_TAIL_SEC) * sample_rate as f64).ceil() as u32;
    let octx = OfflineAudioContext::new_with_number_of_channels_and_length_and_sample_rate(
        2,
        length,
        sample_rate as f32,
    )
    .ok()?;
    let base: &BaseAudioContext = octx.as_ref();
    let graph = Graph::build(base)?;
    graph.master_gain.gain().set_value(render_level);

    let mut engine = MusicEngine::new(note_seed);

    for (t, state) in timeline {
        let tf = *t as f32;
        let lfo_a = lfo(tf, 0.085, 0.0);
        let lfo_b = lfo(tf, 0.047, 1.7);
        let d = engine.drone(state);
        graph.apply_drone(&d, true, *t);
        let tx = engine.texture(state, lfo_a, lfo_b);
        graph.apply_texture(&d, &tx, true, *t);
        graph.apply_master_brightness(d.cutoff_hz, *t);
    }

    let mut next = timeline[0].0;
    let mut idx = 0usize;
    let mut notes = Vec::new();
    while next < duration {
        while idx + 1 < timeline.len() && timeline[idx + 1].0 <= next {
            idx += 1;
        }
        let state = &timeline[idx].1;
        notes.clear();
        engine.generate_step(state, &mut notes);
        for ev in &notes {
            graph.trigger(base, ev, next);
        }
        next += engine.step_seconds(state);
    }

    let rendered = wasm_bindgen_futures::JsFuture::from(octx.start_rendering().ok()?)
        .await
        .ok()?;
    let buffer: AudioBuffer = rendered.dyn_into().ok()?;
    let left = buffer.get_channel_data(0).ok()?;
    let right = buffer.get_channel_data(1).ok()?;
    Some((left, right))
}

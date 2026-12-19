//! Shared Web Audio node graph used by both live playback and offline WAV rendering.

use super::dsp::{
    bandpass, breathing, compressor, connect, connect_param, gain, highpass, lowpass,
    make_impulse_response, make_noise_buffer, octave_up_shaper, panner, ramp, tape_saturator,
    voice_spread,
};
use crate::music::{DroneTarget, NoteEvent, TextureTarget, Waveform, DRONE_VOICES};
use web_sys::{
    AudioBufferSourceNode, BaseAudioContext, BiquadFilterNode, ConvolverNode, GainNode,
    OscillatorNode, OscillatorType, StereoPannerNode,
};

/// High twinkling "starfield" voices tuned to upper harmonics of the pad.
const STAR_VOICES: usize = 5;
const STAR_MULT: [f32; STAR_VOICES] = [8.0, 12.0, 16.0, 24.0, 32.0];
/// Depth (cents) of slow per-voice analog pitch drift on the drone oscillators.
const ANALOG_DRIFT_CENTS: f32 = 4.0;

/// Persistent Web Audio node graph, independent of real-time vs offline context.
pub(super) struct Graph {
    pub(super) master_gain: GainNode,
    master_lp: BiquadFilterNode,
    pub(super) breath_gain: GainNode,
    reverb_in: GainNode,
    reverb_wet: GainNode,
    delay_in: GainNode,
    delay_feedback: GainNode,
    delay_wet: GainNode,
    drone_oscs: Vec<OscillatorNode>,
    drone_gain: GainNode,
    drone_lp: BiquadFilterNode,
    field_pan: StereoPannerNode,
    sub_osc: OscillatorNode,
    sub_gain: GainNode,
    star_oscs: Vec<OscillatorNode>,
    star_lp: BiquadFilterNode,
    star_gain: GainNode,
    shimmer_gain: GainNode,
    noise_gain: GainNode,
    _holds: Vec<AudioBufferSourceNode>,
    _lfos: Vec<OscillatorNode>,
}

struct MasterChain {
    master_gain: GainNode,
    master_lp: BiquadFilterNode,
    breath_gain: GainNode,
}

struct SpaceBuses {
    field_pan: StereoPannerNode,
    reverb_in: GainNode,
    reverb_wet: GainNode,
    delay_in: GainNode,
    delay_feedback: GainNode,
    delay_wet: GainNode,
}

struct DronePad {
    oscs: Vec<OscillatorNode>,
    gain: GainNode,
    lp: BiquadFilterNode,
    lfos: Vec<OscillatorNode>,
}

struct Starfield {
    oscs: Vec<OscillatorNode>,
    lp: BiquadFilterNode,
    gain: GainNode,
    lfos: Vec<OscillatorNode>,
}

impl Graph {
    /// Build the full node graph on `ctx` (real-time or offline).
    pub(super) fn build(ctx: &BaseAudioContext) -> Option<Self> {
        let master = build_master_chain(ctx)?;
        let space = build_space_buses(ctx, &master.master_gain)?;
        let drone = build_drone_pad(ctx, &space.field_pan)?;
        let shimmer_gain = build_shimmer(ctx, &drone.lp, &space.reverb_in)?;
        let (sub_osc, sub_gain) = build_sub_bass(ctx, &master.master_gain)?;
        let starfield = build_starfield(ctx, &space.field_pan)?;
        let (noise_gain, noise_src) = build_noise_bed(ctx, &master.master_gain)?;

        let mut lfos = drone.lfos;
        lfos.extend(starfield.lfos);

        Some(Self {
            master_gain: master.master_gain,
            master_lp: master.master_lp,
            breath_gain: master.breath_gain,
            reverb_in: space.reverb_in,
            reverb_wet: space.reverb_wet,
            delay_in: space.delay_in,
            delay_feedback: space.delay_feedback,
            delay_wet: space.delay_wet,
            drone_oscs: drone.oscs,
            drone_gain: drone.gain,
            drone_lp: drone.lp,
            field_pan: space.field_pan,
            sub_osc,
            sub_gain,
            star_oscs: starfield.oscs,
            star_lp: starfield.lp,
            star_gain: starfield.gain,
            shimmer_gain,
            noise_gain,
            _holds: vec![noise_src],
            _lfos: lfos,
        })
    }

    /// Glide the pad and sub-bass toward `d`. Returns the breathing-modulated pad
    /// energy (`0..1`) for the subtle visual pulse.
    pub(super) fn apply_drone(&self, d: &DroneTarget, on: bool, now: f64) -> f32 {
        let breath = 0.85 + 0.15 * breathing(now as f32);
        for (i, osc) in self.drone_oscs.iter().enumerate() {
            ramp(&osc.frequency(), d.freqs[i], now);
            ramp(&osc.detune(), (i as f32 - 1.0) * d.detune_cents, now);
        }
        ramp(
            &self.drone_lp.frequency(),
            (d.cutoff_hz * 0.45).clamp(110.0, 2400.0),
            now,
        );
        let pad_gain = if on { d.gain * breath } else { 0.0 };
        ramp(&self.drone_gain.gain(), pad_gain, now);
        ramp(
            &self.sub_osc.frequency(),
            (d.freqs[0] * 0.5).clamp(36.0, 120.0),
            now,
        );
        let sub_gain = if on { d.sub_gain * breath } else { 0.0 };
        ramp(&self.sub_gain.gain(), sub_gain, now);
        ((pad_gain + sub_gain) / 0.85).clamp(0.0, 1.0)
    }

    /// Glide the ambient texture (starfield, shimmer, space buses, noise, pan).
    pub(super) fn apply_texture(&self, d: &DroneTarget, tx: &TextureTarget, on: bool, now: f64) {
        ramp(&self.drone_lp.q(), tx.pad_resonance, now);
        ramp(&self.reverb_wet.gain(), tx.reverb_wet, now);
        ramp(&self.delay_wet.gain(), tx.delay_wet, now);
        ramp(&self.delay_feedback.gain(), tx.delay_feedback, now);
        ramp(&self.noise_gain.gain(), tx.noise_gain, now);
        ramp(&self.field_pan.pan(), tx.field_pan, now);
        ramp(
            &self.shimmer_gain.gain(),
            if on { tx.shimmer_gain } else { 0.0 },
            now,
        );
        for (osc, mult) in self.star_oscs.iter().zip(STAR_MULT) {
            ramp(
                &osc.frequency(),
                (d.freqs[0] * mult).clamp(120.0, 2200.0),
                now,
            );
        }
        ramp(&self.star_lp.frequency(), tx.star_cutoff_hz, now);
        ramp(
            &self.star_gain.gain(),
            if on { tx.star_gain } else { 0.0 },
            now,
        );
    }

    /// Whole-mix brightness from zoom plus the coherent ~0.1 Hz breath swell.
    pub(super) fn apply_master_brightness(&self, cutoff_hz: f32, now: f64) {
        let b = breathing(now as f32);
        ramp(
            &self.master_lp.frequency(),
            cutoff_hz * (0.92 + 0.08 * b),
            now,
        );
        ramp(&self.breath_gain.gain(), 0.9 + 0.1 * b, now);
    }

    /// Trigger one synthesized note with a soft fade-in envelope.
    pub(super) fn trigger(&self, ctx: &BaseAudioContext, ev: &NoteEvent, when: f64) {
        let t0 = when.max(ctx.current_time() + 0.005);
        let (osc, env, pan) = match (
            OscillatorNode::new(ctx),
            GainNode::new(ctx),
            StereoPannerNode::new(ctx),
        ) {
            (Ok(o), Ok(g), Ok(p)) => (o, g, p),
            _ => return,
        };
        osc.set_type(match ev.waveform {
            Waveform::Sine => OscillatorType::Sine,
            Waveform::Triangle => OscillatorType::Triangle,
        });
        let _ = osc.frequency().set_value_at_time(ev.freq, t0);
        pan.pan().set_value(ev.pan.clamp(-1.0, 1.0));

        let dur = ev.duration as f64;
        let attack = (dur * 0.5).min(0.6);
        let peak = (ev.velocity * 0.4).max(0.0008);
        let g = env.gain();
        let _ = g.set_value_at_time(0.0001, t0);
        let _ = g.linear_ramp_to_value_at_time(peak, t0 + attack);
        let _ = g.exponential_ramp_to_value_at_time(0.0006, t0 + dur);

        connect(&osc, &env);
        connect(&env, &pan);
        connect(&pan, &self.master_gain);
        connect(&pan, &self.reverb_in);
        connect(&pan, &self.delay_in);

        let _ = osc.start_with_when(t0);
        let _ = osc.stop_with_when(t0 + dur + 0.1);
    }
}

fn build_master_chain(ctx: &BaseAudioContext) -> Option<MasterChain> {
    let master_gain = gain(ctx, 0.0)?;
    let master_hp = highpass(ctx, 28.0, 0.707)?;
    let saturator = tape_saturator(ctx)?;
    let master_lp = lowpass(ctx, 1400.0, 0.7)?;
    let comp = compressor(ctx)?;
    let breath_gain = gain(ctx, 1.0)?;

    connect(&master_gain, &master_hp);
    connect(&master_hp, &saturator);
    connect(&saturator, &master_lp);
    connect(&master_lp, &comp);
    connect(&comp, &breath_gain);
    connect(&breath_gain, &ctx.destination());

    Some(MasterChain {
        master_gain,
        master_lp,
        breath_gain,
    })
}

fn build_space_buses(ctx: &BaseAudioContext, master_gain: &GainNode) -> Option<SpaceBuses> {
    let field_pan = StereoPannerNode::new(ctx).ok()?;
    connect(&field_pan, master_gain);

    let reverb_in = gain(ctx, 1.0)?;
    connect(&field_pan, &reverb_in);
    let convolver = ConvolverNode::new(ctx).ok()?;
    convolver.set_normalize(true);
    if let Some(ir) = make_impulse_response(ctx, 8.0) {
        convolver.set_buffer(Some(&ir));
    }
    let reverb_lp = lowpass(ctx, 1900.0, 0.5)?;
    let reverb_wet = gain(ctx, 0.6)?;
    connect(&reverb_in, &convolver);
    connect(&convolver, &reverb_lp);
    connect(&reverb_lp, &reverb_wet);
    connect(&reverb_wet, master_gain);

    let delay_in = gain(ctx, 1.0)?;
    let delay = ctx.create_delay_with_max_delay_time(2.0).ok()?;
    delay.delay_time().set_value(0.55);
    let delay_tone = lowpass(ctx, 1600.0, 0.7)?;
    let delay_feedback = gain(ctx, 0.4)?;
    let delay_wet = gain(ctx, 0.22)?;
    connect(&delay_in, &delay);
    connect(&delay, &delay_tone);
    connect(&delay_tone, &delay_feedback);
    connect(&delay_feedback, &delay);
    connect(&delay_tone, &delay_wet);
    connect(&delay_wet, master_gain);

    Some(SpaceBuses {
        field_pan,
        reverb_in,
        reverb_wet,
        delay_in,
        delay_feedback,
        delay_wet,
    })
}

fn build_drone_pad(ctx: &BaseAudioContext, field_pan: &StereoPannerNode) -> Option<DronePad> {
    let drone_gain = gain(ctx, 0.0)?;
    let lp = lowpass(ctx, 600.0, 0.6)?;
    connect(&drone_gain, &lp);
    connect(&lp, field_pan);

    let mut oscs = Vec::with_capacity(DRONE_VOICES);
    let mut lfos = Vec::with_capacity(DRONE_VOICES);
    for i in 0..DRONE_VOICES {
        let osc = OscillatorNode::new(ctx).ok()?;
        osc.set_type(if i == 0 {
            OscillatorType::Sine
        } else {
            OscillatorType::Triangle
        });
        osc.frequency().set_value(110.0);
        osc.detune().set_value((i as f32 - 1.0) * 5.0);

        let drift = OscillatorNode::new(ctx).ok()?;
        drift.set_type(OscillatorType::Sine);
        drift.frequency().set_value(0.027 + 0.019 * i as f32);
        let drift_depth = gain(ctx, ANALOG_DRIFT_CENTS)?;
        connect(&drift, &drift_depth);
        connect_param(&drift_depth, &osc.detune());
        let _ = drift.start();
        lfos.push(drift);

        let voice_pan = panner(ctx, voice_spread(i))?;
        connect(&osc, &voice_pan);
        connect(&voice_pan, &drone_gain);
        let _ = osc.start();
        oscs.push(osc);
    }

    Some(DronePad {
        oscs,
        gain: drone_gain,
        lp,
        lfos,
    })
}

fn build_shimmer(
    ctx: &BaseAudioContext,
    drone_lp: &BiquadFilterNode,
    reverb_in: &GainNode,
) -> Option<GainNode> {
    let shaper = octave_up_shaper(ctx)?;
    let band = bandpass(ctx, 1800.0, 0.45)?;
    let shimmer_gain = gain(ctx, 0.0)?;
    connect(drone_lp, &shaper);
    connect(&shaper, &band);
    connect(&band, &shimmer_gain);
    connect(&shimmer_gain, reverb_in);
    Some(shimmer_gain)
}

fn build_sub_bass(
    ctx: &BaseAudioContext,
    master_gain: &GainNode,
) -> Option<(OscillatorNode, GainNode)> {
    let sub_osc = OscillatorNode::new(ctx).ok()?;
    sub_osc.set_type(OscillatorType::Sine);
    sub_osc.frequency().set_value(55.0);
    let sub_lp = lowpass(ctx, 120.0, 0.5)?;
    let sub_gain = gain(ctx, 0.0)?;
    connect(&sub_osc, &sub_lp);
    connect(&sub_lp, &sub_gain);
    connect(&sub_gain, master_gain);
    let _ = sub_osc.start();
    Some((sub_osc, sub_gain))
}

fn build_starfield(ctx: &BaseAudioContext, field_pan: &StereoPannerNode) -> Option<Starfield> {
    let lp = lowpass(ctx, 2200.0, 0.5)?;
    let star_gain = gain(ctx, 0.0)?;
    connect(&lp, &star_gain);
    connect(&star_gain, field_pan);

    let mut oscs = Vec::with_capacity(STAR_VOICES);
    let mut lfos = Vec::with_capacity(STAR_VOICES);
    for i in 0..STAR_VOICES {
        let osc = OscillatorNode::new(ctx).ok()?;
        osc.set_type(OscillatorType::Sine);
        osc.frequency().set_value(880.0);
        osc.detune().set_value((i as f32 - 2.0) * 4.0);

        let voice_gain = gain(ctx, 0.5)?;
        connect(&osc, &voice_gain);
        connect(&voice_gain, &lp);

        let lfo = OscillatorNode::new(ctx).ok()?;
        lfo.set_type(OscillatorType::Sine);
        lfo.frequency().set_value(0.05 + 0.031 * i as f32);
        let depth = gain(ctx, 0.5)?;
        connect(&lfo, &depth);
        connect_param(&depth, &voice_gain.gain());
        let _ = lfo.start();
        let _ = osc.start();
        oscs.push(osc);
        lfos.push(lfo);
    }

    Some(Starfield {
        oscs,
        lp,
        gain: star_gain,
        lfos,
    })
}

fn build_noise_bed(
    ctx: &BaseAudioContext,
    master_gain: &GainNode,
) -> Option<(GainNode, AudioBufferSourceNode)> {
    let noise_src = AudioBufferSourceNode::new(ctx).ok()?;
    if let Some(buf) = make_noise_buffer(ctx, 4.0) {
        noise_src.set_buffer(Some(&buf));
    }
    noise_src.set_loop(true);

    let noise_lp = lowpass(ctx, 240.0, 0.4)?;
    let noise_lp2 = lowpass(ctx, 480.0, 0.4)?;
    let noise_gain = gain(ctx, 0.0)?;
    connect(&noise_src, &noise_lp);
    connect(&noise_lp, &noise_lp2);
    connect(&noise_lp2, &noise_gain);
    connect(&noise_gain, master_gain);
    let _ = noise_src.start();

    Some((noise_gain, noise_src))
}

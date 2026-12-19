//! Offline WAV export packaging for composed cinematic arrangements.

use crate::scenarios::Scenario;
use crate::{arrangement, audio, mastering};
use wasm_bindgen::JsValue;

/// Composed-piece render sample rate (keeps BS.1770 loudness coefficients exact).
const EXPORT_SAMPLE_RATE: u32 = 48_000;
/// Sampling cadence for the composed-piece automation timeline (~30 Hz).
const RECORD_DT: f64 = 1.0 / 30.0;
/// Maximum length (seconds) for a composed piece (15 min).
pub(crate) const MAX_RECORD_SEC: f64 = 900.0;

pub(crate) async fn generate_piece_wav(
    scenario: Scenario,
    duration: f64,
    seed: u32,
    target_lufs: f32,
) -> Result<JsValue, JsValue> {
    let arr = arrangement::Arrangement::new(duration, seed, scenario);
    let timeline = arr.timeline(RECORD_DT);
    let sr = EXPORT_SAMPLE_RATE;
    let (left, right) = audio::render_offline(&timeline, sr, audio::MASTER_LEVEL, seed as u64)
        .await
        .ok_or_else(|| JsValue::from_str("Offline audio render failed in this browser."))?;
    let settings = mastering::MasterSettings {
        sample_rate: sr,
        target_lufs,
        true_peak_ceiling_db: -1.0,
    };
    let (ml, mr, report) = mastering::master(&left, &right, &settings);
    let wav = mastering::encode_wav_24(&ml, &mr, sr);
    Ok(build_export_result(&wav, &report, sr))
}

fn format_report(r: &mastering::MasterReport, sr: u32) -> String {
    format!(
        "{:.0}s · {} kHz / 24-bit WAV\nLoudness: {:.1} → {:.1} LUFS ({:+.1} dB)\nTrue peak: {:.1} dBTP · Sample peak: {:.1} dBFS\nStereo: {:.2} correlation · Tonal tilt: {:+.1} dB\n{}",
        r.duration_secs,
        sr / 1000,
        r.lufs_in,
        r.lufs_out,
        r.gain_db,
        r.true_peak_db,
        r.sample_peak_db,
        r.stereo_correlation,
        r.spectral_tilt_db,
        if r.limited {
            "Peak limiter engaged to hold the -1 dBTP ceiling."
        } else {
            "Clean headroom — no limiting needed."
        }
    )
}

fn build_export_result(wav: &[u8], report: &mastering::MasterReport, sr: u32) -> JsValue {
    let obj = js_sys::Object::new();
    let bytes = js_sys::Uint8Array::new_with_length(wav.len() as u32);
    bytes.copy_from(wav);
    let _ = js_sys::Reflect::set(&obj, &"wav".into(), &bytes.into());
    let _ = js_sys::Reflect::set(&obj, &"report".into(), &format_report(report, sr).into());
    let _ = js_sys::Reflect::set(
        &obj,
        &"lufs".into(),
        &JsValue::from_f64(report.lufs_out as f64),
    );
    let _ = js_sys::Reflect::set(
        &obj,
        &"truePeakDb".into(),
        &JsValue::from_f64(report.true_peak_db as f64),
    );
    let _ = js_sys::Reflect::set(
        &obj,
        &"durationSec".into(),
        &JsValue::from_f64(report.duration_secs as f64),
    );
    let _ = js_sys::Reflect::set(&obj, &"sampleRate".into(), &JsValue::from_f64(sr as f64));
    obj.into()
}

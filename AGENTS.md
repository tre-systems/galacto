# Agent Notes

Operational guidance for Claude Code and other repo agents.

## Project

galacto is a browser-based **self-gravitating N-body** galaxy sandbox: 16,384 bodies by default (adjustable up to 10× via the body-count slider) attract each other through an all-pairs gravity sum that runs entirely on the GPU (WebGPU **compute** shaders, workgroup-tiled), drawn with one instanced **billboard** draw. Rust → WebAssembly (single-threaded), `wgpu`/WebGPU, deployed to Cloudflare Pages at [galacto.org](https://galacto.org/). See the [README](README.md) for features and the scenarios.

Read these before substantial work:

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — how the code is organized and how one frame is produced.
- [docs/diagrams/README.md](docs/diagrams/README.md) — the system-overview, frame-loop, and GPU-buffer diagrams.
- [BACKLOG.md](BACKLOG.md) — ordered next work and known constraints.

## Workflow

- Work directly on `main`.
- Check `git status` before editing; preserve unrelated local changes.
- For user-visible code changes the standing flow is: commit, push, watch CI, then smoke-test the live site. Docs-only changes just need commit + push.

## Verification

Fast local gate — mirrors the `.husky/pre-commit` hook and remains the core of CI:

```bash
cargo fmt --check
cargo clippy -- -D warnings
cargo test
cargo check --target wasm32-unknown-unknown
```

- Web build: `npm run build` (wasm-pack `--target web` emits raw output in `pkg/`, then `scripts/assemble-dist.mjs` builds a clean `dist/` from `static/` + the generated JS/WASM, `scripts/cache-bust.mjs` stamps the JS/CSS/WASM/service-worker URLs with `?v=<git-sha>`, and `scripts/verify-build.mjs` checks the deploy artifact).
- Brand rasters: `npm run icons` rasterises `assets/icons/*.svg` → `static/icons/*.png` and `assets/og-card.svg` → `static/og-card.png` (committed; needs librsvg's `rsvg-convert` on PATH — `brew install librsvg`). Re-run after editing those SVGs.
- Local run: `npm run dev` (builds, then serves `dist/` on port 8000). Needs a WebGPU-capable browser.
- Build hardening: `npm run check:js` syntax-checks repo-owned JavaScript, `npm run audit` runs npm + RustSec advisory checks, `npm run smoke` browser-smokes the built `dist/` artifact, and `npm run smoke:live` checks the deployed site (accepting a graceful WebGPU-unsupported page on machines without a usable adapter).
- Diagrams: `npm run diagrams` to render, `npm run check:diagrams` to verify (needs Graphviz on PATH — `brew install graphviz`).
- Never bypass the hook with `--no-verify` unless explicitly asked.

## Architecture Rules

- Keep the three concerns separate: **simulation** (GPU compute), **rendering** (GPU draw), and **input/camera** (CPU).
- All physics lives in `src/shaders/update.wgsl` (the `drift_half`, `compute_accel`, and `kick_drift_half` kernels). The CPU never touches per-body state — the particle and accel buffers are GPU-resident and never read back, with one narrow, sanctioned exception: a throttled, async reduction (`reduce_core`) reads back a tiny aggregate (windowed central mass + radial flux, a few floats) purely to drive the audio. It never feeds the simulation, stays off the per-frame hot path (one readback in flight at a time), and must not grow into per-body readback.
- Gravity is all-pairs and self-gravitating (every body attracts every other), evaluated with workgroup-shared tiles. The body count is adjustable (default `NUM_PARTICLES`, up to `MAX_PARTICLES` = 10×) from the body-count slider: the GPU buffers are allocated once at the maximum and only the active `count` is dispatched, drawn, and read back. Every count must stay a multiple of `WORKGROUP_SIZE` (the tile size) so the tile loop never reads out of bounds — `clamp_particle_count` enforces this. Per-body mass scales as `NUM_PARTICLES / count` in `scenarios.rs` so changing the count refines the same galaxy rather than changing its total mass.
- Each fixed step is a drift–kick–drift leapfrog of three compute passes — `drift_half` (half-step drift), `compute_accel` (all-pairs gravity at the midpoint → accel buffer, plus the static halo force and a Chandrasekhar **dynamical-friction** drag against the halo, ∝ each body's mass so only the heavy cores feel it), then `kick_drift_half` (kick + second half-drift, in place); the render pass then reads the particle buffer. One draw per frame.
- Tunable constants split by concern: the core solver's (`G`, the halo's `HALO_V0` / `HALO_RC` / `NFW_RS` / `NFW_G_MAX`, `FIXED_DT`, surfaced to the shader via the `SimulationParams` uniform) in `src/simulation/types.rs`; the scenario / initial-condition ones (`BULGE_SCALE`, `STAR_MASS`, `DISK_RD`, the per-scenario softenings, the disk stability — `DEFAULT_TEMP` is the default Toomre Q, `toomre_sigma` sets the spiral disk's dispersion from it (with the `TOOMRE_SOFT` softening/thickness correction), `DISP_FRAC` scales the merger disks) in `src/scenarios/`. Keep them there rather than scattering magic numbers across the shaders or generators.
- Keep modules small and single-purpose. Match the existing split rather than growing `lib.rs`.
- The soundscape is driven by a `GalaxyState` assembled each frame from the camera (zoom, rotation speed, and orbit angle), the live sim knobs, and the galaxy's own core dynamics from the four-lane `reduce_core` readback — central mass + radial flux + churn + z-axis angular momentum (`core_spin`), plus a *coherence* derived from them (organized collapse vs. random churn) — so it reacts to what's on screen, not just the controls. Those signals are slew-limited (`ease_slew` in `src/core_signals.rs`) so the sound always glides and never lurches. It's tuned for calm and serene awe per the relaxation research — a slow/sparse note grid (`step_seconds`, ~50–85 steps/minute, at most one note/sparkle per step), soft note onsets, consonant scales, a live subsonic high-pass, and a ~0.1 Hz breathing-cue swell on the bed (`breathing()` in `src/audio/dsp.rs`), with vastness (sub-bass + cavernous reverb + shimmer) carrying the awe; prefer slow expansion over abrupt dynamics. Note onsets and pad energy also drive a restrained, bounded bloom/exposure pulse (`src/visual_pulse.rs` → `PostParams` in `src/postprocess.rs`), strictly subordinate to the simulation. Keep the generative logic (`music.rs`, which emits a `DroneTarget` pad, a `TextureTarget` for the surrounding space, and `NoteEvent`s) free of web/audio dependencies so it stays native-testable; keep all Web Audio (`web-sys`) in `src/audio/`. All sound is synthesized — no sample/wave files or external audio sources. The WAV export follows the same discipline: `audio::render_offline` replays an `Arrangement` `GalaxyState` timeline through the shared `Graph` on an `OfflineAudioContext`, and the mastering/analysis/WAV-encode DSP lives in the pure, native-tested `mastering.rs` (no web/audio deps).

## Code Map

- WASM boundary + render loop: `src/lib.rs` (`#[wasm_bindgen(start)]`, `#[wasm_bindgen]` exports, `animation_frame`, `halt_rendering`) and `src/app.rs` (`AppState` owns all subsystems; drives `update` → `update_audio` → `render`; fixed-step accumulator scales via `set_speed`; live uniform setters vs. re-seed setters; `set_auto_replay`; `set_sound_enabled` / `set_volume` / `set_muted`).
- Pure loop helpers: `src/core_signals.rs` (`ease_slew`, adaptive `CoreSignals`), `src/visual_pulse.rs` (bounded onset/pad exposure+bloom breath), `src/auto_replay.rs` (unattended display fade + re-seed cycle), `src/export_wav.rs` (WAV export packaging).
- WebGPU setup: `src/graphics.rs` (instance → adapter → device/queue → surface config; `resize`, `reconfigure`). No depth buffer — the renderer is additive and order-independent.
- Simulation: `src/simulation/` (`mod.rs` orchestration, `types.rs` solver constants & POD Rust↔WGSL structs, `resources.rs` buffers/pipelines/bind groups, `readback.rs` async 4-lane core-stat readback, `reference.rs` native/test CPU mirror of `update.wgsl` + conservation diagnostics).
- Scenarios / initial conditions: `src/scenarios/` (`mod.rs` `Scenario` enum, `disk.rs` halo-supported exponential disk & bulge, `galaxies.rs` multi-galaxy collisions, `flyby.rs` M51 / retrograde / polar / twin / composed flybys, `tests.rs` unit tests).
- Camera: `src/camera.rs` (pure-Rust orbit camera — scale + rotation; `build_view_projection_matrix`, `billboard_basis`, `autopilot_step`).
- Input: `src/input.rs` (mouse, wheel, touch/pinch, keyboard → camera; pause/reset).
- Units (display only): `src/units.rs` (physical-scale calibration — kpc / km·s⁻¹ / Myr per sim unit, anchored at 0.1 kpc and a 220 km/s halo asymptote; `G = 1` in the sim, so the solver never sees these). Feeds the rotation-curve overlay (`rotation_curve` export → `scenarios::rotation_components`, the disk+bulge+halo decomposition under the live gravity/halo) and the elapsed-time clock (`elapsed_myr`, from `AppState::sim_time`).
- Helpers: `src/utils.rs` (`set_panic_hook`, `console_log!`).
- Core error type: `src/error.rs` (`AppError`); only `lib.rs` / `app.rs` converts it to `JsValue` at the wasm-bindgen boundary.
- Post-processing: `src/postprocess.rs` (HDR `rgba16float` scene target + bloom + `PostParams` uniform for `VisualPulse` and `AutoReplay` fades; rebuilt on resize). Owned by `AppState`, run after the particle pass each frame.
- Music (pure): `src/music.rs` (`MusicEngine` + the `GalaxyState` snapshot → a `DroneTarget` pad (with sub-bass), a `TextureTarget` (starfield, shimmer, reverb/echo/noise levels, pad resonance, orbit-driven stereo bias), and a stream of `NoteEvent`s; maps the visuals to a cosmic ambient soundscape; no web/audio deps, so it unit-tests natively like `scenarios`).
- Audio (Web Audio): `src/audio/` (`mod.rs` `AudioEngine` look-ahead scheduler + `render_offline` + read-only visual pulse telemetry; `graph.rs` context-agnostic `Graph` shared by live and offline paths; `dsp.rs` node builders, procedural reverb IR, noise loop, and slow LFO/breathing helpers. No sample files).
- Arrangement (pure): `src/arrangement.rs` (`Arrangement` — a deterministic `seed`+`duration` cinematic A→B→C arc that drives BOTH the visuals (camera pose + normalised live physics, applied in `app.rs`) and the audio (a synthetic `GalaxyState` timeline rendered offline), so a composed piece's picture and sound stay locked. No web/audio deps; native-tested).
- Mastering (pure): `src/mastering.rs` (offline mastering + analysis DSP on planar stereo `f32` — stereo-balance correction, subsonic high-pass, mono-bass sum, ITU-R BS.1770 integrated-loudness measurement + normalisation to a target LUFS, a look-ahead true-peak limiter to a -1 dBTP ceiling, raised-cosine fades, 24-bit WAV encoding, and a `MasterReport`. No web/audio deps, so it unit-tests natively).
- Headless harness: `examples/headless.rs` (native CPU, headless `wgpu`, or side-by-side `--backend compare` runner over `update.wgsl` and `simulation::reference` for profiling and `--strict` conservation/parity checks).
- Shaders: `src/shaders/update.wgsl` (compute: tiled all-pairs self-gravity + halo + Chandrasekhar dynamical friction + leapfrog integration, in three kernels — `drift_half`, `compute_accel`, `kick_drift_half` (which also dissipates the gas: `vel.w > 0.5` flags gas in `has_gas` scenarios, damped toward circular orbits by `GAS_DAMP`) — plus `reduce_core`, the workgroup tree-reduction of windowed central mass + radial flux for the audio; helpers `halo_vc_sq` / `erf_approx` support the friction term), `src/shaders/render.wgsl` (vertex: project + colour — spiral by live radius (gas, `vel.w > 0.5`, drawn blue), merger by `vel.w` galaxy tint; fragment: brightness/glow), `src/shaders/halo.wgsl` (the optional dark-matter halo overlay: one camera-facing billboard at the origin with a soft radial violet falloff, additive), `src/shaders/post.wgsl` (fullscreen bright-pass / separable blur / tonemap composite).
- Frontend: `static/index.html` (WebGPU support check, loading/error UI, WASM bootstrap, control wiring: scenario dropdown + a restart icon, body-count / speed (reads Myr/s) / disk-temp (Toomre Q) / gas-fraction / bulge-fraction / gravity / star-size / volume sliders, mute button, a grouped **Dark matter halo** section (model dropdown + strength slider (reads km/s) + a Size slider for the scale radius (`set_halo_concentration`, reads kpc) + a Show toggle that drives `set_halo_visible`, and a Curve toggle for the rotation-curve overlay — a `<canvas>` chart fed by the `rotation_curve` / `elapsed_myr` exports, redrawn on gravity/halo/size/bulge changes), a `setupInfoButtons` pass that adds a "?" by each control label (descriptions in one map, a shared popover), a Sentry feedback button (hidden until `sentry.js` attaches the form — `static/sentry.js` loads the feedback-capable SDK bundle and calls `attachTo` only when a DSN is configured), and a draggable cog toggle pinned top-left (the chrome is on the body, so the cog never shifts when the panel opens/closes; position is not persisted) that also closes on an outside click or a scenario switch; a `?compose=SEED&dur=SECONDS[&particles=N]` URL param auto-plays the arrangement (once `is_ready()`) and exposes a headless `window.galacto` API (`isReady` / `whenReady` / `startArrangement` / `setParticleCount` / `fps` / `renderPieceTo`) so the automated pipeline can drive it without the UI — the setters silently no-op until the async WebGPU init finishes, so callers must await readiness; the soundscape auto-starts on the visitor's first interaction; registers the service worker), `static/styles.css`.
- Production scripts: `scripts/produce.mjs` (one command — `npm run produce -- --seed N --duration S` — builds, serves the verified `dist/` artifact, and runs the capture in `--produce` mode → a finished captioned MP4; defaults to a 10-min piece at 4K and `--particles 32768`); `scripts/capture-canvas-video.mjs` (headless-Chrome canvas capture; `--compose <seed>` plays the arrangement, `--particles N` sets the body count, `--produce` also renders the matching audio via `window.galacto.renderPieceTo`, muxes, and adds captions — it samples `window.galacto.fps()` during the record and warns if the rate dropped below target); `scripts/add-video-captions.mjs` (SVG→PNG start/end caption overlays via `rsvg-convert`, HEVC/MP4 out). The three share `scripts/cli.mjs` (arg parsing + a `run` helper); `capture` also takes `--reuse-chunks` to resume from an existing chunk dir without re-recording.
- PWA: `static/site.webmanifest` (+ an identical `manifest.json`), `static/sw.js` (the service worker: precaches the app shell, network-first navigation, stale-while-revalidate assets; `__CACHE_BUST__` → per-deploy cache name), and `static/icons/*.png`. The app installs to the home screen and launches offline. A new worker does **not** `skipWaiting` on its own — it waits, the page shows an "update available" toast (`#update-toast` in `index.html`), and only on the user's click does the page post `SKIP_WAITING` and reload. Social/SEO: `static/og-card.png` + Open Graph / Twitter / canonical meta in `index.html` (canonical domain `galacto.org`) and `static/sitemap.xml`. Brand PNGs come from `assets/*.svg` via `scripts/gen-icons.mjs`.

## Tests

- The crate is `cdylib` + `rlib`, so `cargo test` runs native unit tests with no GPU plus Naga WGSL shader validation (`tests/shaders.rs`). Coverage: `Particle` / `SimulationParams` layout, tile-count invariants, 4-lane readback lifecycle, and CPU solver/conservation checks (`src/simulation/`), camera math (`src/camera.rs`), scenario seeding & flyby contrasts (`src/scenarios/`), core-signal conditioning (`src/core_signals.rs`), visual pulse bounds (`src/visual_pulse.rs`), auto-replay cycling (`src/auto_replay.rs`), the generative music engine (`src/music.rs`), deterministic arrangement (`src/arrangement.rs`), and offline mastering DSP (`src/mastering.rs`).
- For GPU compute validation and profiling without a browser, run `cargo run --release --example headless -- --backend compare --strict`.

## Commits

- Keep messages short and outcome-focused; reference `file.rs:line` where it helps a reader.
- Stage explicit paths.
- On a pre-commit hook failure, fix the issue and make a NEW commit — do not blind-`--amend`; the failed commit did not happen.

## Code Style

- Files preferably under ~200 lines; functions short and focused.
- `rustfmt` + `clippy` clean: fix all warnings. Write idiomatic, concise Rust.
- Organize code by concern (graphics / simulation / camera / input), not by technical layer.

## Docs

- Docs describe the current state in the present tense. Keep history in git, not in docs.
- Diagrams: Graphviz `.dot` rendered to a committed PNG (`npm run diagrams`) for standalone architecture and flow diagrams; Mermaid inline in Markdown for small ones. See [docs/diagrams/README.md](docs/diagrams/README.md).
- Add a BACKLOG item for useful intent that should not be built immediately.

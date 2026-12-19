# galacto — Architecture

> Scope: how the code is organized and how one rendered frame is produced. The codebase is organized into small single-purpose Rust modules and 4 WGSL shaders, and it is GPU-first: all physics runs in compute shaders and never touches the CPU.

![System overview](diagrams/system-overview.png)

## Stack

| Layer            | Choice                          | Notes                                                          |
| ---------------- | ------------------------------- | -------------------------------------------------------------- |
| Language         | Rust (edition 2021)             | ~7k lines of Rust (+ 4 WGSL shaders)                           |
| GPU access       | `wgpu` 29 (WebGPU)              | Compute + render pipelines; `BROWSER_WEBGPU` backend           |
| Shaders          | WGSL                            | `update.wgsl` (compute), `render.wgsl` (billboards), `halo.wgsl` (halo overlay), `post.wgsl` (bloom) |
| Math             | Pure Rust (`src/camera.rs`)     | Self-contained perspective + look-at for the orbit camera      |
| WASM bindings    | `wasm-bindgen` + `web-sys`      | Canvas, events, `requestAnimationFrame`, console               |
| Audio            | Web Audio (`web-sys`)           | Synthesized layered soundscape — drone pad, sub-bass, twinkling starfield, octave-up shimmer, procedural reverb/delay, compressor (no sample files); offline render + pure-Rust mastering to a 24-bit WAV export |
| Build            | `wasm-pack` (`--target web`)    | Emits raw WASM output in `pkg/`; deploy artifact assembled in `dist/` |
| Host             | Cloudflare Pages                | Serves the verified static `dist/` directory                    |
| Scale            | 16,384 self-gravitating bodies (default; adjustable up to 10× = 163,840) | Three compute passes per step (leapfrog: half-drift, all-pairs gravity, kick + half-drift) + one instanced draw |

The toolchain is plain `stable` (`rust-toolchain.toml`) — no nightly, no `build-std`, no threads.

## Repo Layout

```
src/
├── lib.rs               # WASM boundary: #[wasm_bindgen] exports + rAF bootstrap
├── app/
│   ├── mod.rs           # AppState composition root: update/audio/render loop + GalaxyState assembly
│   └── controls.rs      # Live/staged setters, reseed, arrangement playback, audio controls
├── core_signals.rs      # Pure slew-limited core-dynamics conditioning (mass, flux, churn, coherence, spin)
├── visual_pulse.rs      # Pure bounded audio-reactive exposure/bloom envelope
├── auto_replay.rs       # Pure unattended display fade + re-seed state machine
├── export_wav.rs        # Offline WAV export packaging for composed arrangements
├── graphics.rs          # WebGPU init: instance → adapter → device/queue → surface
├── simulation/
│   ├── mod.rs           # Simulation orchestration (compute/render passes, halo overlay, readback)
│   ├── types.rs         # Solver constants, POD Rust↔WGSL structs, CoreStats, HaloKind, Reseed
│   ├── resources.rs     # Buffers, shaders, bind-group layouts, compute/render pipelines
│   ├── readback.rs      # Async readback lifecycle + four-lane partial summation
│   └── reference.rs     # Native/test CPU mirror of update.wgsl + diagnostics (excluded from WASM)
├── scenarios/
│   ├── mod.rs           # Scenario enum (spiral, mergers, M51/retrograde/polar/twin flybys)
│   ├── disk.rs          # Exponential spiral disk, bulge, halo balance, Toomre Q dispersion
│   ├── galaxies.rs      # Compact self-bound galaxy seeding + multi-galaxy collisions
│   ├── flyby.rs         # Grand-design (M51), retrograde, polar, twin, and composed flybys
│   └── tests.rs         # Scenario seeding and physical-contrast unit tests
├── camera.rs            # Orbit camera: scale + rotation → view-projection matrix
├── input.rs             # Mouse / wheel / touch (pinch) / keyboard → camera; pause + reset
├── music/
│   ├── mod.rs           # Pure generative engine: GalaxyState → pad + texture + note events
│   ├── harmony.rs       # Scales, concert-pitch helper, per-scenario modal character
│   └── tests.rs         # Native unit tests for music generation and bounds
├── audio/
│   ├── mod.rs           # Live AudioEngine scheduler + offline render_offline + pulse telemetry
│   ├── graph.rs         # Shared Web Audio node Graph (live + offline)
│   └── dsp.rs           # Web Audio node builders, procedural IR/noise, LFO helpers
├── mastering.rs         # Pure mastering/analysis DSP: LUFS, true-peak limit, 24-bit WAV
├── arrangement.rs       # Pure deterministic cinematic arc → drives visuals + audio for a composed piece
├── utils.rs             # set_panic_hook, console_log! macro
├── error.rs             # AppError — the core's domain error (no JsValue)
├── postprocess.rs       # HDR scene target + bloom + PostParams uniform (pulse/replay fade)
├── units.rs             # Display-only physical units: kpc, km/s, Myr
└── shaders/
    ├── update.wgsl      # Compute: tiled all-pairs self-gravity + leapfrog + 4-lane reduce_core
    ├── render.wgsl      # Billboard vertex + radial-glow fragment (additive)
    ├── halo.wgsl        # Dark-matter halo overlay billboard
    └── post.wgsl        # Fullscreen bright-pass, separable blur, uniform-driven tonemap composite
examples/
└── headless.rs          # Native CPU / headless wgpu / compare validation and profiling runner
static/                  # Frontend: index.html, app.js, styles.css, favicon.svg, _headers
pkg/                     # raw wasm-pack output (git-ignored)
dist/                    # verified deploy root assembled from static/ + pkg/ (git-ignored)
scripts/                 # build assembly/checks, smoke test, diagrams, production capture
```

## Patterns

galacto is small, but nearly every file is an instance of one of a handful of recurring patterns. Naming them once makes the rest of the code predictable; the detailed sections below are each an elaboration of one of these. When adding a feature, first ask which pattern it should fit. If it does not fit any of them, that is a design signal, not just a documentation gap.

**GPU-resident state, near-zero readback.** After the initial upload, every body's position/velocity/mass lives only in a GPU storage buffer (plus a scratch acceleration buffer). The compute passes are the sole writers and the render pass the sole reader; the CPU never reads *per-body* data back. The single exception serves the audio: a throttled `reduce_core` pass collapses all bodies to a few core-statistics scalars (windowed central mass, radial flux) that are copied to a mappable buffer and read back asynchronously — a tiny aggregate, one readback in flight at a time, off the critical path and never fed back into the sim. The CPU's only per-frame writes are the small camera uniform (and, when sliders move, the params uniform).

**Pass-ordered hazards instead of ping-pong.** The all-pairs sum means every body reads every other body's position, so positions must not change mid-sum. Rather than double-buffer the whole particle array (ping-pong), each step runs as separate passes over one buffer: a half-drift moves every body to the step midpoint, `compute_accel` reads those positions and writes a separate `accel` buffer, then the kick + second half-drift reads `accel` and advances each body in place (see Simulation & Physics for the leapfrog). Each body only ever writes its own slot, and every pass boundary makes the previous pass's writes visible to the next read — so a single particle buffer suffices, with the small `accel` buffer as the only extra copy.

**Owning composition root (`AppState`).** One struct (`src/app/`) owns the long-lived subsystems — `Graphics`, `Simulation`, `Camera`, `InputHandler`, `PostProcess`, the optional `AudioEngine`, `CoreSignals`, `VisualPulse`, `AutoReplay`, and the arrangement/autopilot state — and is the only orchestrator. Each frame it calls `update()`, `update_audio()`, then `render()`. Exported setters in `src/lib.rs` mutate `AppState` and delegate narrowly to the owning subsystem. Subsystems never reach for each other; they are wired together only through `AppState`.

**Standalone render loop.** Rust initializes the engine and signals when the first frame can run. The page schedules the next animation frame only after the current WASM call returns successfully. A fatal frame exception or unexpected device loss stops scheduling, leaves the original error reportable, and offers a manual restart at the default particle count. A rejected audio readback alone does not stop the renderer. The loop, resize handler and controls share the same `AppState`; the halt flag is independent of its borrow so a trapped frame is not re-entered. The performance host owns its own frame loop.

**POD structs mirrored Rust ↔ WGSL.** `Particle` and `SimulationParams` are `#[repr(C)]` + `bytemuck::Pod`, byte-for-byte identical to their WGSL `struct` counterparts, so they `cast_slice` straight into buffers with no serialization. `Particle` packs position+mass and velocity into two `vec4`s (`pos_mass`, `vel` = 32 bytes; `vel.w` carries a per-body colour tint, see Rendering); using `vec4` rather than `vec3` sidesteps WGSL's 16-byte `vec3` alignment, so the Rust and WGSL layouts are unambiguous. A native unit test asserts both structs are 32 bytes so the contract can't silently drift. Trailing `u32` pads keep `SimulationParams` 16-byte aligned for a uniform. **The Rust definition and the WGSL definition are one contract and must change together.**

**Upload-once, with explicit re-seed.** The particle buffer is seeded at init and then evolved in place on the GPU; the `accel` buffer is GPU-only scratch. Both are allocated once at `MAX_PARTICLES` (10× the default), so the body-count slider grows the sim without reallocating buffers or bind groups — only the active `count` (a tile multiple) is ever dispatched, drawn, or read back. Re-seeding (the scenario dropdown, the body-count slider, and the Restart button) regenerates the bodies on the CPU and re-uploads the particle buffer via `Simulation::reseed` — an explicit, occasional event, never per-frame. The small uniforms are written more freely: the camera matrix + star size every frame, and the `SimulationParams` uniform whenever the gravity/halo sliders move (`Simulation::set_physics`, no re-seed). Seed-time properties such as disk temperature, gas fraction, bulge fraction, and body count are staged while the user drags and committed only on the re-seed/export boundary.

**Stage, preview, commit.** Controls are split by cost and meaning. Cheap live parameters (gravity, halo strength/size, star size, glow, volume) update uniforms or audio targets immediately. Expensive or seed-defining parameters use paired stage/commit exports (`stage_gas_fraction`/`set_gas_fraction`, `stage_bulge_fraction`/`set_bulge_fraction`, `stage_particle_count`/`set_particle_count`) so the UI and sound can preview intent while the GPU buffers are rebuilt only once, at release. New controls should choose one of these two paths deliberately.

**Labeled resources.** Every buffer, pipeline, bind group, pass, and texture carries a `label: Some(...)` so it is identifiable in browser GPU debuggers and validation messages.

**Derived visuals in-shader (single source of truth).** Brightness and glow are pure functions of a body's speed and position, computed in the shaders and never stored. Colour is too for the spiral disk (by live galactocentric radius); the merger instead reads a fixed per-body tint from `vel.w` (which galaxy it came from), set once at seed time so the two populations stay distinguishable as they mix — a colour-mode flag in the camera uniform selects which. Position + velocity (+ that static tint) is the only per-body state; the rest of appearance is recomputed each frame, so it can never drift out of sync with the simulation.

**Typed boundary snapshots and targets.** Cross-module communication is packaged as small typed structs rather than broad object access. `Simulation::reseed` takes one `Reseed` intent, the audio layer receives a per-frame `GalaxyState`, `music.rs` emits `DroneTarget`, `TextureTarget`, and `NoteEvent`, and `SimulationParams` is the single Rust/WGSL uniform contract. This keeps ownership local: modules exchange compact facts or targets, not handles to each other's internals.

**Pure core, thin platform adapters.** Decision logic stays native-testable when it can. `scenarios.rs` generates initial conditions with no browser dependency; `music.rs` maps a `GalaxyState` to musical targets and notes; `arrangement.rs` defines the deterministic cinematic timeline; `mastering.rs` performs DSP and WAV encoding; Web APIs stay in `lib.rs`, `graphics.rs`, `input.rs`, and `audio.rs`. New logic should start pure, then add the smallest WebGPU/Web Audio/DOM adapter needed.

**Shared definitions across live and offline paths.** When the same concept is used in two execution modes, the definition is shared rather than duplicated. The audio node graph is factored as `audio::Graph`, so live `AudioContext` playback and `OfflineAudioContext` export use the same synthesis topology. `arrangement.rs` drives both the visible camera/physics performance and the offline audio timeline from the same seed + duration. This is the pattern for future production tooling: share the intent, vary only the adapter.

**Deferred input: accumulate, then drain.** DOM event handlers write into one shared `InputState` behind an `Rc<RefCell>` (`src/input.rs`). The frame loop reads that state once per frame: it acts on *level* state (is-rotating) and **drains** *edge* state — the pause/reset flags and the accumulated zoom delta are reset as they are consumed. This decouples asynchronous, bursty event delivery from the synchronous once-per-frame update.

**Retained closures keep listeners alive.** Each `add_event_listener` closure is pushed into the handler's `_closures` vector so it is not dropped at the end of setup — dropping it would silently unregister the listener.

**Display-synced canvas sizing.** A `resize` listener keeps the drawing buffer at the displayed size × `devicePixelRatio` and reconfigures the surface and camera aspect together (`AppState::resize`), so the view fills the window without stretching.

**Compile-time-embedded shaders.** WGSL is brought in with `include_str!`, so shaders are compiled into the WASM; there is no runtime fetch or separate asset to deploy.

**Fullscreen-triangle post passes.** Every bloom/composite step (`src/postprocess.rs`) is a single oversized triangle (3 verts, no vertex buffer) run through one shared `pass()` helper and built by one pipeline-factory closure, so the four passes differ only by entry point and bind groups — the standard cheaper-than-a-quad fullscreen idiom.

**Deterministic seeded initialization.** All initial particle state is generated from a fixed RNG seed (`StdRng::seed_from_u64(42)`), so every page load produces an identical starting configuration.

**All-pairs self-gravity, tiled.** Every body has mass and attracts every other: each body's acceleration is the softened sum over all `N` bodies — `O(N²)` per step. The kernel amortises global-memory reads by staging the bodies in workgroup-shared "tiles": each workgroup loads a tile of positions/masses into shared memory behind a `workgroupBarrier`, then every thread accumulates that tile's pull on its own body. This `O(N²)` cost is why `N` defaults to ~16k (the body-count slider goes to 10×, but each doubling quadruples the per-step work), not the hundreds of thousands a test-particle sim allows — but it is also what makes spiral arms real: in a cold disk, self-gravity amplifies small over-densities into recurrent density-wave spirals rather than the structure being painted on.

**Fixed-timestep accumulator.** The render loop runs at the display's refresh rate, but physics advances in whole `FIXED_DT` (1/60 s) steps: each frame adds the real elapsed time — scaled by the speed-slider multiplier — to an accumulator and runs as many fixed steps as have accumulated, clamped by `MAX_FRAME_DT` plus a count-aware substep budget so a long stall cannot spiral. The speed slider tops out at `MAX_SPEED` (8×) at the default count; at higher counts the effective speed cap shrinks with the square of the body-count ratio, matching the `O(N²)` gravity cost and preventing a high-count catch-up burst from hanging the browser. Step size never changes, so integration accuracy is unaffected and the same seed evolves identically regardless of frame rate — on a given GPU; the massively-parallel all-pairs sum is not bit-reproducible across different hardware, so the long-run trajectory can diverge between machines even though the seeded starting state is identical everywhere.

**Symplectic leapfrog integration with softening.** The step is a drift–kick–drift leapfrog — half-drift `position += velocity · dt/2`, evaluate the acceleration at that midpoint, then `velocity += a · dt` and a second half-drift `position += velocity · dt/2`. It is symplectic and 2nd-order, conserving energy far better than the 1st-order Euler it replaces, so the cold disk and individual orbits hold their structure over many more rotations. A Plummer softening length (the `ε²` in the force sum — see Simulation & Physics) keeps close encounters finite; it is kept small relative to the disk so self-gravity stays sharp enough to spiral, but large enough to damp two-body scattering noise. There is no velocity clamp and no boundary.

**Eased continuous output.** Discontinuous inputs are allowed at the boundaries, but not at the user-facing outputs. Camera/input deltas feed a frame loop, core audio signals pass through `ease_slew`, and Web Audio parameters move with ramps/time constants rather than jumps. The same rule applies visually and musically: if a value is perceived continuously, it should glide unless a deliberate cut is part of the interaction.

**FFI-free core with a `JsValue` boundary.** The engine modules avoid `wasm_bindgen::JsValue` unless they are actually touching the browser. `Graphics::new` returns a domain `AppError` (`src/error.rs`); `Simulation`, `Camera`, `InputHandler`, `MusicEngine`, `Arrangement`, and mastering helpers keep ordinary Rust contracts. `JsValue` is confined to the boundary: `lib.rs` converts domain/browser errors at the `#[wasm_bindgen]` surface, while most UI exports take plain scalars and are infallible, as is the per-frame hot path.

**Patterns to keep leaning into.** The current code is broadly consistent with this catalogue; the pressure points are future work rather than known violations. If `lib.rs`, `simulation.rs`, `scenarios.rs`, `music.rs`, or `audio.rs` gains another independent concern, split it by the same composition-root, pure-core, or adapter pattern instead of just growing the file. Any new GPU readback should look like `reduce_core`: aggregate-only, throttled, asynchronous, typed, and one-way. Any new UI control should choose live uniform/audio update or staged commit explicitly.

## How a Frame Is Produced

![Frame loop: update then render](diagrams/frame-loop.png)

A single `requestAnimationFrame` callback (`animation_frame` in `src/lib.rs`) does three things on the shared `AppState`:

1. **`update(time)`** — let the `InputHandler` apply pending rotate/zoom/reset to the `Camera`, toggle pause if Space was pressed, then add the real frame delta (scaled by the speed multiplier) to the fixed-timestep accumulator and compute how many `FIXED_DT` steps to run this frame (0 when paused).
2. **`update_audio()`** — assemble a `GalaxyState` snapshot from the camera (zoom/rotation), the live sim knobs, and the galaxy's own core dynamics (central mass + radial flux from the latest GPU readback), then let the `AudioEngine` glide the pad, sub-bass, starfield, and effects toward it and schedule any due notes (a no-op until sound is enabled). See [Audio](#audio).
3. **`render()`** — open a command encoder, then:
   - run the **compute passes** once per scheduled step (each its own pass, so later reads see earlier writes): a half-drift advances positions to the step midpoint, `compute_accel` sums the all-pairs gravity there into the accel buffer, then the kick + second half-drift advances every body in place — each over `count / 256` workgroups (64 at the default 16,384);
   - record the **core-statistics reduction** for the audio (`reduce_core`, throttled — skipped while a prior readback is still mapped): a workgroup tree-reduction of windowed central mass + radial flux into a per-workgroup partials buffer (64 entries at the default count), copied to a mappable staging buffer (mapped back asynchronously after submit);
   - run the **particle pass**: write the camera matrix (+ billboard size/aspect) into the camera uniform; if the dark-matter halo overlay is toggled on, draw one additive billboard at the origin (`halo.wgsl`, sized to the active profile's scale radius) first; then issue one instanced draw — a billboard quad per body, `draw(0..4, 0..count)` — additively blended with no depth buffer, into the **HDR scene** target;
   - run the **bloom passes** (`postprocess`): bright-pass + downsample, separable blur (H, V), then a tonemapped composite of scene + bloom into the swapchain;
   - submit, `present()`, and (if the reduction ran) kick off the async map of the staging buffer — its callback sums the partials into `CoreStats` a few frames later.

Then it schedules the next frame. The simulation state lives only in GPU memory between frames — there is no CPU-side particle array after the initial upload.

The core-statistics staging buffer is unmapped after both successful and rejected
map requests, before the in-flight guard is released. A rejected map preserves the
last audio statistics and permits a clean retry without interrupting rendering.
Monitoring reports at most one readback warning per page with the WebGPU backend,
map phase, particle count, and byte range; it does not collect adapter descriptions,
raw GPU messages, or user input. Native lifecycle tests and browser fault injection
cover rejection followed by recovery.
`npm run smoke -- --exercise-readback --reject-map` injects two rejected maps into
a local build and requires successful readbacks afterward. Fault injection is
disabled for remote URLs; `npm run smoke:live -- --exercise-readback` checks real
production readbacks without injecting failures.

## GPU Data Model

`Simulation::new` (`src/simulation/mod.rs`, backed by `src/simulation/resources.rs`) creates the simulation buffers, uniforms, readback staging, and pipelines listed here:

| Resource          | Contents                                          | Usage                                  |
| ----------------- | ------------------------------------------------- | -------------------------------------- |
| Particle buffer   | `MAX_PARTICLES × Particle` (`pos_mass: vec4`, `vel: vec4` — 32 B each; ~5 MB at the 10× max, of which `count` are active) | `STORAGE \| COPY_DST` |
| Accel buffer      | `MAX_PARTICLES × vec4<f32>` scratch accelerations  | `STORAGE` |
| Params buffer     | `SimulationParams { dt, g, softening, particle_count, halo_v0², halo_rc², halo_kind, has_gas }` | `UNIFORM \| COPY_DST` |
| Camera buffer     | view-projection matrix + billboard size / aspect / colour-mode / glow (80 B) | `UNIFORM \| COPY_DST`              |
| Halo viz buffer   | dark-matter halo overlay uniform — camera right/up, colour+intensity, radius (64 B) | `UNIFORM \| COPY_DST` |
| Reductions buffer | `MAX_WORKGROUPS × vec4<f32>` core-statistics partials (mass, flux, churn, z-angular-momentum; one per workgroup), for the audio | `STORAGE \| COPY_SRC` |
| Reduction staging | mappable copy of the reductions buffer, the active `count`'s prefix read back asynchronously | `COPY_DST \| MAP_READ` |

- **Compute bind group** (`@compute` visibility), shared by all four compute pipelines: binding 0 = particle buffer as `storage, read_write`; binding 1 = params as `uniform`; binding 2 = accel buffer as `storage, read_write`; binding 3 = reductions buffer as `storage, read_write`. `compute_accel` reads particles and writes accel; the leapfrog `drift_half` / `kick_drift_half` kernels advance particles in place (the kick reading accel); `reduce_core` reads particles and writes the reductions partials (binding 3 is unused by the other three kernels — a shader may bind a subset of the layout).
- **Render bind group** (`@vertex` visibility): binding 0 = camera as `uniform`; binding 1 = the *same* particle buffer as `storage, read`.

The particle buffer is written by the compute stage and read by the vertex stage, so the data the compute shader just wrote is exactly what the vertex shader reads — no copies, no staging. The vertex shader indexes `particles[instance_index]` directly rather than using a vertex buffer layout. It carries `COPY_DST` because a re-seed — switching scenario, or changing the body count, Toomre Q, gas fraction, or bulge fraction — re-uploads a freshly generated disk into it (`Simulation::reseed`).

## Simulation & Physics

All physics is in `src/shaders/update.wgsl`, driven by the `SimulationParams` uniform (`dt`, `g`, `softening`, `particle_count`). Three kernels run per step — a drift–kick–drift leapfrog — each in its own pass so each sees the previous one's writes:

- **`drift_half`.** Advances each body half a step using its current velocity (`position += velocity · dt/2`) — no force is read, so a freshly seeded scenario needs no primed accelerations. This moves every body to the interval midpoint where gravity is sampled.
- **`compute_accel`.** Each body sums the softened gravitational pull of *every* body, `a = Σ G · mⱼ · dⱼ / (|dⱼ|² + ε²)^{3/2}` (where `dⱼ` is body_j − body_i), and writes it to the accel buffer. The sum is tiled through workgroup-shared memory: each workgroup loads `WORKGROUP_SIZE` bodies into a shared array behind a `workgroupBarrier`, every thread accumulates that tile, then the next tile loads. The self term (`dⱼ = 0`) contributes nothing, so it needs no special case. Finally a static **dark-matter halo** term is added, in one of two profiles selected by `halo_kind`: a **logarithmic** halo `a -= v₀² · pos / (|pos|² + r_c²)` (an unbounded potential that keeps the system bound — debris orbits back — with a flat outer rotation curve), or an **NFW** halo (the cold-dark-matter `ρ ∝ 1/[r(1+r/r_s)²]`, normalised so `v₀` is its peak circular speed) whose rotation curve rises then falls and whose finite potential lets fast debris escape. The spiral seeding mirrors the same formula (`halo_velocity_sq` in `scenarios.rs`) so the disk starts in equilibrium with the active halo. Finally a **Chandrasekhar dynamical-friction** drag against the halo is added, scaled by each body's mass — negligible for the light disk stars, but enough to make the heavy galaxy cores lose orbital energy and sink together (so mergers actually merge); WGSL has no `erf`, so an approximation (`erf_approx`) supplies its velocity factor.
- **`kick_drift_half`.** Reads the midpoint acceleration, applies the whole-step velocity kick (`velocity += a · dt`), then the second half-drift (`position += velocity · dt/2`), writing the body back in place and carrying its `vel.w` colour tint through unchanged. With `drift_half` it forms a symplectic, 2nd-order leapfrog.

`NUM_PARTICLES` must be a multiple of `WORKGROUP_SIZE` (the tile size, 256) so the tile loop never reads past the buffer — a `debug_assert` at init and a native test guard it. Core solver constants live in `src/simulation/types.rs`, in the sim's arbitrary unit system: `G = 1`, the halo `HALO_V0 = 75` / `HALO_RC = 150` (plus `NFW_RS = 70` and `NFW_G_MAX` for the NFW profile), and `FIXED_DT`. The scenario/disk constants — masses, the disk profile, the per-scenario softenings, and the disk-stability tunables (`DEFAULT_TEMP` is the default Toomre Q; `toomre_sigma` sets the spiral disk's dispersion from it with the `TOOMRE_SOFT` softening/thickness correction, while `DISP_FRAC` scales the merger disks) — live with the initial conditions in `src/scenarios/`.

Initial conditions come from a `Scenario` (`src/scenarios/`, seeded `StdRng(42)` → reproducible). The same solver runs for every scenario; they differ only in the seeded bodies and the softening, and all build their disks through the shared `push_disk_star` helper — a single halo-supported spiral disk via `seed_spiral_disk`, or compact self-bound galaxies via `seed_galaxy`. Beyond the spiral disk and multi-galaxy collisions, `src/scenarios/flyby.rs` adds prograde (M51), retrograde, polar, and twin tidal flybys over the same solver. A few representative scenarios:

- **`Scenario::Spiral`** (`generate_disk`) — a compact central bulge spheroid (`BULGE_SCALE`) plus an **exponential disk** of lighter stars (`STAR_MASS`), radii sampled so surface density ∝ e^(−r/`DISK_RD`), thin in `z`. The disk's summed mass dominates its own region (a "maximal disk"), making it spiral-prone. The bulge fraction redistributes a fixed baryonic mass between bulge and disk (`bulge_mass` / `disk_mass`) rather than changing total galaxy mass. Each disk star gets a **prograde circular velocity** (bulge + enclosed disk + the active halo profile, via `circular_velocity`) plus a **random velocity dispersion** set per-radius from the **Toomre stability parameter Q** (`toomre_sigma`: σ_R = Q · 3.36 G Σ(r) / κ(r), with the `TOOMRE_SOFT` softening/thickness correction). Q ≲ 1 fragments into clumps, Q ≫ 2 is a featureless smear, and **spiral arms** (swing amplification) live in the Q ≈ 1–2 sweet spot. A fraction of the disk is tagged as dissipative **gas** — cooled toward circular, in-plane orbits each step (in `kick_drift_half`) so it stays cold, gathers into the arms, and renders blue. Softening is small (`SPIRAL_SOFTENING = 12`) so self-gravity stays sharp.
- **`Scenario::Merger`** (`generate_merger`) — two galaxies, each a heavy core (`CENTER_MASS`) plus a centrally-concentrated disk, placed at `x = ±120` (both at `y = 0`) and given opposite `±20` cross-velocities in `y` — a bound prograde approach, so self-gravity and dynamical friction merge them into one spinning remnant. Each galaxy's bodies carry a fixed `vel.w` tint (0 vs 1) so the render shader can colour the two populations differently and you can watch them mix. Softening is larger (`MERGER_SOFTENING = 25`) so the two heavy cores coalesce instead of locking into a hard binary.
- **`Scenario::GrandDesign`** (`generate_grand_design`) — the M51 setup: a cold `seed_spiral_disk` main galaxy at the origin plus a compact `seed_galaxy` companion (`FLYBY_COMPANION_*`) on a close prograde flyby. The companion's tide draws out a bridge toward it and amplifies a grand-design two-arm pattern, surviving the pass rather than immediately merging. It keeps the sharp `SPIRAL_SOFTENING` so the disk still swing-amplifies.

The scenario dropdown, the body-count slider, the Restart button, and the Toomre Q / gas / bulge sliders all funnel through `Simulation::reseed(queue, Reseed { scenario, temp, gas_fraction, bulge_frac, count, gravity, halo_v0, halo_rc_scale, halo_kind })`, which regenerates the bodies and re-uploads the particle buffer, adopts the new active `count`, *and* rewrites the `SimulationParams` uniform (scenarios use different softening). It restarts the galaxy from fresh initial conditions — switch scenarios freely, change the resolution, or sweep the disk clumpy → spiral → smooth with Toomre Q. (Live gravity, halo strength, and halo size go through `set_physics` instead — a uniform rewrite, no re-seed.)

## Rendering

`src/shaders/render.wgsl` draws each particle as a camera-facing **billboard quad** (instanced: 4 verts × N particles):

- **Vertex** — transform the body's position (`pos_mass.xyz`) by the camera matrix, then offset the four quad corners in clip space to a screen-constant size (divided by aspect so they stay square). Colour comes from a warm-to-cool ramp: the spiral disk maps it from live galactocentric radius (warm yellow-white bulge → cool blue arms), while the merger maps it from each body's `vel.w` (galaxy of origin) so the two populations read distinctly — the camera uniform's colour-mode flag picks which. A slight speed-driven brightness boost is added on top.
- **Fragment** — a soft radial falloff from the quad center (`(1 − d)²`) makes each particle a round glow, scaled down so its per-particle contribution stays modest.

The pipeline uses `TriangleStrip` topology with **additive** blending and **no depth buffer** — additive glow is order-independent and there is no opaque geometry — so overlapping particles accumulate brightness. It renders into an offscreen **HDR** (`rgba16float`) target (cleared to a near-black blue `(0.01, 0.01, 0.05)`) so dense regions can exceed 1.0 before tonemapping.

**Count-aware billboard size.** The per-particle billboard size passed into the camera uniform is scaled by `√(default_count / active_count)` (clamped), so the *total* glow area on screen — the dominant 4K fill-rate cost, and the additive brightness pile-up — stays roughly constant as the body count grows. A denser galaxy therefore reads as **finer detail at a steady frame rate** instead of a heavier, brighter blob; at the default count the scale is 1.0, leaving the established look untouched. This is what lets the production pipeline render 2× bodies at a locked 4K/60 (see [docs/VIDEO_PRODUCTION.md](VIDEO_PRODUCTION.md)); past a few × the default the `O(N²)` gravity, not fill-rate, becomes the limit.

## Post-processing

`src/postprocess.rs` (`src/shaders/post.wgsl`) turns the HDR scene into the final image with a bloom chain, each step a fullscreen pass: a **bright-pass** that box-downsamples to quarter resolution and keeps pixels above a threshold; a **separable Gaussian blur** (horizontal then vertical) on the reduced-resolution bloom buffers; and a **composite** that adds the blurred bloom back to the scene, applies an exposure tonemap (`1 − e^(−c·hdr)`), and writes the swapchain. Composite exposure and bloom strength live in a 16-byte `PostParams` uniform (`@group(1) @binding(1)`), defaulting to `1.3` / `0.35`, modulated gently by `VisualPulse` (subtle onset/pad breath when audio is active) and faded smoothly during unattended `AutoReplay` re-seeds. The scene and bloom targets are rebuilt on resize.

## Camera & Input

`Camera` (`src/camera.rs`) is an orbit camera: it keeps a `scale` (zoom), `rotation_x` / `rotation_y`, and an aspect ratio, and places the eye at `distance = 800 / scale` rotated around the origin, always looking at `(0,0,0)` through a 45° perspective (near 0.1, far 10,000,000 — generous because there is no depth buffer, so far zoom-out never clips). It starts face-on (no rotation, looking down the disk normal) and zoomed out (`scale = 0.7`) so the whole disk sits in frame; `rotation_x` is clamped to ±1.5 rad and `scale` to 0.001–5.0 (distance `800 / scale`, so 160–800000, wide enough to pull right back from the disk). Wheel/pinch zoom maps the device delta through a bounded exponential step, so a notch is a consistent zoom regardless of input device.

A `resize` listener on the window (`src/lib.rs`) keeps the canvas drawing buffer matched to its displayed size × `devicePixelRatio`, calling `AppState::resize` to reconfigure the surface and update the camera aspect — so the view fills the window at native resolution without stretching.

`InputHandler` (`src/input.rs`) registers DOM listeners and translates them into camera intent, polled once per frame: it acts on level state (is-rotating) and drains edge state (the pause/reset flags and accumulated zoom delta). The full input → action mapping (mouse, keyboard, touch, the sliders, and the scenario dropdown) lives in the [README § Controls](../README.md#controls).

## Audio

The optional soundscape is a **cosmic ambient** generator, entirely synthesized — no sample or wave files — and **driven by the visuals**. It splits the same way the rest of the engine does: a pure logic module and a thin platform module.

- **`music.rs` (pure, native-tested).** A `MusicEngine` turns a per-frame `GalaxyState` — assembled by `AppState` from the camera (zoom, rotation speed, and orbit angle), the active `Scenario`, the live knobs, and, as the *primary* drivers, the galaxy's own core dynamics from the GPU readback (`core_mass` = how much mass has gathered at the centre; `core_flux` = matter moving in/out of it; `core_activity` = core churn; `coherence` = whether that motion is an organized collapse/expansion or random thermal churn) — into a `DroneTarget` (the pad's voice pitches, brightness, level, detune, and **sub-bass**), a `TextureTarget` (the surrounding deep space — the **starfield** level/brightness, the octave-up **shimmer**, the reverb/echo depth, the noise bed, the pad resonance, and the orbit-driven **stereo bias**), and a stream of `NoteEvent`s (sparse, scale-quantised "starlight" notes). It maps each scenario to a musical character (a serene major/Lydian for the lone disks; darker, busier Dorian/Phrygian/Aeolian for the collisions), wanders a random walk over that scale for the melody, and scales note probability, register, and loudness with the core's churn and gathered mass. Each slow grid step emits at most one event — either a main note or a high quiet sparkle — so sparkle never doubles the density. It carries no web/audio dependency, so it unit-tests natively like `scenarios.rs`.
- **`audio.rs` (Web Audio).** An `AudioEngine` owns the `AudioContext` and a layered node graph. The sustained bed is a set of detuned drone oscillators — each hard-panned for width — through a low-pass filter, an octave-below **sub-bass** sine for weight, and a high **starfield** of oscillators tuned to the pad's upper harmonics, each twinkling on its own slow LFO. The pad + starfield share a **field panner** that swings with the camera orbit before the master gain → subsonic high-pass → tape saturator → brightness low-pass → compressor → output chain. Three sends colour the space: a convolver **reverb** whose impulse response is **generated in code** (no file) — a dense early-reflection cluster over the first ~170 ms followed by a diffuse tail of xorshift noise shaped by a one-pole low-pass whose cutoff falls over time, so the tail darkens as it decays the way a real hall does (highs absorbed faster than lows) — a band-limited feedback **delay**, and a **shimmer** send that taps the pad through a `2x²−1` waveshaper (a clean octave-up frequency doubler) and a softened band-pass into the reverb. Per note it spins up a fresh oscillator + ADSR envelope + stereo panner, routes it to the master and the reverb/delay sends, and lets the browser reclaim the nodes when the envelope ends. A **look-ahead scheduler** queues notes on the AudioContext clock (not the frame clock), so timing is sample-accurate and frame-rate-independent, with a per-frame cap bounding catch-up after a stall.

**How the visuals drive it.** The galaxy's core dynamics are the centre of it: **central mass** swells the pad's body and the sub-bass and lifts note density; **radial flux** makes the pad breathe — matter collapsing inward raises it into tension, brightens it, and opens the shimmer, while matter streaming back out lets it settle; **core churn** opens the reverb and drives note density; **coherence** focuses the pad into a clear tone when the motion is organized and widens/detunes it into beating when it is random churn. The camera and knobs each take a distinct, legible voice: **zoom** is treated as distance — close is bright and dry, far is dark and cavernous; the **orbit** swings the whole pad + starfield across the stereo field (`sin` of the azimuth); **rotation speed** stirs the delay and detune; **scenario** swaps the scale and pad chord; **gravity** leans the pad pitch; **body count** sets the starfield density; **gas** and **glow** open the air and shimmer; **halo strength/size** deepen the body and the reverb space; **bulge** adds low-end weight. The pad sits two octaves below the scenario root — a deep bed — and its filter resonance, the reverb depth, the shimmer, and the starfield level drift on slow, free-running LFOs, so the space keeps breathing even when the galaxy is momentarily still.

**Always eased, never abrupt.** Two stages keep it cinematic. The core signals are slew-rate-limited as they're built (`ease_slew` in `src/core_signals.rs`), so even a sudden collision spike ramps in over ~2 s rather than snapping; then every Web Audio parameter is moved with a long `set_target_at_time` time constant, so the graph glides between states. Physics → audio stays strictly one-way; only a restrained, bounded exposure/bloom breath (`src/visual_pulse.rs`) feeds back into post-processing.

**Tuned for calm and scale.** The design follows the relaxation literature where it is solid and keeps the article honest where it is aesthetic: a slow, sparse note grid kept in the ~50–85 steps/min range, with at most one note/sparkle per step (never frantic), soft note onsets (long fade-ins, no startle-inducing transients), consonant scales with no repeating melody, and a gentle **~0.1 Hz amplitude swell on the bed** (`breathing()` in `audio.rs`) near the common voluntary HRV-breathing resonance. The swell is a calm cue, not a clinical pacer. The sense of scale comes from *vastness held calm*: the deep but modest sub-bass, the long cavernous reverb, and the shimmer open space while dynamics expand and contract slowly (the breath, the core swells, layers opening as you zoom) rather than through abrupt crescendos. The live graph trims subsonic rumble before compression, and the timbre is kept **warm and low-sharpness for long sessions** — the starfield and shimmer sit below the ear's most fatiguing upper-mid presence region and the starfield twinkles intermittently (each voice dipping to silence) rather than holding steady.

**Lifecycle.** Browsers block an `AudioContext` until a user gesture, so the soundscape starts on the visitor's first interaction: the page arms a one-shot pointer/key/touch/wheel listener that calls the `set_sound_enabled` export, and that first enable constructs the `AudioEngine` inside the gesture so the context is allowed to start (true on-load autoplay is not possible). It is stored as an `Option` on `AppState` (absent until then, or if the browser denies a context — in which case the sim simply runs silent), and enabling ramps the master gain up rather than cutting it in.

**Export — a mastered WAV with no DAW.** `generate_piece(duration, seed, target_lufs)` renders a complete composed arrangement (`src/arrangement.rs`) to a release-ready file, **headlessly** — the production pipeline drives it via `window.galacto.renderPieceTo`; there is no in-app export UI. It builds the piece's automation timeline (`(seconds, GalaxyState)` at ~30 Hz), then `audio::render_offline` rebuilds the *same* node graph (factored out as `Graph`, so live and offline share one definition) on an `OfflineAudioContext` and replays the timeline through it — scheduling the drone/texture automation and the generative notes across the whole duration up front, then rendering faster than real time and glitch-free (no underruns, fixed 48 kHz). The rendered stereo `f32` then goes through `mastering.rs` — pure DSP that mirrors a real mastering session on a finished mixdown: a stereo-balance correction (centres the image when the orbit pan didn't average out over a short take), a subsonic high-pass, the deep bass summed to mono (for translation on phones/mono speakers), **ITU-R BS.1770** integrated-loudness measurement and normalisation to the chosen target LUFS, a stereo-linked **look-ahead true-peak limiter** holding a −1 dBTP ceiling (so it survives lossy-codec inter-sample peaks), and raised-cosine fades — before a 24-bit WAV encode. A `MasterReport` (loudness in/out, true peak, stereo correlation, spectral tilt) comes back with it. The whole render-and-master path is pure enough to unit-test, and runs entirely in WASM; the production pipeline writes the returned bytes to disk. The split keeps the contract clean: real-time playback never tries to be a mastering chain (integrated loudness is a whole-file measurement, and a target-LUFS render is inherently a measure-then-apply pass), so mastering lives on the offline path where it belongs.

**Composed pieces (for video).** Beyond recording a live take, the panel can render a *complete arranged piece* with no recording: `arrangement.rs` is a deterministic cinematic arc (`seed` + `duration`) shaped as the classic ambient A→B→C — a sparse, distant intro; a build where gravity rises so the galaxy gathers, the camera drifts in, and layers enter; a serene awe peak ~two-thirds through; then a dispersing resolution. The arc drives *both* sides from one source: `generate_piece` renders the audio from the arrangement's synthetic `GalaxyState` timeline (`audio::render_offline`, then mastered), while `start_arrangement` plays the *same* arc live — setting the camera pose and pushing the live physics each frame so the on-screen galaxy performs it. Because it's deterministic, a captured video (the page auto-plays the arrangement from a `?compose=SEED&dur=…` URL, loaded by the canvas-capture script) and the offline-mastered audio rendered from the same seed/duration stay locked, and are muxed into the final video (see [Video production](VIDEO_PRODUCTION.md)).

## Performance host integration

`performance/instrument.json` defines API 1 of the versioned source package.
The adapter and `static/controller-bindings.js` own Galacto's parameter mapping.
The host owns the shared XL3 driver/panel, connection, output fades and frame clock.

The optional `performance-host` Cargo feature exposes `src/performance.rs`.
It skips standalone auto-boot and accepts a canvas, shared AudioContext and output
bus. `AudioEngine::hosted` builds the same graph as normal playback and routes its
final output to that bus. The host calls update, audio and rendering together;
it parks the galaxy only when its output gain reaches zero. No source rewriting
is needed at build time. Normal builds use the existing standalone lifecycle.

`npm run smoke -- --exercise-controls` checks that obsolete saved XL3 layout
preferences cannot hide the ordinary controls. The full host integration tests
exercise MIDI, audio fades, staged changes, defaults and three-instrument handovers
in isolated browsers without opening the owner's controller.

## Build & Deploy

- `npm run build` → `wasm-pack build --target web --release --out-dir pkg --out-name galacto` (wasm-opt `-O2` is configured in `Cargo.toml`), then `scripts/assemble-dist.mjs` creates a clean `dist/` from `static/` plus `pkg/galacto.js` and `pkg/galacto_bg.wasm`. `scripts/cache-bust.mjs` stamps the JS/CSS/WASM/service-worker URLs with `?v=<git-sha>`, and `scripts/verify-build.mjs` fails the build if the deploy root is missing required files, still has placeholders, or contains raw `wasm-pack` package artifacts.
- `npm run dev` serves `dist/` locally with `scripts/serve-static.mjs`, and `npm run deploy` ships `dist/` to Cloudflare Pages — see [README § Key Commands](../README.md#key-commands) for the full command table.
- Deploy metadata is checked from source before the web build: `static/site.webmanifest` is the canonical PWA manifest, `static/manifest.json` is a byte-identical compatibility copy, and the committed PWA icons must match the SVG sources in `assets/` (`npm run icons` regenerates icons plus `static/og-card.png`; `npm run check:deploy-metadata` verifies manifest identity, icon drift, and the OG card's 1200×630 dimensions). `scripts/verify-build.mjs` repeats the manifest identity and OG-dimension checks inside `dist/`.
- CI (`.github/workflows/ci-cd.yml`) runs the verification gate on every push/PR, including Naga WGSL parse/validation through `cargo test` (`tests/shaders.rs`), JavaScript syntax checks, deploy-metadata drift checks, npm/Rust advisory checks, a verified web build, and a headless browser smoke test. Pushes to `main` run checks without deploying. An approved manual workflow run with `deploy: true` deploys the checked main branch to Cloudflare Pages. The Pages project/output directory is captured in `wrangler.jsonc`, and the same smoke script can verify production with `npm run smoke:live`.

## What This Architecture Deliberately Does Not Include

- **No server-side simulation state.** The Pages Worker only handles routing and optional fixed-category action counts at `/api/usage` for the `app_usage` dataset.
- **No CPU physics.** All per-body work is on the GPU; the CPU only sets `dt`, the camera, and pause/speed state. Per-body data is never read back — only a tiny core-statistics aggregate, asynchronously and throttled, to drive the audio.
- **No threads.** The WASM is single-threaded — no `rayon`, no `SharedArrayBuffer`. It therefore needs **no** cross-origin-isolation (COOP/COEP) headers. The `_headers` file sets no-cache revalidation plus the site's CSP and other browser-safety headers; the JS glue is cache-busted via `?v=`.
- **No force approximation (yet).** Gravity is the exact all-pairs sum, `O(N²)`. That is what keeps the default body count near ~16k for interactive speed — the body-count slider goes to 10×, but at the top end the ~100× work makes it heavy on most GPUs; a Barnes-Hut tree or particle-mesh/FFT solver would scale to far more bodies cheaply but is a much larger change (see the [backlog](../BACKLOG.md)).
- **Headless reference harness (native only).** `examples/headless.rs` runs the exact `src/shaders/update.wgsl` kernels natively on `wgpu`, the matching pure-Rust reference solver (`src/simulation/reference.rs`), or both side-by-side (`--backend compare`) with fixed-seed scenarios, reporting total energy, angular momentum, half-mass radius, velocity dispersion, `reduce_core` agreement, and step timings. Production buffers remain strictly GPU-resident; only the standalone example maps particle state for validation.
- **No fluid solver or live halo response.** The disk's gas component is a velocity-damping ("sticky gas") stand-in: it dissipates non-circular motion to stay cold and gather into the arms, but has no pressure, no shocks, and no real star formation. Likewise the merger dynamical friction is the analytic Chandrasekhar drag rather than friction emerging from halo particles (the halo is a static background). These are deliberate simplifications of the current model.
- **No WebGL fallback.** The renderer targets WebGPU; `index.html` checks for it up front and shows a "WebGPU not supported" message rather than degrading.
- **One-way audio coupling with a restrained visual pulse.** The soundscape is driven by the visuals — including the bodies' GPU-side core dynamics (central mass, signed radial flux, radial churn, coherence, and net z-axis angular momentum) via the four-lane `reduce_core` readback — and feeds back only a tiny, bounded, slew-limited bloom/exposure breath (`VisualPulse` → `PostParams`) that never touches particle state or geometry.

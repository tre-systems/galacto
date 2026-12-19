//! Native headless simulation/reference harness for validation and profiling.
//!
//! Runs the exact `src/shaders/update.wgsl` kernels on a native `wgpu` device,
//! the matching CPU reference solver (`galacto::simulation::reference`), or both
//! side-by-side (`--backend compare`) with fixed-seed initial conditions.
//!
//! Usage:
//!   cargo run --release --example headless -- --backend compare --scenario grand-design --count 1024 --steps 60 --strict

use galacto::scenarios::{Scenario, DEFAULT_BULGE_FRAC, DEFAULT_GAS_FRACTION, DEFAULT_TEMP};
use galacto::simulation::reference::{self, Diagnostics};
use galacto::simulation::{
    build_params, clamp_particle_count, CoreStats, HaloKind, Particle, SimulationParams, FIXED_DT,
    G, HALO_V0, WORKGROUP_SIZE,
};
use std::future::Future;
use std::sync::mpsc;
use std::task::{Context, Poll, Wake, Waker};
use std::time::Instant;
use wgpu::util::DeviceExt;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Backend {
    Cpu,
    Wgpu,
    Compare,
}

struct Config {
    backend: Backend,
    scenario: Scenario,
    count: u32,
    steps: u32,
    dt: f32,
    temp: f32,
    gas: f32,
    bulge: f32,
    gravity: f32,
    halo_kind: HaloKind,
    halo_v0: f32,
    halo_scale: f32,
    report_every: u32,
    strict: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            backend: Backend::Cpu,
            scenario: Scenario::GrandDesign,
            count: 1024,
            steps: 120,
            dt: FIXED_DT,
            temp: DEFAULT_TEMP,
            gas: DEFAULT_GAS_FRACTION,
            bulge: DEFAULT_BULGE_FRAC,
            gravity: G,
            halo_kind: HaloKind::Logarithmic,
            halo_v0: HALO_V0,
            halo_scale: 1.0,
            report_every: 30,
            strict: false,
        }
    }
}

fn parse_args() -> Result<Config, String> {
    let mut cfg = Config::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut next = || {
            args.next()
                .ok_or_else(|| format!("missing value for {arg}"))
        };
        match arg.as_str() {
            "-h" | "--help" => {
                println!(
                    "galacto headless reference harness\n\
                     Options:\n  \
                     --backend <cpu|wgpu|compare>\n  \
                     --scenario <id|name> (spiral, merger, head-on, retrograde, minor-merger, group, grand-design, flyby, retrograde-flyby, polar-flyby, twin-flyby)\n  \
                     --count <n> (clamped to multiples of {WORKGROUP_SIZE})\n  \
                     --steps <n>\n  \
                     --dt <f32>\n  \
                     --temp <q>\n  \
                     --gas <frac>\n  \
                     --bulge <frac>\n  \
                     --gravity <g>\n  \
                     --halo <log|nfw>\n  \
                     --halo-v0 <v>\n  \
                     --halo-scale <s>\n  \
                     --report-every <n>\n  \
                     --strict"
                );
                std::process::exit(0);
            }
            "--backend" => {
                cfg.backend = match next()?.as_str() {
                    "cpu" => Backend::Cpu,
                    "wgpu" => Backend::Wgpu,
                    "compare" => Backend::Compare,
                    other => return Err(format!("unknown backend: {other}")),
                };
            }
            "--scenario" => {
                let s = next()?;
                cfg.scenario =
                    Scenario::from_name(&s).ok_or_else(|| format!("unknown scenario: {s}"))?;
            }
            "--count" => cfg.count = next()?.parse().map_err(|e| format!("bad --count: {e}"))?,
            "--steps" => cfg.steps = next()?.parse().map_err(|e| format!("bad --steps: {e}"))?,
            "--dt" => cfg.dt = next()?.parse().map_err(|e| format!("bad --dt: {e}"))?,
            "--temp" => cfg.temp = next()?.parse().map_err(|e| format!("bad --temp: {e}"))?,
            "--gas" => cfg.gas = next()?.parse().map_err(|e| format!("bad --gas: {e}"))?,
            "--bulge" => cfg.bulge = next()?.parse().map_err(|e| format!("bad --bulge: {e}"))?,
            "--gravity" => {
                cfg.gravity = next()?.parse().map_err(|e| format!("bad --gravity: {e}"))?;
            }
            "--halo" => {
                cfg.halo_kind = match next()?.to_ascii_lowercase().as_str() {
                    "0" | "log" | "logarithmic" => HaloKind::Logarithmic,
                    "1" | "nfw" => HaloKind::Nfw,
                    other => return Err(format!("unknown halo profile: {other}")),
                };
            }
            "--halo-v0" => {
                cfg.halo_v0 = next()?.parse().map_err(|e| format!("bad --halo-v0: {e}"))?;
            }
            "--halo-scale" => {
                cfg.halo_scale = next()?
                    .parse()
                    .map_err(|e| format!("bad --halo-scale: {e}"))?;
            }
            "--report-every" => {
                cfg.report_every = next()?
                    .parse()
                    .map_err(|e| format!("bad --report-every: {e}"))?;
            }
            "--strict" => cfg.strict = true,
            other => return Err(format!("unknown option: {other}")),
        }
    }
    cfg.count = clamp_particle_count(cfg.count);
    Ok(cfg)
}

struct ThreadWake(std::thread::Thread);
impl Wake for ThreadWake {
    fn wake(self: std::sync::Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let waker = Waker::from(std::sync::Arc::new(ThreadWake(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut fut = std::pin::pin!(future);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(out) => return out,
            Poll::Pending => std::thread::park(),
        }
    }
}

fn print_diag(label: &str, step: u32, d: &Diagnostics, base: &Diagnostics) {
    let de = (d.total_energy - base.total_energy) / base.total_energy.abs().max(1.0);
    let dlz = (d.angular_momentum[2] - base.angular_momentum[2])
        / base.angular_momentum[2].abs().max(1.0);
    let inv_m = 1.0 / d.core_stats.mass.max(1.0);
    println!(
        "[{label}] step={step:5} E={:+.4e} (dE/E={:+.3e}) Lz={:+.4e} (dLz/Lz={:+.3e}) \
         r_half={:6.2} v_disp={:6.2} core_m={:8.1} core_vr={:+.2} core_lz={:+.1} nan={}",
        d.total_energy,
        de,
        d.angular_momentum[2],
        dlz,
        d.half_mass_radius,
        d.velocity_dispersion,
        d.core_stats.mass,
        d.core_stats.flux * inv_m,
        d.core_stats.ang_mom * inv_m,
        d.non_finite_count,
    );
}

fn run_cpu(cfg: &Config, initial: &[Particle], params: &SimulationParams) -> Vec<Particle> {
    let mut particles = initial.to_vec();
    let mut accel = vec![[0.0_f32; 4]; particles.len()];
    let base = reference::measure(&particles, params);
    print_diag("cpu", 0, &base, &base);
    let started = Instant::now();
    for step in 1..=cfg.steps {
        reference::step_leapfrog(&mut particles, &mut accel, params);
        if cfg.report_every > 0 && (step % cfg.report_every == 0 || step == cfg.steps) {
            let d = reference::measure(&particles, params);
            print_diag("cpu", step, &d, &base);
        }
    }
    let elapsed = started.elapsed();
    let ms_per_step = elapsed.as_secs_f64() * 1000.0 / cfg.steps.max(1) as f64;
    println!(
        "[cpu] done: {} steps x {} bodies in {:.2?} ({ms_per_step:.3} ms/step)",
        cfg.steps, cfg.count, elapsed
    );
    particles
}

fn read_buffer_vec<T: bytemuck::Pod>(device: &wgpu::Device, buf: &wgpu::Buffer) -> Vec<T> {
    let slice = buf.slice(..);
    let (tx, rx) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv()
        .expect("map callback dropped")
        .expect("buffer map failed");
    let out = {
        let data = slice.get_mapped_range();
        bytemuck::cast_slice::<u8, T>(&data[..]).to_vec()
    };
    buf.unmap();
    out
}

fn run_wgpu(
    cfg: &Config,
    initial: &[Particle],
    params: &SimulationParams,
) -> Result<(Vec<Particle>, CoreStats), String> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::all(),
        flags: wgpu::InstanceFlags::default(),
        backend_options: wgpu::BackendOptions::default(),
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        display: None,
    });
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .map_err(|e| format!("no headless wgpu adapter: {e:?}"))?;
    let info = adapter.get_info();
    println!(
        "[wgpu] adapter: {} ({:?}, {:?})",
        info.name, info.backend, info.device_type
    );
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        .map_err(|e| format!("request_device failed: {e:?}"))?;

    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Headless Compute Shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../src/shaders/update.wgsl").into()),
    });

    let groups = cfg.count / WORKGROUP_SIZE;
    let p_bytes = (cfg.count as u64) * std::mem::size_of::<Particle>() as u64;
    let r_bytes = (groups as u64) * 16;

    let particle_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Headless Particles"),
        contents: bytemuck::cast_slice(initial),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
    });
    let particle_stage = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Headless Particles Staging"),
        size: p_bytes,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let params_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Headless Params"),
        contents: bytemuck::cast_slice(&[*params]),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let accel_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Headless Accel"),
        size: (cfg.count as u64) * 16,
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    });
    let reductions_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Headless Reductions"),
        size: r_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let reductions_stage = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Headless Reductions Staging"),
        size: r_bytes,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Headless Compute Layout"),
        entries: &[
            storage_entry(0),
            uniform_entry(1),
            storage_entry(2),
            storage_entry(3),
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Headless Pipeline Layout"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let make_pipeline = |entry: &str| {
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        })
    };
    let drift = make_pipeline("drift_half");
    let accel = make_pipeline("compute_accel");
    let kick = make_pipeline("kick_drift_half");
    let reduce = make_pipeline("reduce_core");

    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Headless Compute BG"),
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: particle_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: params_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: accel_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: reductions_buf.as_entire_binding(),
            },
        ],
    });

    let base = reference::measure(initial, params);
    let started = Instant::now();
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("Headless Encoder"),
    });
    for _ in 0..cfg.steps {
        for (pipe, label) in [(&drift, "drift"), (&accel, "accel"), (&kick, "kick")] {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some(label),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(groups, 1, 1);
        }
    }
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("reduce_core"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&reduce);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(groups, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&particle_buf, 0, &particle_stage, 0, p_bytes);
    encoder.copy_buffer_to_buffer(&reductions_buf, 0, &reductions_stage, 0, r_bytes);
    queue.submit(std::iter::once(encoder.finish()));

    let out_particles: Vec<Particle> = read_buffer_vec(&device, &particle_stage);
    let partials: Vec<[f32; 4]> = read_buffer_vec(&device, &reductions_stage);
    let elapsed = started.elapsed();

    let mut gpu_core = CoreStats::default();
    for p in partials {
        gpu_core.mass += p[0];
        gpu_core.flux += p[1];
        gpu_core.activity += p[2];
        gpu_core.ang_mom += p[3];
    }
    let diag = reference::measure(&out_particles, params);
    print_diag("wgpu", cfg.steps, &diag, &base);
    let ms_per_step = elapsed.as_secs_f64() * 1000.0 / cfg.steps.max(1) as f64;
    println!(
        "[wgpu] done: {} steps x {} bodies in {:.2?} ({ms_per_step:.3} ms/step)",
        cfg.steps, cfg.count, elapsed
    );
    Ok((out_particles, gpu_core))
}

fn storage_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: false },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn check_strict(
    cfg: &Config,
    base: &Diagnostics,
    final_diag: &Diagnostics,
    compare: Option<reference::CompareReport>,
    core_rel_err: Option<f64>,
) -> Result<(), String> {
    if final_diag.non_finite_count > 0 {
        return Err(format!(
            "found {} non-finite bodies",
            final_diag.non_finite_count
        ));
    }
    if cfg.halo_v0 == 0.0 && !cfg.scenario.has_gas() {
        let de = ((final_diag.total_energy - base.total_energy) / base.total_energy.abs().max(1.0))
            .abs();
        if de > 5e-3 {
            return Err(format!("conservative energy drift too large: {de:.3e}"));
        }
    }
    if let Some(c) = compare {
        if c.rms_pos_err > 1e-2 || c.rms_vel_err > 1e-2 {
            return Err(format!(
                "wgpu vs cpu diverged: rms_pos={:.3e}, rms_vel={:.3e}",
                c.rms_pos_err, c.rms_vel_err
            ));
        }
    }
    if let Some(err) = core_rel_err {
        if err > 1e-3 {
            return Err(format!("reduce_core mismatch: max_rel_err={err:.3e}"));
        }
    }
    Ok(())
}

fn main() {
    let cfg = parse_args().unwrap_or_else(|e| {
        eprintln!("error: {e}");
        std::process::exit(2);
    });
    let initial = cfg.scenario.generate_with(
        cfg.count,
        cfg.temp,
        cfg.gas,
        cfg.bulge,
        cfg.halo_kind,
        600.0,
    );
    let mut params = build_params(
        cfg.scenario.softening(),
        cfg.gravity,
        cfg.halo_v0,
        cfg.halo_scale,
        cfg.halo_kind,
        cfg.count,
        cfg.scenario.has_gas(),
    );
    params.dt = cfg.dt;
    let base = reference::measure(&initial, &params);

    println!(
        "scenario={} count={} steps={} dt={:.5} halo={:?} v0={} scale={} gas={}",
        cfg.scenario.slug(),
        cfg.count,
        cfg.steps,
        cfg.dt,
        cfg.halo_kind,
        cfg.halo_v0,
        cfg.halo_scale,
        cfg.scenario.has_gas()
    );

    let (final_diag, compare, core_err) = match cfg.backend {
        Backend::Cpu => {
            let out = run_cpu(&cfg, &initial, &params);
            (reference::measure(&out, &params), None, None)
        }
        Backend::Wgpu => {
            let (out, gpu_core) = run_wgpu(&cfg, &initial, &params).unwrap_or_else(|e| {
                eprintln!("wgpu error: {e}");
                std::process::exit(1);
            });
            let cpu_core = reference::reduce_core(&out);
            let rel = core_max_rel_err(gpu_core, cpu_core);
            println!(
                "[wgpu] reduce_core vs cpu: mass=({:.2} vs {:.2}) flux=({:.2} vs {:.2}) \
                 act=({:.2} vs {:.2}) lz=({:.2} vs {:.2}) max_rel={rel:.3e}",
                gpu_core.mass,
                cpu_core.mass,
                gpu_core.flux,
                cpu_core.flux,
                gpu_core.activity,
                cpu_core.activity,
                gpu_core.ang_mom,
                cpu_core.ang_mom,
            );
            (reference::measure(&out, &params), None, Some(rel))
        }
        Backend::Compare => {
            let cpu_out = run_cpu(&cfg, &initial, &params);
            let (gpu_out, gpu_core) = run_wgpu(&cfg, &initial, &params).unwrap_or_else(|e| {
                eprintln!("wgpu error: {e}");
                std::process::exit(1);
            });
            let cmp = reference::compare_states(&cpu_out, &gpu_out);
            let cpu_core = reference::reduce_core(&gpu_out);
            let rel = core_max_rel_err(gpu_core, cpu_core);
            println!(
                "[compare] max_pos={:.3e} rms_pos={:.3e} max_vel={:.3e} rms_vel={:.3e} core_rel={rel:.3e}",
                cmp.max_pos_err, cmp.rms_pos_err, cmp.max_vel_err, cmp.rms_vel_err
            );
            (reference::measure(&gpu_out, &params), Some(cmp), Some(rel))
        }
    };

    if cfg.strict {
        if let Err(err) = check_strict(&cfg, &base, &final_diag, compare, core_err) {
            eprintln!("STRICT FAIL: {err}");
            std::process::exit(1);
        }
        println!("[strict] ok");
    }
}

fn core_max_rel_err(a: CoreStats, b: CoreStats) -> f64 {
    [
        (a.mass, b.mass),
        (a.flux, b.flux),
        (a.activity, b.activity),
        (a.ang_mom, b.ang_mom),
    ]
    .into_iter()
    .map(|(x, y)| ((x - y) as f64).abs() / (y.abs().max(1.0) as f64))
    .fold(0.0_f64, f64::max)
}

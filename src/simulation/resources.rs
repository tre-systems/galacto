//! GPU buffer, shader, bind-group, and pipeline construction for [`super::Simulation`].

use super::types::{
    HaloKind, HaloVizParams, Particle, SimulationParams, FIXED_DT, G, HALO_RC, HALO_V0,
    MAX_PARTICLES, MAX_REDUCTION_BYTES, NFW_RS, NUM_PARTICLES,
};
use crate::scenarios::{Scenario, DEFAULT_TEMP};
use bytemuck::Zeroable;
use wgpu::util::DeviceExt;

pub(super) struct GpuBuffers {
    pub(super) particle: wgpu::Buffer,
    pub(super) accel: wgpu::Buffer,
    pub(super) params: wgpu::Buffer,
    pub(super) camera: wgpu::Buffer,
    pub(super) reductions: wgpu::Buffer,
    pub(super) reduction_staging: wgpu::Buffer,
}

pub(super) struct ShaderModules {
    pub(super) compute: wgpu::ShaderModule,
    pub(super) render: wgpu::ShaderModule,
}

pub(super) struct BindGroupLayouts {
    pub(super) compute: wgpu::BindGroupLayout,
    pub(super) render: wgpu::BindGroupLayout,
}

pub(super) struct ComputePipelines {
    pub(super) accel: wgpu::ComputePipeline,
    pub(super) drift: wgpu::ComputePipeline,
    pub(super) kick: wgpu::ComputePipeline,
    pub(super) reduce: wgpu::ComputePipeline,
}

pub(super) struct BindGroups {
    pub(super) compute: wgpu::BindGroup,
    pub(super) render: wgpu::BindGroup,
}

pub(super) struct HaloRenderResources {
    pub(super) pipeline: wgpu::RenderPipeline,
    pub(super) viz_buffer: wgpu::Buffer,
    pub(super) bind_group: wgpu::BindGroup,
}

/// Build the `SimulationParams` uniform. `softening` varies per scenario; `gravity`
/// and `halo_v0` are live knobs driven by their sliders; `halo_kind` selects the
/// halo profile (mirrored by the spiral seeding so the disk starts in equilibrium).
pub fn build_params(
    softening: f32,
    gravity: f32,
    halo_v0: f32,
    halo_rc_scale: f32,
    halo_kind: HaloKind,
    count: u32,
    has_gas: bool,
) -> SimulationParams {
    // The shader reads halo_rc2 as the active profile's squared radius (the log
    // core radius or the smaller NFW scale radius), scaled by the live
    // concentration knob (<1 = more concentrated, >1 = more diffuse).
    let base_rc = match halo_kind {
        HaloKind::Logarithmic => HALO_RC,
        HaloKind::Nfw => NFW_RS,
    };
    let rc = base_rc * halo_rc_scale;
    SimulationParams {
        dt: FIXED_DT,
        g: gravity,
        softening,
        particle_count: count,
        halo_v0_sq: halo_v0 * halo_v0,
        halo_rc2: rc * rc,
        halo_kind: halo_kind.as_u32(),
        has_gas: has_gas as u32,
    }
}

pub(super) fn create_buffers(device: &wgpu::Device, scenario: Scenario) -> GpuBuffers {
    let particles = scenario.generate(NUM_PARTICLES, DEFAULT_TEMP, HaloKind::Logarithmic);

    // The particle buffer is sized for MAX_PARTICLES (zero-padded past the active
    // count) so the body-count slider can grow the sim without reallocating it.
    let mut initial = vec![Particle::zeroed(); MAX_PARTICLES as usize];
    initial[..particles.len()].copy_from_slice(&particles);
    let particle = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Particle Buffer"),
        contents: bytemuck::cast_slice(&initial),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
    });

    // Scratch accel buffer, rewritten every step; no initial contents needed.
    let accel = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Accel Buffer"),
        size: (MAX_PARTICLES as u64) * 16, // vec4<f32> per body
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    });

    let params = build_params(
        scenario.softening(),
        G,
        HALO_V0,
        1.0,
        HaloKind::Logarithmic,
        NUM_PARTICLES,
        scenario.has_gas(),
    );
    let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Params Buffer"),
        contents: bytemuck::cast_slice(&[params]),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    });

    let camera = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Camera Buffer"),
        size: 80, // mat4 (64) + vec4 params (size, aspect, color_mode, glow)
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    // Core-statistics reduction output (one vec4 per workgroup) plus a mappable
    // staging copy for the async readback that feeds the audio. Sized for the
    // maximum body count; only the active prefix is copied and read each frame.
    let reductions = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Core Reduction Buffer"),
        size: MAX_REDUCTION_BYTES,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let reduction_staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Core Reduction Staging"),
        size: MAX_REDUCTION_BYTES,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    GpuBuffers {
        particle,
        accel,
        params,
        camera,
        reductions,
        reduction_staging,
    }
}

pub(super) fn create_shaders(device: &wgpu::Device) -> ShaderModules {
    // Compute shader holds the drift, gravity, kick, and audio-reduction kernels.
    let compute = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Compute Shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/update.wgsl").into()),
    });
    let render = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Render Shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/render.wgsl").into()),
    });
    ShaderModules { compute, render }
}

pub(super) fn create_bind_group_layouts(device: &wgpu::Device) -> BindGroupLayouts {
    // Compute bind group: particles (rw), params (uniform), accel (rw), reductions (rw).
    // All compute kernels share this one layout and bind group.
    let compute = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Compute Bind Group Layout"),
        entries: &[
            storage_rw_entry(0),
            uniform_entry(1, wgpu::ShaderStages::COMPUTE),
            storage_rw_entry(2),
            // Binding 3: core-statistics partials, written only by `reduce_core`.
            storage_rw_entry(3),
        ],
    });

    let render = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Render Bind Group Layout"),
        entries: &[
            // Camera uniform is read in vertex (transform/size) and fragment (glow).
            uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });

    BindGroupLayouts { compute, render }
}

pub(super) fn create_compute_pipelines(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::BindGroupLayout,
) -> ComputePipelines {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Compute Pipeline Layout"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });

    let make = |label: &'static str, entry_point: &'static str| {
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(label),
            layout: Some(&pipeline_layout),
            module: shader,
            entry_point: Some(entry_point),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        })
    };

    ComputePipelines {
        accel: make("Accel Pipeline", "compute_accel"),
        drift: make("Drift Pipeline", "drift_half"),
        kick: make("Kick Pipeline", "kick_drift_half"),
        reduce: make("Core Reduce Pipeline", "reduce_core"),
    }
}

pub(super) fn create_render_pipeline(
    device: &wgpu::Device,
    color_format: wgpu::TextureFormat,
    shader: &wgpu::ShaderModule,
    bind_group_layout: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Render Pipeline Layout"),
        bind_group_layouts: &[Some(bind_group_layout)],
        immediate_size: 0,
    });
    create_additive_billboard_pipeline(device, "Render Pipeline", &layout, shader, color_format)
}

pub(super) fn create_bind_groups(
    device: &wgpu::Device,
    layouts: &BindGroupLayouts,
    buffers: &GpuBuffers,
) -> BindGroups {
    let compute = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Compute Bind Group"),
        layout: &layouts.compute,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: buffers.particle.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: buffers.params.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: buffers.accel.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: buffers.reductions.as_entire_binding(),
            },
        ],
    });

    let render = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Render Bind Group"),
        layout: &layouts.render,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: buffers.camera.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: buffers.particle.as_entire_binding(),
            },
        ],
    });

    BindGroups { compute, render }
}

pub(super) fn create_halo_resources(
    device: &wgpu::Device,
    color_format: wgpu::TextureFormat,
    camera_buffer: &wgpu::Buffer,
) -> HaloRenderResources {
    // Dark-matter halo overlay: camera uniform + a small halo uniform, one
    // additive billboard quad. Shares the HDR target and blend with the particles.
    let viz_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Halo Viz Buffer"),
        size: std::mem::size_of::<HaloVizParams>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Halo Shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/halo.wgsl").into()),
    });
    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Halo Bind Group Layout"),
        entries: &[
            uniform_entry(0, wgpu::ShaderStages::VERTEX),
            uniform_entry(1, wgpu::ShaderStages::VERTEX_FRAGMENT),
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Halo Pipeline Layout"),
        bind_group_layouts: &[Some(&bind_group_layout)],
        immediate_size: 0,
    });
    let pipeline = create_additive_billboard_pipeline(
        device,
        "Halo Pipeline",
        &pipeline_layout,
        &shader,
        color_format,
    );
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Halo Bind Group"),
        layout: &bind_group_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: viz_buffer.as_entire_binding(),
            },
        ],
    });

    HaloRenderResources {
        pipeline,
        viz_buffer,
        bind_group,
    }
}

fn storage_rw_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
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

fn uniform_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn create_additive_billboard_pipeline(
    device: &wgpu::Device,
    label: &'static str,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    color_format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let targets = [Some(additive_color_target(color_format))];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            targets: &targets,
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        cache: None,
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        // No depth buffer: additive glow is order-independent and there is no
        // opaque geometry to occlude against.
        depth_stencil: None,
        multisample: wgpu::MultisampleState {
            count: 1,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        multiview_mask: None,
    })
}

fn additive_color_target(format: wgpu::TextureFormat) -> wgpu::ColorTargetState {
    wgpu::ColorTargetState {
        format,
        // Additive: overlapping glowing particles or halo pixels accumulate
        // brightness (order-independent, correct for points on black).
        blend: Some(wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        }),
        write_mask: wgpu::ColorWrites::ALL,
    }
}

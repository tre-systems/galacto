//! GPU N-body simulation: leapfrog compute passes, instanced billboard draw,
//! dark-matter halo overlay, and throttled aggregate core-statistics readback.

mod readback;
#[cfg(any(test, not(target_arch = "wasm32")))]
pub mod reference;
mod resources;
mod types;

use crate::scenarios::Scenario;
use crate::utils::console_log;
use readback::ReduceState;
use std::cell::RefCell;
use std::rc::Rc;

pub use resources::build_params;
pub use types::{
    clamp_particle_count, CoreStats, HaloKind, HaloVizParams, Particle, Reseed, SimulationParams,
    CORE_R, DEFAULT_PARTICLE_SIZE, FIXED_DT, G, HALO_RC, HALO_V0, MAX_PARTICLES, NFW_G_MAX, NFW_RS,
    NUM_PARTICLES, WORKGROUP_SIZE,
};

pub struct Simulation {
    /// Active body count (a multiple of `WORKGROUP_SIZE`, ≤ `MAX_PARTICLES`). The
    /// buffers are sized for the maximum; only these many bodies are dispatched,
    /// drawn, and read back. Set by `reseed` from the body-count slider.
    count: u32,
    /// Whether the current scenario has a dissipative gas population (the disk
    /// scenarios); carried into the params uniform so the kick kernel cools the gas.
    has_gas: bool,
    // Written at init and re-uploaded on reseed (temperature changes).
    particle_buffer: wgpu::Buffer,
    #[expect(dead_code)] // held only to keep the GPU resource alive
    accel_buffer: wgpu::Buffer,
    // Written at init and re-uploaded on reseed (scenario softening changes).
    params_buffer: wgpu::Buffer,
    accel_pipeline: wgpu::ComputePipeline,
    // Leapfrog integration is split into two position passes around gravity.
    drift_pipeline: wgpu::ComputePipeline,
    kick_pipeline: wgpu::ComputePipeline,
    render_pipeline: wgpu::RenderPipeline,
    compute_bind_group: wgpu::BindGroup,
    render_bind_group: wgpu::BindGroup,
    camera_buffer: wgpu::Buffer,
    // Optional dark-matter halo overlay (the "Show" toggle): a single billboard
    // glow at the origin, sized to the active halo's scale radius.
    halo_pipeline: wgpu::RenderPipeline,
    halo_viz_buffer: wgpu::Buffer,
    halo_bind_group: wgpu::BindGroup,
    // Core-statistics reduction for the audio: a compute pass writes per-workgroup
    // partials, copied to a mappable staging buffer and read back asynchronously.
    reduce_pipeline: wgpu::ComputePipeline,
    reductions_buffer: wgpu::Buffer,
    reduction_staging: wgpu::Buffer,
    reduce_state: Rc<RefCell<ReduceState>>,
}

impl Simulation {
    pub fn new(device: &wgpu::Device, color_format: wgpu::TextureFormat) -> Self {
        console_log!("Creating simulation...");

        // The tiled gravity kernel reads bodies in whole WORKGROUP_SIZE-sized
        // tiles with no tail guard, so every count must divide evenly.
        debug_assert_eq!(NUM_PARTICLES % WORKGROUP_SIZE, 0);
        debug_assert_eq!(MAX_PARTICLES % WORKGROUP_SIZE, 0);

        // Start in the grand-design (M51) flyby at the default temperature and body
        // count, balanced against the default (logarithmic) halo.
        let scenario = Scenario::GrandDesign;
        let buffers = resources::create_buffers(device, scenario);
        let shaders = resources::create_shaders(device);
        let layouts = resources::create_bind_group_layouts(device);
        let compute_pipelines =
            resources::create_compute_pipelines(device, &shaders.compute, &layouts.compute);
        let render_pipeline = resources::create_render_pipeline(
            device,
            color_format,
            &shaders.render,
            &layouts.render,
        );
        let bind_groups = resources::create_bind_groups(device, &layouts, &buffers);
        let halo = resources::create_halo_resources(device, color_format, &buffers.camera);

        console_log!(
            "✨ Self-gravitating galaxy ({} bodies) initialized!",
            NUM_PARTICLES
        );
        console_log!("🌌 Pick a scenario and tweak the sliders.");

        Self {
            count: NUM_PARTICLES,
            has_gas: scenario.has_gas(),
            particle_buffer: buffers.particle,
            accel_buffer: buffers.accel,
            params_buffer: buffers.params,
            accel_pipeline: compute_pipelines.accel,
            drift_pipeline: compute_pipelines.drift,
            kick_pipeline: compute_pipelines.kick,
            render_pipeline,
            compute_bind_group: bind_groups.compute,
            render_bind_group: bind_groups.render,
            camera_buffer: buffers.camera,
            halo_pipeline: halo.pipeline,
            halo_viz_buffer: halo.viz_buffer,
            halo_bind_group: halo.bind_group,
            reduce_pipeline: compute_pipelines.reduce,
            reductions_buffer: buffers.reductions,
            reduction_staging: buffers.reduction_staging,
            reduce_state: Rc::new(RefCell::new(ReduceState::default())),
        }
    }

    /// Regenerate from fresh initial conditions and upload them, restarting the
    /// galaxy. Also rewrites the params uniform (scenarios use different softening;
    /// gravity/halo carry the current live values).
    pub fn reseed(&mut self, queue: &wgpu::Queue, r: Reseed) {
        self.count = clamp_particle_count(r.count);
        self.has_gas = r.scenario.has_gas();
        let particles = r.scenario.generate_with(
            self.count,
            r.temp,
            r.gas_fraction,
            r.bulge_frac,
            r.halo_kind,
            r.duration_secs,
        );
        queue.write_buffer(&self.particle_buffer, 0, bytemuck::cast_slice(&particles));
        self.set_physics(
            queue,
            r.scenario.softening(),
            r.gravity,
            r.halo_v0,
            r.halo_rc_scale,
            r.halo_kind,
        );
    }

    /// Rewrite only the params uniform (live gravity / halo changes), leaving the
    /// running bodies and the active count untouched.
    pub fn set_physics(
        &self,
        queue: &wgpu::Queue,
        softening: f32,
        gravity: f32,
        halo_v0: f32,
        halo_rc_scale: f32,
        halo_kind: HaloKind,
    ) {
        let params = build_params(
            softening,
            gravity,
            halo_v0,
            halo_rc_scale,
            halo_kind,
            self.count,
            self.has_gas,
        );
        queue.write_buffer(&self.params_buffer, 0, bytemuck::cast_slice(&[params]));
    }

    /// Record one leapfrog (drift–kick–drift) step: half-drift, recompute the
    /// all-pairs accelerations at the midpoint, then kick + the second half-drift.
    pub fn compute_pass(&self, encoder: &mut wgpu::CommandEncoder) {
        self.dispatch(encoder, &self.drift_pipeline, "Drift Pass");
        self.dispatch(encoder, &self.accel_pipeline, "Accel Pass");
        self.dispatch(encoder, &self.kick_pipeline, "Kick Pass");
    }

    /// Record the core-statistics reduction for the audio: a compute pass that
    /// writes per-workgroup partials, then a copy into the mappable staging buffer.
    /// Skipped (returns `false`) while a previous readback is still mapped or
    /// cooling down after a failure.
    pub fn record_core_reduction(&self, encoder: &mut wgpu::CommandEncoder) -> bool {
        if !self.reduce_state.borrow_mut().should_record() {
            return false;
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("Core Reduce Pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.reduce_pipeline);
            pass.set_bind_group(0, &self.compute_bind_group, &[]);
            pass.dispatch_workgroups(self.count / WORKGROUP_SIZE, 1, 1);
        }
        encoder.copy_buffer_to_buffer(
            &self.reductions_buffer,
            0,
            &self.reduction_staging,
            0,
            self.reduction_bytes(),
        );
        true
    }

    /// Bytes the core-statistics reduction produces at the current body count: one
    /// `vec4<f32>` per workgroup. Only this active prefix of the staging buffer is
    /// copied and read each frame.
    fn reduction_bytes(&self) -> u64 {
        (self.count / WORKGROUP_SIZE) as u64 * 16
    }

    /// Kick off the async map of the staging buffer (call after the queue submit
    /// that ran [`record_core_reduction`]).
    #[cfg(target_arch = "wasm32")]
    pub fn map_core_readback(&self) {
        if !self.reduce_state.borrow_mut().begin() {
            return;
        }
        let staging = self.reduction_staging.clone();
        let state = self.reduce_state.clone();
        let bytes = self.reduction_bytes();
        let count = self.count;
        self.reduction_staging
            .slice(0..bytes)
            .map_async(wgpu::MapMode::Read, move |res| {
                let stats = if res.is_ok() {
                    let data = staging.slice(0..bytes).get_mapped_range();
                    Some(readback::sum_reduction_partials(&data[..]))
                } else {
                    None
                };
                state.borrow_mut().complete(stats, || staging.unmap());
                if res.is_err() && !crate::is_render_halted() {
                    crate::utils::report_gpu_readback_failure(count, bytes);
                }
            });
    }

    /// No-op on non-wasm (native test) builds — see the wasm variant above.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn map_core_readback(&self) {}

    /// The most recent core statistics read back from the GPU (see [`CoreStats`]).
    pub fn core_stats(&self) -> CoreStats {
        self.reduce_state.borrow().stats
    }

    fn dispatch(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::ComputePipeline,
        label: &str,
    ) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(label),
            timestamp_writes: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.compute_bind_group, &[]);
        pass.dispatch_workgroups(self.count / WORKGROUP_SIZE, 1, 1);
    }

    pub fn render_pass<'a>(&'a self, render_pass: &mut wgpu::RenderPass<'a>) {
        render_pass.set_pipeline(&self.render_pipeline);
        render_pass.set_bind_group(0, &self.render_bind_group, &[]);
        render_pass.draw(0..4, 0..self.count);
    }

    /// Update the halo-overlay uniform with the camera's billboard basis and the
    /// active halo's colour/size.
    pub fn update_halo_view(
        &self,
        queue: &wgpu::Queue,
        right: [f32; 3],
        up: [f32; 3],
        radius: f32,
        color: [f32; 3],
        intensity: f32,
    ) {
        let params = HaloVizParams {
            right: [right[0], right[1], right[2], 0.0],
            up: [up[0], up[1], up[2], 0.0],
            color: [color[0], color[1], color[2], intensity],
            radius,
            _pad: [0.0; 3],
        };
        queue.write_buffer(&self.halo_viz_buffer, 0, bytemuck::cast_slice(&[params]));
    }

    /// Draw the dark-matter halo overlay — one additive billboard at the origin.
    pub fn render_halo<'a>(&'a self, render_pass: &mut wgpu::RenderPass<'a>) {
        render_pass.set_pipeline(&self.halo_pipeline);
        render_pass.set_bind_group(0, &self.halo_bind_group, &[]);
        render_pass.draw(0..4, 0..1);
    }

    pub fn update_camera(
        &self,
        queue: &wgpu::Queue,
        camera: &crate::camera::Camera,
        scenario: Scenario,
        particle_size: f32,
        glow: f32,
    ) {
        let matrix = camera.build_view_projection_matrix();
        let color_mode = if scenario.uses_radius_color() {
            0.0
        } else {
            1.0
        };
        // mat4 (16 floats) then vec4 params (size, aspect, color_mode, glow).
        let mut data = [0f32; 20];
        data[..16].copy_from_slice(&matrix);
        data[16..].copy_from_slice(&[particle_size, camera.aspect_ratio, color_mode, glow]);
        queue.write_buffer(&self.camera_buffer, 0, bytemuck::cast_slice(&data));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_layout_matches_wgsl() {
        // Particle and SimulationParams are mirrored byte-for-byte by the structs
        // in update.wgsl.
        assert_eq!(std::mem::size_of::<Particle>(), 32);
        assert_eq!(std::mem::size_of::<SimulationParams>(), 32);
    }

    #[test]
    fn particle_count_is_a_tile_multiple() {
        assert_eq!(NUM_PARTICLES % WORKGROUP_SIZE, 0);
        assert_eq!(MAX_PARTICLES % WORKGROUP_SIZE, 0);
        assert_eq!(MAX_PARTICLES, NUM_PARTICLES * 10);
    }

    #[test]
    fn clamp_particle_count_tiles_and_bounds() {
        for req in [0, 1, 100, 200, 16_384, 100_000, MAX_PARTICLES, u32::MAX] {
            let c = clamp_particle_count(req);
            assert_eq!(c % WORKGROUP_SIZE, 0, "clamp({req}) = {c} must tile evenly");
            assert!((WORKGROUP_SIZE..=MAX_PARTICLES).contains(&c));
        }
        assert_eq!(clamp_particle_count(0), WORKGROUP_SIZE);
        assert_eq!(clamp_particle_count(NUM_PARTICLES), NUM_PARTICLES);
        assert_eq!(clamp_particle_count(u32::MAX), MAX_PARTICLES);
    }
}

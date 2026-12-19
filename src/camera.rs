//! Orbit camera and cinematic autopilot — pure Rust, zero external math crates.

const AUTOPILOT_SPIN: f32 = 0.05; // rad/s at 1.0× — ~125 s per revolution
const AUTOPILOT_ZOOM_MID: f32 = 0.7; // centre scale (matches the default view)
const AUTOPILOT_ZOOM_AMP: f32 = 0.55; // log-amplitude of the in/out glide
const AUTOPILOT_ZOOM_RATE: f32 = 0.10; // rad/s — ~63 s glide cycle
const AUTOPILOT_NOD_AMP: f32 = 0.35; // rad — gentle tilt either side of face-on
const AUTOPILOT_NOD_RATE: f32 = 0.07; // rad/s — ~90 s nod cycle
const AUTOPILOT_EASE_TAU: f32 = 1.5; // s — how gently scale/tilt chase their targets

const FOVY_RAD: f32 = std::f32::consts::FRAC_PI_4; // 45°
const NEAR_PLANE: f32 = 0.1;
const FAR_PLANE: f32 = 10_000_000.0;

/// Frame-rate-independent exponential ease of `current` toward `target`.
fn ease(current: f32, target: f32, dt: f32, tau: f32) -> f32 {
    current + (target - current) * (1.0 - (-dt / tau.max(1e-3)).exp())
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = dot(v, v).sqrt().max(1e-12);
    [v[0] / len, v[1] / len, v[2] / len]
}

/// Multiply two column-major 4×4 matrices (`a * b`).
fn mul_mat4(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0_f32; 16];
    for col in 0..4 {
        for row in 0..4 {
            let mut sum = 0.0;
            for k in 0..4 {
                sum += a[k * 4 + row] * b[col * 4 + k];
            }
            out[col * 4 + row] = sum;
        }
    }
    out
}

pub struct Camera {
    pub scale: f32,
    pub aspect_ratio: f32,
    pub rotation_x: f32,
    pub rotation_y: f32,
}

impl Camera {
    pub fn new() -> Self {
        Self {
            // Zoomed out and face-on (looking down the disk normal) so the
            // whole galactic disk sits in frame.
            scale: 0.7,
            aspect_ratio: 1.0,
            rotation_x: 0.0,
            rotation_y: 0.0,
        }
    }

    pub fn set_aspect_ratio(&mut self, aspect_ratio: f32) {
        self.aspect_ratio = aspect_ratio;
    }

    pub fn rotate(&mut self, delta_x: f32, delta_y: f32) {
        self.rotation_y += delta_x;
        self.rotation_x = (self.rotation_x + delta_y).clamp(-1.5, 1.5);
    }

    pub fn zoom(&mut self, delta: f32) {
        // Map raw wheel/pinch deltas through a bounded exponential step so mice
        // and trackpads feel consistent without inverting or overshooting.
        let step = (delta * 0.1).clamp(-0.8, 0.8);
        self.scale = (self.scale * step.exp()).clamp(0.001, 5.0);
    }

    pub fn reset(&mut self) {
        self.scale = 0.7;
        self.rotation_x = 0.0;
        self.rotation_y = 0.0;
    }

    /// One frame of the cinematic autopilot: slow orbit, gentle zoom glide, and
    /// soft tilt nod, eased toward targets so toggling never snaps the view.
    pub fn autopilot_step(&mut self, dt: f32, t: f32, speed: f32) {
        self.rotation_y += AUTOPILOT_SPIN * speed * dt;
        let target_scale =
            AUTOPILOT_ZOOM_MID * (AUTOPILOT_ZOOM_AMP * (t * AUTOPILOT_ZOOM_RATE).sin()).exp();
        self.scale = ease(self.scale, target_scale, dt, AUTOPILOT_EASE_TAU).clamp(0.001, 5.0);
        let target_x = AUTOPILOT_NOD_AMP * (t * AUTOPILOT_NOD_RATE + 1.3).sin();
        self.rotation_x = ease(self.rotation_x, target_x, dt, AUTOPILOT_EASE_TAU).clamp(-1.5, 1.5);
    }

    /// Orthonormal orbit basis: `(eye, right, up, forward)` looking at the origin.
    fn orbit_frame(&self) -> ([f32; 3], [f32; 3], [f32; 3], [f32; 3]) {
        let d = 800.0 / self.scale;
        let (sx, cx) = self.rotation_x.sin_cos();
        let (sy, cy) = self.rotation_y.sin_cos();
        // rot_y * rot_x * (0, 0, d)
        let eye = [d * cx * sy, -d * sx, d * cx * cy];
        let forward = normalize([-eye[0], -eye[1], -eye[2]]);
        let right = normalize(cross(forward, [0.0, 1.0, 0.0]));
        let up = normalize(cross(right, forward));
        (eye, right, up, forward)
    }

    /// The camera's right and up axes in world space for billboarding the halo overlay.
    pub fn billboard_basis(&self) -> ([f32; 3], [f32; 3]) {
        let (_, right, up, _) = self.orbit_frame();
        (right, up)
    }

    /// Column-major right-handed view-projection matrix (`proj * look_at_rh`).
    pub fn build_view_projection_matrix(&self) -> [f32; 16] {
        let (eye, s, u, f) = self.orbit_frame();
        let view = [
            s[0],
            u[0],
            -f[0],
            0.0,
            s[1],
            u[1],
            -f[1],
            0.0,
            s[2],
            u[2],
            -f[2],
            0.0,
            -dot(eye, s),
            -dot(eye, u),
            dot(eye, f),
            1.0,
        ];

        let aspect = self.aspect_ratio.abs().max(1e-4);
        let focal = 1.0 / (FOVY_RAD * 0.5).tan();
        let nf = NEAR_PLANE - FAR_PLANE;
        // Far plane is generous (no depth buffer) so far zoom-out never clips.
        let proj = [
            focal / aspect,
            0.0,
            0.0,
            0.0,
            0.0,
            focal,
            0.0,
            0.0,
            0.0,
            0.0,
            (FAR_PLANE + NEAR_PLANE) / nf,
            -1.0,
            0.0,
            0.0,
            (2.0 * FAR_PLANE * NEAR_PLANE) / nf,
            0.0,
        ];

        mul_mat4(&proj, &view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transform_point(m: &[f32; 16], p: [f32; 3]) -> [f32; 4] {
        [
            m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12],
            m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
            m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14],
            m[3] * p[0] + m[7] * p[1] + m[11] * p[2] + m[15],
        ]
    }

    #[test]
    fn zoom_clamps_to_range() {
        let mut c = Camera::new();
        for _ in 0..200 {
            c.zoom(-1000.0);
        }
        assert!(c.scale >= 0.001 - f32::EPSILON, "scale floor not honoured");
        for _ in 0..200 {
            c.zoom(1000.0);
        }
        assert!(c.scale <= 5.0 + f32::EPSILON, "scale ceiling not honoured");
    }

    #[test]
    fn rotation_x_is_clamped() {
        let mut c = Camera::new();
        c.rotate(0.0, 100.0);
        assert!(c.rotation_x <= 1.5);
        c.rotate(0.0, -100.0);
        assert!(c.rotation_x >= -1.5);
    }

    #[test]
    fn reset_restores_defaults() {
        let mut c = Camera::new();
        c.zoom(50.0);
        c.rotate(1.0, 1.0);
        c.reset();
        assert_eq!(c.scale, 0.7);
        assert_eq!(c.rotation_x, 0.0);
        assert_eq!(c.rotation_y, 0.0);
    }

    #[test]
    fn view_projection_is_finite_and_projects_origin_to_center() {
        let mut c = Camera::new();
        c.set_aspect_ratio(16.0 / 9.0);
        let m = c.build_view_projection_matrix();
        assert!(m.iter().all(|v| v.is_finite()));

        let origin = transform_point(&m, [0.0, 0.0, 0.0]);
        assert!(origin[3] > 0.0);
        assert!((origin[0] / origin[3]).abs() < 1e-6);
        assert!((origin[1] / origin[3]).abs() < 1e-6);

        let right_pt = transform_point(&m, [100.0, 0.0, 0.0]);
        let up_pt = transform_point(&m, [0.0, 100.0, 0.0]);
        assert!(right_pt[0] / right_pt[3] > 0.0);
        assert!(up_pt[1] / up_pt[3] > 0.0);
    }

    #[test]
    fn billboard_basis_is_orthonormal() {
        let mut c = Camera::new();
        c.rotate(0.8, -0.5);
        let (right, up) = c.billboard_basis();
        assert!((dot(right, right) - 1.0).abs() < 1e-5);
        assert!((dot(up, up) - 1.0).abs() < 1e-5);
        assert!(dot(right, up).abs() < 1e-5);
    }

    #[test]
    fn autopilot_stays_bounded_and_finite() {
        for &speed in &[0.0_f32, 0.4, 2.0] {
            let mut c = Camera::new();
            let mut t = 0.0;
            for _ in 0..600 {
                c.autopilot_step(1.0 / 60.0, t, speed);
                t += (1.0 / 60.0) * speed;
                assert!(
                    (0.001..=5.0).contains(&c.scale),
                    "scale {} out of range at speed {speed}",
                    c.scale
                );
                assert!((-1.5..=1.5).contains(&c.rotation_x), "tilt out of range");
                assert!(c.rotation_y.is_finite() && c.scale.is_finite());
            }
        }
    }
}

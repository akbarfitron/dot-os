//! Interruptible 1D spring motion, dock magnification curve, and dot-matrix ripple physics.

use std::f32::consts::PI;

/// Interruptible 1D damped spring with velocity preservation on mid-flight target changes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring1D {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
}

impl Spring1D {
    /// Creates a settled spring initialized at `initial`.
    pub fn new(initial: f32) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
        }
    }

    /// Updates the target without resetting velocity for smooth mid-flight reversals.
    pub fn set_target(&mut self, t: f32) {
        self.target = t;
    }

    /// Advances the spring by `dt` seconds using semi-implicit Euler integration.
    pub fn step(&mut self, dt: f32, stiffness: f32, damping: f32) -> f32 {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.05)
        } else {
            0.0
        };
        if dt > 0.0 {
            let acc = (self.target - self.value) * stiffness - self.velocity * damping;
            self.velocity += acc * dt;
            self.value += self.velocity * dt;
        }
        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
        }
        self.value
    }

    /// Returns `true` when both position error and velocity are below the settle threshold.
    pub fn is_settled(&self) -> bool {
        (self.target - self.value).abs() < 0.001 && self.velocity.abs() < 0.001
    }
}

/// Computes the Dark Transparent Glass Dock magnification scale for a given slot distance.
pub fn dock_magnification_scale(dist_slots: f32) -> f32 {
    let d = dist_slots.abs();
    if !d.is_finite() || d >= 3.0 {
        return 1.0;
    }
    let cosine_bell = 0.5 * (1.0 + (PI * d / 3.0).cos());
    1.0 + 0.45 * cosine_bell.powf(2.05)
}

/// Radial dot-matrix ring ripple used for unlock and interactive pulse feedback.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DotMatrixRipple {
    pub progress: f32,
    pub active: bool,
}

impl DotMatrixRipple {
    /// Creates an inactive ripple at progress `0.0`.
    pub fn new() -> Self {
        Self {
            progress: 0.0,
            active: false,
        }
    }

    /// Starts or restarts the ripple from the center.
    pub fn trigger(&mut self) {
        self.active = true;
        self.progress = 0.0;
    }

    /// Advances the ripple wavefront and deactivates once it exits the bounds.
    pub fn step(&mut self, dt: f32) {
        if !self.active {
            return;
        }
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.05)
        } else {
            0.0
        };
        self.progress += dt * 1.8;
        if self.progress >= 1.2 {
            self.active = false;
        }
    }

    /// Returns crisp ring-wave intensity in `0.0..=1.0` at normalized distance `norm_dist` (`0.0..=1.0`).
    pub fn dot_alpha(&self, norm_dist: f32) -> f32 {
        if !self.active || !norm_dist.is_finite() {
            return 0.0;
        }
        let ring_half_width = 0.22;
        let dist_from_wave = (norm_dist - self.progress).abs();
        let ring = (1.0 - dist_from_wave / ring_half_width).clamp(0.0, 1.0);
        let fade = if self.progress > 0.8 {
            ((1.2 - self.progress) / 0.4).clamp(0.0, 1.0)
        } else {
            1.0
        };
        (ring * ring * fade).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_reverses_mid_flight_smoothly() {
        let mut s = Spring1D::new(0.0);
        s.set_target(100.0);

        for _ in 0..8 {
            s.step(1.0 / 60.0, 220.0, 22.0);
        }
        assert!(s.value > 10.0 && s.value < 100.0);
        let prev_vel = s.velocity;
        assert!(prev_vel > 0.0);

        // Reverse target mid-flight; velocity must be preserved and decelerate smoothly.
        s.set_target(0.0);
        assert!((s.velocity - prev_vel).abs() < f32::EPSILON);

        let first_after_reverse = s.step(1.0 / 60.0, 220.0, 22.0);
        assert!(first_after_reverse.is_finite());
        assert!(s.velocity < prev_vel);

        for _ in 0..240 {
            s.step(1.0 / 60.0, 220.0, 22.0);
        }
        assert!(s.is_settled());
        assert_eq!(s.value, 0.0);
        assert_eq!(s.velocity, 0.0);
    }

    #[test]
    fn spring_clamps_huge_dt_without_nan() {
        let mut s = Spring1D::new(0.0);
        s.set_target(100.0);

        let val = s.step(10.0, 250.0, 25.0);
        assert!(val.is_finite());
        assert!(s.velocity.is_finite());
        // With dt clamped to 0.05: acc = 25000, vel = 1250, value = 62.5 (no explosion).
        assert!((val - 62.5).abs() < 1e-3);

        let nan_val = s.step(f32::NAN, 250.0, 25.0);
        assert!(nan_val.is_finite());
    }

    #[test]
    fn dock_wave_matches_spec_scales() {
        let s0 = dock_magnification_scale(0.0);
        let s1 = dock_magnification_scale(1.0);
        let s2 = dock_magnification_scale(2.0);
        let s3 = dock_magnification_scale(3.0);
        let s_neg1 = dock_magnification_scale(-1.0);
        let s_far = dock_magnification_scale(5.5);

        assert!((s0 - 1.45).abs() < 1e-5);
        assert!((s1 - 1.25).abs() < 0.04 && s1 > 1.18);
        assert!((s2 - 1.03).abs() < 0.06 && s2 > 1.0);
        assert!(s0 > s1 && s1 > s2 && s2 > s3);
        assert_eq!(s3, 1.0);
        assert_eq!(s_far, 1.0);
        assert!((s1 - s_neg1).abs() < 1e-6);
    }

    #[test]
    fn dot_matrix_ripple_expands_and_deactivates() {
        let mut ripple = DotMatrixRipple::new();
        assert!(!ripple.active);
        assert_eq!(ripple.dot_alpha(0.0), 0.0);

        ripple.trigger();
        assert!(ripple.active);
        assert_eq!(ripple.progress, 0.0);
        assert!(ripple.dot_alpha(0.0) > 0.9);
        assert_eq!(ripple.dot_alpha(0.8), 0.0);

        // Advance with dt clamping (~0.05 * 1.8 = 0.09 per step -> ~6 steps to mid-way).
        for _ in 0..6 {
            ripple.step(0.05);
        }
        assert!(ripple.active);
        assert!(ripple.progress > 0.45 && ripple.progress < 0.65);
        assert!(ripple.dot_alpha(0.55) > 0.5);
        assert_eq!(ripple.dot_alpha(0.0), 0.0);

        // Advance until completion.
        for _ in 0..20 {
            ripple.step(0.05);
        }
        assert!(!ripple.active);
        assert_eq!(ripple.dot_alpha(0.5), 0.0);
    }
}

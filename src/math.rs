//! Minimal 3D math: vectors and a perspective orbit camera.

use std::ops::{Add, Mul, Neg, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub const fn v3(x: f32, y: f32, z: f32) -> V3 {
    V3 { x, y, z }
}

impl V3 {
    pub const ZERO: V3 = v3(0., 0., 0.);
    pub const UP: V3 = v3(0., 1., 0.);

    pub fn dot(self, o: V3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn cross(self, o: V3) -> V3 {
        v3(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }
    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }
    pub fn normalize(self) -> V3 {
        let l = self.length();
        if l > 0.0 { self * (1.0 / l) } else { self }
    }
    pub fn lerp(self, o: V3, t: f32) -> V3 {
        self + (o - self) * t
    }
    /// Rotates around the X axis.
    pub fn rotate_x(self, angle: f32) -> V3 {
        let (s, c) = angle.sin_cos();
        v3(self.x, self.y * c - self.z * s, self.y * s + self.z * c)
    }
}

impl Add for V3 {
    type Output = V3;
    fn add(self, o: V3) -> V3 {
        v3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl Sub for V3 {
    type Output = V3;
    fn sub(self, o: V3) -> V3 {
        v3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f32> for V3 {
    type Output = V3;
    fn mul(self, s: f32) -> V3 {
        v3(self.x * s, self.y * s, self.z * s)
    }
}
impl Neg for V3 {
    type Output = V3;
    fn neg(self) -> V3 {
        v3(-self.x, -self.y, -self.z)
    }
}

/// A point projected to the screen.
#[derive(Clone, Copy, Debug)]
pub struct Projected {
    pub x: f32,
    pub y: f32,
    /// Distance along the view direction (larger = farther).
    pub depth: f32,
    /// Pixels per scene unit at this depth.
    pub scale: f32,
}

/// Perspective camera orbiting `target` at `distance`, from `yaw`/`pitch`.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub eye: V3,
    pub right: V3,
    pub up: V3,
    pub forward: V3,
    pub focal: f32,
    pub cx: f32,
    pub cy: f32,
}

impl Camera {
    pub const NEAR: f32 = 0.05;

    /// `viewport` is (left, top, width, height) in pixels.
    pub fn orbit(
        target: V3,
        distance: f32,
        yaw: f32,
        pitch: f32,
        fov_deg: f32,
        viewport: (f32, f32, f32, f32),
    ) -> Self {
        let (left, top, width, height) = viewport;
        let offset = v3(pitch.cos() * yaw.sin(), pitch.sin(), pitch.cos() * yaw.cos()) * distance;
        let eye = target + offset;
        let forward = (target - eye).normalize();
        let right = forward.cross(V3::UP).normalize();
        let up = right.cross(forward);
        Camera {
            eye,
            right,
            up,
            forward,
            focal: 0.5 * height / (fov_deg.to_radians() * 0.5).tan(),
            cx: left + width * 0.5,
            cy: top + height * 0.5,
        }
    }

    /// Camera-space coordinates (x right, y up, z forward).
    pub fn to_view(&self, p: V3) -> V3 {
        let d = p - self.eye;
        v3(d.dot(self.right), d.dot(self.up), d.dot(self.forward))
    }

    pub fn project(&self, p: V3) -> Option<Projected> {
        let v = self.to_view(p);
        if v.z < Self::NEAR {
            return None;
        }
        let scale = self.focal / v.z;
        Some(Projected { x: self.cx + v.x * scale, y: self.cy - v.y * scale, depth: v.z, scale })
    }

    /// Projects a direction at infinity (for stars): ignores translation.
    pub fn project_direction(&self, dir: V3) -> Option<(f32, f32)> {
        let v = v3(dir.dot(self.right), dir.dot(self.up), dir.dot(self.forward));
        if v.z <= 0.01 {
            return None;
        }
        Some((self.cx + v.x / v.z * self.focal, self.cy - v.y / v.z * self.focal))
    }

    /// Rotates a world direction into camera space (for lighting).
    pub fn direction_to_view(&self, dir: V3) -> V3 {
        v3(dir.dot(self.right), dir.dot(self.up), dir.dot(self.forward))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_projects_to_viewport_centre_and_depth_is_distance() {
        let cam = Camera::orbit(v3(1., 2., 3.), 10.0, 0.7, 0.3, 50.0, (0., 0., 800., 600.));
        let p = cam.project(v3(1., 2., 3.)).unwrap();
        assert!((p.x - 400.).abs() < 1e-3 && (p.y - 300.).abs() < 1e-3);
        assert!((p.depth - 10.0).abs() < 1e-3);
        // A point behind the camera is culled.
        assert!(cam.project(cam.eye - (v3(1., 2., 3.) - cam.eye)).is_none());
    }

    #[test]
    fn world_up_projects_upwards_on_screen() {
        let cam = Camera::orbit(V3::ZERO, 10.0, 0.0, 0.2, 50.0, (0., 0., 800., 600.));
        let above = cam.project(v3(0., 1., 0.)).unwrap();
        assert!(above.y < 300.0);
    }
}

//! UI-independent projection of decorative points around an explicit center.

use crate::dots::{Form, Ink};
use vb_mesh::Camera;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dot {
    pub position: [f64; 3],
    pub ink: Ink,
    pub form: Form,
}

pub struct DotField3d {
    /// Pivot in the same coordinates as the points, independent of animation.
    pub center: [f64; 3],
    pub dots: Vec<Dot>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectedDot {
    pub position: [f32; 2],
    pub depth: f64,
    pub scale: f32,
    pub ink: Ink,
    pub form: Form,
}

#[derive(Clone, Copy, Debug)]
pub struct DotCamera {
    pub yaw: f64,
    pub pitch: f64,
    /// Radius of the scene fitting the shorter side of the viewport.
    pub radius: f64,
    pub perspective: bool,
}

impl DotCamera {
    pub fn orbit(&mut self, dx: f64, dy: f64) {
        self.yaw = (self.yaw - dx * 0.01).rem_euclid(std::f64::consts::TAU);
        self.pitch = (self.pitch + dy * 0.01)
            .clamp(-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2);
    }

    /// Project in logical pixels, from far to near. Ties keep input order.
    pub fn project(self, field: &DotField3d, width: f32, height: f32) -> Vec<ProjectedDot> {
        if !(width.is_finite()
            && height.is_finite()
            && width > 0.0
            && height > 0.0
            && self.radius.is_finite()
            && self.radius > 0.0)
        {
            return Vec::new();
        }
        let camera = Camera {
            target: field.center,
            yaw: self.yaw,
            pitch: self.pitch,
            radius: self.radius,
        };
        let (right, up, forward) = camera.basis();
        let pixels_per_unit = f64::from(width.min(height)) / (2.0 * self.radius);
        let eye_distance = 2.5 * self.radius;
        let mut projected: Vec<_> = field
            .dots
            .iter()
            .filter_map(|dot| {
                if !dot.ink.visible() {
                    return None;
                }
                let delta = std::array::from_fn::<_, 3, _>(|i| dot.position[i] - field.center[i]);
                let along =
                    |axis: [f64; 3]| delta.iter().zip(axis).map(|(a, b)| a * b).sum::<f64>();
                let depth = along(forward);
                let scale = if self.perspective {
                    let distance = eye_distance + depth;
                    if distance <= eye_distance * 0.1 {
                        return None;
                    }
                    eye_distance / distance
                } else {
                    1.0
                };
                let position = [
                    (f64::from(width) / 2.0 + along(right) * pixels_per_unit * scale) as f32,
                    (f64::from(height) / 2.0 - along(up) * pixels_per_unit * scale) as f32,
                ];
                (depth.is_finite() && position.iter().all(|p| p.is_finite())).then_some(
                    ProjectedDot {
                        position,
                        depth,
                        scale: scale as f32,
                        ink: dot.ink,
                        form: dot.form,
                    },
                )
            })
            .collect();
        projected.sort_by(|a, b| b.depth.total_cmp(&a.depth));
        projected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_keeps_the_pivot_and_clips_points_behind_the_eye() {
        let center = [2.0, 3.0, 4.0];
        let dot = |position| Dot {
            position,
            ink: Ink::Paper(1.0),
            form: Form::default(),
        };
        let field = DotField3d {
            center,
            dots: vec![dot(center), dot([1.0, 3.0, 4.0]), dot([6.0, 3.0, 4.0])],
        };
        let mut camera = DotCamera {
            yaw: 0.0,
            pitch: 0.0,
            radius: 1.0,
            perspective: true,
        };
        let points = camera.project(&field, 100.0, 80.0);
        assert_eq!(points.len(), 2);
        assert!(points[0].depth > points[1].depth);
        assert_eq!(points[1].position, [50.0, 40.0]);
        camera.orbit(24.0, 1000.0);
        let pivot = camera
            .project(&field, 100.0, 80.0)
            .into_iter()
            .find(|p| p.depth == 0.0)
            .unwrap();
        assert_eq!(pivot.position, [50.0, 40.0]);
    }
}

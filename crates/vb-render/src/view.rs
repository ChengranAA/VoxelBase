//! View description shared by the GPU and CPU renderers.

use vb_core::Affine;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plane {
    Axial,
    Coronal,
    Sagittal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Colormap {
    Gray,
    Hot,
    /// The value is a packed colour, `r << 16 | g << 8 | b` (an RGB24
    /// image); the window does not apply.
    Rgb,
}

impl Colormap {
    pub(crate) fn code(self) -> u32 {
        match self {
            Self::Gray => 0,
            Self::Hot => 1,
            Self::Rgb => 2,
        }
    }
}

/// A 2D view through world space (scanner mm, RAS).
///
/// `u` points to screen-right and `v` to screen-down; both are unit vectors
/// and orthogonal. Orthogonal planes are special cases; any oblique plane
/// (e.g. perpendicular to the cortex) uses the same path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub width: u32,
    pub height: u32,
    pub center: [f64; 3],
    pub u: [f64; 3],
    pub v: [f64; 3],
    pub mm_per_pixel: f64,
    /// Intensity mapped to black / white.
    pub window: (f32, f32),
    pub colormap: Colormap,
    pub label_opacity: f32,
    /// Steps of the sequential label palette (labels at
    /// `SEQUENTIAL_LABEL_BASE + 1..=n`, e.g. cortical layers).
    pub label_steps: u32,
    /// Labels drawn as 1px outlines (checking alignment) instead of filled.
    pub label_outline: bool,
    /// Opacity (0..1) of lines between voxels, drawn when zoomed in far
    /// enough to see single voxels.
    pub voxel_grid: f32,
    /// World point drawn as a crosshair.
    pub crosshair: Option<[f64; 3]>,
}

fn norm(a: [f64; 3]) -> [f64; 3] {
    let l = dot(a, a).sqrt();
    [a[0] / l, a[1] / l, a[2] / l]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl View {
    /// Neurological orientation: patient right is screen right in axial and
    /// coronal views; anterior is screen left in sagittal views.
    pub fn orthogonal(
        plane: Plane,
        center: [f64; 3],
        mm_per_pixel: f64,
        width: u32,
        height: u32,
    ) -> Self {
        let (u, v) = match plane {
            Plane::Axial => ([1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
            Plane::Coronal => ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
            Plane::Sagittal => ([0.0, -1.0, 0.0], [0.0, 0.0, -1.0]),
        };
        Self::oblique(center, u, v, mm_per_pixel, width, height)
    }

    /// Arbitrary plane. `v` is re-orthogonalised against `u`.
    pub fn oblique(
        center: [f64; 3],
        u: [f64; 3],
        v: [f64; 3],
        mm_per_pixel: f64,
        width: u32,
        height: u32,
    ) -> Self {
        let u = norm(u);
        let d = dot(v, u);
        let v = norm([v[0] - d * u[0], v[1] - d * u[1], v[2] - d * u[2]]);
        Self {
            width,
            height,
            center,
            u,
            v,
            mm_per_pixel,
            window: (0.0, 1.0),
            colormap: Colormap::Gray,
            label_opacity: 0.5,
            label_outline: false,
            label_steps: 0,
            voxel_grid: 0.0,
            crosshair: None,
        }
    }

    fn origin(&self) -> [f64; 3] {
        let (hw, hh) = (self.width as f64 / 2.0, self.height as f64 / 2.0);
        let s = self.mm_per_pixel;
        [0, 1, 2].map(|a| self.center[a] - hw * s * self.u[a] - hh * s * self.v[a])
    }

    /// World position of the centre of pixel `(x, y)`.
    pub fn pixel_to_world(&self, x: f64, y: f64) -> [f64; 3] {
        let o = self.origin();
        let s = self.mm_per_pixel;
        [0, 1, 2].map(|a| o[a] + (x + 0.5) * s * self.u[a] + (y + 0.5) * s * self.v[a])
    }

    /// Pixel column / row containing world point `p` (projected onto the plane).
    pub fn world_to_pixel(&self, p: [f64; 3]) -> (i64, i64) {
        let o = self.origin();
        let d = [p[0] - o[0], p[1] - o[1], p[2] - o[2]];
        let s = self.mm_per_pixel;
        (
            (dot(d, self.u) / s).floor() as i64,
            (dot(d, self.v) / s).floor() as i64,
        )
    }

    /// Rows of the 3×3 (+ translation) matrix mapping `(x + 0.5, y + 0.5, 1)`
    /// to continuous voxel coordinates.
    pub(crate) fn pixel_to_voxel(&self, affine: &Affine) -> [[f32; 4]; 3] {
        let inv = affine.inverse().expect("singular affine");
        let s = self.mm_per_pixel;
        let lin = |w: [f64; 3]| [0, 1, 2].map(|r| (0..3).map(|c| inv.0[r][c] * w[c]).sum::<f64>());
        let du = lin(self.u.map(|x| x * s));
        let dv = lin(self.v.map(|x| x * s));
        let o = inv.apply(self.origin());
        // Columns: per-x step, per-y step, offset.
        [
            [du[0] as f32, du[1] as f32, du[2] as f32, 0.0],
            [dv[0] as f32, dv[1] as f32, dv[2] as f32, 0.0],
            [o[0] as f32, o[1] as f32, o[2] as f32, 0.0],
        ]
    }

    pub(crate) fn crosshair_pixel(&self) -> [i32; 2] {
        match self.crosshair {
            Some(p) => {
                let (x, y) = self.world_to_pixel(p);
                let fit = |v: i64, n: u32| {
                    if (0..n as i64).contains(&v) {
                        v as i32
                    } else {
                        -1
                    }
                };
                [fit(x, self.width), fit(y, self.height)]
            }
            None => [-1, -1],
        }
    }
}

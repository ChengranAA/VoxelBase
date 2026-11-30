//! 4x4 voxel-to-world (scanner mm) transforms.

/// Row-major 4x4 affine mapping voxel indices `(i, j, k, 1)` to world mm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine(pub [[f64; 4]; 4]);

#[allow(clippy::needless_range_loop)]
impl Affine {
    pub const IDENTITY: Affine = Affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);

    /// Axis-aligned affine from voxel spacing (mm), no rotation or offset.
    pub fn from_spacing(spacing: [f64; 3]) -> Self {
        let mut m = Self::IDENTITY;
        for (a, s) in spacing.iter().enumerate() {
            m.0[a][a] = *s;
        }
        m
    }

    pub fn apply(&self, p: [f64; 3]) -> [f64; 3] {
        let m = &self.0;
        let mut out = [0.0; 3];
        for (r, o) in out.iter_mut().enumerate() {
            *o = m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3];
        }
        out
    }

    /// Apply `rhs` first, then this transform.
    pub fn compose(self, rhs: Self) -> Self {
        Self(std::array::from_fn(|r| {
            std::array::from_fn(|c| (0..4).map(|k| self.0[r][k] * rhs.0[k][c]).sum())
        }))
    }

    /// Length of each voxel axis in world mm (column norms of the 3x3 part).
    pub fn spacing(&self) -> [f64; 3] {
        let m = &self.0;
        let mut s = [0.0; 3];
        for (c, v) in s.iter_mut().enumerate() {
            *v = (m[0][c].powi(2) + m[1][c].powi(2) + m[2][c].powi(2)).sqrt();
        }
        s
    }

    /// Inverse transform (world mm to continuous voxel index).
    /// Returns `None` if the matrix is singular.
    pub fn inverse(&self) -> Option<Affine> {
        let m = &self.0;
        let (a, b, c) = (m[0][0], m[0][1], m[0][2]);
        let (d, e, f) = (m[1][0], m[1][1], m[1][2]);
        let (g, h, i) = (m[2][0], m[2][1], m[2][2]);
        let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
        if det.abs() < 1e-12 {
            return None;
        }
        let inv = [
            [
                (e * i - f * h) / det,
                (c * h - b * i) / det,
                (b * f - c * e) / det,
            ],
            [
                (f * g - d * i) / det,
                (a * i - c * g) / det,
                (c * d - a * f) / det,
            ],
            [
                (d * h - e * g) / det,
                (b * g - a * h) / det,
                (a * e - b * d) / det,
            ],
        ];
        let t = [m[0][3], m[1][3], m[2][3]];
        let mut out = Self::IDENTITY;
        for r in 0..3 {
            out.0[r][..3].copy_from_slice(&inv[r]);
            out.0[r][3] = -(inv[r][0] * t[0] + inv[r][1] * t[1] + inv[r][2] * t[2]);
        }
        Some(out)
    }

    /// Affine from a NIfTI quaternion (qform).
    pub fn from_quatern(
        b: f64,
        c: f64,
        d: f64,
        offset: [f64; 3],
        pixdim: [f64; 3],
        qfac: f64,
    ) -> Self {
        let a = (1.0 - (b * b + c * c + d * d)).max(0.0).sqrt();
        let r = [
            [
                a * a + b * b - c * c - d * d,
                2.0 * (b * c - a * d),
                2.0 * (b * d + a * c),
            ],
            [
                2.0 * (b * c + a * d),
                a * a + c * c - b * b - d * d,
                2.0 * (c * d - a * b),
            ],
            [
                2.0 * (b * d - a * c),
                2.0 * (c * d + a * b),
                a * a + d * d - c * c - b * b,
            ],
        ];
        let q = if qfac < 0.0 { -1.0 } else { 1.0 };
        let scale = [pixdim[0], pixdim[1], pixdim[2] * q];
        let mut m = Self::IDENTITY;
        for row in 0..3 {
            for col in 0..3 {
                m.0[row][col] = r[row][col] * scale[col];
            }
            m.0[row][3] = offset[row];
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_roundtrip() {
        let mut a = Affine::from_quatern(0.1, -0.2, 0.3, [10.0, -20.0, 5.0], [0.8, 0.8, 0.8], 1.0);
        a.0[0][3] = 12.5;
        let inv = a.inverse().unwrap();
        let p = [13.0, 7.5, 101.0];
        let q = inv.apply(a.apply(p));
        for k in 0..3 {
            assert!((p[k] - q[k]).abs() < 1e-9);
        }
        let s = a.spacing();
        assert!((s[0] - 0.8).abs() < 1e-9 && (s[2] - 0.8).abs() < 1e-9);
    }
}

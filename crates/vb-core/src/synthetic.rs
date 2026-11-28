//! Deterministic synthetic data for tests, demos and visual regression.
//!
//! Changing anything here changes the visual goldens.

use crate::{Affine, Dims, Volume};

fn hash(i: u32) -> u32 {
    let mut x = i.wrapping_mul(0x9e37_79b9) ^ 0x85eb_ca6b;
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x
}

/// MP2RAGE-UNI-like phantom (96×96×80) on an obliquely rotated 0.8 mm grid:
/// bright WM core, GM shell with a "sulcus", dark CSF, and salt-and-pepper background.
pub fn mp2rage_phantom() -> (Volume<f32>, Volume<u16>) {
    let dims = Dims([96, 96, 80]);
    let (s, c) = (12f64.to_radians().sin(), 12f64.to_radians().cos());
    let mut affine = Affine::IDENTITY;
    affine.0[0] = [0.8 * c, -0.8 * s, 0.0, -38.0];
    affine.0[1] = [0.8 * s, 0.8 * c, 0.0, -45.0];
    affine.0[2] = [0.0, 0.0, 0.8, -30.0];
    let mut img = Volume::filled(dims, affine, 0f32);
    let mut lab = Volume::filled(dims, affine, 0u16);
    let [nx, ny, nz] = dims.0;
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let n = hash(i + nx * (j + ny * k));
                let p = [
                    (i as f64 - 48.0) / 40.0,
                    (j as f64 - 48.0) / 44.0,
                    (k as f64 - 40.0) / 32.0,
                ];
                let r = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
                let sulcus = (p[0] - 0.25).abs() < 0.03 && r > 0.55;
                let noise = (n % 200) as f32 - 100.0;
                let (val, l) = if r < 0.6 && !sulcus {
                    (3000.0, if r > 0.56 { 2 } else { 0 })
                } else if r < 0.85 && !sulcus {
                    (2000.0, if r > 0.81 { 1 } else { 3 })
                } else if r < 0.95 {
                    (800.0, 0)
                } else {
                    // MP2RAGE background: salt-and-pepper.
                    ((n % 4000) as f32, 0)
                };
                img.set([i, j, k], val + noise);
                lab.set([i, j, k], l);
            }
        }
    }
    (img, lab)
}

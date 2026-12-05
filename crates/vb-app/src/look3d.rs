//! How the 3D view is drawn (board I3DCutLook 06 A + B): SHADED as lit,
//! LINE as outlines on flat dark faces, DOTS as a halftone. Only the 3D
//! pane; slices never change (pixels are trusted only there).

/// LOOK in the 3D card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Look {
    #[default]
    Shaded,
    Line,
    Dots,
}

impl Look {
    pub const ALL: [Look; 3] = [Look::Shaded, Look::Line, Look::Dots];

    pub fn word(self) -> &'static str {
        match self {
            Look::Shaded => "SHADED",
            Look::Line => "LINE",
            Look::Dots => "DOTS",
        }
    }
}

/// Flat faces in LINE.
const FACE: [u8; 3] = [34, 34, 33];

/// LINE: silhouettes (a jump in depth or nothing beside), creases (depth
/// bending sharply) and label borders, in the surface's own colour
/// brightened; the faces flat and dark.
pub fn line(rgba: &mut [u8], depth: &[f32], label: &[u16], w: usize, h: usize, background: [u8; 3]) {
    let src = rgba.to_vec();
    let at = |x: usize, y: usize| depth[y * w + x];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let d = depth[i];
            if !d.is_finite() {
                continue;
            }
            let mut edge = false;
            let mut crease = 0f32;
            for (dx, dy) in [(1i64, 0i64), (0, 1), (-1, 0), (0, -1)] {
                let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                    continue;
                }
                let n = at(nx as usize, ny as usize);
                if !n.is_finite() || (n - d).abs() > 1.5 || label[ny as usize * w + nx as usize] != label[i] {
                    edge = true;
                }
            }
            if !edge && x > 0 && y > 0 && x + 1 < w && y + 1 < h {
                // Second difference of depth: a fold.
                let lx = at(x - 1, y) + at(x + 1, y) - 2.0 * d;
                let ly = at(x, y - 1) + at(x, y + 1) - 2.0 * d;
                crease = lx.abs().max(ly.abs());
            }
            let o = 4 * i;
            if edge || crease > 0.35 {
                for k in 0..3 {
                    rgba[o + k] = (u16::from(src[o + k]) + 255).div_ceil(2) as u8;
                }
            } else {
                rgba[o..o + 3].copy_from_slice(&FACE);
            }
        }
    }
    let _ = background;
}

/// DOTS: the frame resampled on a square grid of `pitch` pixels, each
/// cell one dot sized by its brightness, in its colour at full light.
pub fn dots(rgba: &mut [u8], depth: &[f32], w: usize, h: usize, pitch: usize, background: [u8; 3]) {
    let src = rgba.to_vec();
    for p in rgba.chunks_mut(4) {
        p[..3].copy_from_slice(&background);
    }
    let pitch = pitch.max(3);
    for cy in (0..h).step_by(pitch) {
        for cx in (0..w).step_by(pitch) {
            let (mut sum, mut lit, mut n) = ([0f32; 3], 0usize, 0usize);
            for y in cy..(cy + pitch).min(h) {
                for x in cx..(cx + pitch).min(w) {
                    n += 1;
                    if depth[y * w + x].is_finite() {
                        lit += 1;
                        for k in 0..3 {
                            sum[k] += f32::from(src[4 * (y * w + x) + k]);
                        }
                    }
                }
            }
            if lit * 2 < n {
                continue;
            }
            let mean = sum.map(|s| s / lit as f32);
            let lum = (0.3 * mean[0] + 0.59 * mean[1] + 0.11 * mean[2]) / 255.0;
            let top = mean.iter().copied().fold(1.0f32, f32::max);
            let colour = mean.map(|c| (c / top * 255.0).round() as u8);
            let r = 0.5 * pitch as f32 * lum.sqrt().clamp(0.15, 1.0);
            let (mx, my) = (cx as f32 + pitch as f32 / 2.0, cy as f32 + pitch as f32 / 2.0);
            for y in cy..(cy + pitch).min(h) {
                for x in cx..(cx + pitch).min(w) {
                    let (dx, dy) = (x as f32 + 0.5 - mx, y as f32 + 0.5 - my);
                    if dx * dx + dy * dy <= r * r {
                        rgba[4 * (y * w + x)..][..3].copy_from_slice(&colour);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_draws_the_rim_and_flattens_the_face() {
        // A 10×10 frame with a lit 6×6 square in the middle.
        let (w, h) = (10, 10);
        let mut rgba = vec![0u8; 4 * w * h];
        let mut depth = vec![f32::INFINITY; w * h];
        for y in 2..8 {
            for x in 2..8 {
                depth[y * w + x] = 5.0;
                rgba[4 * (y * w + x)..][..3].copy_from_slice(&[200, 100, 50]);
            }
        }
        let label = vec![0u16; w * h];
        let mut l = rgba.clone();
        line(&mut l, &depth, &label, w, h, [0; 3]);
        assert_eq!(&l[4 * (5 * w + 5)..][..3], &FACE, "inside: flat");
        assert_eq!(&l[4 * (2 * w + 5)..][..3], &[228, 178, 153], "rim: the colour lit up");
        let mut d = rgba.clone();
        dots(&mut d, &depth, w, h, 3, [1; 3]);
        assert_eq!(&d[0..3], &[1, 1, 1], "background stays");
        assert!(d.chunks(4).any(|p| p[0] == 255), "dots at full light");
    }
}

//! Frosted glass for layers that float over images (the quick ring).
//!
//! GPUI has no custom shaders or backdrop filters, but every pixel under
//! our floating layers is one we drew: the ink ground, flat panels and the
//! rendered pane images. So the backdrop is rebuilt here from that scene,
//! blurred (three box passes ≈ a Gaussian with σ = the CSS blur radius) and
//! tinted, and the shell shows the result under the layer.
//!
//! The blur is low-frequency, so it is computed on a grid `step` device
//! pixels apart and the shell scales the small result up.

use vb_render::Image;

use crate::layout::Rect;

/// What lies under a floating layer, in device pixels, back to front.
pub struct Scene<'a> {
    pub ground: [u8; 3],
    /// Flat rectangles (panels, title strips).
    pub rects: Vec<(Rect, [u8; 3])>,
    /// Rendered images placed at their rectangles (same size as the rect).
    pub images: Vec<(Rect, &'a Image)>,
}

impl Scene<'_> {
    /// Colour of the scene at device pixel (x, y).
    pub fn sample(&self, x: i64, y: i64) -> [u8; 3] {
        let inside = |r: &Rect| {
            x >= r.x as i64 && y >= r.y as i64 && x < (r.x + r.w) as i64 && y < (r.y + r.h) as i64
        };
        for (r, img) in self.images.iter().rev() {
            if inside(r) {
                let (ix, iy) = ((x - r.x as i64) as u32, (y - r.y as i64) as u32);
                if ix < img.width && iy < img.height {
                    let p = img.pixel(ix, iy);
                    return [p[0], p[1], p[2]];
                }
            }
        }
        for (r, c) in self.rects.iter().rev() {
            if inside(r) {
                return *c;
            }
        }
        self.ground
    }
}

/// The frosted backdrop of `region`: the scene blurred by `blur` device
/// pixels (σ) and tinted with `tint` = [r, g, b, alpha] (CSS
/// `background: rgba(...)` over `backdrop-filter: blur(...)`).
///
/// Returns an image `ceil(region / step)` in size, to be stretched over
/// `region`.
pub fn frosted(scene: &Scene, region: Rect, blur: f64, tint: [f32; 4], step: u32) -> Image {
    let step = step.max(1) as i64;
    // Box radius per pass in grid cells: three passes of width 2r + 1
    // have variance 3 * ((2r + 1)^2 - 1) / 12 = σ^2.
    let sigma = blur / step as f64;
    let r = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0)
        .round()
        .max(0.0) as i64;
    let margin = 3 * r;
    let w = (region.w as i64 + step - 1) / step;
    let h = (region.h as i64 + step - 1) / step;
    let (gw, gh) = (w + 2 * margin, h + 2 * margin);
    // Sample the scene on the grid, including a margin so edges blur
    // against what is really there.
    let mut buf = vec![0f32; (gw * gh * 3) as usize];
    for gy in 0..gh {
        for gx in 0..gw {
            let x = region.x as i64 + (gx - margin) * step + step / 2;
            let y = region.y as i64 + (gy - margin) * step + step / 2;
            let c = scene.sample(x, y);
            let i = ((gy * gw + gx) * 3) as usize;
            buf[i] = c[0] as f32;
            buf[i + 1] = c[1] as f32;
            buf[i + 2] = c[2] as f32;
        }
    }
    if r > 0 {
        let mut tmp = vec![0f32; buf.len()];
        for _ in 0..3 {
            box_pass(&buf, &mut tmp, gw, gh, r, true);
            box_pass(&tmp, &mut buf, gw, gh, r, false);
        }
    }
    let [tr, tg, tb, a] = tint;
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let i = (((y + margin) * gw + x + margin) * 3) as usize;
            for (k, t) in [tr, tg, tb].into_iter().enumerate() {
                rgba.push((buf[i + k] * (1.0 - a) + t * a).round().clamp(0.0, 255.0) as u8);
            }
            rgba.push(255);
        }
    }
    Image {
        width: w as u32,
        height: h as u32,
        rgba,
    }
}

/// One running-sum box blur pass along rows (`horizontal`) or columns,
/// clamping at the edges.
fn box_pass(src: &[f32], dst: &mut [f32], w: i64, h: i64, r: i64, horizontal: bool) {
    let (n, lines) = if horizontal { (w, h) } else { (h, w) };
    let idx = |line: i64, k: i64| -> usize {
        let k = k.clamp(0, n - 1);
        (if horizontal {
            line * w + k
        } else {
            k * w + line
        } * 3) as usize
    };
    let norm = 1.0 / (2 * r + 1) as f32;
    for line in 0..lines {
        let mut sum = [0f32; 3];
        for k in -r..=r {
            let i = idx(line, k);
            for c in 0..3 {
                sum[c] += src[i + c];
            }
        }
        for k in 0..n {
            let o = idx(line, k);
            for c in 0..3 {
                dst[o + c] = sum[c] * norm;
            }
            let (add, sub) = (idx(line, k + r + 1), idx(line, k - r));
            for c in 0..3 {
                sum[c] += src[add + c] - src[sub + c];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: u32, y: u32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn uniform_ground_gives_the_flat_tint() {
        // Over plain ink the frosted panel is exactly the flat composite
        // the fixed panels use (0.62 * 28 + 0.38 * 4 = 18.9 -> 19).
        let scene = Scene {
            ground: [4, 4, 4],
            rects: vec![],
            images: vec![],
        };
        let img = frosted(
            &scene,
            rect(10, 10, 40, 30),
            24.0,
            [28.0, 28.0, 28.0, 0.62],
            4,
        );
        assert_eq!((img.width, img.height), (10, 8));
        assert!(img.rgba.chunks(4).all(|p| p == [19, 19, 19, 255]));
    }

    #[test]
    fn blur_spreads_an_image_edge_and_keeps_the_mean() {
        let white = Image {
            width: 100,
            height: 200,
            rgba: vec![255; 100 * 200 * 4],
        };
        // Left half of the region is a white image, right half black ground.
        let scene = Scene {
            ground: [0, 0, 0],
            rects: vec![],
            images: vec![(rect(0, 0, 100, 200), &white)],
        };
        let img = frosted(&scene, rect(50, 50, 100, 100), 8.0, [0.0, 0.0, 0.0, 0.0], 1);
        let row: Vec<u8> = (0..100).map(|x| img.pixel(x, 50)[0]).collect();
        // Far from the edge: unchanged; at the edge: about half; monotone.
        assert!(row[5] > 250 && row[95] < 5, "{row:?}");
        assert!((row[49] as i32 - 128).abs() < 20, "{}", row[49]);
        assert!(row.windows(2).all(|p| p[0] >= p[1]));
        // σ ≈ 8: 16 px in from the edge is still visibly mixed (> 2σ ≈ 2%).
        assert!(row[34] < 255 && row[66] > 0);
    }

    #[test]
    fn coarse_grid_matches_fine_blur() {
        let mut img = Image {
            width: 64,
            height: 64,
            rgba: vec![0; 64 * 64 * 4],
        };
        for y in 0..64u32 {
            for x in 0..64u32 {
                let v = if (x / 8 + y / 8) % 2 == 0 { 220 } else { 30 };
                let i = ((y * 64 + x) * 4) as usize;
                img.rgba[i..i + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let scene = Scene {
            ground: [4, 4, 4],
            rects: vec![(rect(0, 0, 200, 10), [19, 19, 19])],
            images: vec![(rect(60, 60, 64, 64), &img)],
        };
        let region = rect(40, 40, 120, 120);
        let fine = frosted(&scene, region, 24.0, [28.0, 28.0, 28.0, 0.62], 1);
        let coarse = frosted(&scene, region, 24.0, [28.0, 28.0, 28.0, 0.62], 4);
        for (x, y) in [(0, 0), (60, 60), (100, 30), (119, 119)] {
            let a = fine.pixel(x, y)[0] as i32;
            let b = coarse.pixel(x / 4, y / 4)[0] as i32;
            assert!((a - b).abs() <= 4, "({x},{y}): {a} vs {b}");
        }
    }
}

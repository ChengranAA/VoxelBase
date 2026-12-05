//! Offscreen preview of statistical overlays on the MP2RAGE phantom.
//!
//! `cargo run -p vb-render --example overlay_preview -- out.png`
//!
//! Six axial panels, left to right then top to bottom:
//! HOT FADE · HOT HARD · HOT FADE positive only ·
//! COOLWARM FADE · VIRIDIS FADE · MAGMA FADE at a higher threshold.
//! The overlay lives on a 3× coarser (2.4 mm) grid than the anatomy, as a functional
//! map would, and is sampled trilinearly.

use vb_core::{Dims, Volume};
use vb_render::{
    Edge, Image, Overlay, OverlayMap, OverlayStyle, Plane, Sign, View, composite, render_cpu,
};

const PANEL: u32 = 360;
const GAP: u32 = 8;

fn main() {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "target/overlay-preview.png".into());
    let (anat, _) = vb_core::synthetic::mp2rage_phantom();

    // Synthetic z map on a 2.4 mm grid sharing the phantom's orientation.
    let mut affine = anat.affine;
    for row in affine.0.iter_mut().take(3) {
        for x in row.iter_mut().take(3) {
            *x *= 3.0;
        }
    }
    let dims = Dims([32, 32, 27]);
    let blobs: [([f32; 3], f32, f32); 6] = [
        ([11.0, 20.0, 14.0], 7.2, 2.6),
        ([21.0, 20.5, 14.0], 6.1, 2.3),
        ([16.0, 12.0, 13.0], 4.4, 1.8),
        ([10.0, 10.5, 14.0], -4.8, 2.0),
        ([23.0, 10.0, 13.5], 3.6, 1.5),
        ([15.5, 24.0, 14.0], -3.3, 1.3),
    ];
    let mut z = Volume::filled(dims, affine, 0f32);
    let hash = |i: u32| {
        let x = i.wrapping_mul(0x9e37_79b9) ^ 0x85eb_ca6b;
        ((x ^ (x >> 15)).wrapping_mul(0x2c1b_3c6d) >> 8) as f32 / (1u32 << 24) as f32 - 0.5
    };
    for k in 0..dims.0[2] {
        for j in 0..dims.0[1] {
            for i in 0..dims.0[0] {
                let p = [i as f32, j as f32, k as f32];
                let mut v = 0.9 * hash(i + 32 * (j + 32 * k));
                for (c, peak, r) in blobs {
                    let d2: f32 = (0..3).map(|a| (p[a] - c[a]).powi(2)).sum();
                    v += peak * (-d2 / (2.0 * r * r)).exp();
                }
                z.set([i, j, k], v);
            }
        }
    }

    let center = anat.affine.apply([48.0, 48.0, 42.0]);
    let mut view = View::orthogonal(Plane::Axial, center, 0.24, PANEL, PANEL);
    view.window = (0.0, 3500.0);
    view.crosshair = Some(anat.affine.apply([34.0, 60.0, 42.0]));

    let base = OverlayStyle::default();
    let styles = [
        base,
        OverlayStyle {
            edge: Edge::Hard,
            ..base
        },
        OverlayStyle {
            sign: Sign::Positive,
            ..base
        },
        OverlayStyle {
            map: OverlayMap::Coolwarm,
            ..base
        },
        OverlayStyle {
            map: OverlayMap::Viridis,
            ..base
        },
        OverlayStyle {
            map: OverlayMap::Magma,
            threshold: 4.5,
            ..base
        },
    ];

    let (cols, rows) = (3u32, 2u32);
    let (w, h) = (
        cols * PANEL + (cols + 1) * GAP,
        rows * PANEL + (rows + 1) * GAP,
    );
    let mut sheet = Image {
        width: w,
        height: h,
        rgba: [4, 4, 4, 255].repeat((w * h) as usize),
    };
    for (n, style) in styles.iter().enumerate() {
        let mut img = render_cpu(&anat, None, &view);
        composite(
            &mut img,
            &view,
            &[Overlay {
                source: &z,
                style: *style,
                cut: None,
            }],
        );
        let (ox, oy) = (
            GAP + (n as u32 % cols) * (PANEL + GAP),
            GAP + (n as u32 / cols) * (PANEL + GAP),
        );
        for y in 0..PANEL {
            let src = (4 * y * PANEL) as usize;
            let dst = (4 * ((oy + y) * w + ox)) as usize;
            sheet.rgba[dst..dst + 4 * PANEL as usize]
                .copy_from_slice(&img.rgba[src..src + 4 * PANEL as usize]);
        }
    }
    sheet.save_png(&out).expect("write png");
    println!("{out}");
}

//! Visual regression tests.
//!
//! Each case is rendered on the GPU and checked two ways:
//! 1. against the CPU reference renderer (same math, catches shader bugs),
//! 2. against a golden PNG in `tests/golden/` (catches unintended changes).
//!
//! Regenerate goldens after an intended change with
//! `UPDATE_GOLDEN=1 cargo test -p vb-render --test visual`.
//! On failure, actual and diff images are written to `target/visual-diff/`.
//! Without a GPU adapter the GPU half is skipped unless `VB_REQUIRE_GPU=1`.

use std::path::PathBuf;

use vb_core::Volume;
use vb_render::{Colormap, GpuContext, Image, Plane, SliceRenderer, View, render_cpu};

/// Allowed per-channel difference and fraction of pixels allowed to exceed it.
/// Nearest-neighbour lookups can flip at exact voxel boundaries when a GPU
/// fuses multiply-adds, so a tiny fraction of pixels may differ.
const TOL: u8 = 2;
const MAX_BAD_FRACTION: f64 = 0.002;

fn phantom() -> (Volume<f32>, Volume<u16>) {
    vb_core::synthetic::mp2rage_phantom()
}

struct Case {
    name: &'static str,
    view: View,
    with_labels: bool,
}

fn cases(img: &Volume<f32>) -> Vec<Case> {
    let center = img.affine.apply([48.0, 48.0, 40.0]);
    let base = |plane| {
        let mut v = View::orthogonal(plane, center, 0.45, 192, 192);
        v.window = (0.0, 3500.0);
        v.crosshair = Some(center);
        v
    };
    let mut hot = base(Plane::Coronal);
    hot.colormap = Colormap::Hot;
    hot.crosshair = None;
    let mut oblique = View::oblique(center, [0.8, 0.5, 0.3], [-0.2, 0.3, -1.0], 0.4, 160, 128);
    oblique.window = (500.0, 3200.0);
    oblique.label_opacity = 0.35;
    vec![
        Case {
            name: "axial_labels",
            view: base(Plane::Axial),
            with_labels: true,
        },
        Case {
            name: "coronal_labels",
            view: base(Plane::Coronal),
            with_labels: true,
        },
        Case {
            name: "sagittal_labels",
            view: base(Plane::Sagittal),
            with_labels: true,
        },
        Case {
            name: "coronal_hot",
            view: hot,
            with_labels: false,
        },
        Case {
            name: "oblique_labels",
            view: oblique,
            with_labels: true,
        },
    ]
}

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn diff_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/visual-diff")
}

fn check(name: &str, what: &str, actual: &Image, expected: &Image) -> Result<(), String> {
    let d = actual.diff(expected, TOL);
    if d.bad_fraction() <= MAX_BAD_FRACTION {
        return Ok(());
    }
    let dir = diff_dir();
    actual.save_png(dir.join(format!("{name}.actual.png"))).ok();
    expected
        .save_png(dir.join(format!("{name}.expected.png")))
        .ok();
    actual
        .diff_image(expected, TOL)
        .save_png(dir.join(format!("{name}.diff.png")))
        .ok();
    Err(format!(
        "{name}: {what} mismatch: {} of {} pixels off by >{TOL} (max {}); see {}",
        d.bad_pixels,
        d.total_pixels,
        d.max_delta,
        dir.display()
    ))
}

#[test]
fn slice_views_match_reference_and_golden() {
    let (img, lab) = phantom();
    let update = std::env::var_os("UPDATE_GOLDEN").is_some();
    let require_gpu = std::env::var_os("VB_REQUIRE_GPU").is_some();

    let gpu = match GpuContext::headless().and_then(|ctx| SliceRenderer::new(ctx, &img)) {
        Ok(mut r) => {
            eprintln!(
                "GPU: {} ({:?})",
                r.adapter_info().name,
                r.adapter_info().backend
            );
            r.set_labels(Some(&lab));
            Some(r)
        }
        Err(e) if !require_gpu => {
            eprintln!("skipping GPU checks: {e}");
            None
        }
        Err(e) => panic!("GPU required: {e}"),
    };

    let mut failures = Vec::new();
    for case in cases(&img) {
        let labels = case.with_labels.then_some(&lab);
        let cpu = render_cpu(&img, labels, &case.view);

        if let Some(r) = &gpu {
            // The renderer holds labels; temporarily match the case.
            let gpu_img = if case.with_labels {
                r.render(&case.view).unwrap()
            } else {
                let mut v = case.view;
                v.label_opacity = 0.0;
                r.render(&v).unwrap()
            };
            if let Err(e) = check(case.name, "GPU vs CPU", &gpu_img, &cpu) {
                failures.push(e);
            }
        }

        let path = golden_dir().join(format!("{}.png", case.name));
        if update {
            cpu.save_png(&path).unwrap();
            continue;
        }
        match Image::load_png(&path) {
            Ok(golden) => {
                if let Err(e) = check(case.name, "golden", &cpu, &golden) {
                    failures.push(e);
                }
            }
            Err(e) => failures.push(format!(
                "{}: missing golden {} ({e})",
                case.name,
                path.display()
            )),
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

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

use std::sync::Arc;
use std::time::Duration;

use vb_core::{BrickSource, LabelSource, Volume};
use vb_render::{
    Colormap, DEFAULT_POOL_BYTES, GpuContext, Image, Plane, SliceRenderer, View, render_cpu,
};
use vb_seg::{LabelVolume, Replica, brush};
use vb_store::MemoryPyramid;

/// Allowed per-channel difference and fraction of pixels allowed to exceed
/// it: none. Voxel lookups break ties the same way on the GPU and the CPU
/// (`ROUND` in shade.rs and slice.wgsl), so the two must agree exactly.
const TOL: u8 = 1;
const MAX_BAD_FRACTION: f64 = 0.0;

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
    // Zoomed in to single voxels, with the voxel grid, axis-aligned and oblique.
    let mut grid = View::orthogonal(Plane::Axial, center, 0.06, 128, 128);
    grid.window = (0.0, 3500.0);
    grid.voxel_grid = 0.35;
    let mut grid_oblique =
        View::oblique(center, [0.8, 0.5, 0.3], [-0.2, 0.3, -1.0], 0.07, 128, 128);
    grid_oblique.window = (0.0, 3500.0);
    grid_oblique.voxel_grid = 0.35;
    vec![
        Case {
            name: "voxel_grid",
            view: grid,
            with_labels: true,
        },
        Case {
            name: "voxel_grid_oblique",
            view: grid_oblique,
            with_labels: true,
        },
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
        // Labels as 1px outlines (the ALIGN lens).
        Case {
            name: "axial_outlines",
            view: View {
                label_outline: true,
                ..base(Plane::Axial)
            },
            with_labels: true,
        },
        Case {
            name: "oblique_outlines",
            view: View {
                label_outline: true,
                ..oblique
            },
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

    let pyramid: Arc<dyn BrickSource> = Arc::new(MemoryPyramid::from_volume(img.clone()));
    let mut gpu = match GpuContext::headless()
        .and_then(|ctx| SliceRenderer::new(ctx, pyramid, DEFAULT_POOL_BYTES))
    {
        Ok(mut r) => {
            eprintln!(
                "GPU: {} ({:?})",
                r.adapter_info().name,
                r.adapter_info().backend
            );
            // GPU gets the sparse bricked volume, CPU the dense image:
            // also checks that the two storages render identically.
            r.set_labels(Some(&LabelVolume::from_dense(&lab))).unwrap();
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
        let labels = case.with_labels.then_some(&lab as &dyn LabelSource);
        let cpu = render_cpu(&img, labels, &case.view);

        if let Some(r) = &mut gpu {
            assert!(
                r.prepare(&[case.view], Some(Duration::from_secs(20)))
                    .complete()
            );
            assert_eq!(r.level_for(&case.view), 0);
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

/// Editing labels and re-uploading only the dirty bricks gives the same
/// picture as rendering the edited volume on the CPU.
#[test]
fn incremental_label_upload_matches_cpu() {
    let (img, lab) = phantom();
    let Ok(ctx) = GpuContext::headless() else {
        assert!(std::env::var_os("VB_REQUIRE_GPU").is_none(), "GPU required");
        eprintln!("skipping: no GPU");
        return;
    };
    let mut r = SliceRenderer::new(
        ctx,
        Arc::new(MemoryPyramid::from_volume(img.clone())),
        DEFAULT_POOL_BYTES,
    )
    .unwrap();
    let mut rep = Replica::new(1, LabelVolume::from_dense(&lab));
    r.set_labels(Some(&rep.labels)).unwrap();

    // Paint a sphere of a new label that spans several bricks, plus an erase.
    let c = [40, 50, 40];
    let ball = brush::sphere(c, 9.0, img.spacing(), img.dims);
    rep.commit(ball.into_iter().map(|v| (v, 7)).collect());
    rep.commit(
        brush::sphere([60, 40, 40], 4.0, img.spacing(), img.dims)
            .into_iter()
            .map(|v| (v, 0))
            .collect(),
    );
    let dirty = rep.labels.take_dirty();
    assert!(dirty.len() > 1);
    r.update_label_bricks(&rep.labels, dirty).unwrap();

    let center = img.affine.apply([40.0, 50.0, 40.0]);
    for plane in [Plane::Axial, Plane::Coronal, Plane::Sagittal] {
        let mut v = View::orthogonal(plane, center, 0.45, 192, 192);
        v.window = (0.0, 3500.0);
        let cpu = render_cpu(&img, Some(&rep.labels), &v);
        assert!(r.prepare(&[v], Some(Duration::from_secs(20))).complete());
        let gpu = r.render(&v).unwrap();
        check(&format!("incremental_{plane:?}"), "GPU vs CPU", &gpu, &cpu).unwrap();
    }
}

#[test]
fn custom_palettes_hide_and_recolour_labels_identically_on_gpu_and_cpu() {
    let (img, lab) = phantom();
    let mut pal = vb_render::Palette::default();
    pal.set(3, [250, 20, 200], 255); // GM recoloured
    pal.set(1, [0, 0, 0], 0); // CSF border hidden
    pal.set(2, [255, 255, 255], 128); // WM border at half opacity
    let center = img.affine.apply([48.0, 48.0, 40.0]);
    let mut v = View::orthogonal(Plane::Axial, center, 0.45, 192, 192);
    v.window = (0.0, 3500.0);
    v.label_opacity = 0.5;
    let labels = LabelVolume::from_dense(&lab);
    let cpu = vb_render::render_cpu_palette(&img, Some(&labels), &v, &pal);
    // Hidden label: identical to removing it from the data.
    let mut without = lab.clone();
    for l in without.data.iter_mut() {
        if *l == 1 {
            *l = 0;
        }
    }
    let mut pal_rest = pal.clone();
    pal_rest.set(1, vb_render::label_rgb(1), 255);
    let expect = vb_render::render_cpu_palette(
        &img,
        Some(&LabelVolume::from_dense(&without)),
        &v,
        &pal_rest,
    );
    assert_eq!(cpu.rgba, expect.rgba);
    // Recolouring shows: many magenta-tinted pixels, none in the default.
    let magenta = |im: &Image| {
        im.rgba
            .chunks(4)
            .filter(|p| p[0] as i32 > p[1] as i32 + 40 && p[2] as i32 > p[1] as i32 + 40)
            .count()
    };
    let default = render_cpu(&img, Some(&labels), &v);
    assert!(
        magenta(&cpu) > 500 && magenta(&default) == 0,
        "{} {}",
        magenta(&cpu),
        magenta(&default)
    );
    let Ok(ctx) = GpuContext::headless() else {
        eprintln!("skipping GPU half: no GPU");
        return;
    };
    let mut r = SliceRenderer::new(
        ctx,
        Arc::new(MemoryPyramid::from_volume(img.clone())),
        DEFAULT_POOL_BYTES,
    )
    .unwrap();
    r.set_labels(Some(&labels)).unwrap();
    r.set_palette(&pal);
    assert!(r.prepare(&[v], Some(Duration::from_secs(20))).complete());
    let gpu = r.render(&v).unwrap();
    check("palette", "GPU vs CPU", &gpu, &cpu).unwrap();
}

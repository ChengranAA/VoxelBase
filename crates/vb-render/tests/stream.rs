//! Brick streaming: level selection, coarse fallback, eviction under a
//! small pool, and reading from an on-disk store.

use std::sync::Arc;
use std::time::Duration;

use vb_core::{BrickSource, nifti, synthetic::mp2rage_phantom};
use vb_render::{GpuContext, Image, Plane, SliceRenderer, View, render_cpu_level};
use vb_store::MemoryPyramid;

/// Every pixel must come from the same voxel; its grey may differ by one
/// level (GPU and CPU round the window mapping differently).
const TOL: u8 = 1;
const MAX_BAD: f64 = 0.0;
const WAIT: Option<Duration> = Some(Duration::from_secs(20));

fn gpu() -> Option<GpuContext> {
    match GpuContext::headless() {
        Ok(c) => Some(c),
        Err(e) => {
            assert!(
                std::env::var_os("VB_REQUIRE_GPU").is_none(),
                "GPU required: {e}"
            );
            eprintln!("skipping: {e}");
            None
        }
    }
}

fn same(name: &str, a: &Image, b: &Image) {
    let d = a.diff(b, TOL);
    assert!(
        d.bad_fraction() <= MAX_BAD,
        "{name}: {} of {} pixels differ (max {})",
        d.bad_pixels,
        d.total_pixels,
        d.max_delta
    );
}

fn source() -> Arc<dyn BrickSource> {
    Arc::new(MemoryPyramid::from_volume(mp2rage_phantom().0))
}

/// A view of `plane` cut along the phantom's (rotated) voxel grid, as the
/// app shows it: the screen axes are the voxel axes closest to the world
/// ones. Then every pixel's sample is well inside one voxel and the GPU and
/// the CPU must agree exactly. (Cuts across the grid are compared in the
/// app's GUI tests, where boundary pixels are allowed to round either way.)
fn view(plane: Plane, center: [f64; 3], mm: f64, w: u32, h: u32) -> View {
    let a = mp2rage_phantom().0.affine;
    let axis = |i: usize| {
        let c = [a.0[0][i], a.0[1][i], a.0[2][i]];
        let l = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
        c.map(|x| x / l)
    };
    let closest = |w: [f64; 3]| {
        let (i, d) = (0..3)
            .map(|i| {
                let c = axis(i);
                (i, c[0] * w[0] + c[1] * w[1] + c[2] * w[2])
            })
            .max_by(|x, y| x.1.abs().total_cmp(&y.1.abs()))
            .unwrap();
        axis(i).map(|x| x * d.signum())
    };
    let (u, v) = match plane {
        Plane::Axial => ([1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        Plane::Coronal => ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
        Plane::Sagittal => ([0.0, -1.0, 0.0], [0.0, 0.0, -1.0]),
    };
    let mut v = View::oblique(center, closest(u), closest(v), mm, w, h);
    v.window = (0.0, 3500.0);
    v
}

fn center(src: &dyn BrickSource) -> [f64; 3] {
    src.base_affine().apply([48.0, 48.0, 40.0])
}

#[test]
fn zoomed_out_views_use_coarser_levels() {
    let Some(ctx) = gpu() else { return };
    let src = source();
    let mut r = SliceRenderer::new(ctx, src.clone(), 64 << 20).unwrap();
    assert_eq!(r.level_count(), 3);
    let c = center(&*src);
    for (mm, want) in [(0.5, 0), (1.7, 1), (3.3, 2), (20.0, 2)] {
        let v = view(Plane::Coronal, c, mm, 96, 80);
        assert_eq!(r.level_for(&v), want, "{mm} mm/px");
        assert!(r.prepare(&[v], WAIT).complete());
        same(
            &format!("level {want}"),
            &r.render(&v).unwrap(),
            &render_cpu_level(&*src, want, None, &v),
        );
    }
}

#[test]
fn missing_bricks_fall_back_to_the_coarsest_level() {
    let Some(ctx) = gpu() else { return };
    let src = source();
    let r = SliceRenderer::new(ctx, src.clone(), 64 << 20).unwrap();
    let v = view(Plane::Axial, center(&*src), 0.45, 160, 160);
    assert_eq!(r.level_for(&v), 0);
    // Nothing requested yet: only the pinned coarsest level is resident.
    same(
        "fallback",
        &r.render(&v).unwrap(),
        &render_cpu_level(&*src, 2, None, &v),
    );
}

#[test]
fn small_pool_evicts_and_stays_correct() {
    let Some(ctx) = gpu() else { return };
    let src = source();
    // Room for the pinned coarsest brick and 6 more.
    let mut r = SliceRenderer::new(ctx, src.clone(), 7 * 32 * 32 * 32 * 4).unwrap();
    assert_eq!(r.pool_slots(), 7);
    let c = center(&*src);

    // Too big for the pool at its zoom: drawn from a coarser level that
    // fits, completely, instead of bricks evicting each other.
    let big = view(Plane::Axial, c, 0.45, 192, 192);
    assert!(r.needed_bricks(&big, 0).len() > 6);
    let res = r.prepare(&[big], Some(Duration::from_millis(500)));
    assert!(res.complete());
    assert!(r.level_for(&big) > 0);
    r.render(&big).unwrap();

    // Small views in different places, back and forth: each needs eviction,
    // and must still match the CPU exactly (stale page entries would not).
    let a = view(Plane::Axial, c, 0.45, 40, 40);
    let off = [c[0] + 26.0, c[1] - 26.0, c[2]];
    let b = view(Plane::Axial, off, 0.45, 40, 40);
    for (name, v) in [("a", a), ("b", b), ("a again", a), ("b again", b)] {
        assert!(r.needed_bricks(&v, 0).len() <= 6);
        assert!(r.prepare(&[v], WAIT).complete(), "{name}");
        same(
            name,
            &r.render(&v).unwrap(),
            &render_cpu_level(&*src, 0, None, &v),
        );
    }
}

#[test]
fn streams_from_an_on_disk_store() {
    let Some(ctx) = gpu() else { return };
    let dir = std::env::temp_dir().join(format!("vb-render-stream-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src_path = dir.join("uni.nii.gz");
    nifti::write_volume(&src_path, &mp2rage_phantom().0).unwrap();
    let store: Arc<dyn BrickSource> =
        Arc::new(vb_store::convert_nifti(&src_path, &dir.join("uni.zarr"), |_| {}).unwrap());
    let mut r = SliceRenderer::new(ctx, store.clone(), 64 << 20).unwrap();
    let c = center(&*store);
    let views = [
        view(Plane::Axial, c, 0.45, 160, 160),
        view(Plane::Coronal, c, 0.45, 160, 128),
        view(Plane::Sagittal, c, 0.45, 128, 128),
    ];
    assert!(r.prepare(&views, WAIT).complete());
    // Reads already in flight finish shortly; nothing new is queued.
    let t = std::time::Instant::now();
    while r.loading() {
        assert!(
            t.elapsed() < Duration::from_secs(2),
            "loader did not go idle"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    for (i, v) in views.iter().enumerate() {
        same(
            &format!("view {i}"),
            &r.render(v).unwrap(),
            &render_cpu_level(&*store, 0, None, v),
        );
    }
}

#[test]
fn streams_16_bit_scaled_bricks() {
    let Some(ctx) = gpu() else { return };
    let dir = std::env::temp_dir().join(format!("vb-render-u16-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = mp2rage_phantom().0;
    let mut vol = vb_core::Volume::filled(f.dims, f.affine, 0u16);
    for (o, v) in vol.data.iter_mut().zip(&f.data) {
        *o = (v.max(0.0) * 2.0).round().min(65535.0) as u16;
    }
    // Stored raw, read as raw · 0.5 + 10.
    let src_path = dir.join("uni.nii");
    nifti::write_volume(&src_path, &vol).unwrap();
    let mut b = std::fs::read(&src_path).unwrap();
    b[112..116].copy_from_slice(&0.5f32.to_le_bytes());
    b[116..120].copy_from_slice(&10f32.to_le_bytes());
    std::fs::write(&src_path, b).unwrap();
    let store = vb_store::convert_nifti(&src_path, &dir.join("uni.zarr"), |_| {}).unwrap();
    assert_eq!(store.encoding().ty, vb_core::BrickType::U16);
    let store: Arc<dyn BrickSource> = Arc::new(store);

    // Half the bytes a brick: twice the slots for the same memory.
    let mut r = SliceRenderer::new(ctx, store.clone(), 64 << 20).unwrap();
    assert_eq!(r.pool_slots(), (64 << 20) / (32 * 32 * 32 * 2));
    let c = center(&*store);
    for (mm, level) in [(0.45, 0), (1.7, 1), (3.3, 2)] {
        for plane in [Plane::Axial, Plane::Coronal, Plane::Sagittal] {
            let v = view(plane, c, mm, 128, 112);
            assert_eq!(r.level_for(&v), level);
            assert!(r.prepare(&[v], WAIT).complete());
            same(
                &format!("{plane:?} level {level}"),
                &r.render(&v).unwrap(),
                &render_cpu_level(&*store, level, None, &v),
            );
        }
    }
}

#[test]
fn sparse_label_pool_grows_and_frees() {
    use vb_core::{Affine, Dims, Volume};
    use vb_seg::{LabelVolume, Replica, brush};
    let Some(ctx) = gpu() else { return };
    // 8×8×5 = 320 bricks, more than the pool's initial 64 label slots.
    let dims = Dims([256, 256, 160]);
    let mut img = Volume::filled(dims, Affine::from_spacing([0.5; 3]), 0f32);
    for (i, v) in img.data.iter_mut().enumerate() {
        *v = (i % 997) as f32;
    }
    let src: Arc<dyn BrickSource> = Arc::new(MemoryPyramid::from_volume(img.clone()));
    let mut r = SliceRenderer::new(ctx, src.clone(), 64 << 20).unwrap();
    let mut rep = Replica::new(1, LabelVolume::new(dims, img.affine));
    r.set_labels(Some(&rep.labels)).unwrap();
    assert_eq!(
        r.label_bricks(),
        0,
        "empty segmentation uses no label bricks"
    );

    // A small blob in the middle of every brick.
    for z in (16..160).step_by(32) {
        for y in (16..256).step_by(32) {
            for x in (16..256).step_by(32) {
                rep.commit(
                    brush::sphere([x, y, z], 1.0, img.spacing(), dims)
                        .into_iter()
                        .map(|v| (v, 5))
                        .collect(),
                );
            }
        }
    }
    let dirty = rep.labels.take_dirty();
    r.update_label_bricks(&rep.labels, dirty).unwrap();
    assert_eq!(r.label_bricks(), 320);

    let mut v = view(
        Plane::Axial,
        img.affine.apply([128.0, 128.0, 48.0]),
        0.5,
        256,
        256,
    );
    v.window = (0.0, 997.0);
    v.label_opacity = 0.8;
    assert!(r.prepare(&[v], WAIT).complete());
    same(
        "labels after growth",
        &r.render(&v).unwrap(),
        &vb_render::render_cpu(&img, Some(&rep.labels), &v),
    );

    // Undoing everything frees the bricks again.
    while rep.undo().is_some() {}
    let dirty = rep.labels.take_dirty();
    r.update_label_bricks(&rep.labels, dirty).unwrap();
    assert_eq!(r.label_bricks(), 0);
    same(
        "labels erased",
        &r.render(&v).unwrap(),
        &vb_render::render_cpu(&img, None, &v),
    );
}

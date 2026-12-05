use std::path::PathBuf;

use vb_core::{Affine, BrickCoord, Dims, Volume, nifti, synthetic::mp2rage_phantom};
use vb_store::{BrickStore, convert_nifti, level_dims, open_or_convert};

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("vb-store-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Odd-sized volume with a rotated affine and a zero background corner.
fn odd_volume() -> Volume<f32> {
    let dims = Dims([70, 45, 33]);
    let mut a = Affine::from_spacing([0.5, 0.6, 0.7]);
    a.0[0][1] = 0.1;
    a.0[0][3] = -12.0;
    a.0[2][3] = 3.5;
    let mut v = Volume::filled(dims, a, 0f32);
    for k in 0..33 {
        for j in 0..45 {
            for i in 0..70 {
                if i >= 32 || j >= 32 || k >= 32 {
                    v.set([i, j, k], ((i * 7 + j * 13 + k * 29) % 101) as f32 + 0.25);
                }
            }
        }
    }
    v
}

#[test]
fn level0_roundtrips_and_levels_are_means() {
    let dir = scratch("odd");
    let vol = odd_volume();
    let src = dir.join("odd.nii.gz");
    nifti::write_volume(&src, &vol).unwrap();
    let mut calls = 0;
    let store = convert_nifti(&src, &dir.join("odd.zarr"), |_| calls += 1).unwrap();
    assert!(calls > 0);

    // 70 → 35 → 18: three levels.
    assert_eq!(store.levels().len(), 3);
    assert_eq!(store.levels()[1].dims, Dims([35, 23, 17]));
    assert_eq!(store.levels()[2].dims, level_dims(vol.dims, 2));

    let l0 = store.read_level(0).unwrap();
    assert_eq!(l0.data, vol.data);
    assert_eq!(l0.affine, nifti::read_header(&src).unwrap().affine);

    // Level 1 voxel = mean of its (in-bounds) children, including the odd edge.
    let l1 = store.read_level(1).unwrap();
    for p in [[3u32, 4, 5], [34, 22, 16], [0, 0, 0], [20, 10, 16]] {
        let (mut s, mut n) = (0f32, 0);
        for d in 0..8u32 {
            let q = [
                2 * p[0] + (d & 1),
                2 * p[1] + ((d >> 1) & 1),
                2 * p[2] + (d >> 2),
            ];
            if (0..3).all(|a| q[a] < vol.dims.0[a]) {
                s += vol.get(q);
                n += 1;
            }
        }
        assert!((l1.get(p) - s / n as f32).abs() < 1e-4, "{p:?}");
    }

    // A coarse voxel's centre is the mean of its children's centres.
    let a1 = store.levels()[1].affine;
    let c = a1.apply([3.0, 4.0, 5.0]);
    let mut m = [0.0; 3];
    for d in 0..8u32 {
        let q = [
            6.0 + (d & 1) as f64,
            8.0 + ((d >> 1) & 1) as f64,
            10.0 + (d >> 2) as f64,
        ];
        let w = l0.affine.apply(q);
        for a in 0..3 {
            m[a] += w[a] / 8.0;
        }
    }
    for a in 0..3 {
        assert!((c[a] - m[a]).abs() < 1e-9);
    }

    // The all-zero corner brick is not stored but reads as zeros; its
    // neighbours share one shard file (8 × 8 bricks, one deep).
    assert!(
        store
            .read_brick(0, BrickCoord([0, 0, 0]))
            .unwrap()
            .iter()
            .all(|&v| v == 0.0)
    );
    assert!(store.root().join("0/c/0/0/0").exists());
    assert!(!store.root().join("0/c/0/0/1").exists());
}

#[test]
fn phantom_window_and_cache_reuse() {
    let dir = scratch("phantom");
    let (img, _) = mp2rage_phantom();
    let src = dir.join("uni.nii.gz");
    nifti::write_volume(&src, &img).unwrap();
    let cache = dir.join("cache");

    let mut converted = 0;
    let s1 = open_or_convert(&src, Some(&cache), |_| converted += 1).unwrap();
    assert!(converted > 0);
    let (lo, hi) = s1.window();
    assert!(lo < 100.0 && hi > 3000.0, "{lo} {hi}");
    assert_eq!(s1.value(0, [48, 48, 40]), img.get([48, 48, 40]));

    let mut again = 0;
    let s2 = open_or_convert(&src, Some(&cache), |_| again += 1).unwrap();
    assert_eq!(again, 0, "cached store reused");
    assert_eq!(s2.root(), s1.root());

    // Touching the source invalidates the cache entry.
    std::thread::sleep(std::time::Duration::from_millis(20));
    nifti::write_volume(&src, &img).unwrap();
    let mut third = 0;
    let s3 = open_or_convert(&src, Some(&cache), |_| third += 1).unwrap();
    assert!(third > 0);
    assert_ne!(s3.root(), s1.root());
}

#[test]
fn incomplete_store_is_rejected() {
    let dir = scratch("partial");
    let vol = odd_volume();
    let src = dir.join("odd.nii");
    nifti::write_volume(&src, &vol).unwrap();
    let dst = dir.join("odd.zarr");
    convert_nifti(&src, &dst, |_| {}).unwrap();
    let meta = dst.join("zarr.json");
    let text = std::fs::read_to_string(&meta)
        .unwrap()
        .replace("\"complete\": true", "\"complete\": false");
    std::fs::write(&meta, text).unwrap();
    assert!(BrickStore::open(&dst).is_err());
}

#[test]
fn memory_pyramid_matches_converted_store() {
    use vb_core::BrickSource;
    let dir = scratch("pyramid");
    let vol = odd_volume();
    let src = dir.join("odd.nii");
    nifti::write_volume(&src, &vol).unwrap();
    let store = convert_nifti(&src, &dir.join("odd.zarr"), |_| {}).unwrap();
    let mem = vb_store::MemoryPyramid::from_volume(nifti::read_volume(&src).unwrap());
    assert_eq!(mem.level_count(), store.level_count());
    for l in 0..mem.level_count() {
        let g = vb_core::BrickGrid::new(level_dims(mem.base_dims(), l));
        for bz in 0..g.bricks[2] {
            for by in 0..g.bricks[1] {
                for bx in 0..g.bricks[0] {
                    let c = BrickCoord([bx, by, bz]);
                    assert_eq!(mem.brick(l, c), store.brick(l, c), "level {l} brick {c:?}");
                }
            }
        }
    }
}

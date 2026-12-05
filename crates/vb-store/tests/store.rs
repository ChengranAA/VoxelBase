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

/// `vol` written as a 16-bit NIfTI with `scl_slope` 0.5 and `scl_inter` 10.
pub fn write_scaled_u16(path: &std::path::Path, vol: &Volume<u16>) {
    nifti::write_volume(path, vol).unwrap();
    let mut b = std::fs::read(path).unwrap();
    b[112..116].copy_from_slice(&0.5f32.to_le_bytes());
    b[116..120].copy_from_slice(&10f32.to_le_bytes());
    std::fs::write(path, b).unwrap();
}

#[test]
fn sixteen_bit_images_stay_sixteen_bit() {
    use vb_core::{BrickSource, BrickType, Encoding};
    let dir = scratch("u16");
    let f = odd_volume();
    let mut vol = Volume::filled(f.dims, f.affine, 0u16);
    for (o, v) in vol.data.iter_mut().zip(&f.data) {
        *o = (*v * 600.0) as u16; // up to 60 000, the first brick all zero
    }
    let src = dir.join("u16.nii");
    write_scaled_u16(&src, &vol);
    let (_, want) = nifti::read_frame(&src, 0).unwrap();
    let store = convert_nifti(&src, &dir.join("u16.zarr"), |_| {}).unwrap();

    assert_eq!(
        store.encoding(),
        Encoding { ty: BrickType::U16, slope: 0.5, inter: 10.0 }
    );
    let meta = std::fs::read_to_string(dir.join("u16.zarr/0/zarr.json")).unwrap();
    assert!(meta.contains("\"uint16\""), "{meta}");
    // Values as the file says, exactly.
    assert_eq!(store.read_level(0).unwrap().data, want.data);
    // Raw zero is not stored, and reads as the intercept.
    let c = BrickCoord([0, 0, 0]);
    assert!(store.raw_brick(0, c).unwrap().is_none());
    assert!(store.brick(0, c).iter().all(|&v| v == 10.0));
    // A raw brick is the 16-bit elements.
    let c = BrickCoord([1, 0, 0]);
    let raw = BrickSource::raw_brick(&store, 0, c).unwrap();
    assert_eq!(raw.len(), BrickType::U16.brick_bytes());
    let v = u16::from_ne_bytes([raw[2], raw[3]]);
    assert_eq!(v as f32 * 0.5 + 10.0, store.brick(0, c)[1]);

    // Coarser levels: means, rounded to the nearest raw step.
    let l1 = store.read_level(1).unwrap();
    for p in [[3u32, 4, 5], [34, 22, 16], [20, 10, 16]] {
        let (mut s, mut n) = (0f32, 0);
        for d in 0..8u32 {
            let q = [2 * p[0] + (d & 1), 2 * p[1] + ((d >> 1) & 1), 2 * p[2] + (d >> 2)];
            if q[0] < f.dims.0[0] && q[1] < f.dims.0[1] && q[2] < f.dims.0[2] {
                s += want.get(q);
                n += 1;
            }
        }
        let mean = s / n as f32;
        assert!((l1.get(p) - mean).abs() <= 0.25 + 1e-3, "{p:?}: {} vs {mean}", l1.get(p));
    }
}

#[test]
fn stores_before_typed_bricks_still_read_and_get_converted_again() {
    let dir = scratch("v1");
    let vol = odd_volume();
    let src = dir.join("v1.nii.gz");
    nifti::write_volume(&src, &vol).unwrap();
    let cache = dir.join("cache");
    let store = open_or_convert(&src, Some(&cache), |_| {}).unwrap();
    let root = store.root().to_path_buf();
    drop(store);
    // Mark it as written by version 1.
    let p = root.join("zarr.json");
    let meta = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, meta.replace("\"version\": 2", "\"version\": 1")).unwrap();
    let old = BrickStore::open(&root).unwrap();
    assert_eq!(old.version(), 1);
    assert_eq!(old.read_level(0).unwrap().data, vol.data);
    drop(old);
    let mut converted = false;
    let again = open_or_convert(&src, Some(&cache), |_| converted = true).unwrap();
    assert!(converted, "a version 1 store is converted again");
    assert_eq!(again.version(), 2);
}

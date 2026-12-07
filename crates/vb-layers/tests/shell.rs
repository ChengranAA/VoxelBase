//! Validation on concentric spherical shells, where depth and volume
//! fractions are known exactly.

use std::collections::BTreeSet;
use std::time::Instant;

use vb_core::{Affine, Dims, LabelSource, Volume};
use vb_layers::{LayerField, LayerParams, Method};
use vb_seg::{LabelVolume, Replica};

const N: u32 = 96;
const SP: f64 = 0.5;
const R1: f64 = 10.0; // WM surface, mm
const R2: f64 = 20.0; // pial surface, mm

fn radius(v: [u32; 3]) -> f64 {
    let c = (N as f64 - 1.0) / 2.0;
    (((v[0] as f64 - c).powi(2) + (v[1] as f64 - c).powi(2) + (v[2] as f64 - c).powi(2)).sqrt())
        * SP
}

/// LAYNII-style rim of a shell: GM between R1 and R2, inner border = WM
/// voxels touching GM, outer border = CSF voxels touching GM.
fn shell() -> Volume<u16> {
    let dims = Dims([N; 3]);
    let tissue = |v: [i64; 3]| -> u8 {
        if !dims.contains(v) {
            return 2;
        }
        let r = radius(v.map(|x| x as u32));
        if r < R1 {
            0
        } else if r <= R2 {
            1
        } else {
            2
        } // 0 WM, 1 GM, 2 CSF
    };
    let mut out = Volume::filled(dims, Affine::from_spacing([SP; 3]), 0u16);
    for z in 0..N {
        for y in 0..N {
            for x in 0..N {
                let v = [x as i64, y as i64, z as i64];
                let t = tissue(v);
                let touches_gm = [
                    [1i64, 0, 0],
                    [-1, 0, 0],
                    [0, 1, 0],
                    [0, -1, 0],
                    [0, 0, 1],
                    [0, 0, -1],
                ]
                .iter()
                .any(|d| tissue([v[0] + d[0], v[1] + d[1], v[2] + d[2]]) == 1);
                let l = match t {
                    1 => 3,
                    0 if touches_gm => 2,
                    2 if touches_gm => 1,
                    _ => 0,
                };
                out.set([x, y, z], l);
            }
        }
    }
    out
}

fn params(method: Method) -> LayerParams {
    LayerParams {
        layers: 6,
        method,
        ..Default::default()
    }
}

fn gm_voxels(rim: &Volume<u16>) -> Vec<[u32; 3]> {
    let mut v = Vec::new();
    for z in 0..N {
        for y in 0..N {
            for x in 0..N {
                if rim.get([x, y, z]) == 3 {
                    v.push([x, y, z]);
                }
            }
        }
    }
    v
}

fn cv(counts: &[usize]) -> f64 {
    let m = counts.iter().sum::<usize>() as f64 / counts.len() as f64;
    let var = counts.iter().map(|&c| (c as f64 - m).powi(2)).sum::<f64>() / counts.len() as f64;
    var.sqrt() / m
}

#[test]
fn equidistant_depth_matches_the_analytic_shell() {
    let rim = shell();
    let mut f = LayerField::new(rim.dims, rim.affine, params(Method::Equidistant));
    let t = Instant::now();
    f.compute_all(&rim);
    eprintln!(
        "full compute {}³: {:.0} ms",
        N,
        t.elapsed().as_secs_f64() * 1e3
    );
    let gm = gm_voxels(&rim);
    let (mut sum, mut worst) = (0.0, 0.0f64);
    for &v in &gm {
        let want = (radius(v) - R1) / (R2 - R1);
        let got = f.depth(v).expect("every GM voxel gets a depth") as f64;
        sum += (got - want).abs();
        worst = worst.max((got - want).abs());
    }
    let mean = sum / gm.len() as f64;
    eprintln!("equidistant depth error: mean {mean:.3}, max {worst:.3}");
    assert!(mean < 0.04, "mean error {mean}");
    assert!(worst < 0.12, "max error {worst}");
}

#[test]
fn equivolume_layers_hold_equal_volumes() {
    let rim = shell();
    let gm = gm_voxels(&rim);
    let counts = |method| {
        let mut f = LayerField::new(rim.dims, rim.affine, params(method));
        f.compute_all(&rim);
        let mut c = vec![0usize; 6];
        for &v in &gm {
            c[f.layer(v) as usize - 1] += 1;
        }
        (c, f)
    };
    let (ed, fd) = counts(Method::Equidistant);
    let (ev, f) = counts(Method::Equivolume);
    eprintln!(
        "voxels per layer, equidistant {ed:?} (cv {:.2}), equivolume {ev:?} (cv {:.2})",
        cv(&ed),
        cv(&ev)
    );
    assert!(
        cv(&ed) > 0.3,
        "the shell must actually be curved enough to matter"
    );
    // LayNii's equivolume evens the layers out a good deal, not fully.
    assert!(
        cv(&ev) < 0.6 * cv(&ed),
        "equivolume layers should hold more equal volumes"
    );

    // Depth vs. the exact volume fraction of a spherical shell: closer
    // than the equidistant depth.
    let err = |f: &LayerField| {
        let mut sum = 0.0;
        for &v in &gm {
            let r = radius(v);
            let want = (r.powi(3) - R1.powi(3)) / (R2.powi(3) - R1.powi(3));
            sum += (f.depth(v).unwrap() as f64 - want).abs();
        }
        sum / gm.len() as f64
    };
    let (ev_err, ed_err) = (err(&f), err(&fd));
    eprintln!("depth vs exact shell volume fraction: equivolume {ev_err:.3}, equidistant {ed_err:.3}");
    assert!(ev_err < 0.6 * ed_err, "{ev_err} vs {ed_err}");
}

#[test]
fn incremental_update_equals_full_recompute() {
    let rim = shell();
    for method in [Method::Equidistant, Method::Equivolume] {
        let mut rep = Replica::new(1, LabelVolume::from_dense(&rim));
        let mut f = LayerField::new(rim.dims, rim.affine, params(method));
        f.compute_all(&rep.labels);
        rep.labels.take_dirty();

        // Edit: push the WM border outward in one patch (GM → WM border).
        let mut writes = Vec::new();
        for z in 40..56u32 {
            for y in 40..56u32 {
                for x in 60..80u32 {
                    let r = radius([x, y, z]);
                    if (R1..R1 + 2.0).contains(&r) {
                        writes.push(([x, y, z], 2u16));
                    }
                }
            }
        }
        assert!(!writes.is_empty());
        rep.commit(writes);
        let dirty: BTreeSet<_> = rep.labels.take_dirty();
        let t = Instant::now();
        let changed = f.update(&rep.labels, &dirty);
        eprintln!(
            "{method:?}: incremental update of {} dirty bricks: {:.0} ms, {} layer bricks changed",
            dirty.len(),
            t.elapsed().as_secs_f64() * 1e3,
            changed.len()
        );
        assert!(!changed.is_empty());

        let mut fresh = LayerField::new(rim.dims, rim.affine, params(method));
        fresh.compute_all(&rep.labels);
        for z in 0..N {
            for y in 0..N {
                for x in 0..N {
                    let v = [x, y, z];
                    assert_eq!(f.layer(v), fresh.layer(v), "{method:?} layer at {v:?}");
                    assert_eq!(
                        f.depth(v).map(f32::to_bits),
                        fresh.depth(v).map(f32::to_bits),
                        "{method:?} depth at {v:?}"
                    );
                    assert_eq!(
                        f.thickness(v).map(f32::to_bits),
                        fresh.thickness(v).map(f32::to_bits),
                        "{method:?} thickness at {v:?}"
                    );
                }
            }
        }
        // Display encoding.
        let v = gm_voxels(&rim)[0];
        assert_eq!(
            fresh.label(v),
            vb_core::SEQUENTIAL_LABEL_BASE + fresh.layer(v)
        );
    }
}

#[test]
fn thickness_matches_the_shell() {
    let rim = shell();
    let mut f = LayerField::new(rim.dims, rim.affine, params(Method::Equidistant));
    f.compute_all(&LabelVolume::from_dense(&rim));
    let gm = gm_voxels(&rim);
    let t: Vec<f64> = gm
        .iter()
        .filter_map(|&v| f.thickness(v))
        .map(f64::from)
        .collect();
    assert!(
        t.len() > gm.len() * 9 / 10,
        "most GM voxels have a thickness"
    );
    let mean = t.iter().sum::<f64>() / t.len() as f64;
    // Distances run to the border voxels' centres, half a voxel beyond each surface.
    assert!(
        (mean - (R2 - R1)).abs() < 1.2,
        "mean thickness {mean} vs {}",
        R2 - R1
    );
    // Border voxels are not GM but take the nearby value.
    let border = (0..N)
        .map(|x| [x, N / 2, N / 2])
        .find(|&v| rim.get(v) == 2)
        .unwrap();
    assert!(f.thickness(border).is_none());
    let near = f.thickness_near(border).unwrap() as f64;
    assert!((near - (R2 - R1)).abs() < 2.0, "{near}");
    // Outside cortex: nothing.
    assert!(f.thickness_near([0, 0, 0]).is_none());
}

#[test]
fn tiled_full_computation_equals_one_box() {
    // Large enough for several tiles along x.
    let rim = shell();
    let mut big = Volume::filled(Dims([300, N, N]), rim.affine, 0u16);
    for z in 0..N {
        for y in 0..N {
            for x in 0..N {
                let l = rim.get([x, y, z]);
                big.set([x, y, z], l);
                big.set([x + 200, y, z], l);
            }
        }
    }
    let labels = LabelVolume::from_dense(&big);
    for method in [Method::Equidistant, Method::Equivolume] {
        let mut tiled = LayerField::new(big.dims, big.affine, params(method));
        tiled.compute_all(&labels);
        let mut one = LayerField::new(big.dims, big.affine, params(method));
        one.compute_all_untiled(&labels);
        for z in (0..N).step_by(2) {
            for y in (0..N).step_by(2) {
                for x in 0..300 {
                    let v = [x, y, z];
                    assert_eq!(tiled.layer(v), one.layer(v), "{method:?} {v:?}");
                    assert_eq!(
                        tiled.thickness(v).map(f32::to_bits),
                        one.thickness(v).map(f32::to_bits)
                    );
                }
            }
        }
    }
}

#[test]
fn any_labels_layer_like_the_rim() {
    // An aseg-like segmentation of the same shell: white matter 41 filled,
    // cortex 42, nothing outside; layered by picking 42, the inner boundary
    // 41 and the rest outside, it gives the rim's layers.
    let rim = shell();
    let mut aseg = Volume::filled(rim.dims, rim.affine, 0u16);
    for z in 0..N {
        for y in 0..N {
            for x in 0..N {
                let v = [x, y, z];
                let r = radius(v);
                let l = if rim.get(v) == 3 {
                    42
                } else if r < R1 {
                    41
                } else {
                    0
                };
                aseg.set(v, l);
            }
        }
    }
    let picked = LayerParams {
        gm: 42,
        inner: 41,
        outer_rest: true,
        ..params(Method::Equidistant)
    };
    let mut a = LayerField::new(rim.dims, rim.affine, picked);
    a.compute_all(&aseg);
    let mut b = LayerField::new(rim.dims, rim.affine, params(Method::Equidistant));
    b.compute_all(&rim);
    for v in gm_voxels(&rim) {
        assert_eq!(a.layer(v), b.layer(v), "{v:?}");
    }
}

/// The shell layered by LayNii itself (`LN2_LAYERS -rim shell_rim.nii.gz
/// -nr_layers 6 -equivol`, v2.10.0): our layers must be the same voxel for
/// voxel, except where the depth sits on a layer boundary (we use the real
/// π in the smoothing weights, LayNii 3.141592: the last bit can differ).
/// `VB_WRITE_SHELL=path` writes the rim to run LayNii on.
#[test]
fn layers_equal_laynii_on_the_shell() {
    let rim = shell();
    if let Ok(p) = std::env::var("VB_WRITE_SHELL") {
        vb_core::nifti::write_volume(&p, &rim).unwrap();
    }
    let data = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data");
    for (method, file) in [
        (Method::Equidistant, "shell_laynii_layers_equidist.nii.gz"),
        (Method::Equivolume, "shell_laynii_layers_equivol.nii.gz"),
    ] {
        let want = vb_core::nifti::read_labels(format!("{data}/{file}")).unwrap();
        let mut f = LayerField::new(rim.dims, rim.affine, params(method));
        f.compute_all(&rim);
        let mut on_boundary = 0;
        for v in gm_voxels(&rim) {
            let (ours, theirs) = (f.layer(v), want.get(v));
            if ours != theirs {
                let x = f.depth(v).unwrap() as f64 * 6.0;
                assert!(
                    ours.abs_diff(theirs) == 1 && (x - x.round()).abs() < 2e-4,
                    "{method:?} at {v:?}: layer {ours}, LayNii {theirs}, depth·6 {x}"
                );
                on_boundary += 1;
            }
        }
        assert!(on_boundary < 20, "{method:?}: {on_boundary} voxels on a boundary");
    }
}

//! Opt-in: the app on varied real data (one real head stored many ways).
//!
//!     cargo run --release -p vb-core --example real_variants -- target/real-bids target/real-variants
//!     VOXELBASE_REAL_VARIANTS=target/real-variants cargo test --release -p vb-app --test real_variants -- --ignored
//!
//! The UI lint opens the same folder when it exists (tools/ui-lint/run.sh
//! mounts it).

use std::path::{Path, PathBuf};

use vb_app::files::{Class, Workspace};

fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("VOXELBASE_REAL_VARIANTS").expect("VOXELBASE_REAL_VARIANTS"))
}

/// Intensity-weighted centre of the head, in world millimetres, through
/// the app's own open path.
fn centroid(path: &Path) -> [f64; 3] {
    let opened = vb_app::open::open(Some(path), None, None, |_| {}).expect("opens");
    let img = &opened.viewer.image;
    let [nx, ny, nz] = img.dims().0;
    let affine = img.affine();
    let (mut w, mut acc) = (0.0f64, [0.0f64; 3]);
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                let v = img.value([x, y, z]).max(0.0) as f64;
                if v > 0.0 {
                    let p = affine.apply([x as f64, y as f64, z as f64]);
                    w += v;
                    (0..3).for_each(|k| acc[k] += v * p[k]);
                }
            }
        }
    }
    acc.map(|a| a / w.max(1e-9))
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
}

#[test]
#[ignore = "requires target/real-variants (see the header)"]
fn one_head_stored_many_ways_lands_in_one_place() {
    let r = root();
    let at = |rel: &str| r.join(rel);
    let reference = centroid(&at("sub-01/ses-1/anat/sub-01_ses-1_T1w.nii.gz"));
    let mut problems = Vec::new();
    for (rel, tol) in [
        ("sub-01/ses-2/anat/sub-01_ses-2_acq-lps_T1w.nii.gz", 1.5),
        ("sub-03/ses-1/anat/sub-03_ses-1_acq-pir_T1w.nii.gz", 1.5),
        ("sub-02/ses-1/anat/sub-02_ses-1_acq-thick_T1w.nii.gz", 2.5),
    ] {
        let c = centroid(&at(rel));
        let d = dist(c, reference);
        println!("{rel}: centre {c:.1?}, {d:.2} mm from the source");
        if d > tol {
            problems.push(format!(
                "{rel}: the head is {d:.1} mm away ({c:.1?} vs {reference:.1?})"
            ));
        }
    }
    // The oblique copy: same voxels, a turned grid; the reader must keep
    // the turn (not snap it to the axes).
    let oblique = vb_app::open::open(
        Some(&at("sub-02/ses-1/anat/sub-02_ses-1_acq-oblique_T1w.nii.gz")),
        None,
        None,
        |_| {},
    )
    .expect("opens");
    let a = oblique.viewer.image.affine();
    let off_axis = a.0[2][1].abs().max(a.0[1][2].abs());
    if off_axis < 0.2 {
        problems.push(format!("oblique: the tilt was lost ({:?})", a.0));
    }
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
#[ignore = "requires target/real-variants (see the header)"]
fn the_folder_reads_as_subjects_sessions_runs_and_derivatives() {
    let r = root();
    let ws = Workspace::scan(&r);
    let names: Vec<String> = ws
        .images
        .iter()
        .map(|e| e.rel.display().to_string())
        .collect();
    let subjects: std::collections::BTreeSet<_> = ws
        .images
        .iter()
        .map(|e| e.subject.clone())
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(subjects.len(), 3, "{names:#?}");
    let sessions: std::collections::BTreeSet<_> = ws
        .images
        .iter()
        .filter(|e| e.subject == "01")
        .map(|e| e.session.clone())
        .collect();
    assert_eq!(sessions.len(), 2, "{sessions:?}");
    let runs = ws
        .images
        .iter()
        .filter(|e| e.class == Class::Series4d)
        .count();
    assert_eq!(runs, 3, "{names:#?}");
    assert!(
        ws.images
            .iter()
            .any(|e| vb_app::laid::is_statistic(&e.path.to_string_lossy())),
        "the z map reads as a statistic: {names:#?}"
    );
    let t1 = ws
        .images
        .iter()
        .find(|e| e.rel.ends_with("sub-01_ses-1_T1w.nii.gz"))
        .expect("source T1w");
    assert!(
        t1.default_segmentation().is_some(),
        "rim pairs with its T1w"
    );

    // COVERAGE on the second session: two runs 18 mm apart.
    let anat = r.join("sub-01/ses-2/anat/sub-01_ses-2_acq-lps_T1w.nii.gz");
    let img = vb_core::nifti::read_volume(&anat).unwrap();
    let fov = |rel: &str| {
        let h = vb_core::nifti::read_header(r.join(rel)).unwrap();
        vb_app::coverage::Fov {
            dims: h.dims,
            affine: h.affine,
        }
    };
    let runs = [
        fov("sub-01/ses-2/func/sub-01_ses-2_task-rest_acq-prefrontal_run-1_bold.nii.gz"),
        fov("sub-01/ses-2/func/sub-01_ses-2_task-rest_acq-prefrontal_run-2_bold.nii.gz"),
    ];
    let count = vb_app::coverage::count(img.dims, img.affine, &runs);
    let hi = count.data.iter().cloned().fold(0.0f32, f32::max);
    let (_, top) = img.range();
    let missed = vb_app::coverage::missed(&count, |i| img.data[i] > top * 0.1);
    println!(
        "coverage: up to {hi} runs, {:.0}% of the head missed",
        missed * 100.0
    );
    assert_eq!(hi, 2.0);
    // The run is a 150 × 45 × 30 mm prefrontal slab: most of the head is
    // outside it, but not all.
    assert!(
        missed > 0.5 && missed < 0.995,
        "a prefrontal slab misses most of the head"
    );
}

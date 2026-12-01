//! A real FreeSurfer surface as a MESH layer, against its own T1 (fixtures:
//! see the README's "Surface and mesh readers").

use std::path::PathBuf;

use vb_app::meshes::MeshLayer;
use vb_core::IntensitySource;

/// lh.white in scanner space lies on the white-matter boundary of the
/// subject's T1 (FreeSurfer normalises white matter to 110): misplaced by
/// even a few millimetres, the values under its vertices would spread over
/// CSF, grey matter and background.
#[test]
#[ignore = "requires the MNE sample subject (VOXELBASE_SURFACE_QA)"]
fn white_surface_sits_on_the_white_matter_boundary() {
    let qa = PathBuf::from(std::env::var_os("VOXELBASE_SURFACE_QA").unwrap());
    let subject = qa.join("sample");
    let mesh = MeshLayer::open(&subject.join("surf/lh.white")).unwrap();
    assert!(mesh.placed() && mesh.in_slices);
    let t1 = vb_core::mgh::read_frame(subject.join("mri/T1.mgz"), 0).unwrap();
    assert!(!mesh.outside(t1.dims, &t1.affine));
    let inv = t1.affine.inverse().unwrap();
    let mut values: Vec<f32> = mesh
        .chunk
        .positions
        .iter()
        .step_by(37)
        .map(|p| {
            let v = inv.apply(p.map(f64::from)).map(|x| x.round() as u32);
            t1.value(v)
        })
        .collect();
    values.sort_by(f32::total_cmp);
    let median = values[values.len() / 2];
    // On the boundary: between cortex (~70) and white matter (110).
    assert!((80.0..=115.0).contains(&median), "median T1 {median}");
    // The surface must not be shifted: a 3 mm shift along x lands most
    // vertices off the boundary.
    let shifted = mesh
        .chunk
        .positions
        .iter()
        .step_by(37)
        .map(|p| {
            let q = [p[0] as f64 + 3.0, p[1] as f64, p[2] as f64];
            let v = inv.apply(q).map(|x| x.round() as u32);
            t1.value(v)
        })
        .filter(|v| (90.0..=112.0).contains(v))
        .count();
    let here = values
        .iter()
        .filter(|v| (90.0..=112.0).contains(*v))
        .count();
    assert!(
        here > shifted,
        "{here} on the boundary vs {shifted} when shifted"
    );
}

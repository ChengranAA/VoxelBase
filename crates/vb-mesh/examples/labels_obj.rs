//! The surface of some labels as an OBJ (world mm), with the same Surface
//! Nets mesher the 3D view uses. The user manual's mesh picture is the
//! outside of WM + GM of the T1-map rim (tools/manual/t1map_rim.py):
//!
//! `cargo run --release -p vb-mesh --example labels_obj -- rim_dseg.nii.gz out.obj 2 3`

use std::io::Write;

use vb_core::LabelSource;
use vb_mesh::{LabelSet, SurfaceMesher};

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: labels_obj LABELS.nii.gz OUT.obj [LABEL...]");
        std::process::exit(2);
    }
    let labels = vb_core::nifti::read_labels(&args[1]).map_err(std::io::Error::other)?;
    let only: Vec<u16> = args[3..].iter().filter_map(|a| a.parse().ok()).collect();
    let set = if only.is_empty() {
        LabelSet::NonZero
    } else {
        LabelSet::Only(only)
    };
    let mut mesher = SurfaceMesher::new(labels.dims(), labels.affine, set);
    mesher.smoothing = 6;
    mesher.set_level(1);
    mesher.rebuild(&labels);
    let mesh = mesher.welded();
    let mut out = std::io::BufWriter::new(std::fs::File::create(&args[2])?);
    for p in &mesh.positions {
        writeln!(out, "v {:.3} {:.3} {:.3}", p[0], p[1], p[2])?;
    }
    for t in mesh.indices.chunks(3) {
        writeln!(out, "f {} {} {}", t[0] + 1, t[1] + 1, t[2] + 1)?;
    }
    eprintln!("{} triangles", mesh.triangle_count());
    Ok(())
}

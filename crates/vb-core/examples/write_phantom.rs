//! Write the synthetic MP2RAGE phantom and its rim labels as NIfTI.
//!
//! `cargo run -p vb-core --example write_phantom -- OUT_DIR`

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| ".".into()));
    std::fs::create_dir_all(&dir).expect("create output dir");
    let (img, lab) = vb_core::synthetic::mp2rage_phantom();
    vb_core::nifti::write_volume(dir.join("phantom_uni.nii.gz"), &img).expect("write image");
    vb_core::nifti::write_volume(dir.join("phantom_rim.nii.gz"), &lab).expect("write labels");
    println!("wrote {}", dir.display());
}

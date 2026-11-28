//! Convert a NIfTI image into a brick store.
//!
//! `cargo run --release -p vb-store --example convert -- IN.nii[.gz] OUT.zarr`

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(src), Some(dst)) = (args.next(), args.next()) else {
        eprintln!("usage: convert IN.nii[.gz] OUT.zarr");
        std::process::exit(2);
    };
    let t = std::time::Instant::now();
    let store = vb_store::convert_nifti(src.as_ref(), dst.as_ref(), |p| {
        eprint!("\rlevel {} {:5.1}%", p.level, 100.0 * p.fraction());
    })
    .unwrap_or_else(|e| {
        eprintln!("\nerror: {e}");
        std::process::exit(1);
    });
    eprintln!();
    for (l, info) in store.levels().iter().enumerate() {
        println!("level {l}: {:?}", info.dims.0);
    }
    println!(
        "window {:?}, {:.2}s",
        store.window(),
        t.elapsed().as_secs_f64()
    );
}

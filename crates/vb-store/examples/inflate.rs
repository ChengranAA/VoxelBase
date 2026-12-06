//! Reading a NIfTI from start to end as the converter does (32 slices at a
//! time, nothing else): the speed of decompression alone.
//!
//! `cargo run --release -p vb-store --example inflate -- IMAGE.nii[.gz]`

fn main() {
    let p = std::env::args().nth(1).expect("IMAGE");
    let t = std::time::Instant::now();
    let mut r = vb_core::nifti::SliceReader::open(&p, 0).unwrap();
    let mut buf = Vec::new();
    let mut n = 0u64;
    loop {
        r.read_raw_into(32, &mut buf).unwrap();
        if buf.is_empty() {
            break;
        }
        n += buf.len() as u64;
    }
    let s = t.elapsed().as_secs_f64();
    println!("{:.2} GB in {s:.2} s: {:.2} GB/s", n as f64 / 1e9, n as f64 / 1e9 / s);
}

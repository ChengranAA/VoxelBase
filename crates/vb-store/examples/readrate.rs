//! Read rate of stores of the same image: the same bricks (every k-th
//! of level 0), 8 threads as the streamer reads, warm page cache,
//! alternating so neither gets the warmer machine.
//!
//! `cargo run --release -p vb-store --example readrate -- A.zarr B.zarr ...`

use std::time::Instant;

use rayon::prelude::*;
use vb_core::BrickCoord;

fn main() {
    let stores: Vec<_> = std::env::args().skip(1).map(|p| (vb_store::BrickStore::open(&p).unwrap(), p)).collect();
    let info = *stores[0].0.base();
    assert!(
        stores.iter().all(|(s, _)| s.base().dims == info.dims),
        "stores of the same image only"
    );
    let [gx, gy, gz] = info.grid.bricks;
    let total = gx * gy * gz;
    let step = (total / 70_000).max(1);
    let coords: Vec<BrickCoord> = (0..total)
        .step_by(step as usize)
        .map(|i| BrickCoord([i % gx, (i / gx) % gy, i / (gx * gy)]))
        .collect();
    let pool = rayon::ThreadPoolBuilder::new().num_threads(8).build().unwrap();
    let mut best = vec![0f64; stores.len()];
    for _ in 0..4 {
        for (k, (s, _)) in stores.iter().enumerate() {
            let t = Instant::now();
            pool.install(|| coords.par_iter().for_each(|&c| { s.raw_brick(0, c).unwrap(); }));
            best[k] = best[k].max(coords.len() as f64 / t.elapsed().as_secs_f64());
        }
    }
    for ((_, p), b) in stores.iter().zip(best) {
        println!("{b:>9.0} bricks/s  {p}");
    }
}

//! Two stores of the same image, brick by brick: level 0 must match bit
//! for bit; coarser levels report how many values differ (a narrowed
//! store rounds its means).
//!
//! `cargo run --release -p vb-store --example verify -- A.zarr B.zarr`

use rayon::prelude::*;
use vb_core::BrickCoord;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a = vb_store::BrickStore::open(&args[0]).expect("A");
    let b = vb_store::BrickStore::open(&args[1]).expect("B");
    println!("A {:?} v{}  B {:?} v{}", a.encoding(), a.version(), b.encoding(), b.version());
    assert_eq!(a.levels().len(), b.levels().len());
    for (l, info) in a.levels().iter().enumerate() {
        let [gx, gy, gz] = info.grid.bricks;
        let n = (gx * gy * gz) as usize;
        let (diff, max) = (0..n)
            .into_par_iter()
            .map(|i| {
                let i = i as u32;
                let c = BrickCoord([i % gx, (i / gx) % gy, i / (gx * gy)]);
                let (x, y) = (a.read_brick(l as u32, c).unwrap(), b.read_brick(l as u32, c).unwrap());
                x.iter().zip(y.iter()).fold((0usize, 0f32), |(d, m), (p, q)| {
                    if p.to_bits() == q.to_bits() || (p.is_nan() && q.is_nan()) {
                        (d, m)
                    } else {
                        (d + 1, m.max((p - q).abs()))
                    }
                })
            })
            .reduce(|| (0, 0.0), |a, b| (a.0 + b.0, a.1.max(b.1)));
        println!("level {l}: {n} bricks, {diff} values differ (max {max})");
        if l == 0 {
            assert_eq!(diff, 0, "level 0 must match exactly");
        }
    }
}

//! Brick codecs on a real image: bytes on disk and decode speed of each
//! predictor × byte layout × zstd level, against the store's own
//! (`zstd` level 3 on the raw bytes).
//!
//! `cargo run --release -p vb-store --example codec -- IMAGE.nii[.gz] [MAX_BRICKS]`

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use rayon::prelude::*;
use vb_core::{BRICK_SIZE, BrickCoord, BrickType};

const S: usize = BRICK_SIZE as usize;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pred {
    None,
    Left,
    Med,
    Lorenzo,
}

/// Element `i` as a signed integer (f32 by its bits).
fn get(raw: &[u8], ty: BrickType, i: usize) -> i64 {
    match ty {
        BrickType::U8 => raw[i] as i64,
        BrickType::I8 => raw[i] as i8 as i64,
        BrickType::U16 => u16::from_le_bytes([raw[2 * i], raw[2 * i + 1]]) as i64,
        BrickType::I16 => i16::from_le_bytes([raw[2 * i], raw[2 * i + 1]]) as i64,
        BrickType::F32 => i32::from_le_bytes(raw[4 * i..][..4].try_into().unwrap()) as i64,
    }
}

fn bits(ty: BrickType) -> u32 {
    8 * ty.size() as u32
}

fn zig(r: i64, b: u32) -> u64 {
    // Wrap to a signed b-bit residual, then zigzag.
    let r = (r << (64 - b)) >> (64 - b);
    (((r << 1) ^ (r >> 63)) as u64) & (u64::MAX >> (64 - b))
}

fn unzig(u: u64) -> i64 {
    ((u >> 1) as i64) ^ -((u & 1) as i64)
}

fn predict(v: &[i64], p: Pred, x: usize, y: usize, z: usize) -> i64 {
    let at = |x: usize, y: usize, z: usize| v[x + S * (y + S * z)];
    match p {
        Pred::None => 0,
        Pred::Left => {
            if x > 0 {
                at(x - 1, y, z)
            } else if y > 0 {
                at(x, y - 1, z)
            } else if z > 0 {
                at(x, y, z - 1)
            } else {
                0
            }
        }
        Pred::Med => {
            if x == 0 || y == 0 {
                return predict(v, Pred::Left, x, y, z);
            }
            let (a, b, c) = (at(x - 1, y, z), at(x, y - 1, z), at(x - 1, y - 1, z));
            if c >= a.max(b) {
                a.min(b)
            } else if c <= a.min(b) {
                a.max(b)
            } else {
                a + b - c
            }
        }
        Pred::Lorenzo => {
            if x == 0 || y == 0 || z == 0 {
                return predict(v, Pred::Med, x, y, z);
            }
            at(x - 1, y, z) + at(x, y - 1, z) + at(x, y, z - 1)
                - at(x - 1, y - 1, z)
                - at(x - 1, y, z - 1)
                - at(x, y - 1, z - 1)
                + at(x - 1, y - 1, z - 1)
        }
    }
}

/// Filtered bytes: residuals (zigzag), little-endian, optionally shuffled
/// into byte planes.
fn filter(raw: &[u8], ty: BrickType, p: Pred, shuffle: bool) -> Vec<u8> {
    let w = ty.size();
    let n = raw.len() / w;
    let v: Vec<i64> = (0..n).map(|i| get(raw, ty, i)).collect();
    let b = bits(ty);
    let mut out = vec![0u8; raw.len()];
    for z in 0..S {
        for y in 0..S {
            for x in 0..S {
                let i = x + S * (y + S * z);
                let u = if p == Pred::None {
                    (v[i] as u64) & (u64::MAX >> (64 - b))
                } else {
                    zig(v[i] - predict(&v, p, x, y, z), b)
                };
                for k in 0..w {
                    let byte = (u >> (8 * k)) as u8;
                    if shuffle {
                        out[k * n + i] = byte;
                    } else {
                        out[w * i + k] = byte;
                    }
                }
            }
        }
    }
    out
}

/// The inverse of [`filter`], into raw little-endian elements.
fn unfilter(f: &[u8], ty: BrickType, p: Pred, shuffle: bool, out: &mut [u8], v: &mut Vec<i64>) {
    let w = ty.size();
    let n = f.len() / w;
    let b = bits(ty);
    v.clear();
    v.resize(n, 0);
    for z in 0..S {
        for y in 0..S {
            for x in 0..S {
                let i = x + S * (y + S * z);
                let mut u = 0u64;
                for k in 0..w {
                    let byte = if shuffle { f[k * n + i] } else { f[w * i + k] };
                    u |= (byte as u64) << (8 * k);
                }
                let val = if p == Pred::None {
                    let s = u as i64;
                    (s << (64 - b)) >> (64 - b)
                } else {
                    let r = predict(v, p, x, y, z) + unzig(u);
                    (r << (64 - b)) >> (64 - b)
                };
                v[i] = val;
                for k in 0..w {
                    out[w * i + k] = (val >> (8 * k)) as u8;
                }
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let src = PathBuf::from(args.first().expect("IMAGE"));
    let max: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(6000);
    let levels: Vec<i32> = std::env::var("LEVELS")
        .ok()
        .map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect())
        .unwrap_or(vec![1, 3, 6, 9, 15, 19]);

    let cache = PathBuf::from("target/tmp/codec-bench");
    let t = Instant::now();
    let store = vb_store::open_or_convert(&src, Some(&cache), |_| {}).expect("convert");
    let ty = store.encoding().ty;
    let base = *store.base();
    println!(
        "{}: {:?} {:?}, store ready in {:.1} s",
        src.display(),
        base.dims.0,
        ty,
        t.elapsed().as_secs_f64()
    );
    let [gx, gy, gz] = base.grid.bricks;
    let total = (gx * gy * gz) as usize;
    // Every k-th brick, the stored (non-empty) ones.
    let step = (total / (max * 3)).max(1);
    let coords: Vec<BrickCoord> = (0..total)
        .step_by(step)
        .map(|i| {
            let i = i as u32;
            BrickCoord([i % gx, (i / gx) % gy, i / (gx * gy)])
        })
        .collect();
    let bricks: Vec<Arc<[u8]>> = coords
        .par_iter()
        .filter_map(|&c| store.raw_brick(0, c).ok().flatten())
        .collect();
    let bricks: Vec<Arc<[u8]>> = bricks.into_iter().take(max).collect();
    let raw_bytes: usize = bricks.iter().map(|b| b.len()).sum();
    println!(
        "{} of {total} bricks sampled ({} stored), {:.0} MB raw",
        bricks.len(),
        bricks.len(),
        raw_bytes as f64 / 1e6
    );

    if ty == BrickType::F32 {
        let (mut whole, mut lo, mut hi, mut n) = (0usize, f32::MAX, f32::MIN, 0usize);
        for b in &bricks {
            for e in b.as_chunks::<4>().0 {
                let v = f32::from_le_bytes(*e);
                n += 1;
                whole += (v.fract() == 0.0) as usize;
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
        println!("f32: {:.4}% whole numbers, range {lo} .. {hi}", 100.0 * whole as f64 / n as f64);
    }
    // The store's own read rate: 8 threads, as the streamer reads (warm
    // page cache: the second pass).
    {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(8).build().unwrap();
        for pass in 0..2 {
            let t = Instant::now();
            let n: usize = pool.install(|| {
                coords.par_iter().filter(|&&c| store.raw_brick(0, c).ok().flatten().is_some()).count()
            });
            let s = t.elapsed().as_secs_f64();
            println!(
                "store read pass {pass}: {} bricks ({n} stored) in {:.0} ms, {:.0} bricks/s",
                coords.len(),
                s * 1e3,
                coords.len() as f64 / s
            );
        }
    }
    // The library's filters: decode speed (zstd + filter) on one thread,
    // and size at the conversion's level.
    {
        use vb_store::codec::Filter;
        let mut base = 0usize;
        for f in [Filter::None, Filter::Shuffle, Filter::Up, Filter::Med] {
            let enc: Vec<Vec<u8>> = bricks
                .par_iter()
                .map(|b| {
                    let mut o = vec![0u8; b.len()];
                    f.encode(ty, b, &mut o);
                    zstd::bulk::compress(&o, 3).unwrap()
                })
                .collect();
            let size: usize = enc.iter().map(Vec::len).sum();
            if f == Filter::None {
                base = size;
            }
            let mut d = zstd::bulk::Decompressor::new().unwrap();
            let (mut buf, mut out) = (vec![0u8; ty.brick_bytes()], vec![0u8; ty.brick_bytes()]);
            let t = Instant::now();
            for c in &enc {
                d.decompress_to_buffer(c, &mut buf).unwrap();
            }
            let z = t.elapsed().as_secs_f64();
            let t = Instant::now();
            for (i, c) in enc.iter().enumerate() {
                d.decompress_to_buffer(c, &mut buf).unwrap();
                f.decode(ty, &buf, &mut out);
                assert!(out[..] == bricks[i][..]);
            }
            let all = t.elapsed().as_secs_f64();
            let n = enc.len() as f64;
            println!(
                "lib {:<8} smaller x{:.3}  zstd {:5.1} us/brick, zstd+filter {:5.1} us/brick",
                f.name(),
                base as f64 / size as f64,
                z / n * 1e6,
                all / n * 1e6
            );
        }
    }
    // What an ideal coder of each predictor's residuals would need (per
    // brick, model cost ignored): order 0, and with the residual's
    // context (the size of the local gradient, 8 buckets).
    for p in [Pred::Left, Pred::Med, Pred::Lorenzo] {
        let (h0, h1): (f64, f64) = bricks
            .par_iter()
            .map(|b| {
                let n = b.len() / ty.size();
                let v: Vec<i64> = (0..n).map(|i| get(b, ty, i)).collect();
                let mut c0 = std::collections::HashMap::<i64, u32>::new();
                let mut c1 = std::collections::HashMap::<(u8, i64), u32>::new();
                let mut ctx = [0u32; 8];
                for z in 0..S {
                    for y in 0..S {
                        for x in 0..S {
                            let i = x + S * (y + S * z);
                            let r = v[i] - predict(&v, p, x, y, z);
                            let g = if x > 0 && y > 0 {
                                (v[i - 1] - v[i - 1 - S]).abs() + (v[i - S] - v[i - 1 - S]).abs()
                            } else {
                                0
                            };
                            let q = (64 - (g as u64).leading_zeros()).min(7) as u8;
                            *c0.entry(r).or_default() += 1;
                            *c1.entry((q, r)).or_default() += 1;
                            ctx[q as usize] += 1;
                        }
                    }
                }
                let h = |c: u32, t: u32| -(c as f64) * (c as f64 / t as f64).log2();
                let h0: f64 = c0.values().map(|&c| h(c, n as u32)).sum();
                let h1: f64 = c1.iter().map(|(&(q, _), &c)| h(c, ctx[q as usize])).sum();
                (h0 / 8.0, h1 / 8.0)
            })
            .reduce(|| (0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
        println!(
            "{p:?} residual entropy: order 0 ratio {:.2}, with context {:.2}",
            raw_bytes as f64 / h0,
            raw_bytes as f64 / h1
        );
    }
    let preds = [Pred::None, Pred::Left, Pred::Med, Pred::Lorenzo];
    let mut base_size = 0usize;
    println!("pred      shuf  level   ratio  vs-store  enc MB/s/core  zstd-dec MB/s/core");
    for &p in &preds {
        for shuffle in [false, true] {
            if shuffle && ty.size() == 1 {
                continue;
            }
            let filtered: Vec<Vec<u8>> =
                bricks.par_iter().map(|b| filter(b, ty, p, shuffle)).collect();
            for &level in &levels {
                let t = Instant::now();
                let packed: Vec<Vec<u8>> = filtered
                    .par_iter()
                    .map(|f| zstd::bulk::compress(f, level).unwrap())
                    .collect();
                let enc = t.elapsed().as_secs_f64() * rayon::current_num_threads() as f64;
                let size: usize = packed.iter().map(Vec::len).sum();
                if p == Pred::None && !shuffle && level == 3 {
                    base_size = size;
                }
                // Decode on one thread: zstd + unfilter, checked.
                let mut out = vec![0u8; ty.brick_bytes()];
                let mut buf = vec![0u8; ty.brick_bytes()];
                let mut v = Vec::new();
                let mut d = zstd::bulk::Decompressor::new().unwrap();
                let n = packed.len().min(1500);
                let t = Instant::now();
                for c in packed.iter().take(n) {
                    d.decompress_to_buffer(c, &mut buf).unwrap();
                }
                let dec = t.elapsed().as_secs_f64();
                for (i, c) in packed.iter().take(200).enumerate() {
                    d.decompress_to_buffer(c, &mut buf).unwrap();
                    unfilter(&buf, ty, p, shuffle, &mut out, &mut v);
                    assert!(out[..] == bricks[i][..], "round trip");
                }
                let mb = |bytes: usize| bytes as f64 / 1e6;
                println!(
                    "{:<9} {:<5} {:>5}  {:>6.2}  {:>8}  {:>13.0}  {:>13.0}",
                    format!("{p:?}"),
                    shuffle,
                    level,
                    raw_bytes as f64 / size as f64,
                    if base_size > 0 {
                        format!("{:.2}", base_size as f64 / size as f64)
                    } else {
                        "-".into()
                    },
                    mb(raw_bytes) / enc,
                    mb(n * ty.brick_bytes()) / dec,
                );
            }
        }
    }
}

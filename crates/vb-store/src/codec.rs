//! What a brick goes through before zstd, so it packs smaller:
//!
//! * `f32` values: bytes split into planes (all lowest bytes, then the
//!   next…), so zstd sees the slowly varying bytes together: ~11 %
//!   smaller and faster to read than raw;
//! * integers (kept, not used by new stores): each value minus a
//!   prediction from its decoded neighbours (the median edge detector of
//!   LOCO-I / JPEG-LS over the row above, the slice before and their
//!   corner: never the same row, so a row decodes as one vector loop),
//!   zigzagged, in byte planes. On 16-bit images 12.5 % smaller but 19 %
//!   slower to read; read speed was chosen (2026-12-06), so integer
//!   bricks go to zstd as they are.
//!
//! Lossless: decoding gives back the exact elements.

use std::sync::Arc;

use vb_core::{BRICK_SIZE, BrickType};

/// zstd level of packed bricks: the conversion stays bound by reading
/// the source (higher levels gain ~1 % on residuals at a third of the speed).
pub const LEVEL: i32 = 3;

const S: usize = BRICK_SIZE as usize;
const N: usize = S * S * S;

/// How a store's bricks are filtered (`voxelbase.filter` in its metadata).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    /// Raw little-endian elements (stores before version 3).
    None,
    /// Bytes split into planes (`f32`).
    Shuffle,
    /// The row above (or the slice before), residuals in planes.
    Up,
    /// Median edge detector over the row above, the slice before and the
    /// two's corner, residuals in planes.
    Med,
}

impl Filter {
    /// The filter new stores use for `ty`.
    pub fn for_type(ty: BrickType) -> Self {
        match ty {
            BrickType::F32 => Self::Shuffle,
            _ => Self::None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Shuffle => "shuffle",
            Self::Up => "up",
            Self::Med => "med",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "none" => Self::None,
            "shuffle" => Self::Shuffle,
            "up" => Self::Up,
            "med" => Self::Med,
            _ => return None,
        })
    }

    /// `raw` (a whole brick of little-endian `ty` elements) into `out`
    /// (same length).
    pub fn encode(self, ty: BrickType, raw: &[u8], out: &mut [u8]) {
        debug_assert_eq!(raw.len(), N * ty.size());
        match (self, ty) {
            (Self::None, _) => out.copy_from_slice(raw),
            (Self::Shuffle, _) => shuffle(raw, out, ty.size()),
            (p, BrickType::U8) => predict_encode::<u8>(p, raw, out),
            (p, BrickType::I8) => predict_encode::<i8>(p, raw, out),
            (p, BrickType::U16) => predict_encode::<u16>(p, raw, out),
            (p, BrickType::I16) => predict_encode::<i16>(p, raw, out),
            (_, BrickType::F32) => shuffle(raw, out, 4),
        }
    }

    /// The inverse of [`Filter::encode`], into native-order elements.
    pub fn decode(self, ty: BrickType, f: &[u8], out: &mut [u8]) {
        debug_assert_eq!(f.len(), N * ty.size());
        match (self, ty) {
            (Self::None, _) => {
                out.copy_from_slice(f);
                to_native(out, ty.size());
            }
            (Self::Shuffle, _) | (_, BrickType::F32) => {
                unshuffle(f, out, ty.size());
                to_native(out, ty.size());
            }
            (p, BrickType::U8) => predict_decode::<u8>(p, f, out),
            (p, BrickType::I8) => predict_decode::<i8>(p, f, out),
            (p, BrickType::U16) => predict_decode::<u16>(p, f, out),
            (p, BrickType::I16) => predict_decode::<i16>(p, f, out),
        }
    }
}

/// A brick packed by [`pack`] (or a store's converter), decompressed into its final buffer
/// (native byte order): straight in when unfiltered, else through a
/// per-thread buffer and [`Filter::decode`].
pub fn unpack(bytes: &[u8], ty: BrickType, filter: Filter) -> std::io::Result<Arc<[u8]>> {
    thread_local! {
        static DECODER: std::cell::RefCell<Option<(zstd::bulk::Decompressor<'static>, Vec<u8>)>> =
            const { std::cell::RefCell::new(None) };
    }
    let len = ty.brick_bytes();
    // SAFETY: zeroed bytes are initialised bytes.
    let mut out = unsafe { Arc::<[u8]>::new_zeroed_slice(len).assume_init() };
    let dst: &mut [u8] = Arc::get_mut(&mut out).expect("just made");
    DECODER.with(|d| -> std::io::Result<()> {
        let mut d = d.borrow_mut();
        if d.is_none() {
            *d = Some((zstd::bulk::Decompressor::new()?, Vec::new()));
        }
        let (d, scratch) = d.as_mut().unwrap();
        let wrong = || std::io::Error::new(std::io::ErrorKind::InvalidData, "chunk has wrong size");
        if filter == Filter::None {
            if d.decompress_to_buffer(bytes, &mut *dst)? != len {
                return Err(wrong());
            }
            if cfg!(target_endian = "big") {
                for e in dst.chunks_exact_mut(ty.size()) {
                    e.reverse();
                }
            }
        } else {
            scratch.resize(len, 0);
            if d.decompress_to_buffer(bytes, &mut scratch[..])? != len {
                return Err(wrong());
            }
            filter.decode(ty, scratch, dst);
        }
        Ok(())
    })?;
    Ok(out)
}

/// A brick of little-endian `ty` elements through [`Filter::for_type`]
/// and zstd ([`LEVEL`]); `None` when every byte is zero (not stored).
pub fn pack(ty: BrickType, raw: &[u8]) -> std::io::Result<Option<Vec<u8>>> {
    thread_local! {
        static PACK: std::cell::RefCell<Option<(zstd::bulk::Compressor<'static>, Vec<u8>)>> =
            const { std::cell::RefCell::new(None) };
    }
    if raw.iter().all(|&b| b == 0) {
        return Ok(None);
    }
    PACK.with(|p| {
        let mut p = p.borrow_mut();
        if p.is_none() {
            *p = Some((zstd::bulk::Compressor::new(LEVEL)?, Vec::new()));
        }
        let (z, filtered) = p.as_mut().unwrap();
        filtered.resize(raw.len(), 0);
        Filter::for_type(ty).encode(ty, raw, filtered);
        z.compress(filtered).map(Some)
    })
}

fn to_native(b: &mut [u8], size: usize) {
    if cfg!(target_endian = "big") {
        for e in b.chunks_exact_mut(size) {
            e.reverse();
        }
    }
}

fn shuffle(raw: &[u8], out: &mut [u8], w: usize) {
    let n = raw.len() / w;
    match w {
        1 => out.copy_from_slice(raw),
        2 => {
            let (a, b) = out.split_at_mut(n);
            for ((e, a), b) in raw.as_chunks::<2>().0.iter().zip(a).zip(b) {
                (*a, *b) = (e[0], e[1]);
            }
        }
        _ => {
            let (a, rest) = out.split_at_mut(n);
            let (b, rest) = rest.split_at_mut(n);
            let (c, d) = rest.split_at_mut(n);
            let planes = a.iter_mut().zip(b).zip(c).zip(d);
            for (e, (((a, b), c), d)) in raw.as_chunks::<4>().0.iter().zip(planes) {
                (*a, *b, *c, *d) = (e[0], e[1], e[2], e[3]);
            }
        }
    }
}

fn unshuffle(f: &[u8], out: &mut [u8], w: usize) {
    let n = f.len() / w;
    match w {
        1 => out.copy_from_slice(f),
        2 => {
            let (a, b) = f.split_at(n);
            for ((e, a), b) in out.as_chunks_mut::<2>().0.iter_mut().zip(a).zip(b) {
                *e = [*a, *b];
            }
        }
        _ => {
            let (a, rest) = f.split_at(n);
            let (b, rest) = rest.split_at(n);
            let (c, d) = rest.split_at(n);
            let planes = a.iter().zip(b).zip(c).zip(d);
            for (e, (((a, b), c), d)) in out.as_chunks_mut::<4>().0.iter_mut().zip(planes) {
                *e = [*a, *b, *c, *d];
            }
        }
    }
}

/// An integer element type, its bytes and its zigzag.
trait Int: Copy + Ord + Default {
    const W: usize;
    fn add(self, o: Self) -> Self;
    fn sub(self, o: Self) -> Self;
    /// Zigzag of the wrapped residual, as the unsigned bits.
    fn zig(self) -> u16;
    fn unzig(u: u16) -> Self;
    fn from_le(b: &[u8]) -> Self;
    fn put_ne(self, b: &mut [u8]);
}

macro_rules! int {
    ($t:ty, $s:ty, $w:expr) => {
        impl Int for $t {
            const W: usize = $w;
            #[inline(always)]
            fn add(self, o: Self) -> Self {
                self.wrapping_add(o)
            }
            #[inline(always)]
            fn sub(self, o: Self) -> Self {
                self.wrapping_sub(o)
            }
            #[inline(always)]
            fn zig(self) -> u16 {
                let r = self as $s;
                (((r << 1) ^ (r >> ($w * 8 - 1))) as <$s as Unsigned>::U) as u16
            }
            #[inline(always)]
            fn unzig(u: u16) -> Self {
                let u = u as <$s as Unsigned>::U;
                ((u >> 1) as $s ^ -((u & 1) as $s)) as $t
            }
            #[inline(always)]
            fn from_le(b: &[u8]) -> Self {
                <$t>::from_le_bytes(b.try_into().unwrap())
            }
            #[inline(always)]
            fn put_ne(self, b: &mut [u8]) {
                b.copy_from_slice(&self.to_ne_bytes());
            }
        }
    };
}

trait Unsigned {
    type U;
}
impl Unsigned for i8 {
    type U = u8;
}
impl Unsigned for i16 {
    type U = u16;
}

int!(u8, i8, 1);
int!(i8, i8, 1);
int!(u16, i16, 2);
int!(i16, i16, 2);

/// The median edge detector, as the median of `a`, `b` and the plane
/// through all three (`a + b - c`, wrapping): branch-free, so a row of
/// them is a few vector instructions. Any fixed rule decodes exactly;
/// this one is LOCO-I's wherever the plane does not wrap.
#[inline(always)]
fn med<T: Int>(a: T, b: T, c: T) -> T {
    let g = a.add(b).sub(c);
    a.min(b).max(a.max(b).min(g))
}

/// Predict row `(y, z)` of `v` (whole rows before it decoded) into `p`.
/// Only rows above and slices before are used, never the row itself
/// (apart from the very first row), so a row decodes as one vector loop.
#[inline(always)]
fn predict_row<T: Int>(f: Filter, prev: &[T], y: usize, z: usize, p: &mut [T; S]) {
    let row = S * (y + S * z);
    if y > 0 && z > 0 && f == Filter::Med {
        let (up, back, ub) = (&prev[row - S..][..S], &prev[row - S * S..][..S], &prev[row - S - S * S..][..S]);
        for x in 0..S {
            p[x] = med(up[x], back[x], ub[x]);
        }
    } else if y > 0 {
        p.copy_from_slice(&prev[row - S..][..S]);
    } else if z > 0 {
        p.copy_from_slice(&prev[row - S * S..][..S]);
    } else {
        *p = [T::default(); S];
    }
}

fn predict_encode<T: Int>(f: Filter, raw: &[u8], out: &mut [u8]) {
    let v: Vec<T> = raw.chunks_exact(T::W).map(T::from_le).collect();
    let (lo, hi) = out.split_at_mut(N);
    let mut p = [T::default(); S];
    for z in 0..S {
        for y in 0..S {
            let row = S * (y + S * z);
            predict_row(f, &v, y, z, &mut p);
            if y == 0 && z == 0 {
                // The first row: each from the one on its left.
                for x in (1..S).rev() {
                    p[x] = v[x - 1];
                }
            }
            for x in 0..S {
                let u = v[row + x].sub(p[x]).zig();
                lo[row + x] = u as u8;
                if T::W == 2 {
                    hi[row + x] = (u >> 8) as u8;
                }
            }
        }
    }
}

fn predict_decode<T: Int>(f: Filter, enc: &[u8], out: &mut [u8]) {
    // SAFETY: the elements are plain integers: every bit pattern is one.
    let (pre, typed, _) = unsafe { out.align_to_mut::<T>() };
    if pre.is_empty() && typed.len() == N {
        decode_into(f, enc, typed);
    } else {
        let mut v = vec![T::default(); N];
        decode_into(f, enc, &mut v);
        for (o, x) in out.chunks_exact_mut(T::W).zip(&v) {
            x.put_ne(o);
        }
    }
}

/// Rows in order, each from the rows decoded before it.
fn decode_into<T: Int>(f: Filter, enc: &[u8], v: &mut [T]) {
    let (lo, hi) = enc.split_at(N);
    let hi = if T::W == 2 { hi } else { lo };
    let res = |l: u8, h: u8| T::unzig(if T::W == 2 { l as u16 | (h as u16) << 8 } else { l as u16 });
    let mut p = [T::default(); S];
    for z in 0..S {
        for y in 0..S {
            let row = S * (y + S * z);
            let (prev, cur) = v.split_at_mut(row);
            let cur = &mut cur[..S];
            let (l, h) = (&lo[row..][..S], &hi[row..][..S]);
            if y == 0 && z == 0 {
                let mut left = T::default();
                for x in 0..S {
                    left = left.add(res(l[x], h[x]));
                    cur[x] = left;
                }
                continue;
            }
            predict_row(f, prev, y, z, &mut p);
            for x in 0..S {
                cur[x] = p[x].add(res(l[x], h[x]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brick(ty: BrickType, seed: u64) -> Vec<u8> {
        // Smooth field plus noise, with extremes to test wrapping.
        let mut s = seed;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s
        };
        let n = N;
        let mut out = Vec::with_capacity(n * ty.size());
        for i in 0..n {
            let (x, y, z) = (i % S, (i / S) % S, i / (S * S));
            let smooth = (x * 37 + y * 11 + z * 5) as i64;
            let r = next();
            let v = if r % 17 == 0 { r as i64 } else { smooth + (r % 9) as i64 };
            match ty {
                BrickType::U8 => out.push(v as u8),
                BrickType::I8 => out.push(v as i8 as u8),
                BrickType::U16 => out.extend((v as u16).to_le_bytes()),
                BrickType::I16 => out.extend((v as i16).to_le_bytes()),
                BrickType::F32 => out.extend((f32::from_bits(r as u32)).to_le_bytes()),
            }
        }
        out
    }

    #[test]
    fn every_filter_gives_back_the_exact_brick() {
        let types = [BrickType::U8, BrickType::I8, BrickType::U16, BrickType::I16, BrickType::F32];
        for ty in types {
            for f in [Filter::None, Filter::Shuffle, Filter::Up, Filter::Med] {
                for seed in [1, 7, 99] {
                    let raw = brick(ty, seed);
                    let mut enc = vec![0u8; raw.len()];
                    let mut dec = vec![0u8; raw.len()];
                    f.encode(ty, &raw, &mut enc);
                    f.decode(ty, &enc, &mut dec);
                    to_native(&mut dec, ty.size()); // back to little-endian
                    assert_eq!(dec, raw, "{ty:?} {f:?}");
                }
            }
        }
    }
}

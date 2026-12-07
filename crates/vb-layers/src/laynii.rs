//! LayNii's `LN2_LAYERS` (v2.10.0, default options: smoothing on, no
//! borders included): the same layers, computed faster and in less memory.
//!
//! LayNii is © its authors (Renzo Huber, Omer Faruk Gulban and
//! contributors) under the BSD 3-Clause licence:
//! <https://github.com/layerfMRI/LAYNII>.
//!
//! What LayNii does:
//!
//! 1. Grow from the inner border (label 2) through labels 3 and 1, and from
//!    the outer border (label 1) through labels 3 and 2. Each grow goes in
//!    rounds: in round `s` every voxel reached in round `s - 1` (in index
//!    order) offers each of its 26 neighbours its distance plus the step
//!    length; a neighbour takes it if it is shorter, or if the neighbour has
//!    no distance yet, and joins round `s + 1`.
//! 2. Equidistant depth `d_in / (d_in + d_out)`, smoothed three times over
//!    the rim (with the borders at 1 and 0); layer `ceil(depth · n)`.
//! 3. Equivolume: per-voxel curvature from how many voxels share a border
//!    voxel, a weight from it, smoothed 100 times through grey matter,
//!    applied to the normalised distances as a simplex perturbation,
//!    smoothed three times like (2); layer `ceil(depth · n)`.
//!
//! How this gets the same numbers with less work:
//!
//! * **A band around grey matter.** A grow's final distance at a voxel is
//!   the smallest (f32, left-to-right) sum over paths, whatever the visiting
//!   order, and which source wins a tie depends only on the voxels on those
//!   shortest paths. A path through a voxel more than `k` voxels (Chebyshev)
//!   from every grey-matter voxel is longer than `(k + 1) ·` the smallest
//!   voxel size, so if every grey-matter distance comes out no longer than
//!   `k ·` that size, nothing outside the band could have mattered. The
//!   grows run in a box around the band (padded by one empty voxel, so no
//!   bounds checks), and `k` doubles until the check holds.
//! * **The two grows run at the same time**, each over frontier lists in
//!   index order instead of sweeping every voxel each round.
//! * **Everything after the grows is per grey-matter voxel** (compact
//!   arrays), and the smoothings are Jacobi passes over precomputed
//!   neighbour lists on all cores. The final three passes only need the
//!   voxels within three of grey matter (an error at the edge moves one
//!   voxel per pass).
//!
//! Arithmetic is LayNii's: f32 throughout, its 26-neighbour order, its
//! fused multiply-adds in the smoothing (its arm64 build fuses them), only
//! π is the real π (LayNii types 3.141592; the factor cancels in each
//! weighted mean, up to rounding).

use std::sync::atomic::{AtomicBool, Ordering};

/// Rim labels, LayNii's convention.
pub const OUTER: u8 = 1;
pub const INNER: u8 = 2;
pub const GM: u8 = 3;

/// Results at the grey-matter voxels.
pub struct Output {
    /// The grey-matter voxels: linear indices (x fastest), ascending.
    pub gm: Vec<u32>,
    /// Distance from the inner border (mm); 0 where not reached.
    pub d_in: Vec<f32>,
    /// Distance from the outer border (mm); 0 where not reached.
    pub d_out: Vec<f32>,
    /// LayNii's `metric_equidist` / `metric_equivol` (the method asked
    /// for): depth in [0, 1].
    pub metric: Vec<f32>,
    /// LayNii's `layers_equidist` / `layers_equivol`: 1..=n (rarely 0 where
    /// the depth is 0).
    pub layers: Vec<u16>,
}

/// The 26 neighbours in LayNii's order, with which of LayNii's step lengths
/// each takes (0: dX, 1: dY, 2: dZ, 3: xy, 4: yz, 5: xz, 6: xyz).
const NB: [([i32; 3], usize); 26] = [
    ([-1, 0, 0], 0),
    ([1, 0, 0], 0),
    ([0, -1, 0], 1),
    ([0, 1, 0], 1),
    ([0, 0, -1], 2),
    ([0, 0, 1], 2),
    ([-1, -1, 0], 3),
    ([-1, 1, 0], 3),
    ([1, -1, 0], 3),
    ([1, 1, 0], 3),
    ([0, -1, -1], 4),
    ([0, -1, 1], 4),
    ([0, 1, -1], 4),
    ([0, 1, 1], 4),
    ([-1, 0, -1], 5),
    ([1, 0, -1], 5),
    ([-1, 0, 1], 5),
    ([1, 0, 1], 5),
    ([-1, -1, -1], 6),
    ([-1, -1, 1], 6),
    ([-1, 1, -1], 6),
    ([1, -1, -1], 6),
    ([-1, 1, 1], 6),
    ([1, -1, 1], 6),
    ([1, 1, -1], 6),
    ([1, 1, 1], 6),
];

/// The six face neighbours in LayNii's smoothing order.
const FACE: [[i32; 3]; 6] = [
    [-1, 0, 0],
    [1, 0, 0],
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
];

/// No neighbour.
const NONE: u32 = u32::MAX;

fn cancelled(c: Option<&AtomicBool>) -> bool {
    c.is_some_and(|c| c.load(Ordering::Relaxed))
}

fn threads() -> usize {
    std::env::var("VOXELBASE_THREADS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
}

/// The working box: the volume's `[lo, hi)` plus one empty voxel all
/// round. Local linear order keeps the volume's order.
struct Local {
    lo: [usize; 3],
    n: [usize; 3],
}

impl Local {
    fn len(&self) -> usize {
        self.n[0] * self.n[1] * self.n[2]
    }
    fn offset(&self, o: [i32; 3]) -> isize {
        o[0] as isize + self.n[0] as isize * (o[1] as isize + self.n[1] as isize * o[2] as isize)
    }
    /// Global index of local `i`.
    fn global(&self, i: usize, dims: [usize; 3]) -> u32 {
        let x = i % self.n[0] + self.lo[0] - 1;
        let y = (i / self.n[0]) % self.n[1] + self.lo[1] - 1;
        let z = i / (self.n[0] * self.n[1]) + self.lo[2] - 1;
        (x + dims[0] * (y + dims[1] * z)) as u32
    }
}

/// Along one axis (stride `st`, length `len`, in blocks of `st · len`),
/// `out[t] = OR of src[t - r ..= t + r]` (any bits for `r = 1`, 0/1
/// otherwise), the inner loops over contiguous voxels.
fn or_axis(out: &mut [u8], src: &[u8], st: usize, len: usize, r: usize) {
    let block = st * len;
    if r == 1 {
        for (o, s) in out.chunks_mut(block).zip(src.chunks(block)) {
            o.fill(0);
            for t in 0..len {
                let row = &mut o[t * st..(t + 1) * st];
                for u in t.saturating_sub(1)..(t + 2).min(len) {
                    for (a, &b) in row.iter_mut().zip(&s[u * st..(u + 1) * st]) {
                        *a |= b;
                    }
                }
            }
        }
        return;
    }
    // 0/1 masks, any radius: rows since the last set voxel, per lane,
    // forwards and backwards.
    let far = u32::MAX / 2;
    let mut gap = vec![far; st];
    let r = r as u32;
    for (o, s) in out.chunks_mut(block).zip(src.chunks(block)) {
        gap.fill(far);
        for t in 0..len {
            let row = &mut o[t * st..(t + 1) * st];
            for ((a, &b), g) in row.iter_mut().zip(&s[t * st..(t + 1) * st]).zip(gap.iter_mut()) {
                *g = if b != 0 { 0 } else { (*g + 1).min(far) };
                *a = (*g <= r) as u8;
            }
        }
        gap.fill(far);
        for t in (0..len).rev() {
            let row = &mut o[t * st..(t + 1) * st];
            for ((a, &b), g) in row.iter_mut().zip(&s[t * st..(t + 1) * st]).zip(gap.iter_mut()) {
                *g = if b != 0 { 0 } else { (*g + 1).min(far) };
                *a |= (*g <= r) as u8;
            }
        }
    }
}

/// `m` dilated by `r` voxels in the Chebyshev metric (a `(2r + 1)³`
/// cube), separably; `tmp` is scratch. With `r = 1` every bit dilates; for
/// larger `r` the mask must be 0/1.
fn dilate(m: &mut [u8], tmp: &mut Vec<u8>, n: [usize; 3], r: usize) {
    tmp.resize(m.len(), 0);
    tmp.copy_from_slice(m);
    // x: contiguous lines.
    for (o, s) in m.chunks_mut(n[0]).zip(tmp.chunks(n[0])) {
        if r == 1 {
            for t in 0..n[0] {
                let mut v = s[t];
                if t > 0 {
                    v |= s[t - 1];
                }
                if t + 1 < n[0] {
                    v |= s[t + 1];
                }
                o[t] = v;
            }
            continue;
        }
        // Distance to the nearest set voxel on either side.
        let mut last = usize::MAX / 2;
        for t in 0..n[0] {
            if s[t] != 0 {
                last = t;
            }
            o[t] = (t.wrapping_sub(last) <= r) as u8;
        }
        let mut next = usize::MAX / 2;
        for t in (0..n[0]).rev() {
            if s[t] != 0 {
                next = t;
            }
            o[t] |= (next.wrapping_sub(t) <= r) as u8;
        }
    }
    // y and z: whole rows / planes at a time.
    tmp.copy_from_slice(m);
    or_axis(m, tmp, n[0], n[1], r);
    tmp.copy_from_slice(m);
    or_axis(m, tmp, n[0] * n[1], n[2], r);
}

/// One grow: distance and source of every voxel reached from `sources`
/// (in index order) through `pass`, in LayNii's rounds. Offers longer than `cap` are
/// dropped: no grey-matter voxel within `cap` has such a voxel on a
/// shortest path, and the caller widens the band for any it leaves unreached.
///
/// The next round is a bitmap: reading it out gives the round in index
/// order without sorting, and a voxel of this round whose bit is already
/// set was moved on to the next round before its turn (LayNii's
/// `step != grow_step`), so it is skipped.
fn grow(
    rim: &[u8],
    offs: &[(isize, f32); 26],
    sources: Vec<u32>,
    pass: [u8; 2],
    cap: f32,
    cancel: Option<&AtomicBool>,
) -> Option<Vec<(f32, u32)>> {
    let n = rim.len();
    // (distance, source) together: one cache line per update.
    let mut dist = vec![(0f32, 0u32); n];
    let mut cur = sources;
    for &i in &cur {
        dist[i as usize].1 = i;
    }
    let mut bits = vec![0u64; n.div_ceil(64)];
    let (mut lo, mut hi) = (usize::MAX, 0usize);
    while !cur.is_empty() {
        if cancelled(cancel) {
            return None;
        }
        for &i in &cur {
            let i = i as usize;
            // Moved on to the next round while this one ran.
            if bits[i >> 6] >> (i & 63) & 1 != 0 {
                continue;
            }
            let (di, idi) = dist[i];
            for &(o, len) in offs {
                // The box is padded: every neighbour of a rim voxel exists.
                let j = (i as isize + o) as usize;
                let l = rim[j];
                if l != pass[0] && l != pass[1] {
                    continue;
                }
                let d = di + len;
                let dj = dist[j].0;
                if (d < dj || dj == 0.0) && d <= cap {
                    dist[j] = (d, idi);
                    bits[j >> 6] |= 1 << (j & 63);
                    lo = lo.min(j >> 6);
                    hi = hi.max(j >> 6);
                }
            }
        }
        cur.clear();
        if lo <= hi {
            for (w, word) in bits.iter_mut().enumerate().take(hi + 1).skip(lo) {
                let mut b = std::mem::take(word);
                while b != 0 {
                    cur.push((w as u32) << 6 | b.trailing_zeros());
                    b &= b - 1;
                }
            }
        }
        (lo, hi) = (usize::MAX, 0);
    }
    Some(dist)
}

/// LayNii's `gaus`, with the real π.
fn gaus(distance: f32, sigma: f32) -> f32 {
    let d = distance as f64;
    (1.0 / (sigma as f64 * (2.0 * std::f64::consts::PI).sqrt())
        * (-0.5 * d * d / (sigma * sigma) as f64).exp()) as f32
}

/// LayNii's `iterative_smoothing` as Jacobi passes over a compact
/// stencil. `vals` holds the `nb.len()` values that are smoothed, then
/// constants; `nb[k]` lists entry `k`'s face neighbours in LayNii's order,
/// a missing one pointing at a slot that holds 0 (`fma(0, w, v) = v`
/// exactly, so no branches). Each entry's weight total is summed once, in
/// LayNii's order.
///
/// One set of threads does every pass, taking chunks as they go (cores
/// differ in speed), with a barrier between passes; values are f32 bits in
/// relaxed atomics (plain loads and stores).
fn smooth(
    vals: Vec<f32>,
    nb: &[[u32; 6]],
    present: &[u8],
    pix: [f32; 3],
    iters: u32,
    cancel: Option<&AtomicBool>,
    progress: &(dyn Fn(u32) + Sync),
) -> Option<Vec<f32>> {
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicU32, AtomicUsize};
    let w0 = gaus(0.0, 1.0);
    let wp = pix.map(|d| gaus(d, 1.0));
    let w = [wp[0], wp[0], wp[1], wp[1], wp[2], wp[2]];
    let m = nb.len();
    // Weight totals, by which neighbours are there (6 bits).
    let mut totals = [0f32; 64];
    for (bits, t) in totals.iter_mut().enumerate() {
        let mut total = w0;
        for (d, &wd) in w.iter().enumerate() {
            if bits >> d & 1 != 0 {
                total += wd;
            }
        }
        *t = total;
    }
    let buf: [Vec<AtomicU32>; 2] = [
        vals.iter().map(|v| AtomicU32::new(v.to_bits())).collect(),
        vals.iter().map(|v| AtomicU32::new(v.to_bits())).collect(),
    ];
    drop(vals);
    const CHUNK: usize = 8192;
    let chunks = m.div_ceil(CHUNK);
    let nth = threads().min(chunks.max(1));
    let next = [AtomicUsize::new(0), AtomicUsize::new(0)];
    let stop = AtomicBool::new(false);
    let barrier = Barrier::new(nth);
    let work = || {
        for it in 0..iters as usize {
            let (src, dst) = (&buf[it % 2], &buf[(it + 1) % 2]);
            let ctr = &next[it % 2];
            loop {
                let c = ctr.fetch_add(1, Ordering::Relaxed);
                if c >= chunks {
                    break;
                }
                let range = c * CHUNK..((c + 1) * CHUNK).min(m);
                for ((k, n), &p) in range.clone().zip(&nb[range.clone()]).zip(&present[range]) {
                    let get = |i: u32| f32::from_bits(src[i as usize].load(Ordering::Relaxed));
                    let mut v = get(k as u32) * w0;
                    for d in 0..6 {
                        v = get(n[d]).mul_add(w[d], v);
                    }
                    dst[k].store((v / totals[p as usize]).to_bits(), Ordering::Relaxed);
                }
            }
            if barrier.wait().is_leader() {
                // The other counter is the next pass's; everyone is done
                // with it, so reset it now.
                next[(it + 1) % 2].store(0, Ordering::Relaxed);
                if cancelled(cancel) {
                    stop.store(true, Ordering::Relaxed);
                }
                progress(it as u32 + 1);
            }
            barrier.wait();
            if stop.load(Ordering::Relaxed) {
                return;
            }
        }
    };
    std::thread::scope(|sc| {
        for _ in 1..nth {
            sc.spawn(work);
        }
        work();
    });
    if stop.load(Ordering::Relaxed) {
        return None;
    }
    let [a, b] = buf;
    let out = if iters.is_multiple_of(2) { a } else { b };
    Some(out.into_iter().map(|v| f32::from_bits(v.into_inner())).collect())
}

/// `ceil(v · n)` as LayNii stores it (int16).
fn bin(v: f32, n: u16) -> u16 {
    ((v * n as f32).ceil() as i16).max(0) as u16
}

/// The grows on a band of `k` voxels around grey matter, or `None` if a
/// distance runs too long for the band (try a wider one).
struct Grown {
    local: Local,
    rim: Vec<u8>,
    /// Grey matter, local indices ascending.
    gm: Vec<u32>,
    d_in: Vec<f32>,
    d_out: Vec<f32>,
    id_in: Vec<u32>,
    id_out: Vec<u32>,
}

#[allow(clippy::too_many_arguments)]
fn grow_band(
    rim: &[u8],
    dims: [usize; 3],
    gm_lo: [usize; 3],
    gm_hi: [usize; 3],
    k: usize,
    pix: [f32; 3],
    lens: &[f32; 7],
    cancel: Option<&AtomicBool>,
) -> Option<Option<Grown>> {
    let lo = gm_lo.map(|x| x.saturating_sub(k));
    let hi = [0, 1, 2].map(|a| (gm_hi[a] + 1 + k).min(dims[a]));
    let local = Local {
        lo,
        n: [0, 1, 2].map(|a| hi[a] - lo[a] + 2),
    };
    let full = (0..3).all(|a| k >= dims[a]);
    let mut lr = vec![0u8; local.len()];
    let mut band = vec![0u8; local.len()];
    for z in lo[2]..hi[2] {
        for y in lo[1]..hi[1] {
            let g = dims[0] * (y + dims[1] * z);
            let l = local.n[0] * (y - lo[1] + 1 + local.n[1] * (z - lo[2] + 1)) + 1;
            for x in lo[0]..hi[0] {
                let v = rim[g + x];
                lr[l + x - lo[0]] = v;
                band[l + x - lo[0]] = (v == GM) as u8;
            }
        }
    }
    let mut tmp = Vec::new();
    if !full {
        dilate(&mut band, &mut tmp, local.n, k);
        for (v, &b) in lr.iter_mut().zip(&band) {
            if b == 0 {
                *v = 0;
            }
        }
    }
    // Sources that touch something to grow into (the others offer nothing):
    // bit 0 marks voxels the inner grow enters (3, 1), bit 1 the outer (3, 2).
    for (b, &l) in band.iter_mut().zip(&lr) {
        *b = match l {
            GM => 3,
            OUTER => 1,
            INNER => 2,
            _ => 0,
        };
    }
    dilate(&mut band, &mut tmp, local.n, 1);
    let mut src_in = Vec::new();
    let mut src_out = Vec::new();
    for (i, (&l, &b)) in lr.iter().zip(&band).enumerate() {
        if l == INNER && b & 1 != 0 {
            src_in.push(i as u32);
        } else if l == OUTER && b & 2 != 0 {
            src_out.push(i as u32);
        }
    }
    drop((band, tmp));
    let mut offs = [(0isize, 0f32); 26];
    for (t, &(o, li)) in NB.iter().enumerate() {
        offs[t] = (local.offset(o), lens[li]);
    }
    let min_pix = pix.iter().cloned().fold(f32::INFINITY, f32::min);
    let limit = k as f32 * min_pix;
    let cap = if full { f32::INFINITY } else { limit };
    let (a, b) = std::thread::scope(|sc| {
        let inner = sc.spawn(|| grow(&lr, &offs, src_in, [GM, OUTER], cap, cancel));
        let outer = grow(&lr, &offs, src_out, [GM, INNER], cap, cancel);
        (inner.join().expect("grow"), outer)
    });
    let (gin, gout) = (a?, b?);
    let gm: Vec<u32> = (0..lr.len() as u32).filter(|&i| lr[i as usize] == GM).collect();
    if !full
        && gm.iter().any(|&i| {
            let (a, b) = (gin[i as usize].0, gout[i as usize].0);
            a == 0.0 || b == 0.0 || a > limit || b > limit
        })
    {
        return Some(None);
    }
    // Unreached voxels keep LayNii's source 0: the volume's first voxel.
    let zero = if lo == [0; 3] {
        local.n[0] * (1 + local.n[1]) + 1
    } else {
        0
    } as u32;
    // Keep grey matter only, one grow at a time.
    let take = |g: Vec<(f32, u32)>| -> (Vec<f32>, Vec<u32>) {
        gm.iter()
            .map(|&i| match g[i as usize] {
                (d, _) if d == 0.0 => (d, zero),
                v => v,
            })
            .unzip()
    };
    let (d_in, id_in) = take(gin);
    let (d_out, id_out) = take(gout);
    Some(Some(Grown {
        d_in,
        d_out,
        id_in,
        id_out,
        gm,
        local,
        rim: lr,
    }))
}

/// Run LN2_LAYERS on `rim` (labels 0..=3, x fastest) of size `dims` with
/// voxel size `pix` (mm, as in the NIfTI header). `progress` gets
/// `(done, total)`. `None` if cancelled.
pub fn run(
    rim: &[u8],
    dims: [u32; 3],
    pix: [f32; 3],
    nr_layers: u16,
    equivol: bool,
    cancel: Option<&AtomicBool>,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Option<Output> {
    let dims = dims.map(|d| d as usize);
    assert_eq!(rim.len(), dims[0] * dims[1] * dims[2]);
    // Progress: grows 10, equivolume smoothing 100, the rest 4.
    let total = if equivol { 114 } else { 14 };
    progress(0, total);
    let mut gm_lo = [usize::MAX; 3];
    let mut gm_hi = [0usize; 3];
    for (i, &l) in rim.iter().enumerate() {
        if l == GM {
            let v = [i % dims[0], (i / dims[0]) % dims[1], i / (dims[0] * dims[1])];
            for a in 0..3 {
                gm_lo[a] = gm_lo[a].min(v[a]);
                gm_hi[a] = gm_hi[a].max(v[a]);
            }
        }
    }
    if gm_lo[0] == usize::MAX {
        progress(total, total);
        return Some(Output {
            gm: Vec::new(),
            d_in: Vec::new(),
            d_out: Vec::new(),
            metric: Vec::new(),
            layers: Vec::new(),
        });
    }
    let [dx, dy, dz] = pix;
    let lens = [
        dx,
        dy,
        dz,
        (dx * dx + dy * dy).sqrt(),
        (dy * dy + dz * dz).sqrt(),
        (dx * dx + dz * dz).sqrt(),
        (dx * dx + dy * dy + dz * dz).sqrt(),
    ];
    let min_pix = pix.iter().cloned().fold(f32::INFINITY, f32::min);
    // Grey matter is rarely more than 12 mm from a border.
    let mut k = ((12.0 / min_pix).ceil() as usize).max(4);
    let g = loop {
        match grow_band(rim, dims, gm_lo, gm_hi, k, pix, &lens, cancel)? {
            Some(g) => break g,
            None => k *= 2,
        }
    };
    progress(10, total);
    let n = g.gm.len();
    let ln = &g.local;

    // Equidistant depth; how many voxels share each border voxel.
    let mut normdist = vec![0f32; n];
    let mut normdistdiff = vec![0f32; n];
    for t in 0..n {
        let (d1, d2) = (g.d_in[t], g.d_out[t]);
        let total = d1 + d2;
        normdist[t] = d1 / total;
        normdistdiff[t] = (d1 - d2) / total;
    }
    // Border voxels as compact slots, through a box-sized map that is then
    // reused for the stencils.
    let mut pos = vec![NONE; ln.len()];
    let mut ns = 0u32;
    let mut slot = |id: u32| {
        let p = &mut pos[id as usize];
        if *p == NONE {
            *p = ns;
            ns += 1;
        }
        *p
    };
    let s_in: Vec<u32> = g.id_in.iter().map(|&j| slot(j)).collect();
    let s_out: Vec<u32> = g.id_out.iter().map(|&j| slot(j)).collect();
    let ns = ns as usize;
    pos.fill(NONE);
    // Stencils: voxels within three of grey matter (in the rim) for the
    // mild smoothing, grey matter alone for the equivolume weights.
    let mut near = vec![0u8; ln.len()];
    for &i in &g.gm {
        near[i as usize] = 1;
    }
    dilate(&mut near, &mut Vec::new(), ln.n, 3);
    // Local index -> mild-smoothing slot; grey matter first, in order.
    for (t, &i) in g.gm.iter().enumerate() {
        pos[i as usize] = t as u32;
    }
    let mut ring: Vec<u32> = Vec::new();
    for i in 0..ln.len() {
        if near[i] != 0 && g.rim[i] != 0 && g.rim[i] != GM {
            pos[i] = (n + ring.len()) as u32;
            ring.push(i as u32);
        }
    }
    drop(near);
    let m = n + ring.len();
    // Constant slots past the stencil: a rim voxel beyond the ring keeps
    // its border value (1 outer, 0 inner) for these three passes.
    let (c_out, c_in) = (m as u32, m as u32 + 1);
    let face = FACE.map(|o| ln.offset(o));
    let stencil = |i: u32, gm_only: bool| -> [u32; 6] {
        face.map(|o| {
            let j = (i as isize + o) as usize;
            let l = g.rim[j];
            if gm_only {
                return if l == GM { pos[j] } else { NONE };
            }
            match (l, pos[j]) {
                (0, _) => NONE,
                (_, p) if p != NONE => p,
                (OUTER, _) => c_out,
                _ => c_in,
            }
        })
    };
    // Neighbours of the voxels `of` (`NONE` -> the zero slot `zero`) and
    // which are there.
    let stencils = |of: &[u32], gm_only: bool, zero: u32| {
        let mut nb = vec![[0u32; 6]; of.len()];
        let mut present = vec![0u8; of.len()];
        let chunk = of.len().div_ceil(threads()).max(1 << 14);
        std::thread::scope(|sc| {
            for ((v, (nb, pr)), _) in of
                .chunks(chunk)
                .zip(nb.chunks_mut(chunk).zip(present.chunks_mut(chunk)))
                .zip(0..)
            {
                let stencil = &stencil;
                sc.spawn(move || {
                    for ((&i, n), p) in v.iter().zip(nb).zip(pr) {
                        let f = stencil(i, gm_only);
                        let mut bits = 0u8;
                        for (d, &j) in f.iter().enumerate() {
                            bits |= ((j != NONE) as u8) << d;
                        }
                        *n = f.map(|j| if j == NONE { zero } else { j });
                        *p = bits;
                    }
                });
            }
        });
        (nb, present)
    };

    let metric = if !equivol {
        normdist
    } else {
        drop(normdist);
        let mut hot = vec![0i32; ns];
        for t in 0..n {
            hot[s_in[t] as usize] += 1;
            hot[s_out[t] as usize] -= 1;
        }
        let mut curv = vec![0f32; n];
        for t in 0..n {
            let hj = hot[s_in[t] as usize];
            let hk = hot[s_out[t] as usize];
            curv[t] = (hj + hk) as f32 / hj.max(-hk) as f32;
        }
        drop(hot);
        let mut hot_i = vec![0f32; ns];
        let mut hot_o = vec![0f32; ns];
        for t in 0..n {
            let c = curv[t];
            let s = if c < 0.0 {
                s_out[t]
            } else if c > 0.0 {
                s_in[t]
            } else {
                continue;
            } as usize;
            if normdistdiff[t] <= 0.0 {
                hot_i[s] += 1.0;
            }
            if normdistdiff[t] >= 0.0 {
                hot_o[s] += 1.0;
            }
        }
        let mut factors = vec![0f32; n];
        // LayNii keeps the last weight when the curvature is not a number.
        let mut w = 0.5f32;
        for t in 0..n {
            let c = curv[t];
            if c == 0.0 {
                w = 0.5;
            } else if c < 0.0 {
                let k = s_out[t] as usize;
                w = hot_i[k] / (hot_i[k] + hot_o[k]);
            } else if c > 0.0 {
                let j = s_in[t] as usize;
                w = hot_i[j] / (hot_i[j] + hot_o[j]);
            }
            factors[t] = w;
        }
        drop((hot_i, hot_o, curv));
        let (nb, present) = stencils(&g.gm, true, n as u32);
        factors.push(0.0);
        let factors = smooth(factors, &nb, &present, pix, 100, cancel, &|it| {
            progress(10 + it as usize, total)
        })?;
        drop((nb, present));
        for t in 0..n {
            let total = g.d_in[t] + g.d_out[t];
            let d1 = g.d_in[t] / total;
            let d2 = g.d_out[t] / total;
            let a = factors[t];
            let b = 1.0 - a;
            let (x, y) = (d1 * a, d2 * b);
            let s = x + y;
            let mut v = x / s - y / s;
            v /= 2.0;
            v += 0.5;
            normdistdiff[t] = v;
        }
        normdistdiff
    };

    // Mild smoothing with the borders pinned at 1 (outer) and 0 (inner).
    let mut vals = metric;
    vals.reserve(ring.len() + 2);
    for &i in &ring {
        vals.push(if g.rim[i as usize] == OUTER { 1.0 } else { 0.0 });
    }
    vals.push(1.0);
    vals.push(0.0);
    vals.push(0.0);
    let all: Vec<u32> = g.gm.iter().chain(&ring).copied().collect();
    let (nb, present) = stencils(&all, false, m as u32 + 2);
    drop(all);
    drop(pos);
    let base = total - 4;
    let mut vals = smooth(vals, &nb, &present, pix, 3, cancel, &|it| {
        progress(base + it as usize, total)
    })?;
    vals.truncate(n);
    let layers = vals.iter().map(|&v| bin(v, nr_layers)).collect();
    let gm = g.gm.iter().map(|&i| ln.global(i as usize, dims)).collect();
    progress(total, total);
    Some(Output {
        gm,
        d_in: g.d_in,
        d_out: g.d_out,
        metric: vals,
        layers,
    })
}

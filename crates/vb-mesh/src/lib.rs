//! Surfaces of a segmentation for 3D QC.
//!
//! * [`SurfaceMesher`]: Surface Nets on the mask "label ∈ set", kept per
//!   32³ brick so an edit only re-meshes the bricks it touched (and their
//!   neighbours, whose cells share voxels with them)
//! * [`render`]: orthographic CPU z-buffer renderer that also records the
//!   world position under every pixel, for picking
//! * [`draw`]: the same frame on the graphics card ([`gpu`], feature
//!   `gpu`) when there is one, the CPU renderer otherwise
//!
//! Surface Nets puts one vertex in every cell (2×2×2 voxels) the surface
//! passes through, at the mean of its edge crossings, and one quad across
//! every voxel face where the mask changes. Vertices are keyed by cell, so
//! the meshes of neighbouring bricks agree exactly on shared vertices.

pub mod draw;
pub mod freesurfer;
#[cfg(feature = "gpu")]
pub mod gpu;
pub mod gifti;
pub mod import;
pub mod render;
pub mod ribbon;
pub mod stage;
pub mod topology;

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};

use rayon::prelude::*;
use vb_core::{Affine, BRICK_SIZE, BrickCoord, BrickGrid, Dims, LabelSource};

pub use draw::{Cutaway, draw, on_gpu, use_gpu};
pub use render::{Camera, ClipFn, Frame, Look, render, render_clipped, render_with};
pub use topology::{Component, Issue, IssueKind, Topology};

/// Which labels count as inside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LabelSet {
    NonZero,
    Only(Vec<u16>),
    /// Every label but these (hidden ones).
    Except(Vec<u16>),
}

impl LabelSet {
    pub fn contains(&self, l: u16) -> bool {
        match self {
            LabelSet::NonZero => l != 0,
            LabelSet::Only(v) => v.contains(&l),
            LabelSet::Except(v) => l != 0 && !v.contains(&l),
        }
    }
}

/// The part of the surface owned by one brick: the quads across voxel
/// faces whose lower voxel lies in the brick.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Chunk {
    /// World mm.
    pub positions: Vec<[f32; 3]>,
    /// Unit outward normals (world).
    pub normals: Vec<[f32; 3]>,
    /// Most common inside label around the vertex (for colour).
    pub labels: Vec<u16>,
    /// Mean curvature (1/mm), positive where the surface is convex (bulges
    /// outwards, e.g. gyral crowns of the pial surface), negative in folds.
    pub curvature: Vec<f32>,
    /// Cell (min corner voxel) of each vertex; equal cells are the same vertex.
    pub cells: Vec<[i32; 3]>,
    /// Triangles, counter-clockwise seen from outside.
    pub indices: Vec<u32>,
}

impl Chunk {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

const S: i64 = BRICK_SIZE as i64;

/// Corner offsets of a cell, bit a of the index = offset along axis a.
const fn corner(i: usize) -> [i64; 3] {
    [(i & 1) as i64, ((i >> 1) & 1) as i64, ((i >> 2) & 1) as i64]
}

/// A surface cell before smoothing (voxel space).
#[derive(Clone, Copy)]
struct Raw {
    pos: [f64; 3],
    /// Unnormalised outward gradient of the mask (voxel space).
    grad: [f64; 3],
    label: u16,
}

/// Labels of the voxels around one brick, 0 outside the volume.
struct Block {
    origin: [i64; 3],
    size: i64,
    labels: Vec<u16>,
}

impl Block {
    fn at(&self, v: [i64; 3]) -> u16 {
        let r = [0, 1, 2].map(|a| v[a] - self.origin[a]);
        debug_assert!(
            r.iter().all(|&t| (0..self.size).contains(&t)),
            "{v:?} outside block"
        );
        self.labels[(r[0] + self.size * (r[1] + self.size * r[2])) as usize]
    }
}

/// A cell's (position, gradient) after some relaxation steps.
type Smoothed = ([f64; 3], [f64; 3]);

const EMPTY: u32 = u32::MAX;

/// Memoised cell data. Cells are indexed densely over the block (a u32 slot
/// per cell) into small arenas: far cheaper than hashing.
struct Cells<'a> {
    block: &'a Block,
    set: &'a LabelSet,
    raw_slot: Vec<u32>,
    raw: Vec<Option<Raw>>,
    /// Per relaxation step: cell → (position, gradient).
    smooth_slot: Vec<Vec<u32>>,
    smooth: Vec<Vec<Smoothed>>,
    /// Curvature per smoothing step (0 = raw umbrella estimate).
    curv_slot: Vec<Vec<u32>>,
    curv: Vec<Vec<f64>>,
    frame_slot: Vec<u32>,
    frames: Vec<([f64; 3], [f64; 3])>,
    affine: Affine,
    spacing2: [f64; 3],
    steps: usize,
}

/// Curvature is averaged over neighbouring surface cells this many times:
/// the raw voxel estimate is noisy (staircase), folds are not.
const CURVATURE_SMOOTHING: usize = 2;

impl<'a> Cells<'a> {
    fn new(block: &'a Block, set: &'a LabelSet, steps: usize, affine: &Affine) -> Self {
        let n = (block.size * block.size * block.size) as usize;
        // Normals transform with the inverse transpose; for the rigid +
        // anisotropic-scaling grids of MRI dividing by spacing² is that.
        let spacing2 =
            [0, 1, 2].map(|a| (0..3).map(|r| affine.0[r][a] * affine.0[r][a]).sum::<f64>());
        Self {
            block,
            set,
            raw_slot: vec![EMPTY; n],
            raw: Vec::new(),
            smooth_slot: vec![vec![EMPTY; n]; steps],
            smooth: vec![Vec::new(); steps],
            curv_slot: vec![vec![EMPTY; n]; CURVATURE_SMOOTHING + 1],
            curv: vec![Vec::new(); CURVATURE_SMOOTHING + 1],
            frame_slot: vec![EMPTY; n],
            frames: Vec::new(),
            affine: *affine,
            spacing2,
            steps,
        }
    }

    /// Unit outward normal (world) and world position of surface cell `q`.
    fn frame(&mut self, q: [i64; 3]) -> ([f64; 3], [f64; 3]) {
        let key = self.key(q);
        if self.frame_slot[key] != EMPTY {
            return self.frames[self.frame_slot[key] as usize];
        }
        let f = self.compute_frame(q);
        self.frame_slot[key] = self.frames.len() as u32;
        self.frames.push(f);
        f
    }

    fn compute_frame(&mut self, q: [i64; 3]) -> ([f64; 3], [f64; 3]) {
        let (pos, grad) = self.smoothed(q, self.steps);
        let m = &self.affine.0;
        let g = [0, 1, 2].map(|a| grad[a] / self.spacing2[a]);
        let g = [0, 1, 2].map(|r| m[r][0] * g[0] + m[r][1] * g[1] + m[r][2] * g[2]);
        let len = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt().max(1e-12);
        (g.map(|x| x / len), self.affine.apply(pos))
    }

    /// Mean curvature at surface cell `q` after `j` averaging steps.
    ///
    /// Raw: umbrella operator on the face-adjacent surface cells. On a sphere
    /// of radius R, neighbours at distance h sit h²/2R below the tangent
    /// plane, so H = −2·(L·n)/mean(h²). On voxel surfaces this reads about
    /// 20 % high (the staircase adds to L); it is meant for colouring folds
    /// against crowns, not as an absolute measurement. Each averaging step
    /// moves a value halfway to its neighbours' mean, like the positions.
    fn curvature(&mut self, q: [i64; 3], j: usize) -> f64 {
        let key = self.key(q);
        let slot = self.curv_slot[j][key];
        if slot != EMPTY {
            return self.curv[j][slot as usize];
        }
        let value = if j == 0 {
            let (n, p) = self.frame(q);
            let (mut sum, mut h2, mut cnt) = ([0.0f64; 3], 0.0f64, 0.0f64);
            for a in 0..3 {
                for d in [-1, 1] {
                    let mut m = q;
                    m[a] += d;
                    if self.raw(m).is_some() {
                        let pm = self.frame(m).1;
                        for t in 0..3 {
                            sum[t] += pm[t] - p[t];
                        }
                        h2 += (0..3).map(|t| (pm[t] - p[t]).powi(2)).sum::<f64>();
                        cnt += 1.0;
                    }
                }
            }
            if cnt >= 2.0 && h2 > 0.0 {
                let l = sum.map(|x| x / cnt);
                -2.0 * (l[0] * n[0] + l[1] * n[1] + l[2] * n[2]) / (h2 / cnt)
            } else {
                0.0
            }
        } else {
            let own = self.curvature(q, j - 1);
            let (mut sum, mut cnt) = (0.0, 0.0);
            for a in 0..3 {
                for d in [-1, 1] {
                    let mut m = q;
                    m[a] += d;
                    if self.raw(m).is_some() {
                        sum += self.curvature(m, j - 1);
                        cnt += 1.0;
                    }
                }
            }
            if cnt > 0.0 {
                0.5 * own + 0.5 * sum / cnt
            } else {
                own
            }
        };
        self.curv_slot[j][key] = self.curv[j].len() as u32;
        self.curv[j].push(value);
        value
    }

    fn key(&self, q: [i64; 3]) -> usize {
        let b = self.block;
        let r = [0, 1, 2].map(|a| q[a] - b.origin[a]);
        debug_assert!(
            r.iter().all(|&t| (0..b.size - 1).contains(&t)),
            "cell {q:?} outside block"
        );
        (r[0] + b.size * (r[1] + b.size * r[2])) as usize
    }

    fn raw(&mut self, q: [i64; 3]) -> Option<Raw> {
        let key = self.key(q);
        if self.raw_slot[key] != EMPTY {
            return self.raw[self.raw_slot[key] as usize];
        }
        let ins: [bool; 8] = std::array::from_fn(|i| {
            let k = corner(i);
            self.set
                .contains(self.block.at([q[0] + k[0], q[1] + k[1], q[2] + k[2]]))
        });
        let r = if ins.iter().all(|&b| b) || ins.iter().all(|&b| !b) {
            None
        } else {
            let (mut sum, mut n) = ([0.0f64; 3], 0.0f64);
            for i in 0..8 {
                for a in 0..3 {
                    let j = i | (1 << a);
                    if i & (1 << a) == 0 && ins[i] != ins[j] {
                        let (ci, cj) = (corner(i), corner(j));
                        for t in 0..3 {
                            sum[t] += (ci[t] + cj[t]) as f64 * 0.5;
                        }
                        n += 1.0;
                    }
                }
            }
            let mut grad = [0.0f64; 3];
            let mut counts: [(u16, u8); 8] = [(0, 0); 8];
            for (i, &inn) in ins.iter().enumerate() {
                let k = corner(i);
                if inn {
                    let l = self.block.at([q[0] + k[0], q[1] + k[1], q[2] + k[2]]);
                    if let Some(e) = counts.iter_mut().find(|e| e.1 > 0 && e.0 == l) {
                        e.1 += 1;
                    } else if let Some(e) = counts.iter_mut().find(|e| e.1 == 0) {
                        *e = (l, 1);
                    }
                } else {
                    for a in 0..3 {
                        grad[a] += k[a] as f64 * 2.0 - 1.0;
                    }
                }
            }
            let label = counts
                .iter()
                .max_by_key(|e| (e.1, std::cmp::Reverse(e.0)))
                .map_or(0, |e| e.0);
            Some(Raw {
                pos: [0, 1, 2].map(|a| q[a] as f64 + sum[a] / n),
                grad,
                label,
            })
        };
        self.raw_slot[key] = self.raw.len() as u32;
        self.raw.push(r);
        r
    }

    /// Position and gradient after `k` relaxation steps: each step moves a
    /// vertex halfway to the mean of its face-adjacent surface cells.
    /// Depends only on the mask, so neighbouring bricks agree.
    fn smoothed(&mut self, q: [i64; 3], k: usize) -> ([f64; 3], [f64; 3]) {
        if k == 0 {
            let r = self.raw(q).expect("surface cell");
            return (r.pos, r.grad);
        }
        let key = self.key(q);
        let slot = self.smooth_slot[k - 1][key];
        if slot != EMPTY {
            return self.smooth[k - 1][slot as usize];
        }
        let (p, g) = self.smoothed(q, k - 1);
        let (mut sp, mut sg, mut n) = ([0.0; 3], [0.0; 3], 0.0);
        for a in 0..3 {
            for d in [-1, 1] {
                let mut m = q;
                m[a] += d;
                if self.raw(m).is_some() {
                    let (mp, mg) = self.smoothed(m, k - 1);
                    for t in 0..3 {
                        sp[t] += mp[t];
                        sg[t] += mg[t];
                    }
                    n += 1.0;
                }
            }
        }
        let out = if n == 0.0 {
            (p, g)
        } else {
            (
                [0, 1, 2].map(|t| 0.5 * p[t] + 0.5 * sp[t] / n),
                [0, 1, 2].map(|t| 0.5 * g[t] + 0.5 * sg[t] / n),
            )
        };
        self.smooth_slot[k - 1][key] = self.smooth[k - 1].len() as u32;
        self.smooth[k - 1].push(out);
        out
    }
}

fn mesh_chunk<L: LabelSource + ?Sized>(
    labels: &L,
    set: &LabelSet,
    affine: &Affine,
    smoothing: u32,
    c: BrickCoord,
) -> Chunk {
    let dims = labels.dims();
    let k = smoothing as i64;
    let lo = c.origin().map(|x| x as i64);
    let hi = [0, 1, 2].map(|a| (lo[a] + S).min(dims.0[a] as i64));
    // Quads use cells [lo-2, hi-1]; curvature averaging reaches c cells
    // further, the raw curvature one more, position smoothing k more; a
    // cell reads its 2×2×2 voxels.
    let c = CURVATURE_SMOOTHING as i64;
    let size = S + 5 + 2 * k + 2 * c;
    let origin = lo.map(|x| x - 3 - k - c);
    let mut block = Block {
        origin,
        size,
        labels: vec![0u16; (size * size * size) as usize],
    };
    let mut any = false;
    for z in 0..size {
        for y in 0..size {
            for x in 0..size {
                let v = [origin[0] + x, origin[1] + y, origin[2] + z];
                if dims.contains(v) {
                    let l = labels.label(v.map(|t| t as u32));
                    any |= set.contains(l);
                    block.labels[(x + size * (y + size * z)) as usize] = l;
                }
            }
        }
    }
    if !any {
        return Chunk::default();
    }
    let inside = |v: [i64; 3]| set.contains(block.at(v));
    let mut cells = Cells::new(&block, set, smoothing as usize, affine);

    let mut chunk = Chunk::default();
    let mut index = vec![EMPTY; (size * size * size) as usize];
    let mut vertex = |q: [i64; 3], chunk: &mut Chunk| -> u32 {
        let key = cells.key(q);
        if index[key] != EMPTY {
            return index[key];
        }
        let label = cells.raw(q).expect("surface cell").label;
        let (normal, pos) = cells.frame(q);
        let i = chunk.positions.len() as u32;
        chunk.positions.push(pos.map(|x| x as f32));
        chunk.normals.push(normal.map(|x| x as f32));
        chunk.labels.push(label);
        let curvature = cells.curvature(q, CURVATURE_SMOOTHING);
        chunk.curvature.push(curvature as f32);
        chunk.cells.push(q.map(|x| x as i32));
        index[key] = i;
        i
    };

    let start = [0, 1, 2].map(|a| if lo[a] == 0 { -1 } else { lo[a] });
    for z in start[2]..hi[2] {
        for y in start[1]..hi[1] {
            for x in start[0]..hi[0] {
                let p = [x, y, z];
                let pin = inside(p);
                for a in 0..3 {
                    let mut p2 = p;
                    p2[a] += 1;
                    if inside(p2) == pin {
                        continue;
                    }
                    let (b, c) = ((a + 1) % 3, (a + 2) % 3);
                    let mut q = [p; 4];
                    q[1][b] -= 1;
                    q[2][b] -= 1;
                    q[2][c] -= 1;
                    q[3][c] -= 1;
                    let v = q.map(|q| vertex(q, &mut chunk));
                    // Counter-clockwise about +a when the inside is below.
                    let v = if pin { v } else { [v[0], v[3], v[2], v[1]] };
                    chunk
                        .indices
                        .extend_from_slice(&[v[0], v[1], v[2], v[0], v[2], v[3]]);
                }
            }
        }
    }
    chunk
}

/// Labels at half resolution: each voxel is the most common in-set label
/// of its 2×2×2 children (0 if none is in the set), so thin structures
/// such as a 2-voxel cortex survive.
struct Pooled<'a, L: ?Sized> {
    inner: &'a L,
    set: &'a LabelSet,
    dims: Dims,
}

impl<L: LabelSource + ?Sized> LabelSource for Pooled<'_, L> {
    fn dims(&self) -> Dims {
        self.dims
    }

    fn label(&self, v: vb_core::Voxel) -> u16 {
        let d = self.inner.dims().0;
        let mut counts: [(u16, u8); 8] = [(0, 0); 8];
        for i in 0..8 {
            let k = corner(i);
            let c = [0, 1, 2].map(|a| 2 * v[a] as i64 + k[a]);
            if (0..3).any(|a| c[a] >= d[a] as i64) {
                continue;
            }
            let l = self.inner.label(c.map(|x| x as u32));
            if !self.set.contains(l) {
                continue;
            }
            if let Some(e) = counts.iter_mut().find(|e| e.1 > 0 && e.0 == l) {
                e.1 += 1;
            } else if let Some(e) = counts.iter_mut().find(|e| e.1 == 0) {
                *e = (l, 1);
            }
        }
        counts
            .iter()
            .filter(|e| e.1 > 0)
            .max_by_key(|e| (e.1, std::cmp::Reverse(e.0)))
            .map_or(0, |e| e.0)
    }
}

/// A copy of a label volume's non-empty bricks, to mesh on another thread
/// while editing continues.
pub struct LabelSnapshot {
    grid: BrickGrid,
    bricks: Vec<Option<Box<[u16]>>>,
}

impl LabelSnapshot {
    /// The half-resolution pooling of `labels` (see [`Pooled`]), brick by
    /// brick in parallel.
    fn pooled<L: LabelSource + Sync + ?Sized>(labels: &L, set: &LabelSet) -> Self {
        let dims = vb_core::level_dims(labels.dims(), 1);
        let grid = BrickGrid::new(dims);
        let b = grid.bricks;
        let coords: Vec<BrickCoord> = (0..grid.brick_count() as u32)
            .map(|i| BrickCoord([i % b[0], (i / b[0]) % b[1], i / (b[0] * b[1])]))
            .collect();
        let pool = Pooled {
            inner: labels,
            set,
            dims,
        };
        let bricks = coords
            .into_par_iter()
            .map(|c| Self::pool_brick(&pool, c))
            .collect();
        Self { grid, bricks }
    }

    fn pool_brick<L: LabelSource + ?Sized>(
        pool: &Pooled<'_, L>,
        c: BrickCoord,
    ) -> Option<Box<[u16]>> {
        let o = c.origin();
        let d = pool.dims.0;
        let mut out = vec![0u16; vb_core::BRICK_VOXELS];
        let mut any = false;
        for z in 0..BRICK_SIZE {
            for y in 0..BRICK_SIZE {
                for x in 0..BRICK_SIZE {
                    let v = [o[0] + x, o[1] + y, o[2] + z];
                    if v[0] < d[0] && v[1] < d[1] && v[2] < d[2] {
                        let l = pool.label(v);
                        any |= l != 0;
                        out[BrickCoord::local_index(v)] = l;
                    }
                }
            }
        }
        any.then(|| out.into_boxed_slice())
    }

    /// Re-pool the coarse bricks covering full-resolution bricks `fine`.
    fn repool<L: LabelSource + Sync + ?Sized>(
        &mut self,
        labels: &L,
        set: &LabelSet,
        fine: &BTreeSet<BrickCoord>,
    ) {
        let coarse: BTreeSet<BrickCoord> = fine
            .iter()
            .map(|c| BrickCoord(c.0.map(|x| x >> 1)))
            .collect();
        let pool = Pooled {
            inner: labels,
            set,
            dims: self.grid.dims,
        };
        let done: Vec<(usize, Option<Box<[u16]>>)> = coarse
            .into_par_iter()
            .map(|c| (self.grid.brick_index(c), Self::pool_brick(&pool, c)))
            .collect();
        for (i, b) in done {
            self.bricks[i] = b;
        }
    }

    pub fn of<L: LabelSource + ?Sized>(labels: &L) -> Self {
        let grid = BrickGrid::new(labels.dims());
        let b = grid.bricks;
        let mut bricks = Vec::with_capacity(grid.brick_count());
        let mut buf = vec![0u16; vb_core::BRICK_VOXELS];
        for z in 0..b[2] {
            for y in 0..b[1] {
                for x in 0..b[0] {
                    labels.copy_brick(BrickCoord([x, y, z]), &mut buf);
                    bricks.push(
                        buf.iter()
                            .any(|&l| l != 0)
                            .then(|| buf.clone().into_boxed_slice()),
                    );
                }
            }
        }
        Self { grid, bricks }
    }
}

impl LabelSource for LabelSnapshot {
    fn dims(&self) -> Dims {
        self.grid.dims
    }

    fn label(&self, v: vb_core::Voxel) -> u16 {
        match &self.bricks[self.grid.brick_index(BrickCoord::of(v))] {
            Some(b) => b[BrickCoord::local_index(v)],
            None => 0,
        }
    }
}

/// A surface kept up to date with a label volume, brick by brick.
pub struct SurfaceMesher {
    pub set: LabelSet,
    /// Relaxation steps (0 = plain Surface Nets). Changing it needs a rebuild.
    pub smoothing: u32,
    /// 0 = full resolution, 1 = half (2×2×2 voxels per cell input).
    level: u32,
    base_dims: Dims,
    base_affine: Affine,
    affine: Affine,
    grid: BrickGrid,
    chunks: HashMap<BrickCoord, Chunk>,
    generation: u64,
    /// At level 1: the pooled labels, kept up to date with edits.
    pooled: Option<LabelSnapshot>,
}

/// Source of mesh generations, shared by every mesher in the process, so
/// two meshes never carry the same generation. A background rebuild starts
/// from a fresh mesher (`empty_like`): with a per-mesher counter it could
/// come back with the very generation the old mesh had, and caches keyed by
/// it (vertex colours, topology) would be taken for the new mesh.
static GENERATIONS: AtomicU64 = AtomicU64::new(1);

fn next_generation() -> u64 {
    GENERATIONS.fetch_add(1, Ordering::Relaxed)
}

impl SurfaceMesher {
    pub fn new(dims: Dims, affine: Affine, set: LabelSet) -> Self {
        Self {
            set,
            smoothing: 2,
            level: 0,
            base_dims: dims,
            base_affine: affine,
            affine,
            grid: BrickGrid::new(dims),
            chunks: HashMap::new(),
            generation: next_generation(),
            pooled: None,
        }
    }

    /// Same configuration, no surface yet (e.g. to build in the background).
    pub fn empty_like(&self) -> Self {
        let mut m = Self::new(self.base_dims, self.base_affine, self.set.clone());
        m.smoothing = self.smoothing;
        m.set_level(self.level);
        m
    }

    /// Mesh at pyramid `level` (0 = full resolution, 1 = half). Clears the
    /// surface; rebuild afterwards.
    pub fn set_level(&mut self, level: u32) {
        self.level = level.min(1);
        self.affine = vb_core::level_affine(&self.base_affine, self.level);
        self.grid = BrickGrid::new(vb_core::level_dims(self.base_dims, self.level));
        self.chunks.clear();
        self.pooled = None;
        self.generation = next_generation();
    }

    pub fn level(&self) -> u32 {
        self.level
    }

    /// Changes whenever the surface does; unique across all meshers.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn all_bricks(&self) -> Vec<BrickCoord> {
        let b = self.grid.bricks;
        let mut out = Vec::with_capacity(self.grid.brick_count());
        for z in 0..b[2] {
            for y in 0..b[1] {
                for x in 0..b[0] {
                    out.push(BrickCoord([x, y, z]));
                }
            }
        }
        out
    }

    fn remesh<L: LabelSource + Sync + ?Sized>(
        &mut self,
        labels: &L,
        bricks: Vec<BrickCoord>,
    ) -> usize {
        let (set, affine, k) = (&self.set, &self.affine, self.smoothing);
        let done: Vec<(BrickCoord, Chunk)> = match &self.pooled {
            Some(p) if self.level == 1 => bricks
                .into_par_iter()
                .map(|c| (c, mesh_chunk(p, set, affine, k, c)))
                .collect(),
            _ => bricks
                .into_par_iter()
                .map(|c| (c, mesh_chunk(labels, set, affine, k, c)))
                .collect(),
        };
        let n = done.len();
        for (c, chunk) in done {
            if chunk.indices.is_empty() {
                self.chunks.remove(&c);
            } else {
                self.chunks.insert(c, chunk);
            }
        }
        self.generation = next_generation();
        n
    }

    /// Mesh everything from scratch.
    pub fn rebuild<L: LabelSource + Sync + ?Sized>(&mut self, labels: &L) {
        self.chunks.clear();
        self.pooled = (self.level == 1).then(|| LabelSnapshot::pooled(labels, &self.set));
        let all = self.all_bricks();
        self.remesh(labels, all);
    }

    /// Re-mesh after the labels of `dirty` bricks changed. A voxel feeds the
    /// quads of its own brick and of the bricks just below it on each axis,
    /// and the cell vertices of those, so the neighbours are redone too.
    /// Returns the number of bricks re-meshed.
    pub fn update<L: LabelSource + Sync + ?Sized>(
        &mut self,
        labels: &L,
        dirty: impl IntoIterator<Item = BrickCoord>,
    ) -> usize {
        let b = self.grid.bricks.map(|x| x as i64);
        let mut todo = BTreeSet::new();
        let fine: BTreeSet<BrickCoord> = dirty.into_iter().collect();
        if let Some(p) = &mut self.pooled {
            p.repool(labels, &self.set, &fine);
        }
        // Full-resolution brick coordinates → this level's.
        let dirty: BTreeSet<BrickCoord> = fine
            .into_iter()
            .map(|c| BrickCoord(c.0.map(|x| x >> self.level)))
            .collect();
        for c in dirty {
            for dz in -1..=1i64 {
                for dy in -1..=1i64 {
                    for dx in -1..=1i64 {
                        let n = [c.0[0] as i64 + dx, c.0[1] as i64 + dy, c.0[2] as i64 + dz];
                        if (0..3).all(|a| (0..b[a]).contains(&n[a])) {
                            todo.insert(BrickCoord(n.map(|x| x as u32)));
                        }
                    }
                }
            }
        }
        if todo.is_empty() {
            return 0;
        }
        self.remesh(labels, todo.into_iter().collect())
    }

    pub fn chunks(&self) -> impl Iterator<Item = &Chunk> {
        self.chunks.values()
    }

    pub fn triangle_count(&self) -> usize {
        self.chunks.values().map(Chunk::triangle_count).sum()
    }

    /// The whole surface as one mesh, vertices shared between bricks merged.
    pub fn welded(&self) -> Chunk {
        let mut out = Chunk::default();
        let mut index: HashMap<[i32; 3], u32> = HashMap::new();
        let mut keys: Vec<&BrickCoord> = self.chunks.keys().collect();
        keys.sort();
        for k in keys {
            let ch = &self.chunks[k];
            let map: Vec<u32> = (0..ch.positions.len())
                .map(|i| {
                    *index.entry(ch.cells[i]).or_insert_with(|| {
                        out.positions.push(ch.positions[i]);
                        out.normals.push(ch.normals[i]);
                        out.labels.push(ch.labels[i]);
                        out.curvature.push(ch.curvature[i]);
                        out.cells.push(ch.cells[i]);
                        (out.positions.len() - 1) as u32
                    })
                })
                .collect();
            out.indices
                .extend(ch.indices.iter().map(|&i| map[i as usize]));
        }
        out
    }
}

#[cfg(test)]
mod tests;

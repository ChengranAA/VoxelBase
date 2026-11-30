//! Topology QC of a surface: connected components, their Euler
//! characteristic and genus, small islands, and non-manifold edges — each
//! with a location to jump to.
//!
//! A cortical surface (pial or white) of one hemisphere should be a single
//! closed component of genus 0. Handles (genus > 0) are the classic
//! segmentation defect: a bridge across a sulcus or a hole through a gyrus.
//! Islands are stray voxels; non-manifold edges appear where voxels touch
//! only along an edge.

use rayon::prelude::*;

use crate::Chunk;

#[derive(Debug, Clone, PartialEq)]
pub struct Component {
    pub vertices: usize,
    pub triangles: usize,
    /// χ = V − E + F.
    pub euler: i64,
    /// Every edge has exactly two triangles.
    pub closed: bool,
    /// (2 − χ) / 2 for closed, manifold components.
    pub genus: Option<u32>,
    pub area_mm2: f64,
    /// A vertex near the component's centroid (world mm).
    pub anchor: [f64; 3],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IssueKind {
    /// A closed component with `genus` handles.
    Handle { genus: u32 },
    /// A small separate piece.
    Island { area_mm2: f64 },
    /// Edges shared by more than two triangles (or by one), `count` of them
    /// near this spot.
    NonManifold { count: usize },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Issue {
    pub kind: IssueKind,
    /// Where to look (world mm).
    pub at: [f64; 3],
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Topology {
    /// Largest first.
    pub components: Vec<Component>,
    /// Edges with a triangle count other than two.
    pub bad_edges: usize,
    pub issues: Vec<Issue>,
}

struct Dsu(Vec<u32>);

impl Dsu {
    fn find(&mut self, mut x: u32) -> u32 {
        while self.0[x as usize] != x {
            let p = self.0[x as usize];
            self.0[x as usize] = self.0[p as usize];
            x = p;
        }
        x
    }
    fn union(&mut self, a: u32, b: u32) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a.max(b) as usize] = a.min(b);
        }
    }
}

/// Components whose area is below this fraction of the largest are islands.
pub const ISLAND_FRACTION: f64 = 0.02;
/// Non-manifold edges are reported in clusters of this size (mm).
const CLUSTER_MM: f64 = 4.0;

/// Analyse a welded mesh (see [`crate::SurfaceMesher::welded`]).
pub fn analyze(m: &Chunk) -> Topology {
    let nv = m.positions.len();
    if m.indices.is_empty() {
        return Topology::default();
    }
    // Edges as sorted u64 keys; runs give per-edge triangle counts.
    let mut edges: Vec<u64> = m
        .indices
        .par_chunks_exact(3)
        .flat_map_iter(|t| {
            [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]
                .map(|(a, b)| ((a.min(b) as u64) << 32) | a.max(b) as u64)
        })
        .collect();
    edges.par_sort_unstable();

    let mut dsu = Dsu((0..nv as u32).collect());
    for t in m.indices.as_chunks::<3>().0 {
        dsu.union(t[0], t[1]);
        dsu.union(t[1], t[2]);
    }
    let root: Vec<u32> = (0..nv as u32).map(|v| dsu.find(v)).collect();
    // Dense component ids.
    let mut id = vec![u32::MAX; nv];
    let mut n = 0usize;
    for v in 0..nv {
        let r = root[v] as usize;
        if id[r] == u32::MAX {
            id[r] = n as u32;
            n += 1;
        }
        id[v] = id[r];
    }
    // A vertex with no triangles cannot occur in a welded Surface Nets mesh,
    // but count only vertices that triangles use.
    let mut used = vec![false; nv];
    for &i in &m.indices {
        used[i as usize] = true;
    }

    #[derive(Default, Clone)]
    struct Acc {
        v: usize,
        e: usize,
        f: usize,
        bad: usize,
        area: f64,
        sum: [f64; 3],
    }
    let mut acc = vec![Acc::default(); n];
    for v in 0..nv {
        if used[v] {
            let a = &mut acc[id[v] as usize];
            a.v += 1;
            for k in 0..3 {
                a.sum[k] += m.positions[v][k] as f64;
            }
        }
    }
    let pos = |i: u32| m.positions[i as usize].map(f64::from);
    for t in m.indices.as_chunks::<3>().0 {
        let a = &mut acc[id[t[0] as usize] as usize];
        a.f += 1;
        let (p, q, r) = (pos(t[0]), pos(t[1]), pos(t[2]));
        let (u, w) = (
            [0, 1, 2].map(|k| q[k] - p[k]),
            [0, 1, 2].map(|k| r[k] - p[k]),
        );
        let c = [
            u[1] * w[2] - u[2] * w[1],
            u[2] * w[0] - u[0] * w[2],
            u[0] * w[1] - u[1] * w[0],
        ];
        a.area += 0.5 * (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
    }
    let mut bad_at: Vec<[f64; 3]> = Vec::new();
    let mut i = 0;
    while i < edges.len() {
        let mut j = i + 1;
        while j < edges.len() && edges[j] == edges[i] {
            j += 1;
        }
        let (a, b) = ((edges[i] >> 32) as u32, edges[i] as u32);
        let acc = &mut acc[id[a as usize] as usize];
        acc.e += 1;
        if j - i != 2 {
            acc.bad += 1;
            let (p, q) = (pos(a), pos(b));
            bad_at.push([0, 1, 2].map(|k| (p[k] + q[k]) / 2.0));
        }
        i = j;
    }

    let mut comps: Vec<(Component, usize)> = acc
        .iter()
        .enumerate()
        .filter(|(_, a)| a.f > 0)
        .map(|(c, a)| {
            let euler = a.v as i64 - a.e as i64 + a.f as i64;
            let closed = a.bad == 0;
            let genus = (closed && euler <= 2 && euler % 2 == 0).then(|| ((2 - euler) / 2) as u32);
            let centroid = a.sum.map(|s| s / a.v.max(1) as f64);
            (
                Component {
                    vertices: a.v,
                    triangles: a.f,
                    euler,
                    closed,
                    genus,
                    area_mm2: a.area,
                    anchor: centroid,
                },
                c,
            )
        })
        .collect();
    // Anchor: the component's vertex closest to its centroid.
    let mut best = vec![(f64::INFINITY, [0.0; 3]); n];
    for v in 0..nv {
        if !used[v] {
            continue;
        }
        let c = id[v] as usize;
        let cen = acc[c].sum.map(|s| s / acc[c].v.max(1) as f64);
        let p = pos(v as u32);
        let d = (0..3).map(|k| (p[k] - cen[k]).powi(2)).sum::<f64>();
        if d < best[c].0 {
            best[c] = (d, p);
        }
    }
    for (comp, c) in &mut comps {
        comp.anchor = best[*c].1;
    }
    comps.sort_by(|a, b| b.0.area_mm2.total_cmp(&a.0.area_mm2));
    let components: Vec<Component> = comps.into_iter().map(|(c, _)| c).collect();

    let largest = components.first().map_or(0.0, |c| c.area_mm2);
    let mut issues = Vec::new();
    for c in &components {
        if let Some(g) = c.genus
            && g > 0
        {
            issues.push(Issue {
                kind: IssueKind::Handle { genus: g },
                at: c.anchor,
            });
        }
    }
    for c in &components {
        if c.area_mm2 < ISLAND_FRACTION * largest {
            issues.push(Issue {
                kind: IssueKind::Island {
                    area_mm2: c.area_mm2,
                },
                at: c.anchor,
            });
        }
    }
    // Cluster bad edges on a coarse grid.
    let mut clusters: std::collections::BTreeMap<[i64; 3], (usize, [f64; 3])> = Default::default();
    for p in &bad_at {
        let k = p.map(|x| (x / CLUSTER_MM).floor() as i64);
        let e = clusters.entry(k).or_insert((0, *p));
        e.0 += 1;
    }
    let mut nm: Vec<_> = clusters.into_values().collect();
    nm.sort_by_key(|c| std::cmp::Reverse(c.0));
    issues.extend(nm.into_iter().map(|(count, at)| Issue {
        kind: IssueKind::NonManifold { count },
        at,
    }));
    Topology {
        components,
        bad_edges: bad_at.len(),
        issues,
    }
}

impl crate::SurfaceMesher {
    /// Topology of the current surface.
    pub fn topology(&self) -> Topology {
        analyze(&self.welded())
    }
}

//! 3D without a segmentation, and cutting it open (board Volume3D,
//! HANDOFF §7.30). UI-free.
//!
//! The image is sampled once onto a coarser grid ([`Grid`], a few million
//! voxels). From it: SURFACE, an iso-surface at a level, meshed by the
//! same Surface Nets as the segmentation (so picking and colouring work the
//! same); MIP, the brightest value along each ray; GLASS, a half-clear
//! volume in which supra-threshold layer voxels glow. The crosshair is the
//! knife: CORNER takes away the octant facing the camera, HALF the half in
//! front of the main plane, and the faces of the cut show the slices.

use rayon::prelude::*;
use vb_core::{Affine, Dims, IntensitySource, LabelSource, Voxel};
use vb_mesh::{Camera, Frame, LabelSet, SurfaceMesher};

/// How the 3D view draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Draw {
    /// The segmentation's surface (and MESH layers).
    #[default]
    Seg,
    /// The image as an iso-surface at a level.
    Surface,
    /// Maximum intensity projection.
    Mip,
    /// Half-clear volume rendering.
    Glass,
}

impl Draw {
    pub const ALL: [Draw; 4] = [Draw::Seg, Draw::Surface, Draw::Mip, Draw::Glass];

    pub fn word(self) -> &'static str {
        match self {
            Draw::Seg => "SEG",
            Draw::Surface => "SURFACE",
            Draw::Mip => "MIP",
            Draw::Glass => "GLASS",
        }
    }

    /// Drawn from the image grid (not from the segmentation).
    pub fn from_image(self) -> bool {
        self != Draw::Seg
    }
}

/// How the crosshair cuts the 3D view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Cut {
    #[default]
    Off,
    /// The octant facing the camera.
    Corner,
    /// The half in front of the main plane.
    Half,
    /// A knife at any angle through the crosshair, set from the camera
    /// and then held by the head (board Solo3D 03 A).
    Plane,
    /// A ball about the crosshair (board I3DCutLook 05 A).
    Sphere,
}

impl Cut {
    pub const ALL: [Cut; 5] = [Cut::Off, Cut::Corner, Cut::Half, Cut::Plane, Cut::Sphere];

    pub fn word(self) -> &'static str {
        match self {
            Cut::Off => "OFF",
            Cut::Corner => "CORNER",
            Cut::Half => "HALF",
            Cut::Plane => "PLANE",
            Cut::Sphere => "SPHERE",
        }
    }
}

/// The image on a coarser grid.
#[derive(Clone)]
pub struct Grid {
    pub dims: Dims,
    /// Grid voxel → world mm.
    pub affine: Affine,
    inv: Affine,
    pub data: Vec<f32>,
    /// `data` lightly smoothed (3³ box): the iso-surface and its level
    /// are taken from it, so noise in the background does not wall the
    /// head in.
    pub smooth: Vec<f32>,
    /// A level between background and head (Otsu).
    pub auto_level: f32,
    /// 1st and 99th percentile of the non-zero values.
    pub range: (f32, f32),
    /// The background is light (most of the grid's faces above the
    /// automatic level): tissue is the darker part (board WhiteBg 01 A).
    pub light: bool,
    /// Some(c): the values are turned over, `c − v`, so that the darker
    /// part is drawn as tissue (board WhiteBg 02 A).
    pub flip: Option<f32>,
}

impl Grid {
    /// Sample `image` every `s` voxels, `s` the smallest stride that keeps
    /// the grid within `max_voxels`. A very large image is sampled on a
    /// coarser level, each value the mean of the voxels it stands for.
    pub fn sample(image: &dyn IntensitySource, max_voxels: usize) -> Grid {
        // The smallest stride on level `l` within `max_voxels`, and the
        // grid that makes.
        let fit = |l: u32| {
            let d = vb_core::level_dims(image.dims(), l).0;
            let count = |s: u32| d.iter().map(|&n| n.div_ceil(s) as usize).product::<usize>();
            let mut s = 1u32;
            while count(s) > max_voxels.max(1) {
                s += 1;
            }
            (d, s, count(s))
        };
        // Level 0 costs a brick read per sample on a large store: the
        // coarsest level that still gives half the grid.
        let full = fit(0).2;
        let level = (0..image.levels())
            .rev()
            .find(|&l| 2 * fit(l).2 >= full)
            .unwrap_or(0);
        let (_, s, _) = fit(level);
        Grid::sample_on(image, level, s, [0; 3], None)
    }

    /// Sample `image` every `factor` voxels (board Detail3D): on the
    /// pyramid level that pools as much of `factor` as there is, each
    /// value the mean of the voxels it stands for. `region` (voxels,
    /// `lo..hi` on the full image) limits it to a box.
    pub fn sample_detail(
        image: &dyn IntensitySource,
        factor: u32,
        region: Option<([u32; 3], [u32; 3])>,
    ) -> Grid {
        let factor = factor.max(1);
        let level = factor.ilog2().min(image.levels().saturating_sub(1));
        let s = (factor >> level).max(1);
        let lo = region.map_or([0; 3], |(lo, _)| lo.map(|x| x >> level));
        let hi = region.map(|(_, hi)| hi.map(|x| x.div_ceil(1 << level)));
        Grid::sample_on(image, level, s, lo, hi)
    }

    /// The automatic level, range and background of `whole` (a box of an
    /// image takes them from the whole image, so the LEVEL does not jump
    /// when the box changes).
    pub fn with_stats_of(mut self, whole: &Grid) -> Grid {
        self.auto_level = whole.auto_level;
        self.range = whole.range;
        self.light = whole.light;
        self
    }

    /// Every `s` voxels of pyramid `level`, from `lo` to `hi` (None: the
    /// whole image).
    fn sample_on(
        image: &dyn IntensitySource,
        level: u32,
        s: u32,
        lo: [u32; 3],
        hi: Option<[u32; 3]>,
    ) -> Grid {
        let full = vb_core::level_dims(image.dims(), level).0;
        let hi = hi.map_or(full, |h| [0, 1, 2].map(|a| h[a].min(full[a])));
        let lo = [0, 1, 2].map(|a| lo[a].min(hi[a].saturating_sub(1)));
        let d = [0, 1, 2].map(|a| (hi[a] - lo[a]).max(1));
        let g = [d[0].div_ceil(s), d[1].div_ceil(s), d[2].div_ceil(s)];
        let (gx, gy) = (g[0] as usize, g[1] as usize);
        let mut data = vec![0f32; gx * gy * g[2] as usize];
        data.par_chunks_mut(gx * gy)
            .enumerate()
            .for_each(|(z, plane)| {
                for y in 0..gy {
                    for x in 0..gx {
                        let v = [x as u32 * s, y as u32 * s, z as u32 * s];
                        let v = [0, 1, 2].map(|a| lo[a] + v[a].min(d[a] - 1));
                        let val = image.level_value(level, v);
                        plane[y * gx + x] = if val.is_finite() { val } else { 0.0 };
                    }
                }
            });
        let mut shift = Affine::from_spacing([s as f64; 3]);
        for a in 0..3 {
            shift.0[a][3] = lo[a] as f64;
        }
        let affine = vb_core::level_affine(&image.affine(), level).compose(shift);
        let inv = affine.inverse().unwrap_or(Affine::IDENTITY);
        let smooth = box3(&data, g);
        let (auto_level, range) = levels(&smooth);
        let light = light_faces(&smooth, g, auto_level);
        Grid {
            dims: Dims(g),
            affine,
            inv,
            data,
            smooth,
            auto_level,
            range,
            light,
            flip: None,
        }
    }

    /// The grid turned over (`c − v`, `c` the largest value), its level
    /// and range taken again: the darker part becomes what is drawn
    /// (board WhiteBg). Exact zeros stay zero: padding round a slide is
    /// not tissue.
    pub fn flipped(&self) -> Grid {
        let c = self.data.iter().copied().fold(f32::MIN, f32::max).max(0.0);
        let data: Vec<f32> = self
            .data
            .par_iter()
            .map(|&v| if v == 0.0 { 0.0 } else { (c - v).max(0.0) })
            .collect();
        let smooth = box3(&data, self.dims.0);
        let (auto_level, range) = levels(&smooth);
        Grid {
            dims: self.dims,
            affine: self.affine,
            inv: self.inv,
            data,
            smooth,
            auto_level,
            range,
            light: self.light,
            flip: Some(c),
        }
    }

    /// A grid value in the image's own units (turned back when flipped).
    pub fn shown(&self, v: f32) -> f32 {
        self.flip.map_or(v, |c| c - v)
    }

    #[inline]
    fn index(&self, v: [i64; 3]) -> Option<usize> {
        let d = self.dims.0;
        if v.iter().zip(d).all(|(&a, n)| a >= 0 && a < n as i64) {
            Some(v[0] as usize + d[0] as usize * (v[1] as usize + d[1] as usize * v[2] as usize))
        } else {
            None
        }
    }

    /// The grid with everything outside `keep` (world mm) put to the
    /// background: 3D BY a label (board I3DCutLook 05 B).
    pub fn within(&self, keep: impl Fn([f64; 3]) -> bool + Sync) -> Grid {
        let d = self.dims.0.map(|n| n as usize);
        let mut g = self.clone();
        let floor = self.range.0.min(0.0);
        let mask: Vec<bool> = (0..d[0] * d[1] * d[2])
            .into_par_iter()
            .map(|i| {
                let v = [i % d[0], (i / d[0]) % d[1], i / (d[0] * d[1])];
                keep(self.affine.apply(v.map(|x| x as f64)))
            })
            .collect();
        for (i, k) in mask.into_iter().enumerate() {
            if !k {
                g.data[i] = floor;
                g.smooth[i] = floor;
            }
        }
        g
    }

    /// Nearest grid value at world `p` (0 outside).
    #[inline]
    pub fn at_world(&self, p: [f64; 3]) -> f32 {
        let c = self.inv.apply(p);
        self.index([
            c[0].round() as i64,
            c[1].round() as i64,
            c[2].round() as i64,
        ])
        .map_or(0.0, |i| self.data[i])
    }

    /// The grid's corners in world mm.
    fn corners(&self) -> [[f64; 3]; 8] {
        let d = self.dims.0.map(|n| n as f64 - 0.5);
        let mut out = [[0.0; 3]; 8];
        for (k, o) in out.iter_mut().enumerate() {
            let v = [
                if k & 1 == 0 { -0.5 } else { d[0] },
                if k & 2 == 0 { -0.5 } else { d[1] },
                if k & 4 == 0 { -0.5 } else { d[2] },
            ];
            *o = self.affine.apply(v);
        }
        out
    }

    /// The smallest grid spacing, mm.
    fn step(&self) -> f64 {
        self.affine
            .spacing()
            .iter()
            .cloned()
            .fold(f64::INFINITY, f64::min)
    }
}

/// Grid points of sampling `dims` every `factor` voxels within `region`
/// (None: all of it).
pub fn detail_points(dims: [u32; 3], factor: u32, region: Option<([u32; 3], [u32; 3])>) -> u64 {
    let f = factor.max(1);
    (0..3)
        .map(|a| {
            let n = region.map_or(dims[a], |(lo, hi)| hi[a].min(dims[a]).saturating_sub(lo[a]));
            u64::from(n.max(1).div_ceil(f))
        })
        .product()
}

/// A 3×3×3 box average (separable; edges average what is there).
fn box3(data: &[f32], d: [u32; 3]) -> Vec<f32> {
    let (nx, ny, nz) = (d[0] as usize, d[1] as usize, d[2] as usize);
    let pass = |src: &[f32], stride: usize, n: usize| -> Vec<f32> {
        let mut out = vec![0f32; src.len()];
        out.par_iter_mut().enumerate().for_each(|(i, o)| {
            let k = (i / stride) % n;
            let (mut sum, mut cnt) = (src[i], 1.0);
            if k > 0 {
                sum += src[i - stride];
                cnt += 1.0;
            }
            if k + 1 < n {
                sum += src[i + stride];
                cnt += 1.0;
            }
            *o = sum / cnt;
        });
        out
    };
    let a = pass(data, 1, nx);
    let b = pass(&a, nx, ny);
    pass(&b, nx * ny, nz)
}

/// Whether most voxels on the grid's six faces lie above `level`: a
/// light background (a slide, a stain), not air.
fn light_faces(data: &[f32], d: [u32; 3], level: f32) -> bool {
    let (nx, ny, nz) = (d[0] as usize, d[1] as usize, d[2] as usize);
    if nx < 3 || ny < 3 {
        return false;
    }
    let (mut above, mut all) = (0usize, 0usize);
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                let face = x == 0 || y == 0 || x + 1 == nx || y + 1 == ny || (nz > 2 && (z == 0 || z + 1 == nz));
                if face {
                    all += 1;
                    above += usize::from(data[x + nx * (y + ny * z)] > level);
                }
            }
        }
    }
    all > 0 && above * 10 > all * 7
}

/// Otsu's level over a 256-bin histogram of the positive values, and the
/// 1st–99th percentile range.
fn levels(data: &[f32]) -> (f32, (f32, f32)) {
    let mut v: Vec<f32> = data.iter().copied().filter(|x| *x > 0.0).collect();
    if v.len() < 2 {
        return (0.5, (0.0, 1.0));
    }
    let k1 = v.len() / 100;
    let k99 = (v.len() * 99 / 100).min(v.len() - 1);
    let lo = *v.select_nth_unstable_by(k1, f32::total_cmp).1;
    let hi = *v.select_nth_unstable_by(k99, f32::total_cmp).1;
    let hi = if hi > lo { hi } else { lo + 1.0 };
    let mut hist = [0f64; 256];
    for &x in data {
        let b = (((x - lo) / (hi - lo)) * 255.0).clamp(0.0, 255.0) as usize;
        hist[b] += 1.0;
    }
    let total: f64 = hist.iter().sum();
    let sum: f64 = hist.iter().enumerate().map(|(i, h)| i as f64 * h).sum();
    let (mut w0, mut s0, mut best, mut at) = (0.0, 0.0, -1.0, 0usize);
    for (i, h) in hist.iter().enumerate() {
        w0 += h;
        s0 += i as f64 * h;
        let w1 = total - w0;
        if w0 == 0.0 || w1 == 0.0 {
            continue;
        }
        let (m0, m1) = (s0 / w0, (sum - s0) / w1);
        let between = w0 * w1 * (m0 - m1).powi(2);
        if between > best {
            best = between;
            at = i;
        }
    }
    (lo + (hi - lo) * (at as f32 + 0.5) / 255.0, (lo, hi))
}

/// The grid above a level, as labels (1 inside) for Surface Nets.
pub struct IsoMask<'a> {
    pub grid: &'a Grid,
    pub level: f32,
}

impl LabelSource for IsoMask<'_> {
    fn dims(&self) -> Dims {
        self.grid.dims
    }

    fn label(&self, v: Voxel) -> u16 {
        let i = self
            .grid
            .index([v[0] as i64, v[1] as i64, v[2] as i64])
            .map_or(0.0, |i| self.grid.smooth[i]);
        u16::from(i >= self.level)
    }
}

/// The iso-surface of `grid` at `level`.
pub fn iso_surface(grid: &Grid, level: f32) -> SurfaceMesher {
    let mut m = SurfaceMesher::new(grid.dims, grid.affine, LabelSet::NonZero);
    m.rebuild(&IsoMask { grid, level });
    m
}

/// Small islands left out of an iso-surface (board I3DStructures 02 A):
/// only how 3D draws, never the segmentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clean {
    Off,
    /// Islands of fewer voxels than this are not drawn.
    Min(u32),
    /// Only the largest piece.
    Largest,
}

impl Default for Clean {
    fn default() -> Clean {
        Clean::Min(200)
    }
}

impl Clean {
    pub fn word(self) -> &'static str {
        match self {
            Clean::Off => "OFF",
            Clean::Min(_) => "MIN",
            Clean::Largest => "LARGEST",
        }
    }

    /// A number for keys.
    pub fn key(self) -> u64 {
        match self {
            Clean::Off => 0,
            Clean::Min(n) => 1 | u64::from(n) << 2,
            Clean::Largest => 2,
        }
    }
}

/// The voxels of `grid` at or above `level`, without the islands `clean`
/// leaves out (6-connected pieces).
pub fn kept_mask(grid: &Grid, level: f32, clean: Clean) -> Vec<bool> {
    let above: Vec<bool> = grid.smooth.iter().map(|&x| x >= level).collect();
    if clean == Clean::Off {
        return above;
    }
    let d = grid.dims.0.map(|n| n as usize);
    let mut piece = vec![u32::MAX; above.len()];
    let mut sizes: Vec<u32> = Vec::new();
    let mut stack = Vec::new();
    for start in 0..above.len() {
        if !above[start] || piece[start] != u32::MAX {
            continue;
        }
        let id = sizes.len() as u32;
        let mut n = 0u32;
        piece[start] = id;
        stack.push(start);
        while let Some(i) = stack.pop() {
            n += 1;
            let (x, y, z) = (i % d[0], (i / d[0]) % d[1], i / (d[0] * d[1]));
            let mut visit = |j: usize| {
                if above[j] && piece[j] == u32::MAX {
                    piece[j] = id;
                    stack.push(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < d[0] {
                visit(i + 1);
            }
            if y > 0 {
                visit(i - d[0]);
            }
            if y + 1 < d[1] {
                visit(i + d[0]);
            }
            if z > 0 {
                visit(i - d[0] * d[1]);
            }
            if z + 1 < d[2] {
                visit(i + d[0] * d[1]);
            }
        }
        sizes.push(n);
    }
    let keep: Vec<bool> = match clean {
        Clean::Off => unreachable!(),
        Clean::Min(min) => sizes.iter().map(|&n| n >= min).collect(),
        Clean::Largest => {
            let big = sizes.iter().copied().max().unwrap_or(0);
            let first = sizes.iter().position(|&n| n == big);
            (0..sizes.len()).map(|i| Some(i) == first).collect()
        }
    };
    piece.iter().map(|&p| p != u32::MAX && keep[p as usize]).collect()
}

/// A kept mask as labels for Surface Nets.
struct MaskLabels<'a> {
    dims: Dims,
    mask: &'a [bool],
}

impl LabelSource for MaskLabels<'_> {
    fn dims(&self) -> Dims {
        self.dims
    }

    fn label(&self, v: Voxel) -> u16 {
        let d = self.dims.0;
        let i = v[0] as usize + d[0] as usize * (v[1] as usize + d[1] as usize * v[2] as usize);
        u16::from(self.mask.get(i).copied().unwrap_or(false))
    }
}

/// The iso-surface of `grid` at `level`, cleaned.
pub fn iso_surface_clean(grid: &Grid, level: f32, clean: Clean) -> SurfaceMesher {
    if clean == Clean::Off {
        return iso_surface(grid, level);
    }
    let mask = kept_mask(grid, level, clean);
    let mut m = SurfaceMesher::new(grid.dims, grid.affine, LabelSet::NonZero);
    m.rebuild(&MaskLabels { dims: grid.dims, mask: &mask });
    m
}

/// A layer resampled onto the grid: per voxel the supra-threshold colour
/// (rgb) and how strong (0 = below threshold, 255 = at the layer's top).
pub type LayerGrid = Vec<[u8; 4]>;

/// Resample with `value(world) -> Some((rgb, strength 0..1))` above threshold.
pub fn layer_grid(
    grid: &Grid,
    value: impl Fn([f64; 3]) -> Option<([u8; 3], f32)> + Sync,
) -> LayerGrid {
    let d = grid.dims.0.map(|n| n as usize);
    let mut out = vec![[0u8; 4]; d[0] * d[1] * d[2]];
    out.par_chunks_mut(d[0] * d[1])
        .enumerate()
        .for_each(|(z, plane)| {
            for y in 0..d[1] {
                for x in 0..d[0] {
                    let p = grid.affine.apply([x as f64, y as f64, z as f64]);
                    if let Some((rgb, s)) = value(p) {
                        plane[y * d[0] + x] = [
                            rgb[0],
                            rgb[1],
                            rgb[2],
                            (s.clamp(0.0, 1.0) * 254.0) as u8 + 1,
                        ];
                    }
                }
            }
        });
    out
}

/// What the cut takes away.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clip {
    pub cut: Cut,
    pub at: [f64; 3],
    /// Per axis, the side taken away (+1 or −1): the camera's side.
    pub away: [f64; 3],
    /// HALF: the axis normal to the main plane.
    pub axis: usize,
    /// PLANE: the knife's normal (unit, world), toward the side taken
    /// away.
    pub normal: [f64; 3],
    /// SPHERE: its radius (mm), and whether only its inside is kept.
    pub radius: f64,
    pub keep_inside: bool,
}

impl Clip {
    pub fn new(cut: Cut, at: [f64; 3], camera: &Camera, axis: usize) -> Clip {
        let (_, _, f) = camera.basis();
        // Toward the eye is −forward.
        let away = f.map(|x| if x > 0.0 { -1.0 } else { 1.0 });
        Clip {
            cut,
            at,
            away,
            axis: axis.min(2),
            normal: f.map(|x| -x),
            radius: 32.0,
            keep_inside: false,
        }
    }

    /// SPHERE's radius and side.
    pub fn with_sphere(mut self, radius: f64, keep_inside: bool) -> Clip {
        self.radius = radius;
        self.keep_inside = keep_inside;
        self
    }

    /// The PLANE knife's normal (toward the side taken away).
    pub fn with_normal(mut self, n: [f64; 3]) -> Clip {
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if l > 1e-12 {
            self.normal = n.map(|x| x / l);
        }
        self
    }

    #[inline]
    pub fn removed(&self, p: [f64; 3]) -> bool {
        let side = |a: usize| (p[a] - self.at[a]) * self.away[a] > 0.0;
        match self.cut {
            Cut::Off => false,
            Cut::Corner => side(0) && side(1) && side(2),
            Cut::Half => side(self.axis),
            Cut::Plane => {
                let n = self.normal;
                (0..3).map(|a| (p[a] - self.at[a]) * n[a]).sum::<f64>() > 0.0
            }
            Cut::Sphere => {
                let d2: f64 = (0..3).map(|a| (p[a] - self.at[a]).powi(2)).sum();
                (d2 < self.radius * self.radius) != self.keep_inside
            }
        }
    }

    /// The same cut for the renderers ([`vb_mesh::draw`]); None when
    /// nothing is taken away.
    pub fn cutaway(&self) -> Option<vb_mesh::Cutaway> {
        match self.cut {
            Cut::Off => None,
            Cut::Corner => Some(vb_mesh::Cutaway::Corner {
                at: self.at,
                away: self.away,
            }),
            Cut::Half => Some(vb_mesh::Cutaway::Half {
                at: self.at,
                away: self.away,
                axis: self.axis,
            }),
            Cut::Plane => Some(vb_mesh::Cutaway::Plane {
                at: self.at,
                normal: self.normal,
            }),
            Cut::Sphere => Some(vb_mesh::Cutaway::Sphere {
                at: self.at,
                radius: self.radius,
                keep_inside: self.keep_inside,
            }),
        }
    }

    fn faces(&self) -> &'static [usize] {
        match (self.cut, self.axis) {
            (Cut::Off | Cut::Plane | Cut::Sphere, _) => &[],
            (Cut::Corner, _) => &[0, 1, 2],
            (Cut::Half, 0) => &[0],
            (Cut::Half, 1) => &[1],
            (Cut::Half, _) => &[2],
        }
    }

    fn on_face(&self, axis: usize, p: [f64; 3]) -> bool {
        match self.cut {
            Cut::Corner => (0..3)
                .filter(|&b| b != axis)
                .all(|b| (p[b] - self.at[b]) * self.away[b] >= 0.0),
            Cut::Half | Cut::Plane | Cut::Sphere => true,
            Cut::Off => false,
        }
    }
}

/// Pixel → ray origin (on the plane through the camera target) and the
/// forward direction, for an orthographic camera.
fn ray_setup(camera: &Camera, w: u32, h: u32) -> impl Fn(u32, u32) -> [f64; 3] + Sync {
    let (r, u, _) = camera.basis();
    let s = w.min(h) as f64 / (2.0 * camera.radius.max(1e-6));
    let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
    let t = camera.target;
    move |x, y| {
        let dx = (x as f64 + 0.5 - cx) / s;
        let dy = (cy - (y as f64 + 0.5)) / s;
        [0, 1, 2].map(|a| t[a] + r[a] * dx + u[a] * dy)
    }
}

/// Paint the cut's faces over `frame`: where the ray meets a face nearer
/// than what is drawn, and `inside(p)`, the pixel takes `color(p)`.
pub fn paint_faces(
    frame: &mut Frame,
    camera: &Camera,
    clip: &Clip,
    inside: impl Fn([f64; 3]) -> bool + Sync,
    color: impl Fn([f64; 3]) -> [u8; 3] + Sync,
) {
    let faces = clip.faces();
    let plane = clip.cut == Cut::Plane;
    let sphere = clip.cut == Cut::Sphere;
    if faces.is_empty() && !plane && !sphere {
        return;
    }
    let (w, h) = (frame.width, frame.height);
    let origin = ray_setup(camera, w, h);
    let (_, _, f) = camera.basis();
    let Frame {
        rgba, depth, world, ..
    } = frame;
    rgba.par_chunks_mut(4 * w as usize)
        .zip(depth.par_chunks_mut(w as usize))
        .zip(world.par_chunks_mut(w as usize))
        .enumerate()
        .for_each(|(y, ((rgba, depth), world))| {
            for x in 0..w as usize {
                let o = origin(x as u32, y as u32);
                let mut best: Option<(f64, [f64; 3])> = None;
                if plane {
                    let n = clip.normal;
                    let fn_: f64 = (0..3).map(|k| f[k] * n[k]).sum();
                    if fn_.abs() > 1e-9 {
                        let t = (0..3).map(|k| (clip.at[k] - o[k]) * n[k]).sum::<f64>() / fn_;
                        let p = [0, 1, 2].map(|k| o[k] + f[k] * t);
                        if inside(p) {
                            best = Some((t, p));
                        }
                    }
                }
                if sphere {
                    // The ball's wall: the far side seen through the hole
                    // (keep outside), the near side (keep inside).
                    let oc = [0, 1, 2].map(|k| o[k] - clip.at[k]);
                    let b: f64 = (0..3).map(|k| oc[k] * f[k]).sum();
                    let c: f64 = (0..3).map(|k| oc[k] * oc[k]).sum::<f64>() - clip.radius * clip.radius;
                    let disc = b * b - c;
                    if disc >= 0.0 {
                        let t = if clip.keep_inside { -b - disc.sqrt() } else { -b + disc.sqrt() };
                        let p = [0, 1, 2].map(|k| o[k] + f[k] * t);
                        if inside(p) {
                            best = Some((t, p));
                        }
                    }
                }
                for &a in faces {
                    if f[a].abs() < 1e-9 {
                        continue;
                    }
                    let t = (clip.at[a] - o[a]) / f[a];
                    let p = [0, 1, 2].map(|k| o[k] + f[k] * t);
                    if clip.on_face(a, p) && best.is_none_or(|(bt, _)| t < bt) && inside(p) {
                        best = Some((t, p));
                    }
                }
                if let Some((t, p)) = best
                    && (t as f32) < depth[x]
                {
                    depth[x] = t as f32;
                    world[x] = p.map(|v| v as f32);
                    let c = color(p);
                    rgba[4 * x..4 * x + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
                }
            }
        });
}

/// GLASS's density ramp from a level: clear at half of it, full at one
/// and a half (the default when FROM / TO are not set).
pub fn glass_ramp(level: f32) -> (f32, f32) {
    (level * 0.5, level * 1.5)
}

/// GLASS's ramp (board I3DColorBy 04 B): clear below `from`, full above
/// `to`, coloured along `colors` between them (None: the window's grey).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ramp {
    pub from: f32,
    pub to: f32,
    pub colors: Option<[[u8; 3]; vb_mesh::gpu::RAMP_STOPS]>,
}

impl From<(f32, f32)> for Ramp {
    fn from((from, to): (f32, f32)) -> Self {
        Self { from, to, colors: None }
    }
}

impl Ramp {
    /// `map`'s colours, evenly from FROM to TO.
    pub fn with_map(self, map: Option<vb_render::OverlayMap>) -> Self {
        let n = vb_mesh::gpu::RAMP_STOPS;
        let colors = map.map(|m| std::array::from_fn(|k| m.color(true, k as f32 / (n - 1) as f32)));
        Self { colors, ..self }
    }

    /// The colour at `u` in 0..=1 (as the card's `ramp_at`).
    fn at(&self, u: f32) -> Option<[f32; 3]> {
        let c = self.colors.as_ref()?;
        let n = c.len();
        let f = u.clamp(0.0, 1.0) * (n - 1) as f32;
        let i = (f.floor() as usize).min(n - 2);
        let w = f - i as f32;
        Some([0, 1, 2].map(|k| (c[i][k] as f32 * (1.0 - w) + c[i + 1][k] as f32 * w).round()))
    }
}


/// MIP or GLASS of `grid` (window `lo..hi` for grey), with an optional
/// layer glowing in it, skipping what `clip` takes away.
#[allow(clippy::too_many_arguments)]
pub fn raymarch(
    grid: &Grid,
    layer: Option<&LayerGrid>,
    camera: &Camera,
    w: u32,
    h: u32,
    draw: Draw,
    window: (f32, f32),
    ramp: impl Into<Ramp>,
    clip: &Clip,
    background: [u8; 3],
) -> Frame {
    let ramp = ramp.into();
    // On the graphics card when there is one (board GPU3D 06 G4).
    if vb_mesh::on_gpu()
        && let Some(f) = raymarch_gpu(
            grid, layer, camera, w, h, draw, window, ramp, clip, background,
        )
    {
        return f;
    }
    raymarch_cpu(
        grid, layer, camera, w, h, draw, window, ramp, clip, background,
    )
}

/// [`raymarch`]'s depth range and steps: the grid's corners along the view.
fn march_span(grid: &Grid, camera: &Camera) -> (f64, f64, usize) {
    let (_, _, f) = camera.basis();
    let (mut t0, mut t1) = (f64::INFINITY, f64::NEG_INFINITY);
    for c in grid.corners() {
        let d: f64 = (0..3).map(|a| (c[a] - camera.target[a]) * f[a]).sum();
        t0 = t0.min(d);
        t1 = t1.max(d);
    }
    let step = grid.step() * 0.8;
    let n = (((t1 - t0) / step).ceil() as usize).min(4096);
    (t0, step, n)
}

/// [`raymarch`] on the graphics card (None: no card, or it failed).
#[allow(clippy::too_many_arguments)]
pub(crate) fn raymarch_gpu(
    grid: &Grid,
    layer: Option<&LayerGrid>,
    camera: &Camera,
    w: u32,
    h: u32,
    draw: Draw,
    window: (f32, f32),
    ramp: Ramp,
    clip: &Clip,
    background: [u8; 3],
) -> Option<Frame> {
    let gpu = vb_mesh::gpu::shared()?;
    let (t0, step, n) = march_span(grid, camera);
    let inv = grid.inv.0;
    let vol = vb_mesh::gpu::Volume {
        key: (grid.data.as_ptr() as u64) ^ ((grid.data.len() as u64) << 20),
        dims: grid.dims.0,
        inv: [inv[0], inv[1], inv[2]],
        data: &grid.data,
        layer: layer.map(|l| l.as_slice()),
        layer_key: layer.map_or(0, |l| (l.as_ptr() as u64) ^ ((l.len() as u64) << 20)),
    };
    let march = vb_mesh::gpu::March {
        glass: draw != Draw::Mip,
        window,
        ramp: (ramp.from, ramp.to),
        colors: ramp.colors,
        t0,
        step,
        steps: n as u32,
    };
    let cut = clip.cutaway();
    let r = gpu.lock().unwrap_or_else(|e| e.into_inner()).raymarch(
        &vol,
        camera,
        w,
        h,
        &march,
        cut.as_ref(),
        background,
    );
    match r {
        Ok(f) => Some(f),
        Err(e) => {
            eprintln!("voxelbase: MIP / GLASS on the graphics card failed: {e}");
            None
        }
    }
}

/// [`raymarch`] on the CPU (the reference).
#[allow(clippy::too_many_arguments)]
pub(crate) fn raymarch_cpu(
    grid: &Grid,
    layer: Option<&LayerGrid>,
    camera: &Camera,
    w: u32,
    h: u32,
    draw: Draw,
    window: (f32, f32),
    ramp: Ramp,
    clip: &Clip,
    background: [u8; 3],
) -> Frame {
    let (_, _, f) = camera.basis();
    let origin = ray_setup(camera, w, h);
    let (t0, step, n) = march_span(grid, camera);
    let span = (window.1 - window.0).max(1e-6);
    let grey = |v: f32| ((v - window.0) / span).clamp(0.0, 1.0);
    let (wu, hu) = (w as usize, h as usize);
    let mut rgba = vec![0u8; 4 * wu * hu];
    let mut depth = vec![f32::INFINITY; wu * hu];
    let mut world = vec![[0f32; 3]; wu * hu];
    let at = |p: [f64; 3]| -> (f32, [u8; 4]) {
        let c = grid.inv.apply(p);
        match grid.index([
            c[0].round() as i64,
            c[1].round() as i64,
            c[2].round() as i64,
        ]) {
            Some(i) => (grid.data[i], layer.map_or([0; 4], |l| l[i])),
            None => (0.0, [0; 4]),
        }
    };
    rgba.par_chunks_mut(4 * wu)
        .zip(depth.par_chunks_mut(wu))
        .zip(world.par_chunks_mut(wu))
        .enumerate()
        .for_each(|(y, ((rgba, depth), world))| {
            for x in 0..wu {
                let o = origin(x as u32, y as u32);
                let mut out = [
                    background[0] as f32,
                    background[1] as f32,
                    background[2] as f32,
                ];
                let mut hit: Option<(f64, [f64; 3])> = None;
                match draw {
                    Draw::Mip => {
                        let (mut best, mut glow, mut gs) = (f32::NEG_INFINITY, [0u8; 4], 0u8);
                        for k in 0..n {
                            let t = t0 + (k as f64 + 0.5) * step;
                            let p = [0, 1, 2].map(|a| o[a] + f[a] * t);
                            if clip.removed(p) {
                                continue;
                            }
                            let (v, l) = at(p);
                            if v > best {
                                best = v;
                                hit = Some((t, p));
                            }
                            if l[3] > gs {
                                gs = l[3];
                                glow = l;
                            }
                        }
                        if best > window.0 {
                            let g = grey(best) * 255.0;
                            out = [g; 3];
                        } else {
                            hit = None;
                        }
                        if gs > 0 {
                            let a = 0.45 + 0.4 * (gs as f32 / 255.0);
                            for c in 0..3 {
                                out[c] = out[c] * (1.0 - a) + glow[c] as f32 * a;
                            }
                        }
                    }
                    _ => {
                        // GLASS, front to back.
                        let (mut acc, mut alpha) = ([0f32; 3], 0f32);
                        let soft = ramp;
                        for k in 0..n {
                            let t = t0 + (k as f64 + 0.5) * step;
                            let p = [0, 1, 2].map(|a| o[a] + f[a] * t);
                            if clip.removed(p) {
                                continue;
                            }
                            let (v, l) = at(p);
                            let (c, a) = if l[3] > 0 {
                                ([l[0] as f32, l[1] as f32, l[2] as f32], 0.35)
                            } else {
                                let u = ((v - soft.from) / (soft.to - soft.from).max(1e-6)).clamp(0.0, 1.0);
                                (soft.at(u).unwrap_or([grey(v) * 255.0; 3]), u * 0.035)
                            };
                            if a <= 0.0 {
                                continue;
                            }
                            for j in 0..3 {
                                acc[j] += (1.0 - alpha) * a * c[j];
                            }
                            alpha += (1.0 - alpha) * a;
                            if hit.is_none() && alpha > 0.3 {
                                hit = Some((t, p));
                            }
                            if alpha > 0.97 {
                                break;
                            }
                        }
                        for j in 0..3 {
                            out[j] = acc[j] + (1.0 - alpha) * out[j];
                        }
                    }
                }
                rgba[4 * x..4 * x + 4].copy_from_slice(&[
                    out[0] as u8,
                    out[1] as u8,
                    out[2] as u8,
                    255,
                ]);
                if let Some((t, p)) = hit {
                    depth[x] = t as f32;
                    world[x] = p.map(|v| v as f32);
                }
            }
        });
    Frame {
        width: w,
        height: h,
        rgba,
        depth,
        world,
        label: vec![0; wu * hu],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vb_core::Volume;

    /// A bright ball of radius 10 voxels in a dark 40³ box (1 mm voxels).
    fn ball() -> Volume<f32> {
        let n = 40u32;
        let mut data = Vec::new();
        for z in 0..n {
            for y in 0..n {
                for x in 0..n {
                    let d = ((x as f32 - 20.0).powi(2)
                        + (y as f32 - 20.0).powi(2)
                        + (z as f32 - 20.0).powi(2))
                    .sqrt();
                    data.push(if d < 10.0 { 100.0 } else { 5.0 });
                }
            }
        }
        Volume {
            dims: Dims([n, n, n]),
            affine: Affine::IDENTITY,
            data,
        }
    }

    #[test]
    fn a_box_sampled_finely_lands_where_the_image_is() {
        // A shifted, scaled image: a grid point of the box sits on the
        // world position of the voxel it took its value from.
        let mut vol = ball();
        vol.affine = Affine::from_spacing([0.5; 3]);
        vol.affine.0[0][3] = -7.0;
        let lo = [12, 14, 16];
        let g = Grid::sample_detail(&vol, 1, Some((lo, [28, 26, 24])));
        assert_eq!(g.dims.0, [16, 12, 8]);
        let p = g.affine.apply([3.0, 2.0, 1.0]);
        let want = vol.affine.apply([15.0, 16.0, 17.0]);
        assert!((0..3).all(|a| (p[a] - want[a]).abs() < 1e-9), "{p:?} {want:?}");
        assert_eq!(g.data[3 + 16 * (2 + 12)], vol.data[15 + 40 * (16 + 40 * 17)]);
        // Every 4 voxels: a quarter the points along each axis.
        let c = Grid::sample_detail(&vol, 4, None);
        assert_eq!(c.dims.0, [10, 10, 10]);
        assert_eq!(detail_points([40; 3], 4, None), 1000);
        assert_eq!(detail_points([40; 3], 1, Some((lo, [28, 26, 24]))), 16 * 12 * 8);
        // A box takes the whole image's level and range.
        let b = g.with_stats_of(&c);
        assert_eq!((b.auto_level, b.range), (c.auto_level, c.range));
    }

    #[test]
    fn clean_leaves_out_small_islands() {
        // The ball plus a bright 2³ island far from it.
        let mut vol = ball();
        for (x, y, z) in (0..8).map(|k| (2 + (k & 1), 2 + (k >> 1 & 1), 2 + (k >> 2))) {
            vol.data[x + 40 * (y + 40 * z)] = 100.0;
        }
        let g = Grid::sample(&vol, 1 << 20);
        let l = 50.0;
        let raw = g.smooth.iter().filter(|&&x| x >= l).count();
        let off = kept_mask(&g, l, Clean::Off).iter().filter(|&&k| k).count();
        assert_eq!(raw, off);
        let min = kept_mask(&g, 20.0, Clean::Min(200));
        let all = kept_mask(&g, 20.0, Clean::Off);
        assert!(min.iter().filter(|&&k| k).count() < all.iter().filter(|&&k| k).count(), "the island goes");
        let largest = kept_mask(&g, 20.0, Clean::Largest);
        assert_eq!(largest, min);
        assert!(iso_surface_clean(&g, 20.0, Clean::Largest).chunks().count() > 0);
    }

    fn camera() -> Camera {
        Camera {
            target: [20.0, 20.0, 20.0],
            yaw: 0.7,
            pitch: 0.4,
            radius: 25.0,
        }
    }

    #[test]
    fn the_grid_keeps_within_its_budget_and_finds_the_head() {
        let v = ball();
        let g = Grid::sample(&v, 9000);
        assert!(g.data.len() <= 9000, "{}", g.data.len());
        assert!(
            g.auto_level > 5.0 && g.auto_level < 100.0,
            "{}",
            g.auto_level
        );
        // World positions still line up.
        assert_eq!(g.at_world([20.0, 20.0, 20.0]), 100.0);
        assert_eq!(g.at_world([1.0, 1.0, 1.0]), 5.0);
    }

    #[test]
    fn the_iso_surface_of_a_ball_is_closed_and_round() {
        let v = ball();
        let g = Grid::sample(&v, 1 << 20);
        let m = iso_surface(&g, g.auto_level);
        assert!(m.triangle_count() > 500);
        let f = vb_mesh::render(m.chunks(), &camera(), 100, 100, [0; 3], |_, _, _| [200; 3]);
        // A disc of radius ~10 mm in a 50 mm view: about π·20² px of 100².
        let cover = f.covered() as f64;
        assert!((900.0..1600.0).contains(&cover), "{cover}");
    }

    #[test]
    fn mip_shows_the_ball_and_glass_lets_a_layer_glow() {
        let v = ball();
        let g = Grid::sample(&v, 1 << 20);
        let clip = Clip::new(Cut::Off, [20.0; 3], &camera(), 2);
        let f = raymarch(
            &g,
            None,
            &camera(),
            100,
            100,
            Draw::Mip,
            (0.0, 100.0),
            glass_ramp(g.auto_level),
            &clip,
            [0; 3],
        );
        let centre = 4 * (50 * 100 + 50);
        assert_eq!(
            f.rgba[centre], 255,
            "the ball is the brightest along the ray"
        );
        assert!(f.depth[50 * 100 + 50].is_finite());
        let layer = layer_grid(&g, |p| {
            let d = (0..3).map(|a| (p[a] - 20.0).powi(2)).sum::<f64>().sqrt();
            (d < 3.0).then_some(([255, 0, 0], 1.0))
        });
        let f = raymarch(
            &g,
            Some(&layer),
            &camera(),
            100,
            100,
            Draw::Glass,
            (0.0, 100.0),
            glass_ramp(g.auto_level),
            &clip,
            [0; 3],
        );
        let px = &f.rgba[centre..centre + 3];
        assert!(px[0] > px[1] + 30, "red glows through the glass: {px:?}");
    }

    /// MIP and GLASS on the graphics card against the CPU (board GPU3D
    /// G4). Skipped without a card.
    #[test]
    fn mip_and_glass_on_the_graphics_card_match_the_cpu() {
        if vb_mesh::gpu::shared().is_none() {
            eprintln!("no graphics card: skipped");
            return;
        }
        let v = ball();
        let g = Grid::sample(&v, 1 << 20);
        let layer = layer_grid(&g, |p| {
            let d = (0..3).map(|a| (p[a] - 20.0).powi(2)).sum::<f64>().sqrt();
            (d < 3.0).then_some(([255, 0, 0], 1.0))
        });
        let cam = camera();
        let (w, h) = (120u32, 90u32);
        for cut in [Cut::Off, Cut::Corner, Cut::Plane] {
            let clip = Clip::new(cut, [21.0, 19.5, 20.0], &cam, 2).with_normal([0.4, -0.3, 0.87]);
            for draw in [Draw::Mip, Draw::Glass] {
                for lay in [None, Some(&layer)] {
                    // Coloured GLASS without the layer, grey with it.
                    let map = lay.is_none().then_some(vb_render::OverlayMap::Inferno);
                    let args = (draw, (0.0, 100.0), Ramp::from(glass_ramp(g.auto_level)).with_map(map));
                    let cpu =
                        raymarch_cpu(&g, lay, &cam, w, h, args.0, args.1, args.2, &clip, [5; 3]);
                    let t = std::time::Instant::now();
                    let gpu =
                        raymarch_gpu(&g, lay, &cam, w, h, args.0, args.1, args.2, &clip, [5; 3])
                            .expect("drawn on the card");
                    let ms = t.elapsed().as_secs_f64() * 1000.0;
                    let n = (w * h) as usize;
                    let off = (0..n)
                        .filter(|&i| {
                            (0..3).any(|k| {
                                (cpu.rgba[4 * i + k] as i32 - gpu.rgba[4 * i + k] as i32).abs() > 2
                            })
                        })
                        .count();
                    let z_off = (0..n)
                        .filter(|&i| {
                            let (a, b) = (cpu.depth[i], gpu.depth[i]);
                            a.is_finite() != b.is_finite()
                                || (a.is_finite() && (a - b).abs() > 0.05)
                        })
                        .count();
                    eprintln!(
                        "{cut:?} {draw:?} layer {}: {ms:.1} ms, colour off {off}, depth off {z_off}",
                        lay.is_some()
                    );
                    // Samples on a voxel boundary may round the other way.
                    assert!(
                        off <= n / 100 && z_off <= n / 100,
                        "{cut:?} {draw:?}: {off} / {z_off}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_corner_cut_takes_the_octant_facing_the_camera_and_shows_the_slices() {
        let cam = camera();
        let clip = Clip::new(Cut::Corner, [20.0; 3], &cam, 2);
        let (_, _, f) = cam.basis();
        let toward = [0, 1, 2].map(|a| 20.0 - f[a] * 5.0);
        let behind = [0, 1, 2].map(|a| 20.0 + f[a] * 5.0);
        assert!(clip.removed(toward));
        assert!(!clip.removed(behind));
        let v = ball();
        let g = Grid::sample(&v, 1 << 20);
        let m = iso_surface(&g, g.auto_level);
        let removed = |p: [f32; 3]| clip.removed(p.map(f64::from));
        let mut frame = vb_mesh::render_clipped(
            m.chunks(),
            &cam,
            100,
            100,
            [0; 3],
            |_, _, _| [200; 3],
            Some(&removed),
        );
        paint_faces(
            &mut frame,
            &cam,
            &clip,
            |p| g.at_world(p) >= g.auto_level,
            |_| [9, 99, 9],
        );
        // The middle of the view looks straight into the cut.
        let centre = 4 * (50 * 100 + 50);
        assert_eq!(&frame.rgba[centre..centre + 3], &[9, 99, 9]);
        let p = frame.pick(50, 50).unwrap();
        assert!(
            (0..3).any(|a| (p[a] - 20.0).abs() < 0.6),
            "on a face through the crosshair: {p:?}"
        );
    }

    #[test]
    fn half_takes_the_side_of_the_main_plane_toward_the_eye() {
        let cam = camera();
        let clip = Clip::new(Cut::Half, [20.0; 3], &cam, 2);
        let up = clip.away[2];
        assert!(clip.removed([20.0, 20.0, 20.0 + up]));
        assert!(!clip.removed([20.0, 20.0, 20.0 - up]));
    }
}

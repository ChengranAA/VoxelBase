//! The 3D view's own drawing (board Volume3D 01 A + C, 02 A): what it
//! draws (the segmentation, the image as SURFACE, MIP or GLASS), at which
//! level, and how the crosshair cuts it. The algorithms are in
//! [`crate::volume3d`]; this keeps their state on the [`Viewer`].

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use vb_core::IntensitySource;
use vb_mesh::{Camera, Frame, SurfaceMesher};
use vb_render::OverlayStyle;

use crate::viewer::Viewer;
use crate::volume3d::{Clean, Clip, Cut, Draw, Grid, LayerGrid};

/// At most this many LEVELs (board I3DStructures 01 A).
pub const MAX_LEVELS: usize = 4;

/// Greys of the levels after the first, outside in.
const LEVEL_GREYS: [[u8; 3]; 3] = [[150, 150, 146], [228, 226, 220], [255, 252, 244]];

/// What colours the image's surface (board I3DColorBy 03 A): a layer
/// lends its own colour map and threshold; below it the surface is grey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorBy {
    Gray,
    /// The segmentation's label colours where it has a label.
    Label,
    /// Layer `i` of LAYERS.
    Layer(usize),
}

impl ColorBy {
    fn key(self) -> u64 {
        match self {
            ColorBy::Gray => 1,
            ColorBy::Label => 2,
            ColorBy::Layer(i) => 3 + i as u64,
        }
    }
}

/// The grey of the `i`th LEVEL after the first.
pub fn level_grey(i: usize) -> [u8; 3] {
    LEVEL_GREYS[i.min(LEVEL_GREYS.len() - 1)]
}

/// A LEVEL after the first: its own iso-surface (board I3DStructures 01 A;
/// a row of IN 3D, I3DConflicts 22).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level3d {
    pub level: f32,
    pub opacity: f32,
    pub shown: bool,
    pub color: [u8; 3],
}

/// The image grid's budget (voxels): ~128³.
pub const GRID_VOXELS: usize = 2 << 20;

/// DETAIL (board Detail3D 01 A): by default the finest step within this
/// many grid points…
pub const DETAIL_AUTO: u64 = 32 << 20;
/// …and the finest that can be chosen at all (about 8 bytes a point).
pub const DETAIL_MAX: u64 = 192 << 20;
/// The steps stop at the first this coarse, five at most.
const DETAIL_COARSE: u64 = 2 << 20;
const DETAIL_STEPS: usize = 5;

/// One step of DETAIL: every `factor` voxels, `mm` apart.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetailStep {
    pub factor: u32,
    pub mm: f64,
    /// Grid points for the whole image.
    pub points: u64,
    /// Can be drawn now: the whole image fits, or the box of the kept
    /// part of a cut does (board Detail3D 02 A).
    pub usable: bool,
    /// Usable only because of the cut: the grid points of its box.
    pub cut_points: Option<u64>,
}

/// The DETAIL row: steps coarse to fine, the one drawn, and whether a new
/// one is being built.
#[derive(Debug, Clone, PartialEq)]
pub struct DetailRow {
    pub steps: Vec<DetailStep>,
    pub factor: u32,
    pub building: bool,
    /// The steps are the segmentation's (else the image's).
    pub seg: bool,
}

/// Grey of an iso-surface without a layer on it.
const ISO_GREY: [u8; 3] = [200, 200, 196];

/// (volume pointer, style) of the layer drawn in 3D.
type LayerKey = (usize, OverlayStyle);

/// Iso vertex colours (per chunk, per vertex) for (level, layer, colour
/// choice and the labels' undo depth).
type IsoColors = ((u32, Option<LayerKey>, u64), Vec<Vec<[u8; 3]>>);

pub struct Vol3d {
    /// None: the segmentation when there is one, else SURFACE.
    pub draw: Option<Draw>,
    pub cut: Cut,
    /// None: the grid's own level (Otsu).
    pub level: Option<f32>,
    /// The first level's opacity and whether it is drawn.
    pub first: (f32, bool),
    /// More levels, each its own surface.
    pub extra: Vec<Level3d>,
    /// Islands left out of the image's surfaces.
    pub clean: Clean,
    /// SPHERE: radius (mm) and whether only its inside is kept.
    pub sphere: (f64, bool),
    /// GLASS FROM / TO (None: about the level).
    pub glass: Option<(f32, f32)>,
    /// GLASS's colour ramp (None: grey, board I3DColorBy 04 B).
    pub glass_map: Option<vb_render::OverlayMap>,
    /// None: the layer shown (the current one, else the first).
    pub color_by: Option<ColorBy>,
    /// BY: only what lies in this label is drawn from the image (board
    /// I3DCutLook 05 B; the 2D "cut by" in 3D).
    pub by: Option<u16>,
    /// The grid within BY, for (grid, label, labels' undo depth).
    by_grid: Option<((usize, u16, usize), Arc<Grid>)>,
    /// The image grid and the image it was sampled from.
    grid: Option<(usize, Arc<Grid>)>,
    /// Tissue is the darker part (board WhiteBg 01 A); None: as the
    /// grid's faces say.
    pub dark: Option<bool>,
    /// The grid turned over, for the grid of that image.
    flip_grid: Option<(usize, Arc<Grid>)>,
    grid_job: Option<(usize, Receiver<Grid>)>,
    /// The iso-surface and its level.
    iso: Option<(u32, Arc<SurfaceMesher>)>,
    iso_job: Option<(u32, Receiver<SurfaceMesher>)>,
    /// The extra levels' surfaces, by (level bits, clean) key.
    extra_iso: Vec<(u64, Arc<SurfaceMesher>)>,
    extra_job: Option<(u64, Receiver<SurfaceMesher>)>,
    /// The clean the iso was built with.
    iso_clean: Clean,
    /// DETAIL chosen by hand: every this many voxels (None: automatic).
    pub detail: Option<u32>,
    /// Something else the 3D pane waits for (subjects loading).
    pub(crate) waiting: bool,
    /// Bumped whenever the grid or the iso-surface changes.
    pub(crate) generation: u64,
    /// The layer on the grid (GLASS, MIP).
    layer: RefCell<Option<(LayerKey, Arc<LayerGrid>)>>,
    /// Iso vertex colours for (level, layer).
    iso_colors: RefCell<Option<IsoColors>>,
}

impl Default for Vol3d {
    fn default() -> Vol3d {
        Vol3d {
            draw: None,
            cut: Cut::default(),
            level: None,
            first: (1.0, true),
            extra: Vec::new(),
            clean: Clean::default(),
            sphere: (32.0, false),
            glass: None,
            glass_map: None,
            color_by: None,
            by: None,
            by_grid: None,
            grid: None,
            dark: None,
            flip_grid: None,
            grid_job: None,
            detail: None,
            iso: None,
            iso_job: None,
            extra_iso: Vec::new(),
            extra_job: None,
            iso_clean: Clean::default(),
            waiting: false,
            generation: 0,
            layer: RefCell::new(None),
            iso_colors: RefCell::new(None),
        }
    }
}

fn extra_key(level: f32, clean: Clean) -> u64 {
    u64::from(level.to_bits()) ^ clean.key() << 32
}

impl Vol3d {
    pub fn grid(&self) -> Option<&Grid> {
        if self.by.is_some()
            && let Some((_, g)) = &self.by_grid
        {
            return Some(g);
        }
        self.base().map(|g| &**g)
    }

    /// Tissue is the darker part now: as set, else as the grid's faces
    /// say.
    pub fn dark_now(&self) -> bool {
        self.dark
            .unwrap_or_else(|| self.grid.as_ref().is_some_and(|(_, g)| g.light))
    }

    /// The image grid as drawn: turned over when tissue is dark.
    fn base(&self) -> Option<&Arc<Grid>> {
        let (k, g) = self.grid.as_ref()?;
        if self.dark_now() {
            return self.flip_grid.as_ref().filter(|(f, _)| f == k).map(|(_, g)| g);
        }
        Some(g)
    }

    /// Everything built from the grid's values, dropped: the direction
    /// changed.
    fn forget_values(&mut self) {
        self.by_grid = None;
        self.iso = None;
        self.iso_job = None;
        self.extra_iso.clear();
        self.extra_job = None;
        self.level = None;
        self.extra.clear();
        self.first = (1.0, true);
        self.glass = None;
        *self.iso_colors.borrow_mut() = None;
        self.generation += 1;
    }

    /// The grid the surfaces are built from (BY applied), shared.
    fn grid_arc(&self) -> Option<Arc<Grid>> {
        if self.by.is_some()
            && let Some((_, g)) = &self.by_grid
        {
            return Some(g.clone());
        }
        self.base().cloned()
    }

    /// A number standing for the grid in surface keys (a finer grid
    /// builds its surfaces again).
    fn grid_tag(&self) -> u32 {
        self.grid.as_ref().map_or(0, |(k, _)| (*k as u64 ^ (*k as u64 >> 32)) as u32)
    }

    /// What an extra LEVEL's key carries besides its level: BY and the
    /// grid.
    fn extra_tag(&self) -> u64 {
        u64::from(self.by_key()) << 50 ^ u64::from(self.grid_tag()) << 20
    }

    /// A number standing for BY in surface keys.
    fn by_key(&self) -> u32 {
        self.by.map_or(0, |l| u32::from(l) + 1)
    }

    pub fn building(&self) -> bool {
        self.grid_job.is_some() || self.iso_job.is_some() || self.extra_job.is_some() || self.waiting
    }
}

/// Every how many voxels an image of `dims` is sampled, and within which
/// box: `chosen` when it can be drawn (whole, or the box `region` gives);
/// else the finest that can. None: the finest within [`DETAIL_AUTO`].
fn detail_plan(
    dims: [u32; 3],
    chosen: Option<u32>,
    region: impl Fn(u32) -> Option<VoxelBox>,
) -> (u32, Option<VoxelBox>) {
    use crate::volume3d::detail_points;
    let finest = |cap: u64| {
        let mut f = 1u32;
        while detail_points(dims, f, None) > cap && f < 1 << 12 {
            f *= 2;
        }
        f
    };
    let Some(f) = chosen else {
        return (finest(DETAIL_AUTO), None);
    };
    if detail_points(dims, f, None) <= DETAIL_MAX {
        return (f, None);
    }
    if let Some(r) = region(f)
        && detail_points(dims, f, Some(r)) <= DETAIL_MAX
    {
        return (f, Some(r));
    }
    (finest(DETAIL_MAX).max(f), None)
}

/// A box of voxels, `lo..hi`.
type VoxelBox = ([u32; 3], [u32; 3]);

/// The grid's key: the image, its DETAIL and the box.
fn detail_key(image: usize, factor: u32, region: Option<VoxelBox>) -> usize {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (image, factor, region).hash(&mut h);
    h.finish() as usize
}

/// The image's grid: a 4D run's frames share one 3D (sampled once, not
/// on every frame).
fn image_key(image: &Arc<dyn IntensitySource>) -> usize {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    image.dims().0.hash(&mut h);
    for row in image.affine().0 {
        for x in row {
            x.to_bits().hash(&mut h);
        }
    }
    h.finish() as usize
}

impl Viewer {
    /// The 3D view is on and not drawn yet: its surfaces are being built,
    /// or no frame has come out (command-line answers wait for it).
    pub fn settling_3d(&self) -> bool {
        self.surface.shown
            && (self.surface.vol.building()
                || self.surface.last.borrow().is_none()
                // The image chosen as the source, its grid not begun yet.
                || (self.draw_3d() != Draw::Seg && !self.mesh_only && self.surface.vol.grid().is_none()))
    }

    /// What the 3D view draws now.
    pub fn draw_3d(&self) -> Draw {
        // Meshes alone: only they are there to draw.
        if self.mesh_only {
            return Draw::Seg;
        }
        // The image's own way when it is the source (board Source3D);
        // the surfaces of everything else otherwise.
        if self.sources_3d().has(crate::source3d::Source::Image) {
            self.surface.vol.draw.filter(|d| *d != Draw::Seg).unwrap_or(Draw::Surface)
        } else {
            Draw::Seg
        }
    }

    /// SEG draws the surfaces (the segmentation's when there is one);
    /// SURFACE, MIP and GLASS draw the image.
    pub fn set_draw_3d(&mut self, d: Draw) {
        use crate::source3d::Source;
        if d == Draw::Seg {
            let open = self.sources_open();
            let s = [Source::Seg, Source::Fs, Source::Mesh]
                .into_iter()
                .find(|s| open.has(*s))
                .unwrap_or(Source::Seg);
            self.pick_source_3d(s, false);
        } else {
            self.surface.vol.draw = Some(d);
            self.pick_source_3d(Source::Image, false);
        }
    }

    pub fn cut_3d(&self) -> Cut {
        self.surface.vol.cut
    }

    /// The image grid, once sampled.
    pub fn grid_3d(&self) -> Option<&Grid> {
        self.surface.vol.grid()
    }

    /// The SURFACE / GLASS level now.
    pub fn level_3d(&self) -> Option<f32> {
        let g = self.surface.vol.grid()?;
        Some(self.surface.vol.level.unwrap_or(g.auto_level))
    }

    /// Move the level by `steps` × 1/40 of the image's range; 0 goes back
    /// to the automatic level.
    pub fn nudge_level_3d(&mut self, steps: i32) {
        let Some(g) = self.surface.vol.grid() else {
            return;
        };
        if steps == 0 {
            self.surface.vol.level = None;
            return;
        }
        let step = ((g.range.1 - g.range.0) / 40.0).max(1e-6);
        // Turned over: up still means brighter in the image's own values.
        let steps = if g.flip.is_some() { -steps } else { steps };
        let now = self.surface.vol.level.unwrap_or(g.auto_level);
        let lo = g.range.0.min(g.auto_level);
        self.surface.vol.level = Some((now + step * steps as f32).clamp(lo, g.range.1.max(lo)));
    }

    /// Put the level at `frac` (0..1) of the image's range: a dot of the
    /// LEVEL strip.
    pub fn set_level_3d_frac(&mut self, frac: f32) {
        let Some(g) = self.surface.vol.grid() else {
            return;
        };
        let lo = g.range.0.min(g.auto_level);
        let l = g.range.0 + (g.range.1 - g.range.0) * frac.clamp(0.0, 1.0);
        self.surface.vol.level = Some(l.clamp(lo, g.range.1.max(lo)));
    }

    /// Tissue is the darker part (≤ before LEVEL, board WhiteBg 01 A).
    pub fn dark_3d(&self) -> bool {
        self.surface.vol.dark_now()
    }

    /// Turn the direction over: the levels go back to automatic.
    pub fn flip_3d(&mut self) {
        let v = &mut self.surface.vol;
        let now = v.dark_now();
        v.dark = Some(!now);
        v.forget_values();
    }

    /// The direction as remembered (None: as the image says).
    pub fn set_dark_3d(&mut self, dark: Option<bool>) {
        let v = &mut self.surface.vol;
        if v.dark != dark {
            v.dark = dark;
            v.forget_values();
        }
    }

    /// The level is the automatic one.
    pub fn level_3d_auto(&self) -> bool {
        self.surface.vol.level.is_none()
    }

    /// Every LEVEL: (value, opacity, drawn, colour), the first first.
    pub fn levels_3d(&self) -> Vec<Level3d> {
        let v = &self.surface.vol;
        let Some(first) = self.level_3d() else {
            return Vec::new();
        };
        std::iter::once(Level3d { level: first, opacity: v.first.0, shown: v.first.1, color: ISO_GREY })
            .chain(v.extra.iter().copied())
            .collect()
    }

    /// Add a LEVEL in the widest gap between the ones there are (board
    /// I3DStructures 01 A; at most four). The outer one of the first two
    /// goes to 30 %, as skin over brain.
    pub fn add_level_3d(&mut self) -> bool {
        let Some(g) = self.surface.vol.grid() else {
            return false;
        };
        let range = g.range;
        let mut at: Vec<f32> = self.levels_3d().iter().map(|l| l.level).collect();
        if at.len() >= MAX_LEVELS {
            return false;
        }
        at.push(range.0);
        at.push(range.1);
        at.sort_by(f32::total_cmp);
        let (lo, hi) = at
            .windows(2)
            .map(|w| (w[0], w[1]))
            .max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)))
            .unwrap_or(range);
        let level = (lo + hi) / 2.0;
        let first = self.level_3d().unwrap_or(level);
        let v = &mut self.surface.vol;
        let color = level_grey(v.extra.len());
        let mut opacity = 1.0;
        if v.extra.is_empty() {
            if first < level {
                v.first.0 = 0.3;
            } else {
                opacity = 0.3;
            }
        }
        v.extra.push(Level3d { level, opacity, shown: true, color });
        true
    }

    /// Take LEVEL `i` (≥ 1) away.
    pub fn remove_level_3d(&mut self, i: usize) {
        let v = &mut self.surface.vol;
        if i >= 1 && i <= v.extra.len() {
            v.extra.remove(i - 1);
            if v.extra.is_empty() {
                v.first = (1.0, true);
            }
        }
    }

    /// LEVEL `i` at `frac` of the image's range (0 is the first level).
    pub fn set_level_3d_at(&mut self, i: usize, frac: f32) {
        if i == 0 {
            return self.set_level_3d_frac(frac);
        }
        let Some(g) = self.surface.vol.grid() else {
            return;
        };
        let l = g.range.0 + (g.range.1 - g.range.0) * frac.clamp(0.0, 1.0);
        if let Some(x) = self.surface.vol.extra.get_mut(i - 1) {
            x.level = l;
        }
    }

    /// One more LEVEL at image value `v` (`voxelbase ctl 3d level add`).
    /// Returns its place (0-based), or None when no more fit.
    pub fn add_level_3d_value(&mut self, v: f32) -> Option<usize> {
        if !self.add_level_3d() {
            return None;
        }
        let i = self.levels_3d().len().checked_sub(1)?;
        let (lo, hi) = self.surface.vol.grid()?.range;
        let frac = if hi > lo { (v - lo) / (hi - lo) } else { 0.0 };
        self.set_level_3d_at(i, frac);
        Some(i)
    }

    /// LEVEL `i` in or out of 3D (its swatch, like a label's).
    pub fn toggle_level_3d(&mut self, i: usize) {
        let v = &mut self.surface.vol;
        if i == 0 {
            v.first.1 = !v.first.1;
        } else if let Some(x) = v.extra.get_mut(i - 1) {
            x.shown = !x.shown;
        }
    }

    /// LEVEL `i`'s opacity.
    pub fn set_level_opacity_3d(&mut self, i: usize, o: f32) {
        let o = o.clamp(0.0, 1.0);
        let v = &mut self.surface.vol;
        if i == 0 {
            v.first.0 = o;
        } else if let Some(x) = v.extra.get_mut(i - 1) {
            x.opacity = o;
        }
    }

    /// Back to one automatic LEVEL (⌘K "3D: levels back to automatic").
    pub fn levels_auto_3d(&mut self) {
        let v = &mut self.surface.vol;
        v.level = None;
        v.extra.clear();
        v.first = (1.0, true);
    }

    /// GLASS FROM / TO (board I3DColorBy 04 B): set, or the ramp about
    /// the level.
    pub fn glass_ramp_3d(&self) -> Option<(f32, f32)> {
        self.surface
            .vol
            .glass
            .or_else(|| self.level_3d().map(crate::volume3d::glass_ramp))
    }

    /// GLASS's colour ramp (None: the window's grey).
    pub fn glass_map_3d(&self) -> Option<vb_render::OverlayMap> {
        self.surface.vol.glass_map
    }

    /// GLASS in `map`'s colours, or grey (board I3DColorBy 04 B).
    pub fn set_glass_map_3d(&mut self, map: Option<vb_render::OverlayMap>) {
        self.surface.vol.glass_map = map;
    }

    /// Whether FROM / TO are the user's (not from the level).
    pub fn glass_set_3d(&self) -> bool {
        self.surface.vol.glass.is_some()
    }

    /// FROM (`to` false) or TO at `frac` of the image's range; FROM stays
    /// under TO. None goes back to the level's ramp.
    pub fn set_glass_3d(&mut self, to: bool, frac: Option<f32>) {
        let Some(frac) = frac else {
            self.surface.vol.glass = None;
            return;
        };
        let (Some(g), Some(now)) = (self.surface.vol.grid(), self.glass_ramp_3d()) else {
            return;
        };
        let v = g.range.0 + (g.range.1 - g.range.0) * frac.clamp(0.0, 1.0);
        let (mut a, mut b) = now;
        if to {
            b = v;
            a = a.min(b);
        } else {
            a = v;
            b = b.max(a);
        }
        self.surface.vol.glass = Some((a, b));
    }

    /// SPHERE's radius (mm) and whether it keeps its inside.
    pub fn sphere_3d(&self) -> (f64, bool) {
        self.surface.vol.sphere
    }

    /// The label 3D is drawn BY, if any.
    pub fn by_3d(&self) -> Option<u16> {
        self.surface.vol.by
    }

    /// SPHERE's radius, 2–120 mm.
    pub fn set_sphere_radius_3d(&mut self, mm: f64) {
        self.surface.vol.sphere.0 = mm.clamp(2.0, 120.0);
    }

    /// SPHERE keeps its inside (else its outside).
    pub fn set_sphere_inside_3d(&mut self, inside: bool) {
        self.surface.vol.sphere.1 = inside;
    }

    /// BY: draw only what lies in label `l` (None: all).
    pub fn set_by_3d(&mut self, l: Option<u16>) {
        let v = &mut self.surface.vol;
        v.by = l.filter(|&l| l != 0);
        v.by_grid = None;
        v.generation += 1;
    }

    pub fn clean_3d(&self) -> Clean {
        self.surface.vol.clean
    }

    pub fn set_clean_3d(&mut self, c: Clean) {
        self.surface.vol.clean = c;
    }

    /// The image's size in voxels and its coarsest spacing (mm).
    fn detail_dims(&self) -> ([u32; 3], f64) {
        let sp = self.image.affine().spacing();
        (self.image.dims().0, sp.iter().cloned().fold(0.0, f64::max))
    }

    /// The box (voxels) of what a cut keeps, sampled every `factor`
    /// voxels: SPHERE keeping its inside (board Detail3D 02 A). On a grid
    /// of 16 steps, so a small move of the crosshair keeps the box.
    fn detail_region_3d(&self, factor: u32) -> Option<VoxelBox> {
        let (radius, inside) = self.surface.vol.sphere;
        if self.surface.vol.cut != Cut::Sphere || !inside {
            return None;
        }
        let inv = self.image.affine().inverse()?;
        let (dims, _) = self.detail_dims();
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for c in 0..8 {
            let p = [0, 1, 2].map(|a| self.cursor[a] + if c >> a & 1 == 1 { radius } else { -radius });
            let v = inv.apply(p);
            for a in 0..3 {
                lo[a] = lo[a].min(v[a]);
                hi[a] = hi[a].max(v[a]);
            }
        }
        let q = f64::from(16 * factor.max(1));
        let lo = [0, 1, 2].map(|a| ((lo[a] / q).floor() * q).clamp(0.0, f64::from(dims[a])) as u32);
        let hi = [0, 1, 2].map(|a| ((hi[a] / q).ceil() * q).clamp(0.0, f64::from(dims[a])) as u32);
        (0..3).all(|a| hi[a] > lo[a]).then_some((lo, hi))
    }

    /// The image's DETAIL steps, coarse to fine.
    fn image_detail_steps(&self) -> Vec<DetailStep> {
        use crate::volume3d::detail_points;
        let (dims, mm) = self.detail_dims();
        let mut out = Vec::new();
        let mut f = 1u32;
        loop {
            let points = detail_points(dims, f, None);
            let cut_points = (points > DETAIL_MAX)
                .then(|| self.detail_region_3d(f).map(|r| detail_points(dims, f, Some(r))))
                .flatten()
                .filter(|&n| n <= DETAIL_MAX);
            out.push(DetailStep {
                factor: f,
                mm: mm * f64::from(f),
                points,
                usable: points <= DETAIL_MAX || cut_points.is_some(),
                cut_points,
            });
            if points <= DETAIL_COARSE || f >= 1 << 12 {
                break;
            }
            f *= 2;
        }
        out.truncate(DETAIL_STEPS);
        out.reverse();
        out
    }

    /// The image is sampled every this many voxels, and within this box
    /// (None: all of it): as chosen, when it can be drawn; else the finest
    /// that can.
    pub(crate) fn detail_plan_3d(&self) -> (u32, Option<VoxelBox>) {
        detail_plan(self.detail_dims().0, self.surface.vol.detail, |f| self.detail_region_3d(f))
    }

    /// The DETAIL row (None: one step only, nothing to choose): the
    /// image's when 3D draws the image, else the segmentation's.
    pub fn detail_row_3d(&self) -> Option<DetailRow> {
        let row = if self.draw_3d().from_image() {
            DetailRow {
                steps: self.image_detail_steps(),
                factor: self.detail_plan_3d().0,
                building: self.surface.vol.grid_job.is_some() || self.surface.vol.iso_job.is_some(),
                seg: false,
            }
        } else {
            let dims = self.seg.labels.dims().0;
            let points = crate::volume3d::detail_points(dims, 1, None);
            let mm = self.seg.labels.affine.spacing().iter().cloned().fold(0.0, f64::max);
            let step = |factor: u32| DetailStep {
                factor,
                mm: mm * f64::from(factor),
                points: crate::volume3d::detail_points(dims, factor, None),
                usable: true,
                cut_points: None,
            };
            let steps = if points > DETAIL_COARSE { vec![step(2), step(1)] } else { vec![step(1)] };
            DetailRow {
                steps,
                factor: if self.surface.full_detail() { 1 } else { 2 },
                building: self.surface.seg_building(),
                seg: true,
            }
        };
        (row.steps.len() > 1).then_some(row)
    }

    /// Choose DETAIL: every `factor` voxels (None: automatic).
    pub fn set_detail_3d(&mut self, factor: Option<u32>) {
        if self.draw_3d().from_image() {
            self.surface.vol.detail = factor.map(|f| f.max(1));
        } else {
            let large = crate::volume3d::detail_points(self.seg.labels.dims().0, 1, None)
                > crate::surface::LARGE_VOLUME;
            self.surface.set_full_detail(factor.map_or(!large, |f| f <= 1));
        }
    }

    /// The next finer DETAIL step, back to the coarsest after the finest
    /// that can be drawn (⌘K, W).
    pub fn cycle_detail_3d(&mut self) {
        let Some(row) = self.detail_row_3d() else {
            return;
        };
        let usable: Vec<u32> = row.steps.iter().filter(|s| s.usable).map(|s| s.factor).collect();
        let next = usable
            .iter()
            .position(|&f| f == row.factor)
            .and_then(|i| usable.get(i + 1))
            .or(usable.first())
            .copied();
        self.set_detail_3d(next);
    }

    /// Whether the image grid is needed: drawing from the image, or cut.
    fn needs_grid(&self) -> bool {
        self.draw_3d().from_image() || self.surface.vol.cut != Cut::Off
    }

    /// Start or collect the grid and the iso-surface (on workers).
    /// Returns whether something new arrived.
    pub(crate) fn update_volume3d(&mut self) -> bool {
        if !self.surface.shown || !self.needs_grid() {
            return false;
        }
        let mut changed = false;
        let (factor, region) = self.detail_plan_3d();
        let key = detail_key(image_key(&self.image), factor, region);
        let v = &mut self.surface.vol;
        if let Some((k, rx)) = &v.grid_job {
            match rx.try_recv() {
                Ok(g) => {
                    v.grid = Some((*k, Arc::new(g)));
                    v.grid_job = None;
                    v.generation += 1;
                    changed = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => v.grid_job = None,
            }
        }
        // Tissue dark: the grid turned over, once per image (board
        // WhiteBg 01 A).
        if let Some((k, g)) = &v.grid
            && *k == key
            && v.dark_now()
            && v.flip_grid.as_ref().is_none_or(|(f, _)| *f != key)
        {
            v.flip_grid = Some((key, Arc::new(g.flipped())));
            v.generation += 1;
            changed = true;
        }
        let fresh = v.grid.as_ref().is_some_and(|(k, _)| *k == key);
        // One grid at a time: the newest is started when it is done (the
        // surfaces of the last one stay meanwhile, board Detail3D 03 A).
        if !fresh && v.grid_job.is_none() {
            let image = self.image.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let g = Grid::sample_detail(&*image, factor, region);
                let g = match region {
                    Some(_) => g.with_stats_of(&Grid::sample(&*image, GRID_VOXELS)),
                    None => g,
                };
                let _ = tx.send(g);
            });
            v.grid_job = Some((key, rx));
        }
        // While a finer grid is sampled the last one is used.
        let fresh = fresh || (v.grid.is_some() && v.grid_job.is_some());
        let have = v.grid.as_ref().map_or(0, |(k, _)| *k);
        // BY: the grid within the label, rebuilt when the labels change.
        if fresh && let Some(by) = self.surface.vol.by {
            let key = (have, by, self.seg.undo_depth());
            if self.surface.vol.by_grid.as_ref().is_none_or(|(k, _)| *k != key) {
                let Some(base) = self.surface.vol.base().cloned() else {
                    return changed;
                };
                let labels = &self.seg.labels;
                let inv = self.image.affine().inverse();
                let dims = self.image.dims();
                let g = base.within(|p| {
                    inv.is_some_and(|inv| {
                        let v = inv.apply(p).map(|x| (x + 0.5).floor() as i64);
                        dims.contains(v) && labels.get(v.map(|x| x as u32)) == by
                    })
                });
                let v = &mut self.surface.vol;
                v.by_grid = Some((key, Arc::new(g)));
                v.generation += 1;
                changed = true;
            }
        }
        if self.draw_3d() != Draw::Surface || !fresh {
            return changed;
        }
        let level = self.level_3d().unwrap_or(0.0);
        let v = &mut self.surface.vol;
        if let Some((l, rx)) = &v.iso_job {
            match rx.try_recv() {
                Ok(m) => {
                    v.iso = Some((*l, Arc::new(m)));
                    v.iso_job = None;
                    v.generation += 1;
                    changed = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => v.iso_job = None,
            }
        }
        // The level's bits with the clean folded in (one key).
        let bits = level.to_bits()
            ^ (v.clean.key() as u32).rotate_left(7)
            ^ v.by_key().rotate_left(19)
            ^ v.grid_tag().rotate_left(3);
        let have = v.iso.as_ref().is_some_and(|(l, _)| *l == bits);
        // One job at a time; the newest level is started when it is done.
        if !have && v.iso_job.is_none() {
            let grid = v.grid_arc().unwrap();
            let clean = v.clean;
            v.iso_clean = clean;
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(crate::volume3d::iso_surface_clean(&grid, level, clean));
            });
            v.iso_job = Some((bits, rx));
        }
        // The other levels, one job at a time.
        if let Some((k, rx)) = &v.extra_job {
            match rx.try_recv() {
                Ok(m) => {
                    v.extra_iso.push((*k, Arc::new(m)));
                    v.extra_job = None;
                    v.generation += 1;
                    changed = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => v.extra_job = None,
            }
        }
        let clean = v.clean;
        let by = v.extra_tag();
        let wanted: Vec<u64> = v.extra.iter().map(|l| extra_key(l.level, clean) ^ by).collect();
        v.extra_iso.retain(|(k, _)| wanted.contains(k));
        if v.extra_job.is_none()
            && let Some(l) = v
                .extra
                .iter()
                .find(|l| !v.extra_iso.iter().any(|(k, _)| *k == extra_key(l.level, clean) ^ by))
        {
            let grid = v.grid_arc().unwrap();
            let level = l.level;
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(crate::volume3d::iso_surface_clean(&grid, level, clean));
            });
            v.extra_job = Some((extra_key(level, clean) ^ by, rx));
        }
        changed
    }

    /// Block until the grid and the iso-surface are ready (tests, gallery).
    pub fn wait_volume3d(&mut self) {
        for _ in 0..4 {
            self.update_volume3d();
            let v = &mut self.surface.vol;
            if let Some((k, rx)) = v.grid_job.take()
                && let Ok(g) = rx.recv()
            {
                v.grid = Some((k, Arc::new(g)));
                v.generation += 1;
            }
            self.update_volume3d();
            let v = &mut self.surface.vol;
            if let Some((l, rx)) = v.iso_job.take()
                && let Ok(m) = rx.recv()
            {
                v.iso = Some((l, Arc::new(m)));
                v.generation += 1;
            }
            while let Some((k, rx)) = self.surface.vol.extra_job.take() {
                if let Ok(m) = rx.recv() {
                    let v = &mut self.surface.vol;
                    v.extra_iso.push((k, Arc::new(m)));
                    v.generation += 1;
                }
                self.update_volume3d();
            }
            if !self.surface.vol.building() {
                self.update_volume3d();
                if !self.surface.vol.building() {
                    return;
                }
            }
        }
    }

    /// The layer drawn in 3D: the current one if shown, else the first shown.
    fn layer_3d(&self) -> Option<&crate::overlays::Layer> {
        let shown = |l: &&crate::overlays::Layer| l.visible && !l.missing && !l.held;
        self.overlays
            .get(self.current_overlay)
            .filter(shown)
            .or_else(|| self.overlays.iter().find(shown))
    }

    /// The layer that colours the image's surface.
    fn iso_layer(&self) -> Option<&crate::overlays::Layer> {
        match self.surface.vol.color_by {
            None => self.layer_3d(),
            Some(ColorBy::Layer(i)) => self
                .overlays
                .get(i)
                .filter(|l| !l.missing && !l.held),
            Some(_) => None,
        }
    }

    /// The image's surfaces drawn now (each LEVEL shown): mesh, grey,
    /// opacity — for export (board I3DOutIn 07).
    pub(crate) fn image_surfaces(&self) -> Vec<(Arc<SurfaceMesher>, [u8; 3], f32, f32)> {
        let v = &self.surface.vol;
        if self.draw_3d() != Draw::Surface {
            return Vec::new();
        }
        let mut out = Vec::new();
        if v.first.1
            && let (Some((_, iso)), Some(l)) = (&v.iso, self.level_3d())
        {
            out.push((iso.clone(), ISO_GREY, v.first.0, l));
        }
        let by = v.extra_tag();
        for l in v.extra.iter().filter(|l| l.shown) {
            if let Some((_, m)) = v.extra_iso.iter().find(|(k, _)| *k == extra_key(l.level, v.clean) ^ by) {
                out.push((m.clone(), l.color, l.opacity, l.level));
            }
        }
        out
    }

    /// What colours the image's surface now (None: the automatic choice).
    pub fn color_by_3d(&self) -> Option<ColorBy> {
        self.surface.vol.color_by
    }

    pub fn set_color_by_3d(&mut self, c: Option<ColorBy>) {
        self.surface.vol.color_by = c;
    }

    fn layer_key(&self) -> Option<LayerKey> {
        self.layer_3d()
            .map(|l| {
                let d = l.drawn();
                (d.key(), d.style)
            })
    }

    /// Supra-threshold colour and strength of the 3D layer at `p`.
    fn layer_hit(l: &crate::overlays::Layer, p: [f64; 3]) -> Option<([u8; 3], f32)> {
        let v = l.value_at(p)?;
        // A layer with one hanging under it shows where that one passes,
        // on its colours from 0 (board ThreshOn R1).
        let style = match l.cut_at(p) {
            Some((_, false)) => return None,
            Some((_, true)) => vb_render::OverlayStyle {
                threshold: 0.0,
                floor: Some(l.style.floor.unwrap_or(0.0)),
                ..l.style
            },
            // MIN: small clusters are not drawn in 3D either (ThreshMore R5).
            None if !l.kept_at(p) => return None,
            None => l.style,
        };
        let rgb = vb_render::supra_color(v, &style)?;
        let s = &style;
        let lo = s.floor.unwrap_or(s.threshold);
        let t = (v.abs() - lo) / (s.max - lo).max(1e-12);
        Some((rgb, t.clamp(0.0, 1.0)))
    }

    /// Something to key the 3D frame on.
    pub(crate) fn key_3d(&self) -> [u64; 6] {
        let v = &self.surface.vol;
        let lk = self.layer_key().map_or(0, |(p, s)| {
            p as u64
                ^ (s.threshold.to_bits() as u64) << 7
                ^ (s.max.to_bits() as u64) << 29
                ^ (s.opacity.to_bits() as u64) << 3
                ^ map_key(s.map) << 50
                ^ (s.reverse as u64) << 61
                ^ (s.bands as u64) << 40
                ^ (s.sign as u64) << 55
        });
        [
            self.draw_3d() as u64
                | (v.cut as u64) << 4
                | (self.show_labels as u64) << 8
                | (v.sphere.1 as u64) << 9
                | v.sphere.0.to_bits().rotate_left(13) & !0x3ff
                ^ u64::from(v.by_key()) << 20,
            self.levels_3d().iter().enumerate().fold(v.clean.key(), |h, (i, l)| {
                h.rotate_left(13)
                    ^ u64::from(l.level.to_bits())
                    ^ u64::from(l.opacity.to_bits()) << 17
                    ^ u64::from(l.shown) << (40 + i)
            }),
            v.generation ^ (self.seg.undo_depth() as u64) << 40,
            lk ^ v.glass.map_or(0, |(a, b)| u64::from(a.to_bits()) ^ u64::from(b.to_bits()) << 31)
                ^ v.glass_map.map_or(0, |m| {
                    use std::hash::{Hash, Hasher};
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    m.hash(&mut h);
                    h.finish() | 1
                })
                ^ v.color_by.map_or(0, ColorBy::key).rotate_left(33)
                ^ self.iso_layer().map_or(0, |l| l.drawn().key() as u64).rotate_left(21),
            self.window.0.to_bits() as u64 | (self.window.1.to_bits() as u64) << 32,
            image_key(&self.image) as u64,
        ]
    }

    /// The cut for this camera (None when off, or no grid yet).
    pub(crate) fn clip_3d(&self, camera: &Camera) -> Option<Clip> {
        let cut = self.surface.vol.cut;
        if cut == Cut::Off || self.surface.vol.grid().is_none() {
            return None;
        }
        // HALF: the axis plane that faces the camera most.
        let (_, _, f) = camera.basis();
        let axis = (0..3)
            .max_by(|&a, &b| f[a].abs().total_cmp(&f[b].abs()))
            .unwrap_or(2);
        let (radius, inside) = self.surface.vol.sphere;
        Some(
            Clip::new(cut, self.cursor, camera, axis)
                .with_normal(self.knife())
                .with_sphere(radius, inside),
        )
    }

    /// Draw the 3D frame for the drawing modes that come from the image,
    /// or (for the segmentation) only add the cut. `seg` renders the
    /// segmentation with an optional clip.
    pub(crate) fn render_3d(
        &self,
        camera: &Camera,
        w: u32,
        h: u32,
        background: [u8; 3],
        seg: impl FnOnce(Option<&vb_mesh::Cutaway>) -> Frame,
    ) -> Frame {
        let clip = self.clip_3d(camera);
        let cutaway = clip.and_then(|c| c.cutaway());
        let clip_fn = cutaway.as_ref();
        let v = &self.surface.vol;
        let draw = self.draw_3d();
        let empty = || Frame {
            width: w,
            height: h,
            rgba: background
                .iter()
                .copied()
                .chain([255])
                .cycle()
                .take(4 * (w * h) as usize)
                .collect(),
            depth: vec![f32::INFINITY; (w * h) as usize],
            world: vec![[0.0; 3]; (w * h) as usize],
            label: vec![0; (w * h) as usize],
        };
        let mut frame = match draw {
            Draw::Seg => seg(clip_fn),
            Draw::Surface => match &v.iso {
                Some((bits, iso)) => {
                    let lk = self.iso_layer().map(|l| {
                        let d = l.drawn();
                        (d.key(), d.style)
                    });
                    let by_label = v.color_by == Some(ColorBy::Label);
                    let ck = (
                        *bits,
                        lk,
                        v.color_by.map_or(0, ColorBy::key) ^ (self.seg.undo_depth() as u64) << (8 * u64::from(by_label)),
                    );
                    let mut cache = v.iso_colors.borrow_mut();
                    if cache.as_ref().is_none_or(|(k, _)| *k != ck) {
                        use rayon::prelude::*;
                        let layer = self.iso_layer();
                        // LABEL: the label under each vertex, a step in.
                        let labels = &self.seg.labels;
                        let palette = &self.palette;
                        let inv = self.image.affine().inverse();
                        let dims = self.image.dims();
                        let label_at = |p: [f64; 3]| -> Option<[u8; 3]> {
                            let v = inv?.apply(p).map(|x| (x + 0.5).floor() as i64);
                            if !dims.contains(v) {
                                return None;
                            }
                            let l = labels.get(v.map(|x| x as u32));
                            (l != 0).then(|| palette.get(l).0)
                        };
                        let chunks: Vec<&vb_mesh::Chunk> = iso.chunks().collect();
                        let cols = chunks
                            .par_iter()
                            .map(|ch| {
                                ch.positions
                                    .iter()
                                    .map(|p| {
                                        let p = p.map(|x| x as f64);
                                        if by_label {
                                            return label_at(p).unwrap_or(ISO_GREY);
                                        }
                                        layer
                                            .and_then(|l| Self::layer_hit(l, p))
                                            .map_or(ISO_GREY, |(c, _)| c)
                                    })
                                    .collect()
                            })
                            .collect();
                        *cache = Some((ck, cols));
                    }
                    let cols = &cache.as_ref().unwrap().1;
                    // Every level drawn: the first's chunks, then each
                    // other level's in turn, with its grey and opacity.
                    let first = v.first;
                    let n0 = if first.1 { cols.len() } else { 0 };
                    let clean = v.clean;
                    let by = v.extra_tag();
                    let mut spans: Vec<(usize, [u8; 3], f32)> = Vec::new();
                    let mut chunks: Vec<&vb_mesh::Chunk> = Vec::new();
                    if first.1 {
                        chunks.extend(iso.chunks());
                    }
                    for l in v.extra.iter().filter(|l| l.shown) {
                        if let Some((_, m)) = v.extra_iso.iter().find(|(k, _)| *k == extra_key(l.level, clean) ^ by) {
                            let before = chunks.len();
                            chunks.extend(m.chunks());
                            spans.push((chunks.len() - before, l.color, l.opacity));
                        }
                    }
                    let mut owner: Vec<(usize, [u8; 3], f32)> = Vec::with_capacity(chunks.len());
                    for k in 0..n0 {
                        owner.push((k, ISO_GREY, first.0));
                    }
                    for &(n, c, o) in &spans {
                        for _ in 0..n {
                            owner.push((usize::MAX, c, o));
                        }
                    }
                    let thin = owner.iter().any(|o| o.2 < 1.0);
                    let opacity = |k: usize, _: u16| owner.get(k).map_or(1.0, |o| o.2);
                    let mut look = self.mesh_look(camera, &opacity);
                    if thin {
                        look.opacity = Some(&opacity);
                    }
                    vb_mesh::draw(
                        chunks,
                        camera,
                        w,
                        h,
                        background,
                        |k: usize, _: &vb_mesh::Chunk, i: usize| match owner.get(k) {
                            Some(&(c, _, _)) if c != usize::MAX => cols[c][i],
                            Some(&(_, rgb, _)) => rgb,
                            None => ISO_GREY,
                        },
                        clip_fn,
                        look,
                    )
                }
                None => empty(),
            },
            Draw::Mip | Draw::Glass => match v.grid() {
                Some(g) => {
                    let layer = self.layer_3d().map(|l| {
                        let key = {
                            let d = l.drawn();
                            (d.key(), d.style)
                        };
                        let mut c = v.layer.borrow_mut();
                        if c.as_ref().is_none_or(|(k, _)| *k != key) {
                            let lg = crate::volume3d::layer_grid(g, |p| Self::layer_hit(l, p));
                            *c = Some((key, Arc::new(lg)));
                        }
                        c.as_ref().unwrap().1.clone()
                    });
                    let off = Clip::new(Cut::Off, self.cursor, camera, 2);
                    crate::volume3d::raymarch(
                        g,
                        layer.as_deref(),
                        camera,
                        w,
                        h,
                        draw,
                        // The window in the grid's own (turned) values.
                        g.flip.map_or(self.window, |c| (c - self.window.1, c - self.window.0)),
                        crate::volume3d::Ramp::from(
                            self.glass_ramp_3d()
                                .unwrap_or_else(|| crate::volume3d::glass_ramp(g.auto_level)),
                        )
                        .with_map(self.surface.vol.glass_map),
                        clip.as_ref().unwrap_or(&off),
                        background,
                    )
                }
                None => empty(),
            },
        };
        if let (Some(clip), Some(g)) = (clip, v.grid()) {
            let level = self.level_3d().unwrap_or(g.auto_level);
            let layer = self.layer_3d();
            let span = (self.window.1 - self.window.0).max(1e-6);
            let window = self.window;
            // Only what is Sync goes to the painting threads.
            let image = &*self.image;
            let inv = image.affine().inverse();
            let dims = image.dims();
            let voxel = move |p: [f64; 3]| {
                let v = inv?.apply(p).map(|x| (x + 0.5).floor() as i64);
                dims.contains(v).then(|| v.map(|x| x as u32))
            };
            let labels = &self.seg.labels;
            let palette = &self.palette;
            let show_labels = self.show_labels;
            let hidden: Vec<u16> = self
                .surface
                .hidden()
                .iter()
                .chain(self.surface.hidden_3d())
                .copied()
                .collect();
            crate::volume3d::paint_faces(
                &mut frame,
                camera,
                &clip,
                |p| g.at_world(p) >= level * 0.5 || voxel(p).is_some_and(|vx| labels.get(vx) != 0),
                |p| {
                    let vx = voxel(p);
                    let grey = vx.map_or(0.0, |vx| image.value(vx));
                    let gv = ((grey - window.0) / span).clamp(0.0, 1.0) * 255.0;
                    let mut c = [gv; 3];
                    if show_labels && let Some(vx) = vx {
                        let l = labels.get(vx);
                        if l != 0 && !hidden.contains(&l) {
                            let (rgb, _) = palette.get(l);
                            for k in 0..3 {
                                c[k] = c[k] * 0.45 + rgb[k] as f32 * 0.55;
                            }
                        }
                    }
                    if let Some(l) = layer
                        && let Some((rgb, _)) = Self::layer_hit(l, p)
                    {
                        let a = l.style.opacity.clamp(0.0, 1.0);
                        for k in 0..3 {
                            c[k] = c[k] * (1.0 - a) + rgb[k] as f32 * a;
                        }
                    }
                    c.map(|x| x as u8)
                },
            );
        }
        frame
    }
}

/// A colour map as a number for a frame key.
fn map_key(m: vb_render::OverlayMap) -> u64 {
    match m {
        vb_render::OverlayMap::Custom(i) => 100 + i as u64,
        m => vb_render::OverlayMap::BUILT_IN.iter().position(|&b| b == m).unwrap_or(0) as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::ColorBy;
    use crate::layout::Layout;
    use crate::volume3d::{Cut, Draw};

    #[test]
    fn detail_is_in_millimetres_and_a_finer_step_rebuilds_the_surface() {
        let mut v = crate::viewer::tests::viewer();
        v.replace_labels(None).unwrap();
        v.update_surface();
        v.wait_volume3d();
        // The phantom (96×96×80) fits within 2 million points: one step,
        // nothing to choose, every voxel.
        assert!(v.detail_row_3d().is_none());
        assert_eq!(v.detail_plan_3d(), (1, None));
        let tris = |v: &crate::viewer::Viewer| v.image_surfaces().iter().map(|s| s.0.triangle_count()).sum::<usize>();
        let fine = tris(&v);
        // Every 4 voxels by hand: the surface is built again, coarser.
        v.set_detail_3d(Some(4));
        v.wait_volume3d();
        assert_eq!(v.detail_plan_3d(), (4, None));
        let coarse = tris(&v);
        assert!(coarse * 4 < fine && coarse > 0, "{coarse} vs {fine}");
        // The choice is remembered with the file.
        assert_eq!(v.memory_3d().and_then(|m| m.detail), Some(4));
        // Steps of a big image: coarse to fine, in millimetres.
        let steps = v.image_detail_steps();
        assert_eq!(steps.last().map(|s| s.factor), Some(1));
        assert!(steps.windows(2).all(|w| w[0].mm > w[1].mm));
    }

    #[test]
    fn a_large_image_is_drawn_coarser_whole_and_finest_inside_a_sphere() {
        // A 0.1 mm whole-brain template.
        let dims = [1970, 2330, 1890];
        let none = |_| None;
        // By default every 8 voxels (0.8 mm, ~17 million points).
        assert_eq!(super::detail_plan(dims, None, none), (8, None));
        // Every 4 can be chosen for the whole image; every voxel cannot…
        assert_eq!(super::detail_plan(dims, Some(4), none), (4, None));
        assert_eq!(super::detail_plan(dims, Some(1), none), (4, None));
        // …except within the box of a kept sphere.
        let r = ([900, 1000, 900], [1100, 1200, 1100]);
        assert_eq!(super::detail_plan(dims, Some(1), |_| Some(r)), (1, Some(r)));
        // A box too big for it: the finest the whole image allows.
        let big = ([0, 0, 0], [1970, 2330, 1000]);
        assert_eq!(super::detail_plan(dims, Some(1), |_| Some(big)), (4, None));
    }

    #[test]
    fn a_kept_sphere_makes_a_step_possible_only_inside_it() {
        let mut v = crate::viewer::tests::viewer();
        v.replace_labels(None).unwrap();
        v.update_surface();
        v.set_cut_3d(Cut::Sphere);
        v.set_sphere_inside_3d(true);
        v.set_sphere_radius_3d(5.0);
        let r = v.detail_region_3d(1).expect("a box around the sphere");
        let dims = v.image.dims().0;
        assert!((0..3).all(|a| r.0[a] < r.1[a] && r.1[a] <= dims[a]));
        let inv = v.image.affine().inverse().unwrap();
        let c = inv.apply(v.cursor);
        assert!((0..3).all(|a| f64::from(r.0[a]) <= c[a] && c[a] <= f64::from(r.1[a])), "{r:?} {c:?}");
        v.set_sphere_inside_3d(false);
        assert!(v.detail_region_3d(1).is_none(), "keeping the outside keeps nearly all");
    }

    #[test]
    fn without_a_segmentation_3d_draws_the_image_and_cuts_it() {
        let mut v = crate::viewer::tests::viewer();
        v.replace_labels(None).unwrap();
        v.update_surface();
        assert_eq!(v.draw_3d(), Draw::Surface, "no segmentation: SURFACE");
        v.wait_volume3d();
        let l = Layout::new(1200, 900);
        let lit = |img: &vb_render::Image| {
            img.rgba
                .chunks(4)
                .filter(|p| p[..3] != crate::surface::SURFACE_BACKGROUND)
                .count()
        };
        let surface = v.surface_image(l.surface).unwrap();
        assert!(lit(&surface) > (surface.width * surface.height / 10) as usize);
        for d in [Draw::Mip, Draw::Glass] {
            v.set_draw_3d(d);
            v.wait_volume3d();
            let img = v.surface_image(l.surface).unwrap();
            assert!(lit(&img) > (img.width * img.height / 10) as usize, "{d:?}");
        }
        // The corner cut opens the head: the frame changes and the faces
        // are painted from the image.
        v.set_draw_3d(Draw::Surface);
        let whole = v.surface_image(l.surface).unwrap();
        v.set_cut_3d(Cut::Corner);
        v.wait_volume3d();
        let cut = v.surface_image(l.surface).unwrap();
        assert_ne!(whole.rgba, cut.rgba);
        // The level moves and comes back. Up is brighter in the image's
        // own values, also when the grid is turned over (board WhiteBg:
        // the phantom's faces are light, so it is).
        let shown = |v: &crate::Viewer| v.grid_3d().unwrap().shown(v.level_3d().unwrap());
        assert!(v.grid_3d().unwrap().flip.is_some(), "a light phantom is turned over");
        let auto = v.level_3d().unwrap();
        let auto_shown = shown(&v);
        v.nudge_level_3d(3);
        assert!(shown(&v) > auto_shown && !v.level_3d_auto());
        v.nudge_level_3d(0);
        assert_eq!(v.level_3d(), Some(auto));
    }

    #[test]
    fn a_sphere_cut_and_by_a_label_change_the_picture() {
        let mut v = crate::viewer::tests::viewer();
        v.update_surface();
        v.set_draw_3d(Draw::Surface);
        v.wait_volume3d();
        assert_eq!(v.draw_3d(), Draw::Surface);
        let l = Layout::new(800, 600);
        let whole = v.surface_image(l.surface).unwrap();
        v.set_cut_3d(Cut::Sphere);
        // Big enough to break through the head.
        v.set_sphere_radius_3d(40.0);
        v.wait_volume3d();
        let out = v.surface_image(l.surface).unwrap();
        assert_ne!(whole.rgba, out.rgba, "the ball is taken out");
        v.set_sphere_inside_3d(true);
        let inside = v.surface_image(l.surface).unwrap();
        assert_ne!(out.rgba, inside.rgba, "only the ball kept");
        let clip = crate::volume3d::Clip::new(Cut::Sphere, [0.0; 3], &v.surface.camera, 2).with_sphere(5.0, false);
        assert!(clip.removed([1.0, 1.0, 1.0]) && !clip.removed([9.0, 0.0, 0.0]));
        // BY: the image only inside a label.
        v.set_cut_3d(Cut::Off);
        let label = (1..200u16).find(|&k| v.label_name(k) != format!("{k}") || k == 1).unwrap_or(1);
        v.set_by_3d(Some(label));
        v.wait_volume3d();
        let by = v.surface_image(l.surface).unwrap();
        assert_ne!(whole.rgba, by.rgba);
        v.set_by_3d(None);
        assert_eq!(v.by_3d(), None);
    }

    #[test]
    fn glass_from_to_and_surface_colour_change_the_picture() {
        let mut v = crate::viewer::tests::viewer();
        v.update_surface();
        v.set_draw_3d(Draw::Glass);
        v.wait_volume3d();
        let l = Layout::new(640, 480);
        let auto = v.surface_image(l.surface).unwrap();
        v.set_glass_3d(false, Some(0.8));
        let (a, b) = v.glass_ramp_3d().unwrap();
        assert!(a <= b && v.glass_set_3d());
        let thin = v.surface_image(l.surface).unwrap();
        assert_ne!(auto.rgba, thin.rgba, "FROM high: less of the head shows");
        v.set_glass_3d(false, None);
        assert!(!v.glass_set_3d());
        // GLASS along a colour map.
        v.set_glass_map_3d(Some(vb_render::OverlayMap::Inferno));
        let warm = v.surface_image(l.surface).unwrap();
        let tinted = warm.rgba.chunks(4).any(|p| p[0] as i32 - p[2] as i32 > 20);
        assert!(tinted, "INFERNO tints the glass");
        v.set_glass_map_3d(None);
        // SURFACE by the labels' colours, then grey.
        v.set_draw_3d(Draw::Surface);
        v.wait_volume3d();
        v.set_color_by_3d(Some(ColorBy::Gray));
        let grey = v.surface_image(l.surface).unwrap();
        v.set_color_by_3d(Some(ColorBy::Label));
        v.set_cut_3d(Cut::Corner);
        v.wait_volume3d();
        let labelled = v.surface_image(l.surface).unwrap();
        assert_ne!(grey.rgba, labelled.rgba);
    }

    #[test]
    fn more_levels_draw_more_surfaces() {
        let mut v = crate::viewer::tests::viewer();
        v.replace_labels(None).unwrap();
        v.update_surface();
        v.wait_volume3d();
        let l = Layout::new(800, 600);
        let one = v.surface_image(l.surface).unwrap();
        assert!(v.add_level_3d());
        v.wait_volume3d();
        let levels = v.levels_3d();
        assert_eq!(levels.len(), 2);
        assert!(levels.iter().any(|l| l.opacity < 1.0), "the outer one is see-through");
        let two = v.surface_image(l.surface).unwrap();
        assert_ne!(one.rgba, two.rgba);
        for _ in 0..5 {
            v.add_level_3d();
        }
        assert_eq!(v.levels_3d().len(), crate::view3d::MAX_LEVELS);
        v.remove_level_3d(1);
        assert_eq!(v.levels_3d().len(), crate::view3d::MAX_LEVELS - 1);
        v.levels_auto_3d();
        assert_eq!(v.levels_3d().len(), 1);
    }
}


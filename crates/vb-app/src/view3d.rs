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
use crate::volume3d::{Clip, Cut, Draw, Grid, LayerGrid};

/// The image grid's budget (voxels): ~128³.
pub const GRID_VOXELS: usize = 2 << 20;

/// Grey of an iso-surface without a layer on it.
const ISO_GREY: [u8; 3] = [200, 200, 196];

/// (volume pointer, style) of the layer drawn in 3D.
type LayerKey = (usize, OverlayStyle);

/// Iso vertex colours (per chunk, per vertex) for (level, layer).
type IsoColors = ((u32, Option<LayerKey>), Vec<Vec<[u8; 3]>>);

#[derive(Default)]
pub struct Vol3d {
    /// None: the segmentation when there is one, else SURFACE.
    pub draw: Option<Draw>,
    pub cut: Cut,
    /// None: the grid's own level (Otsu).
    pub level: Option<f32>,
    /// The image grid and the image it was sampled from.
    grid: Option<(usize, Arc<Grid>)>,
    grid_job: Option<(usize, Receiver<Grid>)>,
    /// The iso-surface and its level.
    iso: Option<(u32, Arc<SurfaceMesher>)>,
    iso_job: Option<(u32, Receiver<SurfaceMesher>)>,
    /// Something else the 3D pane waits for (subjects loading).
    pub(crate) waiting: bool,
    /// Bumped whenever the grid or the iso-surface changes.
    pub(crate) generation: u64,
    /// The layer on the grid (GLASS, MIP).
    layer: RefCell<Option<(LayerKey, Arc<LayerGrid>)>>,
    /// Iso vertex colours for (level, layer).
    iso_colors: RefCell<Option<IsoColors>>,
}

impl Vol3d {
    pub fn grid(&self) -> Option<&Grid> {
        self.grid.as_ref().map(|(_, g)| &**g)
    }

    pub fn building(&self) -> bool {
        self.grid_job.is_some() || self.iso_job.is_some() || self.waiting
    }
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

    /// The level is the automatic one.
    pub fn level_3d_auto(&self) -> bool {
        self.surface.vol.level.is_none()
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
        let key = image_key(&self.image);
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
        let fresh = v.grid.as_ref().is_some_and(|(k, _)| *k == key);
        let running = v.grid_job.as_ref().is_some_and(|(k, _)| *k == key);
        if !fresh && !running {
            let image = self.image.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(Grid::sample(&*image, GRID_VOXELS));
            });
            v.grid_job = Some((key, rx));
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
        let bits = level.to_bits();
        let have = v.iso.as_ref().is_some_and(|(l, _)| *l == bits);
        // One job at a time; the newest level is started when it is done.
        if !have && v.iso_job.is_none() {
            let grid = v.grid.as_ref().unwrap().1.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(crate::volume3d::iso_surface(&grid, level));
            });
            v.iso_job = Some((bits, rx));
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
            self.draw_3d() as u64 | (v.cut as u64) << 4 | (self.show_labels as u64) << 8,
            self.level_3d().map_or(0, |l| l.to_bits() as u64),
            v.generation,
            lk,
            self.window.0.to_bits() as u64 | (self.window.1.to_bits() as u64) << 32,
            image_key(&self.image) as u64,
        ]
    }

    /// The cut for this camera (None when off, or no grid yet).
    fn clip_3d(&self, camera: &Camera) -> Option<Clip> {
        let cut = self.surface.vol.cut;
        if cut == Cut::Off || self.surface.vol.grid().is_none() {
            return None;
        }
        // HALF: the axis plane that faces the camera most.
        let (_, _, f) = camera.basis();
        let axis = (0..3)
            .max_by(|&a, &b| f[a].abs().total_cmp(&f[b].abs()))
            .unwrap_or(2);
        Some(Clip::new(cut, self.cursor, camera, axis).with_normal(self.knife()))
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
                    let lk = self.layer_key();
                    let ck = (*bits, lk);
                    let mut cache = v.iso_colors.borrow_mut();
                    if cache.as_ref().is_none_or(|(k, _)| *k != ck) {
                        use rayon::prelude::*;
                        let layer = self.layer_3d();
                        let chunks: Vec<&vb_mesh::Chunk> = iso.chunks().collect();
                        let cols = chunks
                            .par_iter()
                            .map(|ch| {
                                ch.positions
                                    .iter()
                                    .map(|p| {
                                        layer
                                            .and_then(|l| Self::layer_hit(l, p.map(|x| x as f64)))
                                            .map_or(ISO_GREY, |(c, _)| c)
                                    })
                                    .collect()
                            })
                            .collect();
                        *cache = Some((ck, cols));
                    }
                    let cols = &cache.as_ref().unwrap().1;
                    let solid = |_: usize, _: u16| 1.0;
                    vb_mesh::draw(
                        iso.chunks(),
                        camera,
                        w,
                        h,
                        background,
                        |k: usize, _: &vb_mesh::Chunk, i: usize| cols[k][i],
                        clip_fn,
                        self.mesh_look(camera, &solid),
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
                        self.window,
                        self.level_3d().unwrap_or(g.auto_level),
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
    use crate::layout::Layout;
    use crate::volume3d::{Cut, Draw};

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
        // The level moves and comes back.
        let auto = v.level_3d().unwrap();
        v.nudge_level_3d(3);
        assert!(v.level_3d().unwrap() > auto && !v.level_3d_auto());
        v.nudge_level_3d(0);
        assert_eq!(v.level_3d(), Some(auto));
    }
}


//! Navigation, input dispatch and frame composition.

use std::collections::{BTreeMap, BTreeSet};

use std::sync::Arc;

use vb_core::{BrickCoord, IntensitySource, LabelSource, Volume, Voxel};
use vb_render::{Colormap, Image, Plane, View};
use vb_seg::{LabelVolume, Replica, StrokeOp};

use crate::edit::{EditSettings, Overlay, Stroke, Tool};
use crate::layout::{BACKGROUND, Layout, Rect};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use vb_layers::{LayerField, LayerParams, Method};

/// Mouse buttons the viewer distinguishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    /// Paints with the active tool (moves the crosshair in Navigate).
    Primary,
    /// Always moves the crosshair.
    Secondary,
}

pub(crate) fn add(a: [f64; 3], b: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] + s * b[0], a[1] + s * b[1], a[2] + s * b[2]]
}

pub(crate) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

const BRUSH_RING: [u8; 3] = [120, 220, 255];

/// Another person in the session.
#[derive(Debug, Clone, PartialEq)]
pub struct Peer {
    pub name: String,
    /// Their crosshair, world mm.
    pub cursor: Option<[f64; 3]>,
}

/// Distinct colours for collaborators' cursors.
const PEER_COLORS: [[u8; 3]; 8] = [
    [61, 214, 140],
    [76, 154, 255],
    [255, 138, 61],
    [192, 140, 255],
    [255, 210, 77],
    [0, 200, 200],
    [230, 120, 230],
    [255, 99, 132],
];

pub fn peer_color(author: u32) -> [u8; 3] {
    PEER_COLORS[author as usize % PEER_COLORS.len()]
}

/// Everything that determines the picture and what input does.
pub struct Viewer {
    pub image: Arc<dyn IntensitySource>,
    /// The local replica of the (possibly shared) segmentation.
    pub seg: Replica,
    /// Crosshair position, world mm.
    pub cursor: [f64; 3],
    /// Point the panes are centred on (in-plane), world mm.
    pub pan: [f64; 3],
    /// 1 = whole volume fits the pane.
    pub zoom: f64,
    pub window: (f32, f32),
    pub colormap: Colormap,
    pub label_opacity: f32,
    pub show_labels: bool,
    /// Labels as 1px outlines instead of filled (L cycles fill, outline, off).
    pub label_outline: bool,
    /// Dark lines between voxels when zoomed far in. Off by default: they
    /// change the pixels of the image.
    pub voxel_grid: bool,
    pub edit: EditSettings,
    /// Last pointer position over a pane (device px), for the brush outline.
    pub hover: Option<(f64, f64)>,
    /// Collaborators by author id.
    pub peers: BTreeMap<u32, Peer>,
    /// The view last clicked (keyboard focus, highlighted frame).
    pub active_plane: Plane,
    pub(crate) stroke: Option<Stroke>,
    /// Where the last brush stroke ended, for shift-click lines.
    pub(crate) line_from: Option<(Plane, [f64; 3])>,
    /// Per pane (axial, coronal, sagittal): rotation of its plane.
    pub(crate) tilt: [crate::oblique::Mat3; 3],
    /// A tilting drag in progress: pane and last pointer position.
    pub(crate) tilting: Option<(Plane, (f64, f64))>,
    /// This user's display name (on notes).
    pub user_name: String,
    /// Note changes not yet sent; new notes from others not yet announced.
    pub(crate) note_outbox: Vec<vb_seg::NoteDef>,
    pub(crate) incoming_notes: Vec<vb_seg::OpId>,
    pub(crate) note_focus: Option<vb_seg::OpId>,
    /// Lasso outline being drawn.
    pub(crate) lasso: Option<crate::tools::Lasso>,
    /// Label colours / visibility from the table, for the renderers.
    pub palette: vb_render::Palette,
    /// Bumped when `palette` changes (the GPU copy must be refreshed).
    pub palette_generation: u64,
    /// Label table changes not yet sent to collaborators.
    pub(crate) label_outbox: Vec<vb_seg::LabelDef>,
    /// A message for the user about the last action (e.g. a refused fill).
    pub notice: Option<String>,
    /// Conflict group under review: (winner, loser).
    pub(crate) conflict_focus: Option<(vb_seg::OpId, vb_seg::OpId)>,
    /// Committed ops not yet sent to collaborators.
    pub(crate) outbox: Vec<StrokeOp>,
    /// Bricks whose displayed labels changed since the last
    /// [`Viewer::take_label_updates`].
    pub(crate) label_dirty: BTreeSet<BrickCoord>,
    /// Label bricks edited since layers were last brought up to date.
    edit_dirty: BTreeSet<BrickCoord>,
    /// Cortical layers computed from the labels, when shown.
    layers: Option<LayerField>,
    /// Layers being computed on a worker thread (the shown field, if any,
    /// stays until the new one is ready).
    layers_job: Option<LayersJob>,
    /// Compute layers on a worker thread instead of blocking (the GUI sets
    /// this; tests keep the synchronous default).
    pub compute_in_background: bool,
    pub layer_params: LayerParams,
    /// Bumped when what the label overlay shows changes wholesale (labels
    /// ↔ layers, layer parameters): renderers must re-upload everything.
    pub display_generation: u64,
    /// Largest world extent of the volume, mm.
    extent: f64,
    /// The 3D surface view.
    pub surface: crate::surface::Surface,
    pub(crate) step: f64,
    /// Image layers over the underlay, bottom first (statistical maps).
    pub overlays: Vec<crate::overlays::Layer>,
    /// The layer the layer card, the keys and 02 CLUSTER act on.
    pub current_overlay: usize,
    /// MESH layers: surfaces and meshes over the image.
    pub meshes: Vec<crate::meshes::MeshLayer>,
    /// Bumped whenever the meshes or their colours change (3D cache).
    pub meshes_generation: u64,
    /// No image: an empty grid around the meshes stands in for one
    /// (board MeshAlone). Brushes, window and frames do not apply.
    pub mesh_only: bool,
    /// Distance between montage slices, in slices of the plane.
    pub montage_step: u32,
    /// The neighbour strip under the views (K).
    pub strip: bool,
    /// A second image shown beside the first in PAIR (else the current
    /// layer), with its name.
    pub pair: Option<(String, Arc<vb_core::Volume<f32>>)>,
    /// The same file from every subject, side by side (board Volume3D 03).
    pub subjects: Option<crate::subjects::Subjects>,
    /// The InstaCorr seed (world mm): a red ring on the slices through it.
    pub seed: Option<[f64; 3]>,
    /// The last undo or redo: a count that grows with each, the panes
    /// (axial, coronal, sagittal) whose slice it changed, and whether it
    /// was a redo. The shell flashes those panes' title strips.
    pub reverted: (u64, [bool; 3], bool),
}

/// The image row of the neighbour strip: the strip minus a caption row on
/// top for the tiles' offsets (nothing is ever drawn over an image).
pub fn strip_images(layout: &Layout) -> crate::Rect {
    let r = layout.strip;
    let cap = (16.0 * layout.scale).round() as u32;
    if r.w == 0 || r.h <= cap {
        return crate::Rect { w: 0, h: 0, ..r };
    }
    crate::Rect {
        y: r.y + cap,
        h: r.h - cap,
        ..r
    }
}

/// Montage grid (AFNI-style), columns × rows.
pub const MONTAGE: (u32, u32) = (3, 3);

/// A layer field computing on a worker thread.
pub(crate) struct LayersJob {
    rx: Option<std::sync::mpsc::Receiver<LayerField>>,
    done: Arc<AtomicUsize>,
    total: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
}

impl Viewer {
    /// In-memory volume (window from its histogram).
    pub fn new(image: Volume<f32>, labels: Option<Volume<u16>>) -> Self {
        let window = auto_window(&image);
        Self::with_source(Arc::new(image), window, labels)
    }

    /// Any intensity source, e.g. an out-of-core brick store.
    pub fn with_source(
        image: Arc<dyn IntensitySource>,
        window: (f32, f32),
        labels: Option<Volume<u16>>,
    ) -> Self {
        let dims = image.dims();
        let affine = image.affine();
        let [nx, ny, nz] = dims.0.map(|d| d as f64 - 1.0);
        let corners: Vec<[f64; 3]> = (0..8)
            .map(|c| {
                affine.apply([
                    if c & 1 != 0 { nx } else { 0.0 },
                    if c & 2 != 0 { ny } else { 0.0 },
                    if c & 4 != 0 { nz } else { 0.0 },
                ])
            })
            .collect();
        let lo = [0, 1, 2].map(|a| corners.iter().map(|p| p[a]).fold(f64::INFINITY, f64::min));
        let hi = [0, 1, 2].map(|a| {
            corners
                .iter()
                .map(|p| p[a])
                .fold(f64::NEG_INFINITY, f64::max)
        });
        let center = [0, 1, 2].map(|a| (lo[a] + hi[a]) / 2.0);
        let extent = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f64::max).max(1.0);
        let step = image
            .spacing()
            .iter()
            .cloned()
            .fold(f64::INFINITY, f64::min);
        // Rim names by default, plus an entry for every other label in the data.
        let mut table = vb_seg::LabelTable::rim();
        if let Some(l) = &labels {
            let mut seen = vec![false; vb_seg::MAX_LABEL as usize + 1];
            for &x in &l.data {
                if let Some(s) = seen.get_mut(x as usize) {
                    *s = true;
                }
            }
            table.ensure((1..=vb_seg::MAX_LABEL).filter(|&i| seen[i as usize]));
        }
        let labels = match &labels {
            Some(l) => LabelVolume::from_dense(l),
            None => LabelVolume::new(dims, affine),
        };
        // Start the crosshair on a voxel centre, not between slices.
        let cursor = affine.apply(dims.0.map(|d| (d / 2) as f64));
        let mut v = Self {
            palette: vb_render::Palette::default(),
            palette_generation: 0,
            label_outbox: Vec::new(),
            surface: crate::surface::Surface::new(dims, affine, center, extent),
            overlays: Vec::new(),
            current_overlay: 0,
            meshes: Vec::new(),
            meshes_generation: 0,
            mesh_only: false,
            reverted: (0, [false; 3], false),
            montage_step: 2,
            strip: false,
            pair: None,
            subjects: None,
            seed: None,
            seg: Replica::new(1, labels),
            image,
            cursor,
            pan: center,
            zoom: 1.0,
            window,
            colormap: Colormap::Gray,
            label_opacity: 0.45,
            show_labels: true,
            label_outline: false,
            voxel_grid: false,
            edit: EditSettings::default(),
            hover: None,
            peers: BTreeMap::new(),
            active_plane: Plane::Axial,
            stroke: None,
            conflict_focus: None,
            line_from: None,
            lasso: None,
            user_name: std::env::var("USER").unwrap_or_else(|_| "我".into()), // i18n: data
            note_outbox: Vec::new(),
            incoming_notes: Vec::new(),
            note_focus: None,
            tilt: [crate::oblique::IDENTITY; 3],
            tilting: None,
            notice: None,
            outbox: Vec::new(),
            label_dirty: BTreeSet::new(),
            edit_dirty: BTreeSet::new(),
            layers: None,
            layers_job: None,
            compute_in_background: false,
            layer_params: LayerParams {
                max_thickness_mm: 8.0,
                ..Default::default()
            },
            display_generation: 0,
            extent: extent * 1.05,
            step,
        };
        v.seg.table = table;
        v.rebuild_palette();
        v
    }

    /// Put a segmentation under the image in place (or clear it), keeping
    /// the cursor, zoom and layers: picking up a brush loads the saved
    /// labels without reopening the image (Flows A).
    pub fn replace_labels(&mut self, labels: Option<Volume<u16>>) -> Result<(), String> {
        let dims = self.image.dims();
        if let Some(l) = &labels
            && l.dims != dims
        {
            return Err(format!("{:?} ≠ {:?}", l.dims.0, dims.0)); // i18n: data
        }
        self.cancel_stroke();
        let mut table = vb_seg::LabelTable::rim();
        if let Some(l) = &labels {
            let mut seen = vec![false; vb_seg::MAX_LABEL as usize + 1];
            for &x in &l.data {
                if let Some(s) = seen.get_mut(x as usize) {
                    *s = true;
                }
            }
            table.ensure((1..=vb_seg::MAX_LABEL).filter(|&i| seen[i as usize]));
        }
        let volume = match &labels {
            Some(l) => LabelVolume::from_dense(l),
            None => LabelVolume::new(dims, self.image.affine()),
        };
        self.seg = Replica::new(1, volume);
        self.seg.table = table;
        self.rebuild_palette();
        self.surface.rebuild();
        self.collect_dirty();
        self.edit_dirty.clear();
        self.label_dirty.clear();
        self.display_generation += 1;
        Ok(())
    }

    /// The view shown in `rect` for `plane`.
    pub fn view(&self, plane: Plane, rect: crate::Rect) -> View {
        let (u, vv, n) = self.pane_frame(plane);
        let center = add(
            self.pan,
            n,
            dot([0, 1, 2].map(|a| self.cursor[a] - self.pan[a]), n),
        );
        let mut mm = self.extent / (rect.w.min(rect.h).max(1) as f64) / self.zoom;
        let mut center = center;
        self.snap_to_pixels(plane, rect, &mut mm, &mut center);
        let mut v = View::oblique(center, u, vv, mm, rect.w.max(1), rect.h.max(1));
        v.window = self.window;
        v.colormap = self.colormap;
        v.label_opacity = if self.show_labels {
            self.label_opacity
        } else {
            0.0
        };
        v.label_steps = self.layer_params.layers as u32;
        v.label_outline = self.label_outline;
        // Voxel grid from 8 screen pixels per voxel, fully in by 12.
        let px_per_voxel = self
            .image
            .spacing()
            .iter()
            .cloned()
            .fold(f64::INFINITY, f64::min)
            / mm;
        v.voxel_grid = if self.voxel_grid {
            (((px_per_voxel - 8.0) / 4.0).clamp(0.0, 1.0) * 0.35) as f32
        } else {
            0.0
        };
        v.crosshair = Some(self.cursor);
        v
    }

    /// Zoomed in on an untilted pane with square in-plane voxels: make
    /// every voxel a whole number of pixels across and put voxel
    /// boundaries on pixel edges, so each voxel is the same clean square
    /// (no voxels a pixel wider than their neighbours, no pixel split
    /// between two voxels). Changes the zoom by under half a pixel per
    /// voxel and moves the view by under half a pixel. At the fitted view
    /// (zoom 1) the whole slice must fit, so it is left as is.
    fn snap_to_pixels(&self, plane: Plane, rect: crate::Rect, mm: &mut f64, center: &mut [f64; 3]) {
        if self.zoom <= 1.0 + 1e-9 || self.is_oblique(plane) {
            return;
        }
        let a = self.image.affine();
        let Some(inv) = a.inverse() else { return };
        let (_, [ku, kv, _]) = crate::oblique::aligned_frame(&a, plane);
        let axes = crate::oblique::voxel_axes(&a);
        let (su, sv) = (axes[ku].1, axes[kv].1);
        if (su - sv).abs() > 0.01 * su.max(sv) {
            return;
        }
        let ppv = su / *mm;
        if ppv < 1.5 {
            return;
        }
        let k = ppv.round();
        *mm = su / k;
        let (u, v, _) = self.pane_frame(plane);
        let mut c = inv.apply(*center);
        for (ax, dir, px) in [(ku, u, rect.w), (kv, v, rect.h)] {
            // Voxel coordinate along `ax` at the view's first pixel edge;
            // boundaries (j − ½) must land on whole pixels from there.
            let sign = if dot(dir, axes[ax].0) < 0.0 {
                -1.0
            } else {
                1.0
            };
            let e0 = c[ax] - sign * (px as f64 / 2.0) / k;
            let snapped = ((e0 + 0.5) * k).round() / k - 0.5;
            c[ax] += snapped - e0;
        }
        *center = a.apply(c);
    }

    /// The tiles of a montage pane: each tile's rect and the view of its
    /// slice, `montage_step` slices apart around the crosshair.
    pub fn montage_tiles(&self, plane: Plane, r: crate::Rect) -> Vec<(crate::Rect, View)> {
        let (cols, rows) = MONTAGE;
        let gap = 2;
        let tw = r.w.saturating_sub(gap * (cols - 1)) / cols;
        let th = r.h.saturating_sub(gap * (rows - 1)) / rows;
        let n = self.plane_normal(plane);
        let step = self.slice_step(plane) * self.montage_step as f64;
        let mid = (cols * rows / 2) as f64;
        (0..rows * cols)
            .map(|k| {
                let tile = crate::Rect {
                    x: r.x + (k % cols) * (tw + gap),
                    y: r.y + (k / cols) * (th + gap),
                    w: tw.max(1),
                    h: th.max(1),
                };
                let mut v = self.view(plane, tile);
                let off = (k as f64 - mid) * step;
                v.center = add(v.center, n, off);
                // The crosshair shows on the middle tile only.
                if k as f64 != mid {
                    v.crosshair = None;
                }
                (tile, v)
            })
            .collect()
    }

    /// The paired image (Pair arrangement): the current layer's volume in
    /// the same view as the current plane, in grey.
    /// Neighbour strip tiles: slices −4…+4 of the current plane (step
    /// `montage_step`), each with its rect, view and offset.
    pub fn strip_tiles(&self, layout: &Layout) -> Vec<(crate::Rect, View, i32)> {
        let r = strip_images(layout);
        if r.w == 0 {
            return Vec::new();
        }
        let plane = self.active_plane;
        let n = 9u32;
        let gap = 4;
        let tw = r.w.saturating_sub(gap * (n - 1)) / n;
        let normal = self.plane_normal(plane);
        let step = self.slice_step(plane) * self.montage_step as f64;
        (0..n)
            .map(|k| {
                let tile = crate::Rect {
                    x: r.x + k * (tw + gap),
                    y: r.y,
                    w: tw.max(1),
                    h: r.h.max(1),
                };
                let off = k as i32 - 4;
                let mut v = self.view(plane, tile);
                v.center = add(v.center, normal, off as f64 * step);
                if off != 0 {
                    v.crosshair = None;
                }
                (tile, v, off)
            })
            .collect()
    }

    pub fn pair_image(&self, layout: &Layout) -> Option<Image> {
        let r = layout.pair;
        if r.w == 0 {
            return None;
        }
        let plane = layout.pane_at(r.x as f64, r.y as f64)?.0;
        let mut view = self.view(plane, r);
        let blank = || Image {
            width: r.w,
            height: r.h,
            rgba: crate::BACKGROUND.repeat((r.w * r.h) as usize),
        };
        let current = self
            .overlays
            .get(self.current_overlay)
            .filter(|l| !l.missing);
        let source: Arc<vb_core::Volume<f32>> = match (&self.pair, current) {
            (Some((_, v)), _) => v.clone(),
            (None, Some(l)) => l.volume.clone(),
            (None, None) => return Some(blank()),
        };
        let (lo, hi) = source.range();
        view.window = if lo < 0.0 {
            (-hi.abs().max(lo.abs()), hi.abs().max(lo.abs()))
        } else {
            (lo, hi)
        };
        view.label_opacity = 0.0;
        let empty = vb_render::Palette::default();
        Some(vb_render::render_cpu_palette(&*source, None, &view, &empty))
    }

    /// World point under device pixel `(x, y)`, with the pane it is in.
    pub(crate) fn world_at(&self, layout: &Layout, x: f64, y: f64) -> Option<(Plane, [f64; 3])> {
        let (plane, r) = layout.pane_at(x, y)?;
        if r == layout.strip && r.w > 0 {
            // (The caption row is part of the strip but holds no image.)
            let (tile, view, _) = self
                .strip_tiles(layout)
                .into_iter()
                .find(|(t, _, _)| t.contains(x, y))?;
            return Some((
                plane,
                view.pixel_to_world((x - tile.x as f64).floor(), (y - tile.y as f64).floor()),
            ));
        }
        if self.subjects_shown().is_some() && r != layout.strip {
            return Some((plane, self.subjects_world_at(plane, r, x, y)?));
        }
        if layout.montage == Some(plane) && r != layout.pair {
            let (tile, view) = self
                .montage_tiles(plane, r)
                .into_iter()
                .find(|(t, _)| t.contains(x, y))?;
            return Some((
                plane,
                view.pixel_to_world((x - tile.x as f64).floor(), (y - tile.y as f64).floor()),
            ));
        }
        let view = self.view(plane, r);
        Some((
            plane,
            view.pixel_to_world((x - r.x as f64).floor(), (y - r.y as f64).floor()),
        ))
    }

    /// Move the crosshair to device pixel `(x, y)`.
    pub fn point(&mut self, layout: &Layout, x: f64, y: f64) -> bool {
        match self.world_at(layout, x, y) {
            Some((_, w)) => {
                self.cursor = self.clamp_to_volume(w);
                true
            }
            None => false,
        }
    }

    /// Pointer pressed. Returns whether anything changed.
    pub fn pointer_down(&mut self, layout: &Layout, x: f64, y: f64, button: Button) -> bool {
        self.pointer_down_with(layout, x, y, button, crate::Mods::default())
    }

    /// Pointer pressed with modifiers: alt picks the label under the
    /// pointer, shift draws a straight brush line from the last stroke.
    pub fn pointer_down_with(
        &mut self,
        layout: &Layout,
        x: f64,
        y: f64,
        button: Button,
        mods: crate::Mods,
    ) -> bool {
        if self.surface_down(layout, x, y, mods.alt) {
            return false;
        }
        if button == Button::Primary && mods.alt {
            return self.pick_label(layout, x, y);
        }
        if button == Button::Primary && mods.shift && self.line_to(layout, x, y) {
            if let Some((plane, _)) = layout.pane_at(x, y) {
                self.active_plane = plane;
            }
            return true;
        }
        self.hover = layout.pane_at(x, y).map(|_| (x, y));
        if let Some((plane, _)) = layout.pane_at(x, y) {
            self.active_plane = plane;
        }
        if button == Button::Secondary && mods.shift {
            return self.tilt_begin(layout, x, y);
        }
        // A montage is for looking: every tool points there.
        let browse_only =
            layout.montage.is_some() || layout.pair.contains(x, y) || layout.strip.contains(x, y);
        if button == Button::Secondary || self.edit.tool == Tool::Navigate || browse_only {
            return self.point(layout, x, y);
        }
        if self.edit.tool == Tool::Lasso {
            return self.lasso_begin(layout, x, y);
        }
        self.stroke_begin(layout, x, y)
    }

    /// Pointer moved, with the primary/secondary button held or not.
    pub fn pointer_move(&mut self, layout: &Layout, x: f64, y: f64, held: Option<Button>) -> bool {
        if held.is_some()
            && let Some(changed) = self.surface_drag(x, y)
        {
            return changed;
        }
        if held == Some(Button::Secondary)
            && let Some(changed) = self.tilt_drag(x, y)
        {
            return changed;
        }
        let old_hover = self.hover;
        self.hover = layout.pane_at(x, y).map(|_| (x, y));
        let hover_changed = old_hover != self.hover && self.edit.tool.uses_brush();
        match held {
            Some(Button::Primary) if self.lasso.is_some() => self.lasso_extend(x, y),
            Some(Button::Primary) if self.stroke.is_some() => {
                self.stroke_extend(layout, x, y) || hover_changed
            }
            Some(Button::Primary)
                if self.edit.tool == Tool::Navigate
                    || layout.montage.is_some()
                    || layout.pair.contains(x, y)
                    || layout.strip.contains(x, y) =>
            {
                self.point(layout, x, y)
            }
            Some(Button::Secondary) => self.point(layout, x, y),
            _ => hover_changed,
        }
    }

    /// Pointer released: commits a stroke in progress.
    pub fn pointer_up(&mut self) -> Option<StrokeOp> {
        self.tilting = None;
        if self.surface_up().is_some() {
            return None;
        }
        if self.lasso.is_some() {
            return self.lasso_end();
        }
        self.stroke_end()
    }

    /// Scroll over a pane: move through slices of that pane.
    pub fn scroll(&mut self, layout: &Layout, x: f64, y: f64, slices: i32) -> bool {
        if self.surface_scroll(layout, x, y, slices) {
            return true;
        }
        let Some((plane, _)) = layout.pane_at(x, y) else {
            return false;
        };
        self.cursor = self.clamp_to_volume(add(
            self.cursor,
            self.plane_normal(plane),
            slices as f64 * self.slice_step(plane),
        ));
        true
    }

    /// One slice of `plane`: the voxel size along its normal when it cuts
    /// along the grid, else the smallest voxel size.
    pub fn slice_step(&self, plane: Plane) -> f64 {
        if self.is_oblique(plane) {
            return self.step;
        }
        let a = self.image.affine();
        let (_, [_, _, kn]) = crate::oblique::aligned_frame(&a, plane);
        crate::oblique::voxel_axes(&a)[kn].1
    }

    /// Largest world extent of the volume (plus 5 %), mm.
    pub fn extent(&self) -> f64 {
        self.extent
    }

    /// The nearest point of the volume (voxel centres' box) to `w`: clicks
    /// in a pane's margin and scrolling past the last slice stop at the
    /// edge.
    pub fn clamp_to_volume(&self, w: [f64; 3]) -> [f64; 3] {
        let a = self.image.affine();
        let Some(inv) = a.inverse() else { return w };
        let d = self.image.dims().0;
        let v = inv.apply(w);
        let c = [0, 1, 2].map(|i| v[i].clamp(0.0, d[i].saturating_sub(1) as f64));
        if c == v {
            // Inside: unchanged, without the round trip's rounding.
            return w;
        }
        a.apply(c)
    }

    /// Axis-aligned world bounding box of the volume's voxel centres.
    pub fn world_bounds(&self) -> ([f64; 3], [f64; 3]) {
        let d = self.image.dims().0.map(|n| n.saturating_sub(1) as f64);
        let a = self.image.affine();
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for k in 0..8 {
            let c = [0, 1, 2].map(|i| if k & (1 << i) != 0 { d[i] } else { 0.0 });
            let w = a.apply(c);
            for i in 0..3 {
                lo[i] = lo[i].min(w[i]);
                hi[i] = hi[i].max(w[i]);
            }
        }
        (lo, hi)
    }

    /// Zoom towards the crosshair.
    pub fn zoom_by(&mut self, factor: f64) {
        self.zoom = (self.zoom * factor).clamp(0.5, 64.0);
        self.pan = self.cursor;
    }

    /// Show another intensity image on the same grid (a 4D series' frame,
    /// mean or tSNR); labels, layers, notes and edits stay. Returns false
    /// (and changes nothing) if the grid differs.
    pub fn set_intensity(&mut self, image: Arc<dyn IntensitySource>) -> bool {
        if image.dims() != self.image.dims() {
            return false;
        }
        self.image = image;
        true
    }

    /// The zoom levels the − / + controls step through.
    pub const ZOOM_STEPS: [f64; 11] = [1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0, 24.0, 32.0];

    /// Next zoom step up (`dir` > 0) or down from the current zoom,
    /// around the crosshair.
    pub fn zoom_step(&mut self, dir: i32) {
        let z = self.zoom;
        let next = if dir > 0 {
            Self::ZOOM_STEPS
                .iter()
                .copied()
                .find(|&s| s > z * 1.001)
                .unwrap_or(64.0)
        } else {
            Self::ZOOM_STEPS
                .iter()
                .rev()
                .copied()
                .find(|&s| s < z / 1.001)
                .unwrap_or(0.5)
        };
        self.zoom_by(next / z);
    }

    /// A stroke is being drawn.
    pub fn stroking(&self) -> bool {
        self.stroke.is_some()
    }

    /// Zoom by `factor` keeping the world point under device pixel (x, y)
    /// where it is (wheel zoom). Outside a pane: around the crosshair.
    pub fn zoom_at(&mut self, layout: &Layout, x: f64, y: f64, factor: f64) {
        let Some((plane, w)) = self.world_at(layout, x, y) else {
            return self.zoom_by(factor);
        };
        let old = self.zoom;
        self.zoom = (self.zoom * factor).clamp(0.5, 64.0);
        let k = old / self.zoom - 1.0;
        // Move the pan in the pane's plane only.
        let (u, v, _) = self.pane_frame(plane);
        let d = [0, 1, 2].map(|a| self.pan[a] - w[a]);
        let (du, dv) = (dot(d, u), dot(d, v));
        self.pan = [0, 1, 2].map(|a| self.pan[a] + k * (du * u[a] + dv * v[a]));
        // Whole pixels per voxel (snap_to_pixels) makes the real zoom a
        // little off the asked one: correct the pan with the view as it is
        // drawn, so the point under the pointer stays put.
        for _ in 0..3 {
            let Some((_, now)) = self.world_at(layout, x, y) else {
                break;
            };
            let e = [0, 1, 2].map(|a| w[a] - now[a]);
            let (eu, ev) = (dot(e, u), dot(e, v));
            if eu.abs() + ev.abs() < 1e-9 {
                break;
            }
            self.pan = [0, 1, 2].map(|a| self.pan[a] + eu * u[a] + ev * v[a]);
        }
    }

    /// Centre the panes (in `plane`) on world point `w`, keeping the zoom.
    pub fn pan_to(&mut self, plane: Plane, w: [f64; 3]) {
        let (u, v, _) = self.pane_frame(plane);
        let d = [0, 1, 2].map(|a| w[a] - self.pan[a]);
        let (du, dv) = (dot(d, u), dot(d, v));
        self.pan = [0, 1, 2].map(|a| self.pan[a] + du * u[a] + dv * v[a]);
    }

    /// The whole slice of `plane` at the crosshair, fitted into a square
    /// of `size` pixels (the mini map).
    pub fn minimap_view(&self, plane: Plane, size: u32) -> View {
        let (u, vv, n) = self.pane_frame(plane);
        let d = self.image.dims().0.map(|d| (d as f64 - 1.0) / 2.0);
        let mid = self.image.affine().apply(d);
        let center = add(mid, n, dot([0, 1, 2].map(|a| self.cursor[a] - mid[a]), n));
        let mm = self.extent / size.max(1) as f64;
        let mut v = View::oblique(center, u, vv, mm, size.max(1), size.max(1));
        v.window = self.window;
        v.colormap = self.colormap;
        v.label_opacity = 0.0;
        v
    }

    /// Where the pane `rect` of `plane` shows, in mini-map pixels
    /// (x0, y0, x1, y1).
    pub fn minimap_viewport(&self, plane: Plane, rect: Rect, size: u32) -> (f64, f64, f64, f64) {
        let view = self.view(plane, rect);
        let map = self.minimap_view(plane, size);
        let a = view.pixel_to_world(-0.5, -0.5);
        let b = view.pixel_to_world(rect.w as f64 - 0.5, rect.h as f64 - 0.5);
        let pa = map.world_to_pixel(a);
        let pb = map.world_to_pixel(b);
        (pa.0 as f64, pa.1 as f64, pb.0 as f64, pb.1 as f64)
    }

    pub fn reset_view(&mut self) {
        self.zoom = 1.0;
        let d = self.image.dims().0.map(|d| (d as f64 - 1.0) / 2.0);
        self.pan = self.image.affine().apply(d);
    }

    /// Voxel containing world point `p`, if inside the volume.
    pub fn voxel_at(&self, p: [f64; 3]) -> Option<Voxel> {
        let inv = self.image.affine().inverse()?;
        let v = inv.apply(p).map(|x| (x + 0.5).floor() as i64);
        self.image.dims().contains(v).then(|| v.map(|x| x as u32))
    }

    /// World point under pane pixel `(x, y)`, if over an image.
    pub fn world_under(&self, layout: &Layout, x: f64, y: f64) -> Option<[f64; 3]> {
        self.world_at(layout, x, y).map(|(_, w)| w)
    }

    /// Voxel under pane pixel `(x, y)`, if any.
    pub fn world_at_pixel(&self, layout: &Layout, x: f64, y: f64) -> Option<Voxel> {
        self.world_at(layout, x, y)
            .and_then(|(_, w)| self.voxel_at(w))
    }

    /// Voxel under the crosshair, if inside the volume.
    pub fn cursor_voxel(&self) -> Option<Voxel> {
        self.voxel_at(self.cursor)
    }

    /// Labels as displayed: committed segmentation plus the stroke in progress.
    pub fn labels(&self) -> Overlay<'_> {
        Overlay {
            base: &self.seg.labels,
            pending: self.stroke.as_ref().map(|s| &s.pending),
        }
    }

    pub(crate) fn mark_dirty(&mut self, bricks: impl IntoIterator<Item = BrickCoord>) {
        for b in bricks {
            self.label_dirty.insert(b);
            self.edit_dirty.insert(b);
            self.surface.mark([b]);
        }
    }

    pub(crate) fn collect_dirty(&mut self) {
        let d = self.seg.labels.take_dirty();
        self.mark_dirty(d);
    }

    /// What the label overlay shows: the segmentation (with the stroke in
    /// progress) or, when layers are on, the cortical layers.
    pub fn display(&self) -> Box<dyn LabelSource + '_> {
        match &self.layers {
            Some(f) => Box::new(f),
            None => Box::new(self.labels()),
        }
    }

    /// Bring layers up to date with every edit so far (including a stroke
    /// in progress) and return the overlay bricks whose content changed
    /// since the last call, for the GPU.
    pub fn take_label_updates(&mut self) -> BTreeSet<BrickCoord> {
        self.collect_dirty();
        if let Some(f) = &mut self.layers {
            let dirty = std::mem::take(&mut self.edit_dirty);
            self.label_dirty.clear();
            let overlay = Overlay {
                base: &self.seg.labels,
                pending: self.stroke.as_ref().map(|s| &s.pending),
            };
            f.update(&overlay, &dirty)
        } else {
            if self.layers_job.is_none() {
                self.edit_dirty.clear();
            }
            std::mem::take(&mut self.label_dirty)
        }
    }

    /// The layer field, when layers are shown.
    pub fn layer_field(&self) -> Option<&LayerField> {
        self.layers.as_ref()
    }

    /// Layers are on (shown, or the first result is being computed).
    pub fn layers_shown(&self) -> bool {
        self.layers.is_some() || self.layers_job.is_some()
    }

    /// Show / hide cortical layers computed from the rim labels.
    pub fn toggle_layers(&mut self) {
        if self.layers.is_some() || self.layers_job.is_some() {
            if let Some(job) = self.layers_job.take() {
                job.cancel.store(true, Ordering::Relaxed);
            }
            self.layers = None;
        } else {
            self.start_layers();
        }
        self.collect_dirty();
        self.edit_dirty.clear();
        self.label_dirty.clear();
        self.display_generation += 1;
    }

    /// Change layer parameters (recomputes if layers are shown; in the
    /// background the current layers stay on screen until then).
    pub fn set_layer_params(&mut self, params: LayerParams) {
        self.layer_params = params;
        if self.layers.is_some() || self.layers_job.is_some() {
            self.start_layers();
            self.display_generation += 1;
        }
    }

    /// Compute the layer field now, or start a worker for it.
    fn start_layers(&mut self) {
        if let Some(job) = self.layers_job.take() {
            job.cancel.store(true, Ordering::Relaxed);
        }
        self.collect_dirty();
        if !self.compute_in_background {
            let mut f = LayerField::new(self.image.dims(), self.image.affine(), self.layer_params);
            f.compute_all(&self.labels());
            self.layers = Some(f);
            self.edit_dirty.clear();
            return;
        }
        // Edits from here on are applied to the result when it arrives.
        self.edit_dirty.clear();
        let snapshot = vb_mesh::LabelSnapshot::of(&self.labels());
        let (dims, affine, params) = (self.image.dims(), self.image.affine(), self.layer_params);
        let job = LayersJob {
            rx: None,
            done: Arc::new(AtomicUsize::new(0)),
            total: Arc::new(AtomicUsize::new(0)),
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let (done, total, cancel) = (job.done.clone(), job.total.clone(), job.cancel.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut f = LayerField::new(dims, affine, params);
            let progress = |d: usize, t: usize| {
                total.store(t, Ordering::Relaxed);
                done.store(d, Ordering::Relaxed);
            };
            if f.compute_all_with(&snapshot, &progress, Some(&cancel))
                .is_some()
            {
                let _ = tx.send(f);
            }
        });
        self.layers_job = Some(LayersJob {
            rx: Some(rx),
            ..job
        });
    }

    /// Take a finished background layer field, if any (apply the edits
    /// made meanwhile). Returns true when the display changed.
    pub fn poll_layers(&mut self) -> bool {
        let Some(job) = &self.layers_job else {
            return false;
        };
        let Some(rx) = &job.rx else { return false };
        match rx.try_recv() {
            Ok(mut f) => {
                self.layers_job = None;
                self.collect_dirty();
                let dirty = std::mem::take(&mut self.edit_dirty);
                let overlay = Overlay {
                    base: &self.seg.labels,
                    pending: self.stroke.as_ref().map(|s| &s.pending),
                };
                f.update(&overlay, &dirty);
                self.layers = Some(f);
                self.label_dirty.clear();
                self.display_generation += 1;
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.layers_job = None;
                false
            }
        }
    }

    /// Block until background layers are ready and shown (tests).
    pub fn wait_layers(&mut self) {
        while self.layers_job.is_some() {
            if !self.poll_layers() {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
    }

    /// Fraction of the background layer computation done, while it runs.
    pub fn layers_progress(&self) -> Option<f32> {
        let job = self.layers_job.as_ref()?;
        let t = job.total.load(Ordering::Relaxed);
        Some(if t == 0 {
            0.0
        } else {
            job.done.load(Ordering::Relaxed) as f32 / t as f32
        })
    }

    /// Enter a shared session: adopt `author` and replay what is already
    /// known (e.g. a journal), with authoritative sequence numbers where the
    /// server assigned them. Must happen before any local edit; returns
    /// false otherwise.
    pub fn join_session(
        &mut self,
        author: u32,
        history: &[(StrokeOp, Option<u64>)],
        peers: impl IntoIterator<Item = (u32, Peer)>,
    ) -> bool {
        if !self.seg.set_author(author) {
            return false;
        }
        for (op, seq) in history {
            match seq {
                Some(s) if op.id.author != author => self.seg.receive_seq(op, *s),
                Some(s) => {
                    self.seg.receive(op);
                    self.seg.ack(op.id, *s);
                }
                None => self.seg.receive(op),
            }
        }
        self.peers = peers.into_iter().collect();
        true
    }

    /// An op from a collaborator, numbered `seq` by the server.
    pub fn apply_remote(&mut self, op: &StrokeOp, seq: u64) {
        self.seg.receive_seq(op, seq);
    }

    /// The server stored one of our ops as `seq`.
    pub fn acknowledge(&mut self, id: vb_seg::OpId, seq: u64) {
        self.seg.ack(id, seq);
    }

    pub fn peer_cursor(&mut self, author: u32, world: [f64; 3]) {
        self.peers
            .entry(author)
            .or_insert_with(|| Peer {
                name: format!("#{author}"),
                cursor: None,
            })
            .cursor = Some(world);
    }

    pub fn peer_joined(&mut self, author: u32, name: String) {
        self.peers.insert(author, Peer { name, cursor: None });
    }

    pub fn peer_left(&mut self, author: u32) {
        self.peers.remove(&author);
    }

    /// Committed ops waiting to be sent to collaborators.
    pub fn take_outbox(&mut self) -> Vec<StrokeOp> {
        std::mem::take(&mut self.outbox)
    }

    pub fn status(&self) -> String {
        let c = self.cursor;
        let mut s = format!("world  {:7.2} {:7.2} {:7.2} mm\n", c[0], c[1], c[2]);
        match self.cursor_voxel() {
            Some(v) => {
                s += &format!(
                    "voxel  {} {} {}\nvalue  {:.1}\nlabel  {}",
                    v[0],
                    v[1],
                    v[2],
                    self.image.value(v),
                    self.labels().label(v)
                );
            }
            None => s += "outside volume",
        }
        s += &format!(
            "\nwindow {:.0} – {:.0}\nzoom   {:.2}×\n",
            self.window.0, self.window.1, self.zoom
        );
        if let (Some(f), Some(v)) = (&self.layers, self.cursor_voxel()) {
            let p = f.params();
            let method = match p.method {
                Method::Equidistant => "equidistant",
                Method::Equivolume => "equivolume",
            };
            s += &match f.depth(v) {
                Some(d) => format!(
                    "layer  {}/{}  depth {d:.2} ({method})\n",
                    f.layer(v),
                    p.layers
                ),
                None => format!("layers {} ({method}), none here\n", p.layers),
            };
        }
        s += &self.edit.describe();
        s += &format!(
            "\nundo   {} / redo {}",
            self.seg.undo_depth(),
            self.seg.redo_depth()
        );
        if !self.peers.is_empty() {
            let names: Vec<&str> = self.peers.values().map(|p| p.name.as_str()).collect();
            s += &format!("\npeers  {}", names.join(", "));
        }
        s
    }

    /// The views of all panes in `layout`.
    pub fn views_in(&self, layout: &Layout) -> Vec<View> {
        layout
            .panes
            .iter()
            .filter(|(_, r)| r.w > 0 && r.h > 0)
            .flat_map(|&(plane, r)| {
                if layout.montage == Some(plane) {
                    self.montage_tiles(plane, r)
                        .into_iter()
                        .map(|(_, v)| v)
                        .collect::<Vec<_>>()
                } else {
                    vec![self.view(plane, r)]
                }
            })
            .chain(self.strip_tiles(layout).into_iter().map(|(_, v, _)| v))
            .collect()
    }

    /// The views of all panes for a frame of `width`×`height` (scale 1).
    pub fn views(&self, width: u32, height: u32) -> Vec<View> {
        self.views_in(&Layout::new(width, height))
    }

    /// Render each slice view with its overlays (brush outline, collaborator
    /// cursors). `render` draws one view (GPU or CPU). The UI places each
    /// image at its rect.
    pub fn compose_panes(
        &self,
        layout: &Layout,
        mut render: impl FnMut(&View) -> Image,
    ) -> Vec<(Plane, Rect, Image)> {
        let mut out = Vec::new();
        let conflicts = self.conflict_groups();
        for (plane, r) in layout.panes {
            if r.w == 0 || r.h == 0 {
                continue;
            }
            if let Some(s) = self.subjects_shown() {
                s.set_scale(layout.scale);
                out.push((plane, r, self.compose_subjects(s, plane, r)));
                continue;
            }
            if layout.montage == Some(plane) {
                out.push((plane, r, self.compose_montage(plane, r, &mut render)));
                continue;
            }
            let view = self.view(plane, r);
            let mut img = render(&view);
            let shown: Vec<_> = self
                .overlays
                .iter()
                .filter(|l| l.visible && !l.missing)
                .map(|l| l.overlay())
                .collect();
            if !shown.is_empty() {
                vb_render::composite(&mut img, &view, &shown);
            }
            for m in &self.meshes {
                if m.visible && m.in_slices && m.placed() {
                    m.draw(&view, &mut img);
                }
            }
            self.draw_conflicts(plane, &view, &mut img, &conflicts);
            self.draw_lasso(plane, &mut img);
            self.draw_notes(plane, &view, &mut img);
            self.draw_peer_cursors(plane, &view, &mut img);
            self.draw_seed(plane, &view, &mut img);
            self.draw_brush_outline(layout, plane, r, &mut img);
            out.push((plane, r, img));
        }
        if layout.strip.w > 0 {
            let r = strip_images(layout);
            let mut img = Image {
                width: r.w,
                height: r.h,
                rgba: crate::BACKGROUND.repeat((r.w * r.h) as usize),
            };
            for (tile, view, _) in self.strip_tiles(layout) {
                let t = render(&view);
                let (ox, oy) = (tile.x - r.x, tile.y - r.y);
                for y in 0..t.height.min(r.h - oy) {
                    let src = (4 * y * t.width) as usize;
                    let dst = (4 * ((oy + y) * r.w + ox)) as usize;
                    let n = 4 * t.width.min(r.w - ox) as usize;
                    img.rgba[dst..dst + n].copy_from_slice(&t.rgba[src..src + n]);
                }
            }
            out.push((self.active_plane, r, img));
        }
        if let Some(img) = self.pair_image(layout) {
            let plane = layout
                .pane_at(layout.pair.x as f64, layout.pair.y as f64)
                .map_or(Plane::Axial, |p| p.0);
            out.push((plane, layout.pair, img));
        }
        out
    }

    /// A montage pane: each tile rendered with its layers and meshes, on
    /// the window ground.
    fn compose_montage(
        &self,
        plane: Plane,
        r: crate::Rect,
        render: &mut impl FnMut(&View) -> Image,
    ) -> Image {
        let mut out = Image {
            width: r.w,
            height: r.h,
            rgba: crate::BACKGROUND.repeat((r.w * r.h) as usize),
        };
        let shown: Vec<_> = self
            .overlays
            .iter()
            .filter(|l| l.visible && !l.missing)
            .map(|l| l.overlay())
            .collect();
        for (tile, view) in self.montage_tiles(plane, r) {
            let mut img = render(&view);
            if !shown.is_empty() {
                vb_render::composite(&mut img, &view, &shown);
            }
            for m in &self.meshes {
                if m.visible && m.in_slices && m.placed() {
                    m.draw(&view, &mut img);
                }
            }
            let (ox, oy) = (tile.x - r.x, tile.y - r.y);
            for y in 0..img.height.min(r.h - oy) {
                let src = (4 * y * img.width) as usize;
                let dst = (4 * ((oy + y) * r.w + ox)) as usize;
                let n = 4 * img.width.min(r.w - ox) as usize;
                out.rgba[dst..dst + n].copy_from_slice(&img.rgba[src..src + n]);
            }
        }
        out
    }

    /// Walk the crosshair one voxel across the current plane (arrow keys):
    /// `dx` right, `dy` down on screen; `far` steps ten voxels.
    pub fn walk(&mut self, dx: i32, dy: i32, far: bool) -> bool {
        let (u, v, _) = self.pane_frame(self.active_plane);
        let step = self
            .image
            .spacing()
            .iter()
            .cloned()
            .fold(f64::INFINITY, f64::min)
            * if far { 10.0 } else { 1.0 };
        let moved =
            [0, 1, 2].map(|a| self.cursor[a] + step * (dx as f64 * u[a] + dy as f64 * v[a]));
        let next = self.clamp_to_volume(moved);
        let changed = next != self.cursor;
        self.cursor = next;
        changed
    }

    /// The panes composited into one frame on the window background (scale 1).
    pub fn compose(&self, width: u32, height: u32, render: impl FnMut(&View) -> Image) -> Image {
        let layout = Layout::new(width, height);
        let mut out = Image {
            width,
            height,
            rgba: BACKGROUND.repeat((width * height) as usize),
        };
        for (_, r, pane) in self.compose_panes(&layout, render) {
            for y in 0..r.h {
                let src = (4 * y * r.w) as usize;
                let dst = (4 * ((r.y + y) * width + r.x)) as usize;
                out.rgba[dst..dst + 4 * r.w as usize]
                    .copy_from_slice(&pane.rgba[src..src + 4 * r.w as usize]);
            }
        }
        out
    }

    /// CPU rendering of the whole frame.
    pub fn compose_cpu(&self, width: u32, height: u32) -> Image {
        let display = self.display();
        let labels = self.show_labels.then_some(&*display);
        self.compose(width, height, |v| {
            vb_render::render_cpu_palette(&*self.image, labels, v, &self.palette)
        })
    }

    /// The InstaCorr seed: a red ring (radius 5 px) on the slices within
    /// half a step of it.
    fn draw_seed(&self, plane: Plane, view: &View, img: &mut Image) {
        let Some(p) = self.seed else { return };
        let depth = dot(
            [0, 1, 2].map(|a| p[a] - view.center[a]),
            self.plane_normal(plane),
        )
        .abs();
        if depth > self.step * 0.5 {
            return;
        }
        let (x, y) = view.world_to_pixel(p);
        let red = [200u8, 16, 46];
        for k in 0..64 {
            let a = k as f64 * std::f64::consts::TAU / 64.0;
            for r in [4.5f64, 5.5] {
                let (px, py) = (
                    x + (r * a.cos()).round() as i64,
                    y + (r * a.sin()).round() as i64,
                );
                if px < 0 || py < 0 || px >= img.width as i64 || py >= img.height as i64 {
                    continue;
                }
                let idx = 4 * (py as u32 * img.width + px as u32) as usize;
                img.rgba[idx..idx + 3].copy_from_slice(&red);
            }
        }
    }

    /// A cross per collaborator: solid on the slice they are on, dimmed
    /// when they are on another slice.
    fn draw_peer_cursors(&self, plane: Plane, view: &View, img: &mut Image) {
        for (&author, peer) in &self.peers {
            let Some(p) = peer.cursor else { continue };
            let color = peer_color(author);
            let depth = dot(
                [0, 1, 2].map(|a| p[a] - view.center[a]),
                self.plane_normal(plane),
            )
            .abs();
            let c = if depth <= self.step * 0.5 {
                color
            } else {
                color.map(|v| v / 2)
            };
            let (x, y) = view.world_to_pixel(p);
            for d in -6i64..=6 {
                for (px, py) in [(x + d, y), (x, y + d)] {
                    if d.abs() < 2
                        || px < 0
                        || py < 0
                        || px >= img.width as i64
                        || py >= img.height as i64
                    {
                        continue;
                    }
                    let idx = 4 * (py as u32 * img.width + px as u32) as usize;
                    img.rgba[idx..idx + 3].copy_from_slice(&c);
                }
            }
        }
    }

    fn draw_brush_outline(&self, layout: &Layout, plane: Plane, r: Rect, img: &mut Image) {
        if !self.edit.tool.uses_brush() {
            return;
        }
        let Some((x, y)) = self.hover else { return };
        if layout.pane_at(x, y).map(|(p, _)| p) != Some(plane) {
            return;
        }
        let radius = self.edit.radius_mm / self.view(plane, r).mm_per_pixel;
        let (cx, cy) = (x.floor() + 0.5 - r.x as f64, y.floor() + 0.5 - r.y as f64);
        let n = ((radius * 8.0).ceil() as usize).clamp(16, 2048);
        for i in 0..n {
            let a = i as f64 / n as f64 * std::f64::consts::TAU;
            let (px, py) = (cx + radius * a.cos(), cy + radius * a.sin());
            if px >= 0.0 && py >= 0.0 && px < img.width as f64 && py < img.height as f64 {
                let idx = 4 * (py as u32 * img.width + px as u32) as usize;
                img.rgba[idx..idx + 3].copy_from_slice(&BRUSH_RING);
            }
        }
    }
}

/// 0.5–99.5 percentile window of the image (sampled), robust to MP2RAGE's
/// salt-and-pepper background.
pub fn auto_window(image: &Volume<f32>) -> (f32, f32) {
    let stride = (image.data.len() / 200_000).max(1);
    let mut s: Vec<f32> = image
        .data
        .iter()
        .step_by(stride)
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    if s.is_empty() {
        return (0.0, 1.0);
    }
    s.sort_unstable_by(f32::total_cmp);
    let q = |p: f64| s[((s.len() - 1) as f64 * p) as usize];
    let (lo, hi) = (q(0.005), q(0.995));
    if hi > lo { (lo, hi) } else { (lo, lo + 1.0) }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use vb_core::synthetic::mp2rage_phantom;

    pub(crate) fn viewer() -> Viewer {
        let (img, lab) = mp2rage_phantom();
        Viewer::new(img, Some(lab))
    }

    #[test]
    fn labels_come_in_place_without_moving_the_view() {
        let (img, lab) = mp2rage_phantom();
        let mut v = Viewer::new(img, None);
        assert!(!v.seg.labels.to_dense().data.iter().any(|&x| x != 0));
        v.zoom = 2.5;
        v.cursor[0] += 3.0;
        let (cursor, generation) = (v.cursor, v.display_generation);
        v.replace_labels(Some(lab.clone())).unwrap();
        assert_eq!(v.seg.labels.to_dense().data, lab.data);
        assert_eq!((v.cursor, v.zoom), (cursor, 2.5), "the view stays");
        assert!(v.display_generation > generation, "renderers re-upload");
        assert_eq!(v.seg.undo_depth(), 0, "a fresh history");
        let mut small = lab;
        small.dims.0[0] -= 1;
        assert!(v.replace_labels(Some(small)).is_err());
        v.replace_labels(None).unwrap();
        assert!(!v.seg.labels.to_dense().data.iter().any(|&x| x != 0));
    }

    #[test]
    fn clicking_moves_crosshair_within_the_plane() {
        let mut v = viewer();
        let l = Layout::new(1200, 900);
        let (_, r) = l.panes[0]; // axial
        // The axial pane cuts along the (rotated) voxel grid: a click stays
        // on the same voxel layer, i.e. at the same distance along the
        // pane's normal.
        let (u, vv, n) = v.pane_frame(Plane::Axial);
        let before = v.cursor;
        let k0 = v.cursor_voxel().unwrap()[2];
        assert!(v.point(&l, (r.x + r.w / 2 + 40) as f64, (r.y + r.h / 2 - 20) as f64));
        let d = [0, 1, 2].map(|a| v.cursor[a] - before[a]);
        assert!(dot(d, n).abs() < 1e-9, "axial click stays in the plane");
        assert_eq!(v.cursor_voxel().unwrap()[2], k0, "and on the voxel layer");
        let mm = v.view(Plane::Axial, r).mm_per_pixel;
        let p = [0, 1, 2].map(|a| v.cursor[a] - v.pan[a]);
        assert!((dot(p, u) - 40.5 * mm).abs() < mm, "right on screen is +u");
        assert!(dot(p, vv) < 0.0, "up on screen is anterior");
        let view = v.view(Plane::Axial, r);
        assert_eq!(
            view.world_to_pixel(v.cursor),
            ((r.w / 2 + 40) as i64, (r.h / 2 - 20) as i64)
        );
    }

    /// A checkerboard volume, rotated 12° about z (like a tilted scan),
    /// with 0.8 mm voxels.
    fn tilted_checkerboard() -> Viewer {
        use vb_core::{Affine, Dims, Volume};
        let dims = Dims([40, 36, 30]);
        let (sn, cs) = (12f64.to_radians().sin(), 12f64.to_radians().cos());
        let sp = 0.8;
        let affine = Affine([
            [cs * sp, -sn * sp, 0.0, -10.0],
            [sn * sp, cs * sp, 0.0, 5.0],
            [0.0, 0.0, sp, 3.0],
            [0.0, 0.0, 0.0, 1.0],
        ]);
        let mut data = vec![0.0f32; dims.len()];
        for k in 0..30 {
            for j in 0..36 {
                for i in 0..40 {
                    data[i + 40 * (j + 36 * k)] = 300.0 + ((i + j + k) % 2) as f32 * 700.0;
                }
            }
        }
        let mut v = Viewer::new(Volume { dims, affine, data }, None);
        v.window = (0.0, 1000.0);
        v
    }

    /// Lengths of runs of equal pixels along a line, inside the volume
    /// (black is outside), without the runs cut by the volume's or the
    /// view's edge.
    fn runs(px: impl Iterator<Item = [u8; 4]>) -> Vec<usize> {
        let mut out = Vec::new();
        let mut seg: Vec<usize> = Vec::new();
        let mut last: Option<[u8; 4]> = None;
        let mut flush = |seg: &mut Vec<usize>| {
            if seg.len() > 2 {
                out.extend_from_slice(&seg[1..seg.len() - 1]);
            }
            seg.clear();
        };
        for p in px {
            if p[..3] == [0, 0, 0] {
                flush(&mut seg);
                last = None;
                continue;
            }
            if Some(p) == last {
                *seg.last_mut().unwrap() += 1;
            } else {
                seg.push(1);
                last = Some(p);
            }
        }
        flush(&mut seg);
        out
    }

    #[test]
    fn every_voxel_is_the_same_clean_square() {
        // Zoomed in, every voxel must cover exactly k × k pixels, its edges
        // straight (the pane cuts along the voxel grid, not across it) and
        // on pixel boundaries, in every pane, at many zooms.
        let mut v = tilted_checkerboard();
        let l = Layout::new(1000, 800);
        for zoom in [1.6, 2.0, 2.7, 3.3, 4.0, 6.5, 9.0, 13.0] {
            v.zoom = zoom;
            for (plane, r) in l.panes {
                let mut view = v.view(plane, r);
                view.crosshair = None;
                let img = vb_render::render_cpu(&*v.image, None, &view);
                let k = (0.8 / view.mm_per_pixel).round() as usize;
                assert!(
                    (0.8 / view.mm_per_pixel - k as f64).abs() < 1e-9,
                    "{plane:?} at {zoom}×: {} px per voxel",
                    0.8 / view.mm_per_pixel
                );
                let at = |x: u32, y: u32| {
                    let i = (4 * (y * img.width + x)) as usize;
                    [
                        img.rgba[i],
                        img.rgba[i + 1],
                        img.rgba[i + 2],
                        img.rgba[i + 3],
                    ]
                };
                let mut edges: Option<Vec<usize>> = None;
                for y in (0..img.height).step_by(7) {
                    let row = runs((0..img.width).map(|x| at(x, y)));
                    assert!(
                        row.iter().all(|&n| n == k),
                        "{plane:?} at {zoom}× row {y}: runs {row:?}, want {k}"
                    );
                    // Rows wholly outside the volume (black) have no edges.
                    if (0..img.width).all(|x| at(x, y)[..3] == [0, 0, 0]) {
                        continue;
                    }
                    // Straight edges: every row changes colour at the same x.
                    let e: Vec<usize> = (1..img.width)
                        .filter(|&x| at(x, y) != at(x - 1, y))
                        .map(|x| x as usize)
                        .collect();
                    if let Some(prev) = &edges {
                        assert_eq!(&e, prev, "{plane:?} at {zoom}×: edges move between rows");
                    }
                    edges = Some(e);
                }
                for x in (0..img.width).step_by(7) {
                    let col = runs((0..img.height).map(|y| at(x, y)));
                    assert!(
                        col.iter().all(|&n| n == k),
                        "{plane:?} at {zoom}× column {x}: runs {col:?}, want {k}"
                    );
                }
            }
        }
    }

    #[test]
    fn panes_cut_along_the_voxel_grid() {
        let v = tilted_checkerboard();
        let a = v.image.affine();
        let axes = crate::oblique::voxel_axes(&a);
        for (plane, want) in [
            (Plane::Axial, [0, 1, 2]),
            (Plane::Coronal, [0, 2, 1]),
            (Plane::Sagittal, [1, 2, 0]),
        ] {
            let (frame, idx) = crate::oblique::aligned_frame(&a, plane);
            assert_eq!(idx, want, "{plane:?}");
            for (k, f) in frame.iter().enumerate() {
                assert!((dot(*f, axes[idx[k]].0).abs() - 1.0).abs() < 1e-12);
            }
            // One scroll step is one voxel along the normal.
            assert!((v.slice_step(plane) - 0.8).abs() < 1e-12);
        }
    }

    #[test]
    fn scrolling_moves_through_slices() {
        let mut v = viewer();
        let l = Layout::new(600, 600);
        let before = v.cursor_voxel().unwrap();
        let (_, r) = l.panes[2]; // sagittal
        v.scroll(&l, (r.x + 5) as f64, (r.y + 5) as f64, 3);
        let after = v.cursor_voxel().unwrap();
        assert!(after[0] > before[0]);
        assert_eq!(after[2], before[2]);
    }

    #[test]
    fn zoom_centres_on_crosshair() {
        let mut v = viewer();
        let l = Layout::new(600, 600);
        v.point(&l, 50.0, 60.0);
        v.zoom_by(4.0);
        let (_, r) = l.panes[0];
        let (x, y) = v.view(Plane::Axial, r).world_to_pixel(v.cursor);
        assert!((x - (r.w / 2) as i64).abs() <= 1 && (y - (r.h / 2) as i64).abs() <= 1);
    }

    #[test]
    fn auto_window_ignores_extremes() {
        let v = viewer();
        let (img, _) = mp2rage_phantom();
        let (lo, hi) = auto_window(&img);
        let (min, max) = img.range();
        let _ = v;
        assert!(
            lo > min && hi < max && hi > 3000.0,
            "{lo} {hi} ({min} {max})"
        );
    }
}

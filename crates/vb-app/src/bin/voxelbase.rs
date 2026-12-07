//! VoxelBase GPUI shell.
//!
//! Slice pixels come from `vb-render` (GPU if available, CPU otherwise) via
//! `Viewer::compose_panes`; this file lays out the glass UI from the design
//! canvas around them and maps input. Behaviour lives in `vb_app::Viewer`.

#[path = "voxelbase/atlas_layers.rs"]
mod atlas_layers;
#[path = "voxelbase/chrome.rs"]
mod chrome;
/// The one animation clock (docs/design/motion.md).
#[path = "voxelbase/clock.rs"]
mod clock;
#[path = "voxelbase/compact.rs"]
mod compact;
#[path = "voxelbase/compare_ui.rs"]
mod compare_ui;
#[path = "voxelbase/roi_ui.rs"]
mod roi_ui;
#[path = "voxelbase/compute_tools_ui.rs"]
mod compute_tools_ui;
#[path = "voxelbase/compute_ui.rs"]
mod compute_ui;
#[path = "voxelbase/qc_ui.rs"]
mod qc_ui;
#[path = "voxelbase/idle_column.rs"]
mod idle_column;
#[path = "voxelbase/cortex_ui.rs"]
mod cortex_ui;
#[path = "voxelbase/corr_ui.rs"]
mod corr_ui;
#[path = "voxelbase/depth_ui.rs"]
mod depth_ui;
#[path = "voxelbase/devices_ui.rs"]
mod devices_ui;
#[path = "voxelbase/share_ui.rs"]
mod share_ui;
#[path = "voxelbase/follow_ui.rs"]
mod follow_ui;
#[path = "voxelbase/scope_ui.rs"]
mod scope_ui;
#[path = "voxelbase/join_ui.rs"]
mod join_ui;
#[path = "voxelbase/dot_preview.rs"]
mod dot_preview;
#[path = "voxelbase/desk.rs"]
mod desk;
#[path = "voxelbase/drawer.rs"]
mod drawer;
#[path = "voxelbase/file_menu.rs"]
mod file_menu;
#[path = "voxelbase/folders.rs"]
mod folders;
#[path = "voxelbase/frames.rs"]
mod frames;
#[path = "voxelbase/fourd.rs"]
mod fourd;
#[path = "voxelbase/idle.rs"]
mod idle;
#[path = "voxelbase/laid_ui.rs"]
mod laid_ui;
#[path = "voxelbase/layers_ui.rs"]
mod layers_ui;
#[path = "voxelbase/layout_bar.rs"]
mod layout_bar;
#[path = "voxelbase/mesh_alone.rs"]
mod mesh_alone;
#[path = "voxelbase/motion.rs"]
mod motion;
#[path = "voxelbase/nav.rs"]
mod nav;
#[path = "voxelbase/palette.rs"]
mod palette;
#[path = "voxelbase/pointer_ui.rs"]
mod pointer_ui;
#[path = "voxelbase/recent_ui.rs"]
mod recent_ui;
#[path = "voxelbase/rows.rs"]
mod rows;
#[path = "voxelbase/save_keep.rs"]
mod save_keep;
#[path = "voxelbase/screenshot.rs"]
mod screenshot;
#[path = "voxelbase/start.rs"]
mod start;
#[path = "voxelbase/start_motion.rs"]
mod start_motion;
#[path = "voxelbase/subjects_ui.rs"]
mod subjects_ui;
#[path = "voxelbase/surface_ui.rs"]
mod surface_ui;
#[path = "voxelbase/swap.rs"]
mod swap;
#[path = "voxelbase/thresh_more.rs"]
mod thresh_more;
#[path = "voxelbase/map_more.rs"]
mod map_more;
#[path = "voxelbase/thresh_ui.rs"]
mod thresh_ui;
#[path = "voxelbase/transition.rs"]
mod transition;
#[path = "voxelbase/ui.rs"]
mod ui;
#[path = "voxelbase/view3d_ui.rs"]
mod view3d_ui;
#[path = "voxelbase/window_ui.rs"]
mod window_ui;
#[path = "voxelbase/workspace_menu.rs"]
mod workspace_menu;
#[path = "voxelbase/collab_switch.rs"]
mod collab_switch;
#[path = "voxelbase/act.rs"]
mod act;
#[path = "voxelbase/ctl_ui.rs"]
mod ctl_ui;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, ClickEvent, Context, Div,
    FocusHandle, Focusable, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, RenderImage, ScrollDelta, ScrollEvent, TitlebarOptions, Window,
    WindowBounds, WindowOptions, canvas, div, img, prelude::*, px, size,
};

use gpui::{SharedString, Stateful};
use nav::{Nav, SegChoice};
use ui::{INK, LIVE, SURFACE, TEXT, TEXT_2, TEXT_3, TEXT_4, c, ca, line};

/// Conflict hatching colour (matches `vb_app::CONFLICT_COLOR`).
const CONFLICT: u32 = 0xFF40C8;
const BRUSH_RADIUS_MIN: f64 = 0.2;
const BRUSH_RADIUS_MAX: f64 = 30.0;
const BRUSH_SCALE_POINTS: usize = 20;
const BRUSH_SCALE_PITCH: f32 = 8.0;
use vb_app::{BrushKind, Button, Layout, Rect, Session, Tool, Viewer};
use vb_core::{BrickSource, LabelSource};
use vb_layers::Method;
use vb_render::{
    Colormap, DEFAULT_POOL_BYTES, GpuContext, Image, Plane, SliceRenderer, View, render_cpu_overview,
    render_cpu_palette,
};

const USAGE: &str = "\
usage: voxelbase [IMAGE.nii[.gz|.zst] | DICOM_FILE | FOLDER] [FOLDER…] [options]

With no IMAGE the start screen is shown. A FOLDER (or a
BIDS dataset) opens the file navigator on it (` toggles it, ctrl/cmd+up/down
= previous / next image, ctrl/cmd+o = open another folder); edits of BIDS
images are saved to derivatives/voxelbase/. More FOLDERs join the
sidebar beside the first.

options:
  -l, --labels FILE      label / rim image on the same grid
      --overlay FILE     a statistical map as a layer over the image
      --mesh FILE        a surface or mesh as a MESH layer (OBJ / STL in
                         scanner millimetres; FreeSurfer surfaces placed
                         by their subject's mri/orig.mgz)
                         (repeatable; any grid)
      --cpu              force the CPU renderer (slices and 3D)
      --ctl              let `voxelbase ctl …` control this window (this run)
      --screenshot FILE  capture the start window, or render slices / dot preview to a PNG
      --dot-preview      open the standalone 2D / 3D dot preview
      --dot-xyz FILE     open the dot preview with a custom XYZ point set
      --size WxH         window / screenshot size in pixels (default 1200x900)
      --cache DIR        brick cache directory (default: $VOXELBASE_CACHE,
                         $XDG_CACHE_HOME/voxelbase or ~/.cache/voxelbase)
      --join URL         edit together via a voxelbase-server (vb://host:7878);
                         everyone who opened the same image + labels shares a room
      --name NAME        name shown to collaborators (default: $USER)
      --journal DIR      where offline edits are kept (default: <cache>/sessions)
      --author N         test device N (a fixed, public key: tests only; default: this device's key)
      --label-table FILE label names / colours (ITK-SNAP or FreeSurfer LUT;
                         default: <labels>.labels.txt next to the labels)
      --save FILE        where ctrl+s writes the labels (and the table)
                         (default: <labels>_edited.nii.gz or labels_edited.nii.gz)
  -h, --help

control a running window:  voxelbase ctl help   (docs/CTL.md)

view:  left click/drag = crosshair (navigate tool), right click/drag = crosshair,
       wheel = slice, ctrl+wheel or +/- = zoom, 0 = reset view,
       l = toggle labels, c = cycle colormap
edit:  v / b / a / g / o / i / f / p = navigate, brush, adaptive, geodesic, grow,
       shrink, fill, lasso (t cycles them); z = interpolate the active label
       between drawn slices; shift+click = straight line from the
       last stroke, alt+click = pick the label under the pointer,
       1-9 = label, e = erase, [ / ] = brush size, d = 2D/3D,
       k = keep other labels, esc = cancel stroke,
3D:    drag = rotate, wheel = zoom, click = crosshair to the surface point,
       s = show / hide, r = reset view, x = all labels / one rim label,
       w = full / half resolution mesh (half is the default above 8 M voxels),
       j = colour by labels / thickness / curvature,
       q = topology check, then jump from issue to issue
oblique: shift + right drag (or alt + arrows, 5°) tilts the pane's plane
       around the crosshair, \\ resets it
notes: ; = note at the crosshair (@name to address someone)
conflicts: n = next, m = keep mine, h = accept theirs (focused one, else all),
layers: y = cortical layers from the rim (1 CSF border, 2 WM border, 3 GM),
       u = equivolume / equidistant, , / . = fewer / more layers,
       ctrl+z = undo, ctrl+shift+z / ctrl+y = redo, ctrl+s = save labels";

/// Trackpad scroll distance (logical px) per slice.
const SCROLL_PIXELS: f32 = 20.0;

/// Room left for the transparent title bar (macOS traffic lights).
/// Width kept for the zoom number in a pane strip (fits "1.5×", "32×").
const ZOOM_SLOT: f32 = 34.0;

const TITLEBAR_INSET: f64 = if cfg!(target_os = "macos") { 28.0 } else { 0.0 };

/// Mini-map side, logical px.
const MINIMAP: f32 = 92.0;

struct Args {
    image: Option<PathBuf>,
    labels: Option<PathBuf>,
    overlays: Vec<PathBuf>,
    meshes: Vec<PathBuf>,
    cpu: bool,
    phantom: bool,
    dot_preview: bool,
    dot_xyz: Option<PathBuf>,
    screenshot: Option<PathBuf>,
    save: Option<PathBuf>,
    cache: Option<PathBuf>,
    join: Option<String>,
    name: String,
    journal: Option<PathBuf>,
    author: Option<u32>,
    label_table: Option<PathBuf>,
    size: (u32, u32),
    /// More folders, beside the first in the sidebar (board Folders).
    folders: Vec<PathBuf>,
    /// Listen for `voxelbase ctl` this run (board Ctl 01 A).
    ctl: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        image: None,
        labels: None,
        overlays: Vec::new(),
        meshes: Vec::new(),
        cpu: false,
        phantom: false,
        dot_preview: false,
        dot_xyz: None,
        screenshot: None,
        save: None,
        cache: None,
        join: None,
        journal: None,
        author: None,
        label_table: None,
        name: std::env::var("USER").unwrap_or_else(|_| "anonymous".into()),
        size: (1200, 900),
        folders: Vec::new(),
        ctl: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "-h" | "--help" => return Err(String::new()),
            "-l" | "--labels" => a.labels = Some(value(&arg)?.into()),
            "--overlay" => a.overlays.push(value(&arg)?.into()),
            "--mesh" => a.meshes.push(value(&arg)?.into()),
            "--cpu" => a.cpu = true,
            "--ctl" => a.ctl = true,
            "--phantom" => a.phantom = true, // Internal GUI and rendering tests.
            "--dot-preview" => a.dot_preview = true,
            "--dot-xyz" => {
                a.dot_preview = true;
                a.dot_xyz = Some(value(&arg)?.into());
            }
            "--screenshot" | "--screen-shot" => a.screenshot = Some(value(&arg)?.into()),
            "--save" => a.save = Some(value(&arg)?.into()),
            "--cache" => a.cache = Some(value(&arg)?.into()),
            "--join" => a.join = Some(value(&arg)?),
            "--name" => a.name = value(&arg)?,
            "--journal" => a.journal = Some(value(&arg)?.into()),
            "--label-table" => a.label_table = Some(value(&arg)?.into()),
            "--author" => {
                let n: u32 = value(&arg)?
                    .parse()
                    .map_err(|_| "--author expects a number")?;
                if n == 0 {
                    return Err("--author 0 is reserved".into());
                }
                a.author = Some(n);
            }
            "--size" => {
                let v = value(&arg)?;
                let (w, h) = v.split_once('x').ok_or("--size expects WxH")?;
                a.size = (
                    w.parse().map_err(|_| "bad width")?,
                    h.parse().map_err(|_| "bad height")?,
                );
            }
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s if a.image.is_none() => a.image = Some(s.into()),
            s if std::path::Path::new(s).is_dir() => a.folders.push(s.into()),
            s => return Err(format!("unexpected argument {s}")),
        }
    }
    Ok(a)
}

enum Backend {
    /// The renderer, and the viewer's display and palette generations its
    /// labels reflect.
    Gpu(Box<SliceRenderer>, u64, u64),
    Cpu,
}

type Panes = Vec<(Plane, Rect, Image)>;

struct WarmSlices {
    views: Vec<View>,
    images: Vec<Image>,
    display_generation: u64,
    palette_generation: u64,
}

impl Backend {
    fn new(source: Arc<dyn BrickSource>, viewer: &Viewer, force_cpu: bool) -> Self {
        if force_cpu {
            return Backend::Cpu;
        }
        let renderer = GpuContext::headless().and_then(|ctx| {
            let mut r = SliceRenderer::new(ctx, source, DEFAULT_POOL_BYTES)?;
            r.set_labels(Some(&*viewer.display()))?;
            Ok(r)
        });
        match renderer {
            Ok(r) => {
                eprintln!(
                    "renderer: GPU {} ({:?}), {} levels, {} brick slots",
                    r.adapter_info().name,
                    r.adapter_info().backend,
                    r.level_count(),
                    r.pool_slots()
                );
                Backend::Gpu(Box::new(r), viewer.display_generation, u64::MAX)
            }
            Err(e) => {
                eprintln!("renderer: CPU ({e})");
                Backend::Cpu
            }
        }
    }

    /// Render every slice view of `layout`. With `wait`, block until all
    /// bricks are resident. Returns the panes and how many bricks are still
    /// streaming in.
    fn panes(
        &mut self,
        viewer: &Viewer,
        layout: &Layout,
        wait: Option<Duration>,
    ) -> (Panes, usize) {
        match self {
            Backend::Gpu(r, ..) => {
                let views = viewer.views_in(layout);
                let res = r.prepare(&views, wait);
                // Every pane in one GPU round trip; a view the layout
                // composes beyond these is rendered on its own.
                let mut batch: Vec<Option<Image>> = match r.render_views(&views) {
                    Ok(images) => images.into_iter().map(Some).collect(),
                    Err(_) => vec![None; views.len()],
                };
                let panes = viewer.compose_panes(layout, |v: &View| {
                    let ready = views
                        .iter()
                        .position(|w| w == v)
                        .and_then(|i| batch[i].take())
                        .map(Ok);
                    ready.unwrap_or_else(|| r.render(v)).unwrap_or_else(|_| {
                        render_cpu_palette(
                            &*viewer.image,
                            Some(&*viewer.display()),
                            v,
                            &viewer.palette,
                        )
                    })
                });
                (panes, res.missing)
            }
            Backend::Cpu => {
                let display = viewer.display();
                let labels = viewer.show_labels.then_some(&*display);
                (
                    viewer.compose_panes(layout, |v| {
                        render_cpu_palette(&*viewer.image, labels, v, &viewer.palette)
                    }),
                    0,
                )
            }
        }
    }

    fn slots(&self) -> Option<usize> {
        match self {
            Backend::Gpu(r, ..) => Some(r.pool_slots()),
            Backend::Cpu => None,
        }
    }

    fn warm_slices(&mut self, views: &[View]) -> Option<Vec<Image>> {
        let Self::Gpu(renderer, ..) = self else {
            return None;
        };
        let ready = renderer.prepare(views, Some(Duration::from_millis(250)));
        let images = views
            .iter()
            .map(|view| renderer.render(view).ok())
            .collect();
        if ready.missing == 0 { images } else { None }
    }

    /// Push overlay changes (edits, previews, undo, layers) to the GPU.
    fn sync_labels(&mut self, viewer: &mut Viewer) {
        let dirty = viewer.take_label_updates();
        let Backend::Gpu(r, generation, palette) = self else {
            return;
        };
        if *palette != viewer.palette_generation {
            *palette = viewer.palette_generation;
            r.set_palette(&viewer.palette);
        }
        let result = if *generation != viewer.display_generation {
            // Labels <-> layers, or new layer parameters: upload everything.
            *generation = viewer.display_generation;
            r.set_labels(Some(&*viewer.display()))
        } else if !dirty.is_empty() {
            r.update_label_bricks(&*viewer.display(), dirty)
        } else {
            Ok(())
        };
        if let Err(e) = result {
            log::error!("labels: {e}");
        }
    }
}

fn to_render_image(img: Image) -> Arc<RenderImage> {
    let mut bgra = img.rgba;
    // Red and blue swapped a word at a time (it vectorises: half the time
    // of swapping bytes).
    for p in bgra.as_chunks_mut::<4>().0 {
        let x = u32::from_le_bytes(*p);
        *p = (x & 0xFF00_FF00 | (x & 0xFF) << 16 | (x >> 16) & 0xFF).to_le_bytes();
    }
    let buf = image::RgbaImage::from_raw(img.width, img.height, bgra).expect("frame size");
    Arc::new(RenderImage::new(vec![image::Frame::new(buf)]))
}

const LAYER_RAMP: [u32; 6] = [0x46226A, 0x335F86, 0x2B8A8C, 0x3FA787, 0x9CC94A, 0xE5D33A];

struct VoxelBase {
    viewer: Viewer,
    backend: Backend,
    /// Rendered slice views of the current frame.
    panes: Vec<(Plane, Rect, Arc<RenderImage>)>,
    /// The 3D surface view image, when shown.
    surface: Option<(Rect, Arc<RenderImage>)>,
    frame_size: (u32, u32),
    scale: f64,
    dirty: bool,
    /// The slices on screen were drawn at 1× while the views moved: draw
    /// them sharp once they stop.
    soft_panes: bool,
    /// Only the 3D view's camera moved: redraw it alone.
    surface_dirty: bool,
    focus: FocusHandle,
    scroll_accum: f32,
    save_path: PathBuf,
    /// File name and geometry for the header.
    title: String,
    geometry: String,
    /// The synthetic phantom is what is open (`--phantom`, tests only):
    /// the one time the header may name it.
    phantom: bool,
    /// (undo, redo) depth at the last save: anything else is unsaved.
    saved_at: (usize, usize),
    saved_tip: Option<vb_app::OpId>,
    /// One item of the desk shown alone in four views by a double click
    /// (FilesPicks P5 A); Esc or another double click goes back.
    desk_in: bool,
    saved_table: vb_app::LabelTable,
    /// Other files' unsaved edits, kept in memory (board SaveKeep 02 A).
    parked: std::collections::BTreeMap<PathBuf, save_keep::Parked>,
    /// SAVE's springs, its name field and the +N list (SaveKeep 03 A, 04 A).
    save_ui: save_keep::SaveUi,
    /// Feedback toast and its serial (to restart the animation / timer).
    toast: Option<(String, bool, u64)>,
    /// Label being renamed and the text typed so far.
    renaming: Option<(u16, String)>,
    /// A note being written.
    composing: Option<String>,
    /// IME composition (preedit) text, shown but not yet committed.
    preedit: String,
    /// Where the caret is in the text being typed: characters from its
    /// end, and which text that is ([`Self::typing_id`]); another text
    /// starts at its end.
    caret: (usize, u32),
    /// Notes board filter: 0 open, 1 addressed to me, 2 resolved.
    note_filter: u8,
    /// "X asked you to look" card: note, author, text, serial.
    ask: Option<(vb_app::OpId, String, String, u64)>,
    /// Quick (radial) menu: slot assignment, its file, the open ring.
    quick: vb_app::quick::QuickMenu,
    quick_path: PathBuf,
    menu: Option<vb_app::quick::OpenMenu>,
    menu_opened: clock::Instant,
    /// How the view area is divided (the header's layout bar, board Layouts).
    arrangement: vb_app::Arrangement,
    /// A DICOM series put the views in MOSAIC (board Mosaic 05 A): the
    /// arrangement it replaced, given back when an image that does not
    /// open in MOSAIC follows.
    mosaic_auto: Option<vb_app::Arrangement>,
    /// Folders whose DICOM the user moved out of MOSAIC: they open in the
    /// usual views from then on (this session).
    mosaic_declined: std::collections::HashSet<PathBuf>,
    /// The view that takes the large frame in 1+3 (and in 1+2 with 3D
    /// off), a slice or 3D; 3D here also makes SINGLE a page of 3D alone.
    /// Apart from the current view (`viewer.active_plane`): clicking a
    /// view makes it current, dragging its strip onto the large frame
    /// moves it here (board MainView B).
    main_view: vb_app::MainView,
    /// The left button went down on a view's title strip: until it comes
    /// up, the pointer drags that strip and leaves the crosshair alone.
    strip_held: bool,
    /// The view the large frame had before the last swap: it comes back
    /// when the large frame's view is dropped on the column.
    prev_main: Option<vb_app::MainView>,
    /// The view dot under the pointer (SINGLE's strip).
    view_dot_hover: Option<vb_app::MainView>,
    /// The strip pressed (view, frame, where), until it is picked up.
    strip_press: Option<(vb_app::MainView, usize, (f64, f64))>,
    /// A strip picked up and following the pointer (board SwapMotion).
    strip_drag: Option<swap::StripDrag>,
    /// A name going back to its strip after a drop on nothing.
    strip_return: Option<swap::StripReturn>,
    /// Frames gliding to their places after a swap.
    swap_glide: Option<swap::SwapGlide>,
    /// Whether the last frame gave 3D a frame (redraw when that changes).
    surface_framed: bool,
    /// The frames as last drawn: where they glide from when 3D comes or
    /// goes (board D3Reveal 03 A).
    last_frames: [Rect; 4],
    /// The 3D card's options opening and closing (D3Reveal 01 A).
    d3_fold: rows::Fold,
    /// The 3D card's closed line and options as last laid out, logical
    /// px: the heights the card moves between.
    d3_heights: std::rc::Rc<std::cell::Cell<(f32, f32)>>,
    /// Last pointer position, logical px.
    pointer: (f64, f64),
    toast_serial: u64,
    /// Bricks still streaming in for the current frame.
    streaming: usize,
    refresh_scheduled: bool,
    session: Option<Session>,
    /// Raw pixels of the panes and the 3D view (for frosted backdrops),
    /// and a counter bumped whenever they change.
    raw: Vec<(Rect, Image)>,
    raw_serial: u64,
    /// The file navigator and the open image's files.
    nav: Nav,
    image_path: Option<PathBuf>,
    /// The space each file says it is in, read once (board SpaceCheck).
    spaces: std::collections::HashMap<PathBuf, vb_app::space::Space>,
    /// (layer or mesh, base) pairs drawn although their spaces differ:
    /// "show anyway" holds for this pair only, not kept in the workspace
    /// (SpaceCheck 04 · 3).
    space_anyway: std::collections::HashSet<(PathBuf, PathBuf)>,
    /// Two PROC runs compared (board ProcCompare).
    compare: Option<compare_ui::CompareRun>,
    /// The 08 FILE page for the open image (formats.md §4C).
    file_info: Option<vb_app::fileinfo::FileInfo>,
    labels_path: Option<PathBuf>,
    /// Whether picking up a tool already tried to bring this image's
    /// segmentation in (once per image; Flows A).
    labels_offered: bool,
    /// The file compared side by side (PAIR) and the image it was beside:
    /// reopening that image brings it back (issue #19).
    pair_file: Option<(PathBuf, PathBuf, String)>,
    /// The image whose notes are kept on disk and what they were when
    /// last written (issue #20); None in a shared session.
    notes_kept: Option<(PathBuf, (usize, Option<vb_seg::OpId>))>,
    /// The file shown in the paired pane, when it is one (board PairView).
    pair_path: Option<PathBuf>,
    /// The default link turned over for this pair: linked although the
    /// spaces differ (PairView 03 A), or unlinked though unverified (#21).
    pair_anyway: bool,
    /// LAYERS' under row open on its WINDOW strip (board WindowLevel 02).
    window_open: bool,
    /// The strip's histogram, by the image it was made from.
    win_hist: Option<(usize, vb_app::window::Hist)>,
    /// What the press on the strip took, where, and the window then.
    win_grab: Option<(vb_app::window::Grab, usize, (f32, f32))>,
    /// DEPTH: the patch radius around the crosshair, mm (3, 5 or 10).
    depth_radius: f64,
    /// ON SURFACE: the current layer coloured onto the surfaces.
    on_surface: bool,
    /// A slab just opened: fit it once the layout is known (Walk 04).
    fit_slab_pending: bool,
    /// ON SURFACE: which of the five equivolume depths across the ribbon
    /// are read (first, last; board SurfStats 03′ A), and how they are
    /// combined; a drag across the DEPTH dots that is under way.
    surface_layers: (usize, usize),
    surface_combine: vb_app::meshes::Combine,
    surface_layers_drag: Option<usize>,
    /// What the surface colours were last made from.
    surface_key: Option<String>,
    /// How ON SURFACE reads the current layer (SurfStats 07): the way
    /// found, or why none.
    surface_route: Option<vb_app::surfroute::RouteCheck>,
    /// What each folder had laid on (board "Implicit"), the folder whose
    /// state is being written down, and how the segmentation was drawn
    /// before a brush was picked up.
    /// ` pressed over a drawn segmentation: Some(false) until it is held,
    /// Some(true) while it is flashed off (Walk 06).
    align_flash: Option<bool>,
    laid_memory: vb_app::laid::Memory,
    laid_root: Option<PathBuf>,
    seg_before_brush: Option<vb_app::laid::SegShow>,
    /// InstaCorr, while laid on (board InstaCorr).
    corr: Option<corr_ui::Corr>,
    /// ⌘-drag is moving the InstaCorr seed.
    corr_drag: bool,
    /// `--save` for the first file.
    save_override: Option<PathBuf>,
    cache: Option<PathBuf>,
    /// How to (re)join collaboration when another file is opened.
    session_opts: Option<vb_app::SessionOptions>,
    force_cpu: bool,
    /// GPU images no longer shown, freed a little later: GPUI may render
    /// again before flushing an image's upload, and freeing it then
    /// panics.
    stale: Vec<(std::time::Instant, Arc<RenderImage>)>, // clock: real
    /// Nothing opened yet: the start screen (or, with a folder, the
    /// loading panel) instead of the views.
    start: bool,
    /// Start screen ⇄ workspace change under way.
    scene: Option<transition::SceneRun>,
    /// What the screen shows during it (at rest: the workspace as is).
    stage: transition::Stage,
    /// The start screen was showing at the last frame.
    was_on_start: bool,
    /// Returning to the start screen: the workspace's chrome is leaving.
    leaving: bool,
    /// The page tab's highlight on its way to a new tab.
    tab_run: Option<transition::TabRun>,
    /// The inspector page shown at the last frame.
    shown_section: u8,
    /// When the shown page last changed (page.rise, on the shell clock).
    page_since: clock::Instant,
    recents: Vec<start::RecentInfo>,
    /// `--save`, for the first file opened.
    initial_save: Option<PathBuf>,
    /// ⌘K palette, its commands, options pinned to the tool card.
    palette: Option<palette::Palette>,
    commands: Vec<vb_app::commands::Command>,
    pins: Vec<vb_app::commands::Cmd>,
    /// The inspector section that is open (0 = none).
    open_section: u8,
    /// The ROI page: its source and cached table (board RoiTable).
    roi: roi_ui::RoiPage,
    /// The 04 page shows the known devices instead of its rows.
    devices: Option<devices_ui::DevicesView>,
    /// The image in focus, for starting a share session on it.
    image_source: Option<Arc<dyn vb_core::BrickSource>>,
    /// A share this device runs (its session is `session`).
    share: Option<vb_app::share::Sharing>,
    /// Sharing, while another file is open: the shared one's session goes
    /// on in the background (ShareScope Z1: the file is pinned).
    share_bg: Vec<share_ui::ShareBg>,
    /// The name of whoever's share this device joined.
    joined: Option<String>,
    /// Knocking on a share whose file is not here, then fetching its
    /// image (S2d); with the sharer's name.
    fetching: Option<(vb_app::share::Fetch, String)>,
    /// The title of an image opened from a share (it has no path here).
    remote_title: Option<String>,
    /// An image opened from a share (its cache row on the 04 page).
    remote: Option<Arc<vb_sync::RemoteImage>>,
    /// That row is open (sizes, clear).
    cache_open: bool,
    /// The 04 page's “given” list is open (ShareFiles 04).
    given_open: bool,
    /// Shares heard on the network, while the 04 page is open.
    nearby: Option<vb_app::share::Nearby>,
    /// The 04 page shows the nearby shares instead of its rows.
    nearby_open: bool,
    /// The 04 page's “share ›” is open: SCOPE and the rows under it
    /// (ShareFlow 06, ShareScope 02).
    share_open: bool,
    /// The share joined, as heard (its other rooms are knocked on the
    /// same way, ShareScope Z2).
    joined_share: Option<vb_app::share::Share>,
    /// A scope change that stops giving files someone may be in, waiting
    /// for a second click (Z4): the scope and how many.
    scope_confirm: Option<(vb_app::share::Scope, usize)>,
    /// As a joiner: the file of a subject or folder asked for, until its
    /// room is open.
    want_entry: Option<String>,
    /// As the sharer: files colleagues asked for, being read.
    opening: Vec<scope_ui::Opening>,
    /// Joined: the block of theirs the image being fetched is for.
    their_target: Option<u64>,
    /// Joined: their blocks on screen besides the focus, connected (J3).
    their_bg: Vec<join_ui::TheirBg>,
    /// …and those still coming.
    their_fetch: Vec<(u64, vb_app::share::Fetch)>,
    /// Joined: what the share gives, as last heard.
    their_scope: Option<vb_sync::ScopeWire>,
    /// Joined: the ⋯ of their file open, where (J3).
    their_menu: Option<(f32, f32)>,
    /// Joined: the file of their source last clicked, while it comes (J2).
    their_opening: Option<String>,
    share_error: Option<String>,
    /// The collaboration pump runs.
    pumping: bool,
    /// The name shown to others.
    my_name: String,
    inspector_scroll: gpui::ScrollHandle,
    /// The navigator's tree and the start page's recent list (their edge
    /// fades read where they are scrolled to).
    nav_scroll: gpui::ScrollHandle,
    start_scroll: gpui::ScrollHandle,
    /// The tool card shows its "more options".
    tool_more: bool,
    preferences: workspace_menu::Preferences,
    /// `voxelbase ctl` listening (board Ctl 01 A).
    ctl: Option<ctl_ui::CtlState>,
    workspace_menu_open: bool,
    workspace_menu_hover: Option<(&'static str, clock::Instant)>,
    brush_scale_hover: ui::DotHover,
    /// The image card's rows under the pointer (Views 01 A).
    image_rows: rows::RowLens<4>,
    /// The image card's inner width as last laid out (its rows fit it).
    image_card_w: std::rc::Rc<std::cell::Cell<f32>>,
    /// The header path's width as laid out (its end fades when it does
    /// not fit).
    crumbs_w: std::rc::Rc<std::cell::Cell<f32>>,
    /// The cursor card's readings glowing under the pointer: x, y, z,
    /// value, label (motion card `readout.glow`).
    readout_glow: [rows::Fold; 5],
    /// The image card's full file name opening under its name (card.name).
    name_reveal: rows::Fold,
    /// The inspector column folded to its rail (1) or open (0), this
    /// window's own (board Column A, motion card `column.fold`).
    column: rows::Fold,
    /// The compute window and its runs (boards Compute*).
    compute: compute_ui::Compute,
    idle_wake: idle_column::Wake,
    /// FILES stepping into a folder or out of it (folder.step), and where
    /// it was last drawn.
    folder_step: rows::Step,
    folder_seen: Option<(PathBuf, Option<String>)>,
    /// The fold handle's dot glowing under the pointer (`column.handle`).
    column_handle: rows::Fold,
    /// The header's layout bar opening under the pointer.
    layout_bar: rows::Fold,
    /// The image card's row details, for the open image (read once).
    image_detail: std::cell::RefCell<Option<(std::path::PathBuf, [String; 4])>>,
    brush_scale_drag: Option<gpui::Pixels>,
    /// A drag on the 3D card's light ball (its bounds at the press).
    light_drag: Option<gpui::Bounds<gpui::Pixels>>,
    /// The six sides offered under the 3D strip's word (board Look3D
    /// 07 C): where it opened.
    sides_menu: Option<(f32, f32)>,
    /// The 3D strip's ⋯ list open, where.
    export_3d_menu: Option<(f32, f32)>,
    /// The dot strip under the pointer and its dot (board Look3D 01 A).
    scrub_hover: Option<(SharedString, usize)>,
    /// The hovered strip's swell (the brush scale's hover).
    scrub_dot: ui::DotHover,
    /// The dot strip being dragged.
    scrub_drag: Option<view3d_ui::ScrubDrag>,
    /// How many meshes FS colouring last saw.
    fs_seen: usize,
    /// A file dragged over a view: the view's rect (logical px) and
    /// whether dropping makes a layer (else it goes into WORKSPACE).
    drop_zone: Option<((f32, f32, f32, f32), bool)>,
    drop_fold: rows::Fold,
    /// A layer row carried in LAYERS (board ThreshOn).
    layer_carry: Option<thresh_ui::LayerCarry>,
    /// A layer settling under another or coming out.
    nest: Option<thresh_ui::Nest>,
    /// The views fading between the looks before and after a hang.
    cut_fade: Option<clock::Instant>,
    /// The frame pair list's lit frames gliding from where they were.
    frame_glide: Option<(clock::Instant, [f32; 2])>,
    /// The frame columns' scroll and the lit frame each was kept around,
    /// for layer `.0` (LayersTidy 02 A).
    frame_scroll: std::cell::Cell<(usize, [(f32, usize); 2])>,
    /// Turning collaboration off asks first (CollabSwitch 04 A).
    collab_asking_off: bool,
    /// The threshold's details open under THRESHOLD (board ThreshMore 01
    /// A), on their way (05 A), and their height when open.
    thresh_open: bool,
    thresh_fold: rows::Fold,
    thresh_heights: std::rc::Rc<std::cell::Cell<f32>>,
    /// WORKSPACE's blocks folding open under its title (BrowseKeep 06 A,
    /// the threshold details' fold), and their height when open.
    desk_fold: rows::Fold,
    desk_heights: std::rc::Rc<std::cell::Cell<f32>>,
    /// MAP's list open under ⋯ (board ColorMaps 01 B), on its way, and
    /// its height when open; the map chosen while another is pointed at
    /// in the list (R2); the maps used last and the user's own.
    map_open: bool,
    map_fold: rows::Fold,
    map_heights: std::rc::Rc<std::cell::Cell<f32>>,
    /// LAYERS' ATLAS group open or folded to a line (LayersTidy 01 A).
    atlas_fold: rows::Fold,
    atlas_heights: std::rc::Rc<std::cell::Cell<f32>>,
    map_peek: Option<vb_render::OverlayMap>,
    colormaps: vb_app::colormaps::Colormaps,
    /// A colour map being made under "Mine" (ColorMaps 04 A).
    map_edit: Option<map_more::MapEdit>,
    /// A number being typed in place (ThreshMore 04 A).
    num_edit: Option<thresh_more::NumEdit>,
    /// The surface statistic chosen in LAYERS (its name without the
    /// hemisphere): its threshold strip shows.
    surface_map: Option<String>,
    /// CORTEX: the label list open in the card (board SegLayer 03′ A2).
    cortex_list: rows::Reveal,
    /// The region pointer and its atlases (board Pointer).
    regions: pointer_ui::Regions,
    /// atlases.json read and the atlases looked for.
    regions_started: bool,
    /// CORTEX: the next click on a slice picks the label to layer.
    cortex_dropper: bool,
    /// The segmentation the layered labels were chosen for.
    cortex_for: Option<Option<PathBuf>>,
    /// The segmentation's labels and voxel counts, for the segmentation
    /// and brick count they were counted at.
    #[allow(clippy::type_complexity)]
    cortex_present: std::cell::RefCell<Option<((Option<PathBuf>, u64, usize), vb_app::cortex::Counts)>>,
    /// IN 3D: the segmentation's labels folded under its head.
    seg_folded: bool,
    /// IN 3D's LEVELS group folded.
    levels_folded: bool,
    compact: compact::Compact,
    /// The workspace ⇄ compact screen fold.
    fold: transition::Fold,
    warming_start_backend: bool,
    warm_start_slices: Option<WarmSlices>,
    /// Mini-map images per pane (while zoomed in), and a drag on one.
    minimaps: Vec<(Plane, Arc<RenderImage>)>,
    /// The mini maps last drawn, with what they were drawn from (view,
    /// image, palette generation): drawn again only when that changes.
    minimap_cache: Vec<(View, usize, u64, Image)>,
    minimap_drag: bool,
    window_title: String,
    chrome_applied: bool,
    /// The open image is a 4D series.
    fourd: Option<fourd::FourD>,
    /// Rhythm: motifs playing over the seams (see `motion`).
    motion: motion::Motion,
    /// Space kept free at the top for the macOS title bar (0 in full
    /// screen, where there is none).
    top_inset: f64,
    /// The inspector page to return to when a note is cancelled.
    note_return: Option<u8>,
    /// Where the pointer just passed in the reserve area (window px, when).
    fill_touches: Vec<(f32, f32, clock::Instant)>,
    /// Wordmark hover animation: when the pointer arrived, its seed and
    /// when it left.
    logo: Option<(clock::Instant, u64, Option<clock::Instant>)>,
    start_motion: start_motion::StartMotion,
    /// The quick ring's blurred backdrop and what it was computed for.
    ring_backdrop: Option<((i64, i64, u64), Arc<RenderImage>)>,
}

impl Focusable for VoxelBase {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

type Listener<E> = Box<dyn Fn(&E, &mut Window, &mut App)>;

impl VoxelBase {
    fn warm_start_backend(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.start || self.nav.ws.is_some() || !matches!(self.backend, Backend::Gpu(..)) {
            return;
        }
        let scale = f64::from(window.scale_factor());
        let viewport = window.viewport_size();
        let w = (f64::from(f32::from(viewport.width)) * scale).round() as u32;
        let h = (f64::from(f32::from(viewport.height)) * scale).round() as u32;
        let views = self.viewer.views_in(&self.layout_at(w, h, scale));
        let display_generation = self.viewer.display_generation;
        let palette_generation = self.viewer.palette_generation;
        self.backend.sync_labels(&mut self.viewer);
        let mut backend = std::mem::replace(&mut self.backend, Backend::Cpu);
        self.warming_start_backend = true;
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let (backend, cache) = cx
                .background_executor()
                .spawn(async move {
                    let cache = backend.warm_slices(&views).map(|images| WarmSlices {
                        views,
                        images,
                        display_generation,
                        palette_generation,
                    });
                    (backend, cache)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !std::mem::take(&mut this.warming_start_backend) {
                    return;
                }
                this.backend = backend;
                if this.start {
                    this.warm_start_slices = cache;
                } else {
                    if let Backend::Gpu(_, generation, _) = &mut this.backend {
                        // CPU fallback may have consumed incremental edits.
                        *generation = u64::MAX;
                    }
                    this.retry_render(cx, transition::total(transition::Scene::Enter));
                }
            });
        })
        .detach();
    }

    fn retry_render(&mut self, cx: &mut Context<Self>, seconds: f64) {
        if self.refresh_scheduled {
            return;
        }
        self.refresh_scheduled = true;
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            cx.background_executor()
                .timer(Duration::from_secs_f64(seconds))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.refresh_scheduled = false;
                this.changed(cx);
            });
        })
        .detach();
    }

    pub(crate) fn layout(&self) -> Layout {
        self.layout_at(self.frame_size.0, self.frame_size.1, self.scale)
    }

    fn layout_at(&self, width: u32, height: u32, scale: f64) -> Layout {
        self.layout_with_column(width, height, scale, self.column_fold() as f64)
    }

    /// How far the inspector is folded to its rail, as drawn (0 … 1).
    fn column_fold(&self) -> f32 {
        self.column.eased(self.motion.reduced)
    }

    /// Fold the inspector column to its rail, or open it (board Column A).
    pub(crate) fn toggle_column(&mut self) {
        let folded = !self.column.target();
        self.column.set(folded);
        if self.motion.reduced {
            self.column.snap(folded);
        }
        self.dirty = true;
    }

    fn layout_with_column(&self, width: u32, height: u32, scale: f64, column: f64) -> Layout {
        let at = |timeline: f64| {
            Layout::with_reveal(
                width,
                height,
                scale,
                self.navigator_reveal(),
                column,
                self.top_inset,
                timeline,
            )
            .arranged(self.shown_arrangement(), self.layout_main())
            .without_surface(
                !self.surface_in_layout(),
                self.layout_main()
                    .plane()
                    .unwrap_or(self.viewer.active_plane),
            )
            .with_strip(self.viewer.strip)
        };
        match &self.fourd {
            // The open time drawer.
            // The open time drawer: at most 45 % of the height, so the
            // views keep their room.
            Some(f) if f.drawer.page.is_some() => {
                let logical = height as f64 / scale;
                at(drawer::DRAWER_H.min(((logical - 160.0) * 0.45).max(140.0)))
            }
            // The timeline is as tall as its rows of dots need.
            Some(f) if f.sample_mode => {
                let w = at(fourd::TIMELINE_FOLDED_H).timeline.w as f64 / scale;
                at(fourd::timeline_height(w, f.series.frames, f.table_rows()))
            }
            Some(_) => at(fourd::TIMELINE_FOLDED_H),
            None => at(0.0),
        }
    }

    /// How far the shown page has risen into place (page.rise), 0..1.
    fn page_rise(&self) -> f32 {
        if !self.motion.transitions() {
            return 1.0;
        }
        let k = self.page_since.elapsed().as_secs_f64() / vb_app::motion::PAGE_RISE.secs();
        vb_app::ease::SETTLE.at(k.clamp(0.0, 1.0)) as f32
    }

    /// Trace tests (motion.md §2.3): the animated values of this frame,
    /// as seen: an element not on the screen shown has opacity 0, and its
    /// offset counts only as much as it is visible (DESIGN §14.13).
    fn probe_motion(&self) {
        if !ui::probing() {
            return;
        }
        let mut st = self.stage;
        // Which screen is shown, decided as `render` decides it.
        let on_start = self.start && self.nav.ws.is_none() && self.nav.opening.is_none();
        st.start = match self.scene {
            Some(_) => st.start,
            None => on_start,
        };
        if self.scene.is_none() && st.start {
            // The wordmark rests in its place on the start screen.
            st.mark = 0.0;
        }
        let compact = self.compact.active && !self.fold.moving() && !st.start;
        let workspace = !st.start && !compact;
        for (id, l, shown) in [
            ("frames", st.frames, workspace),
            ("header", st.header, workspace),
            ("rail", st.rail, workspace),
            ("inspector", st.inspector, workspace),
            ("footer", st.footer, workspace),
            ("start-left", st.start_left, st.start),
            ("start-recent", st.start_recent, st.start),
            ("start-footer", st.start_footer, st.start),
        ] {
            let o = if shown { l.o } else { 0.0 };
            ui::probe_anim(id, &[("o", o), ("dx", l.dx * o), ("dy", l.dy * o)]);
        }
        ui::probe_anim(
            "stage",
            &[
                ("mark", st.mark),
                ("fold", self.fold.value()),
                ("start", st.start as u8 as f32),
                ("images", st.images as u8 as f32),
            ],
        );
        let (drawer, run) = self.nav.drawer_run.as_ref().map_or(
            (if self.nav.open { 1.0 } else { 0.0 }, 1.0),
            |run| {
                let card = if run.opening {
                    vb_app::motion::FILES_OPEN.secs()
                } else {
                    vb_app::motion::FILES_CLOSE.secs()
                };
                (
                    run.opacity_at(run.elapsed()),
                    (run.elapsed() / card).min(1.0) as f32,
                )
            },
        );
        ui::probe_anim("files", &[("o", drawer), ("run", run)]);
        let tab = self.tab_run.map_or(1.0, |r| r.progress());
        ui::probe_anim("tab", &[("p", tab), ("open", self.open_section as f32)]);
        ui::probe_anim("page", &[("rise", self.page_rise())]);
        // Phrases: the phase of the save cadence; the idle drift.
        let cadence = motion::Motion::playing(&self.motion.cadence).map_or(1.0, |(_, p)| p as f32);
        ui::probe_anim("cadence", &[("p", cadence)]);
        ui::probe_anim(
            "breath",
            &[("phase", motion::breath_phase(ui::clock()).fract() as f32)],
        );
        let drift = self.motion.drifting().map_or(0.0, |d| d as f32);
        ui::probe_anim("drift", &[("secs", drift)]);
        // Phrases, responses and loops: only while they play, so a trace
        // lists what moves.
        if let Some((_, p)) = motion::Motion::playing(&self.motion.arrive) {
            ui::probe_anim("arrive", &[("p", p as f32)]);
        }
        if let Some((_, p)) = motion::Motion::playing(&self.motion.notice) {
            ui::probe_anim("notice", &[("p", p as f32)]);
        }
        if let Some((_, p, _)) = self.motion.leaving() {
            ui::probe_anim("crumb-leave", &[("p", p as f32)]);
        }
        let idle_len = vb_app::motion::WORDMARK_IDLE.secs();
        if let Some((_, t)) = self.motion.idle_mark(idle_len) {
            ui::probe_anim("wordmark-idle", &[("p", (t / idle_len) as f32)]);
        }
        if let Some((_, p, _, _)) = self.motion.reverting() {
            ui::probe_anim("revert", &[("p", p as f32)]);
        }
        for (id, h) in [
            ("dots-hover", Some(&self.brush_scale_hover)),
            ("dots-hover-timeline", self.fourd.as_ref().map(|f| &f.hover)),
        ] {
            if let Some(p) = h.and_then(|h| h.phase()).filter(|p| *p < 1.0) {
                ui::probe_anim(id, &[("p", p)]);
            }
        }
        if let Some(p) = self.image_rows.trace() {
            ui::probe_anim("card-rows", &[("p", p)]);
        }
        if let Some(p) = self.layout_bar.trace() {
            ui::probe_anim("layout-bar", &[("p", p)]);
        }
        if let Some(p) = self.d3_fold.trace() {
            ui::probe_anim("d3-fold", &[("p", p)]);
        }
        if let Some(p) = self.name_reveal.trace() {
            ui::probe_anim("card-name", &[("p", p)]);
        }
        if let Some(p) = self.column.trace() {
            ui::probe_anim("column-fold", &[("p", p)]);
        }
        if let Some(p) = self.column_handle.trace() {
            ui::probe_anim("column-handle", &[("p", p)]);
        }
        if let Some(p) = self
            .readout_glow
            .iter()
            .filter_map(|g| g.trace())
            .reduce(f32::max)
        {
            ui::probe_anim("readout-glow", &[("p", p)]);
        }
        if let Some((_, since)) = self.workspace_menu_hover {
            let p = since.elapsed().as_secs_f64() / vb_app::motion::MENU_DOTS.secs();
            if p < 1.0 {
                ui::probe_anim("menu-dots", &[("p", p as f32)]);
            }
        }
        if let Some((_, _, t)) = self.fill_touches.last() {
            let p = t.elapsed().as_secs_f64() / motion::touch_life();
            if p < 1.0 {
                ui::probe_anim("fill-touch", &[("p", p as f32)]);
            }
        }
        if let Some(p) = self
            .nav
            .arrived
            .as_ref()
            .and_then(|(_, rows)| rows.first())
            .and_then(|p| self.row_arrival(p))
            .filter(|p| *p < 1.0)
        {
            ui::probe_anim("rows", &[("p", p)]);
        }
        if let Some((start, _, None)) = self.logo {
            let cycle = vb_app::wordmark::CYCLE;
            ui::probe_anim(
                "wordmark",
                &[(
                    "phase",
                    (start.elapsed().as_secs_f64() % cycle / cycle) as f32,
                )],
            );
        }
        if st.start && self.motion.ambient && !self.motion.reduced {
            ui::probe_anim("waves", &[("phase", self.start_motion.wave_phase() as f32)]);
        }
        if compact {
            let beat2 = vb_app::rhythm::TEMPO.beat() * 2.0;
            ui::probe_anim(
                "compact-wait",
                &[
                    ("o", self.compact.wait_strength()),
                    ("phase", (ui::clock() / beat2).fract() as f32),
                ],
            );
        }
        if st.start {
            let s = self.scale as f32;
            let l =
                start::StartLayout::new(self.frame_size.0 as f32 / s, self.frame_size.1 as f32 / s);
            ui::probe_anim(
                "start-size",
                &[("reveal", l.reveal), ("recent", l.recent_reveal)],
            );
        }
    }

    /// Trace tests: follow the step file, advancing the manual clock by
    /// each new step and redrawing.
    fn start_step_pipe(&self, cx: &mut Context<Self>) {
        static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let Some(file) = clock::step_file() else {
            return;
        };
        if STARTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let mut last = 0u64;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(5))
                    .await;
                let text = std::fs::read_to_string(&file).unwrap_or_default();
                let mut advanced = false;
                for line in text.lines() {
                    let mut parts = line.split_whitespace();
                    let (Some(n), Some(secs)) = (
                        parts.next().and_then(|n| n.parse::<u64>().ok()),
                        parts.next().and_then(|s| s.parse::<f64>().ok()),
                    ) else {
                        continue;
                    };
                    if n > last {
                        clock::advance(Duration::from_secs_f64(secs.max(0.0)));
                        last = n;
                        advanced = true;
                    }
                }
                if advanced {
                    ui::probe_step(last);
                    let alive = this.update(cx, |this: &mut VoxelBase, cx| {
                        this.dirty = true;
                        this.surface_dirty = true;
                        cx.notify();
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            }
        })
        .detach();
    }

    /// The large view as it can be drawn: 3D only while there is 3D to
    /// draw, else the current slice takes its place.
    fn main_drawn(&self) -> vb_app::MainView {
        match self.main_view {
            vb_app::MainView::Surface if !self.surface_in_layout() => {
                vb_app::MainView::Slice(self.viewer.active_plane)
            }
            m => m,
        }
    }

    /// The view the arrangement is built around: the large frame of 1+3
    /// and 2×2 (with 3D off); in SINGLE 3D when it is the large view,
    /// else the current slice; in MONTAGE and PAIR the current slice.
    fn layout_main(&self) -> vb_app::MainView {
        use vb_app::{Arrangement::*, MainView};
        match (self.shown_arrangement(), self.main_drawn()) {
            (Quad | Main, m) => m,
            (Single, MainView::Surface) => MainView::Surface,
            _ => MainView::Slice(self.viewer.active_plane),
        }
    }

    /// The view in the large frame, when the arrangement has one: 1+3, or
    /// 2×2 with no 3D to draw (1+2).
    fn big_frame(&self) -> Option<vb_app::MainView> {
        use vb_app::Arrangement::{Main, Quad};
        match self.arrangement {
            Main => Some(self.main_drawn()),
            Quad if !self.surface_in_layout() => Some(self.main_drawn()),
            _ => None,
        }
    }

    /// After an image opens: a DICOM series goes into MOSAIC in its
    /// acquisition plane (board Mosaic 05 A), unless its folder was taken
    /// out of it; anything else gives back the views MOSAIC replaced.
    pub(crate) fn mosaic_default(&mut self) {
        let path = self.image_path.clone();
        let found = path.as_ref().and_then(|p| {
            self.nav
                .ws
                .iter()
                .chain(&self.nav.more)
                .find_map(|ws| ws.find(p).map(|i| (ws.root.clone(), ws.images[i].clone())))
        });
        let plane = found
            .as_ref()
            .filter(|(root, _)| !self.mosaic_declined.contains(root))
            .and_then(|(_, e)| mosaic_plane(Some(e), &self.viewer));
        match plane {
            Some(p) => {
                if self.arrangement != vb_app::Arrangement::Montage {
                    self.mosaic_auto.get_or_insert(self.arrangement);
                    self.arrangement = vb_app::Arrangement::Montage;
                }
                self.viewer.active_plane = p;
            }
            None => {
                if let Some(prev) = self.mosaic_auto.take()
                    && self.arrangement == vb_app::Arrangement::Montage
                {
                    self.arrangement = prev;
                }
            }
        }
    }

    /// Divide the view area another way (the header's layout bar).
    pub(crate) fn set_arrangement(&mut self, a: vb_app::Arrangement, cx: &mut Context<Self>) {
        // Another layout leaves the subjects' grid (its glyph stays).
        if self.subjects_leave() && self.arrangement == a {
            cx.notify();
            return;
        }
        if self.arrangement == a {
            return;
        }
        // Out of a MOSAIC a DICOM series chose: its folder keeps the
        // views the user picks.
        if self.mosaic_auto.take().is_some()
            && let Some(ws) = &self.nav.ws
        {
            self.mosaic_declined.insert(ws.root.clone());
        }
        self.arrangement = a;
        // Choosing 1+3 puts the current slice in the large frame, unless
        // 3D is there (dragged there, it stays, also for SINGLE).
        if a == vb_app::Arrangement::Main && self.main_view != vb_app::MainView::Surface {
            self.main_view = vb_app::MainView::Slice(self.viewer.active_plane);
        }
        if a == vb_app::Arrangement::Pair
            && self.viewer.overlays.is_empty()
            && self.viewer.pair.is_none()
        {
            let t = self.tr(
                "PAIR 把当前图层或一个文件放在影像旁边：先加一个图层，或在文件的 ⋯ 里选“并排比较”。",
                "PAIR shows the current layer or a file beside the image: add a layer, or choose Compare side by side in a file's ⋯ menu.",
            );
            self.show_toast(t.into(), false, cx);
        }
        self.dirty = true;
        self.surface_dirty = true;
        cx.notify();
    }

    /// Only the 3D camera moved (turn, zoom): the slices stay as they are.
    fn surface_moved(&mut self, cx: &mut Context<Self>) {
        self.surface_dirty = true;
        cx.notify();
    }

    /// The space `path` says it is in, read once.
    fn space_of(&mut self, path: &std::path::Path) -> vb_app::space::Space {
        if let Some(s) = self.spaces.get(path) {
            return s.clone();
        }
        let s = vb_app::space::of_path(path);
        self.spaces.insert(path.to_path_buf(), s.clone());
        s
    }

    /// A layer's or mesh's space against the base image's (board
    /// SpaceCheck 02): the agreement and both spaces, from what was read;
    /// None without a base or a file.
    pub(crate) fn space_against(
        &self,
        path: Option<&std::path::Path>,
    ) -> Option<(vb_app::space::Agree, &vb_app::space::Space, &vb_app::space::Space)> {
        let base = self.image_path.as_deref().filter(|_| !self.viewer.mesh_only)?;
        let (b, l) = (self.spaces.get(base)?, self.spaces.get(path?)?);
        Some((vb_app::space::agree(b, l), l, b))
    }

    /// Whether `path` is drawn over this base although its space differs.
    pub(crate) fn space_shown_anyway(&self, path: &std::path::Path) -> bool {
        self.image_path
            .as_ref()
            .is_some_and(|b| self.space_anyway.contains(&(path.to_path_buf(), b.clone())))
    }

    /// Draw `path` over this base anyway, or hold it back again.
    pub(crate) fn toggle_space_anyway(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(base) = self.image_path.clone() else { return };
        let key = (path, base);
        if !self.space_anyway.remove(&key) {
            self.space_anyway.insert(key);
        }
        self.viewer.meshes_generation += 1;
        self.changed(cx);
    }

    /// Hold back the layers and meshes whose space is not the base's, and
    /// let them back when it is again (board SpaceCheck 02 A, 04): run
    /// before each frame, reading each file's space once.
    /// Write the image's notes when they changed (issue #20): only alone,
    /// and only for the image they were read for.
    fn keep_notes(&mut self) {
        if self.session.is_some() {
            self.notes_kept = None;
            return;
        }
        let Some((image, sig)) = &mut self.notes_kept else {
            return;
        };
        if self.image_path.as_ref() != Some(image) {
            return;
        }
        let now = vb_app::local_notes::signature(&self.viewer);
        if now != *sig {
            *sig = now;
            if let Err(e) = vb_app::local_notes::save(image, &self.viewer) {
                let t = format!("{}{e}", self.tr("注释没能存下：", "Notes not saved: "));
                self.viewer.notice = Some(t);
            }
        }
    }

    /// Show `volume` from `path` beside the image (PAIR): its own window,
    /// linked only when both say the same space or one says nothing
    /// (board PairView 02, 03 A).
    pub(crate) fn show_pair(&mut self, name: String, volume: std::sync::Arc<vb_core::Volume<f32>>, path: Option<PathBuf>) {
        if self.pair_path != path {
            self.pair_anyway = false;
        }
        self.pair_path = path;
        self.viewer.set_pair(name, volume);
        self.settle_pair_link();
    }

    /// The paired pane linked or on its own, by the two spaces.
    pub(crate) fn settle_pair_link(&mut self) {
        let differ = match (self.image_path.clone(), self.pair_path.clone()) {
            (Some(b), Some(p)) => {
                let (bs, ps) = (self.space_of(&b), self.space_of(&p));
                vb_app::space::agree(&bs, &ps) == vb_app::space::Agree::Differ
            }
            _ => false,
        };
        // `pair_anyway` turns the default over: different spaces linked
        // anyway, an unverified space unlinked (issue #21).
        self.viewer.link_pair(differ == self.pair_anyway);
    }

    /// The line along the paired pane's foot (PairView 02, 03 A): why it
    /// is not linked, with "link anyway"; or that a space is unverified.
    fn pair_space_line(&self, layout: &Layout, cx: &mut Context<Self>) -> Option<AnyElement> {
        let r = layout.pair;
        if r.w == 0 || self.viewer.pair.is_none() {
            return None;
        }
        let (agree, pair, base) = self.space_against(self.pair_path.as_deref())?;
        let (say, act) = match agree {
            vb_app::space::Agree::Same => return None,
            vb_app::space::Agree::Unknown => {
                // Unverified: linked, as one that says nothing is; it can
                // be unlinked (issue #21).
                let (state, act) = if self.pair_anyway {
                    (self.tr("不联动", "not linked"), self.tr("联动", "link"))
                } else {
                    (self.tr("联动", "linked"), self.tr("不联动", "unlink"))
                };
                (format!("{} · {state}", self.tr("空间?", "space?")), Some(act))
            }
            vb_app::space::Agree::Differ => {
                let (state, act) = if self.pair_anyway {
                    (self.tr("仍然联动", "linked anyway"), self.tr("不联动", "unlink"))
                } else {
                    (self.tr("不联动", "not linked"), self.tr("仍然联动", "link anyway"))
                };
                (format!("{} ≠ {} · {state}", pair.words(), base.words()), Some(act))
            }
        };
        let s = self.scale as f32;
        let lp = |v: u32| px(v as f32 / s);
        Some(
            div()
                .absolute()
                .left(lp(r.x) + px(8.0))
                .w(lp(r.w) - px(16.0))
                .top(lp(r.y + r.h) - px(20.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(ui::mono(say, 9.0).text_color(c(TEXT_3))),
                )
                .children(act.map(|t| {
                    compute_ui::link("pair-link".into(), t).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.pair_anyway = !this.pair_anyway;
                            this.settle_pair_link();
                            this.dirty = true;
                            this.changed(cx);
                        },
                    ))
                }))
                .into_any_element(),
        )
    }

    /// After an image is in: its notes kept from before (issue #20).
    pub(crate) fn bring_back_notes(&mut self) {
        self.notes_kept = None;
        if self.session.is_some() {
            return;
        }
        let Some(image) = self.image_path.clone() else {
            return;
        };
        vb_app::local_notes::load(&image, &mut self.viewer);
        self.notes_kept = Some((image, vb_app::local_notes::signature(&self.viewer)));
    }

    fn check_spaces(&mut self) {
        let base = self.image_path.clone().filter(|_| !self.viewer.mesh_only);
        let paths: Vec<PathBuf> = base
            .iter()
            .cloned()
            .chain(self.viewer.overlays.iter().filter_map(|l| l.path.clone()))
            .chain(self.viewer.meshes.iter().map(|m| m.path.clone()))
            .collect();
        for p in &paths {
            self.space_of(p);
        }
        let held = |this: &Self, p: Option<&std::path::Path>| {
            p.is_some_and(|p| {
                matches!(this.space_against(Some(p)), Some((vb_app::space::Agree::Differ, ..)))
                    && !this.space_shown_anyway(p)
            })
        };
        let layers: Vec<bool> = self.viewer.overlays.iter().map(|l| held(self, l.path.as_deref())).collect();
        let meshes: Vec<bool> = self.viewer.meshes.iter().map(|m| held(self, Some(&m.path))).collect();
        let mut changed = false;
        for (l, h) in self.viewer.overlays.iter_mut().zip(layers) {
            changed |= l.held != h;
            l.held = h;
        }
        let mut mesh_changed = false;
        for (m, h) in self.viewer.meshes.iter_mut().zip(meshes) {
            mesh_changed |= m.held != h;
            m.held = h;
        }
        if mesh_changed {
            self.viewer.meshes_generation += 1;
        }
        if changed || mesh_changed {
            self.dirty = true;
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        // Send local edits and cursor moves right away.
        if let Some(s) = &mut self.session {
            s.pump(&mut self.viewer);
        }
        cx.notify();
    }

    /// A click handler that edits the viewer and redraws.
    fn act(
        cx: &mut Context<Self>,
        f: impl Fn(&mut Viewer) + 'static,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
            f(&mut this.viewer);
            this.changed(cx);
        })
    }

    fn device_pos(window: &Window, p: gpui::Point<gpui::Pixels>) -> (f64, f64) {
        let s = window.scale_factor() as f64;
        (f32::from(p.x) as f64 * s, f32::from(p.y) as f64 * s)
    }

    /// Layer computation progress, as shown (the UI lint can pin it with
    /// `VOXELBASE_PROBE_PROGRESS` to check the busy states' layout).
    fn layers_progress(&self) -> Option<f32> {
        ui::forced_progress().or(self.viewer.layers_progress())
    }

    /// The 3D mesh is being rebuilt (as shown).
    fn meshing(&self) -> bool {
        ui::forced_progress().is_some() || self.viewer.surface.building()
    }

    /// The thickness map is being computed (as shown).
    fn thickness_busy(&self) -> bool {
        ui::forced_progress().is_some() || self.viewer.thickness_building()
    }

    fn unsaved(&self) -> bool {
        self.seg_unsaved() || self.viewer.surface_rois_dirty() > 0
    }

    /// Whether the segmentation (or its table) differs from what was
    /// saved. The redo stack is not compared: undoing back to the saved
    /// step is the saved state again; a branch after it changes the tip.
    fn seg_unsaved(&self) -> bool {
        self.viewer.seg.undo_depth() != self.saved_at.0
            || self.viewer.seg.undo_tip() != self.saved_tip
            || self.viewer.seg.table != self.saved_table
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        // Surface regions go to the subject's own voxelbase/ folder, never
        // FreeSurfer's label/ (board I3DConflicts 21, §7.52).
        let had_rois = self.viewer.surface_rois_dirty() > 0;
        if had_rois {
            match self.viewer.save_surface_rois() {
                Ok(n) => {
                    let word = self.tr("区域已保存", "Regions saved");
                    self.show_toast(format!("{word} · {n}"), true, cx);
                }
                Err(e) => {
                    let prefix = self.tr("保存失败", "Save failed");
                    self.show_toast(format!("{prefix}: {e}"), false, cx);
                    return;
                }
            }
        }
        // Meshes alone: no segmentation to write (board MeshAlone). Only
        // regions changed: the segmentation is not written either, so a
        // FreeSurfer folder gets no empty one beside its volumes (§7.58).
        if self.viewer.mesh_only || (had_rois && !self.seg_unsaved()) {
            return;
        }
        // A new segmentation never lands on an earlier one: with nothing
        // loaded, an existing target gets a fresh name beside it.
        if self.labels_path.is_none() && self.save_override.is_none() {
            self.save_path = vb_app::files::fresh_beside(&self.save_path);
        }
        // Labels, and the table next to them (rim.nii.gz → rim.labels.txt).
        // BIDS: derivatives/voxelbase/… with its dataset_description.json.
        let table = vb_app::label_table_path(&self.save_path);
        if let Some(dir) = self
            .save_path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            && let Err(e) = std::fs::create_dir_all(dir)
                .and_then(|()| vb_app::files::ensure_derivative_description(&self.save_path))
        {
            let prefix = self.tr("保存失败", "Save failed");
            self.show_toast(format!("{prefix}: {e}"), false, cx);
            return;
        }
        let forms = vb_app::forms_for(self.labels_path.as_deref(), self.image_path.as_deref());
        let result = self
            .viewer
            .save_labels(&self.save_path, forms)
            .map_err(|e| e.to_string())
            .and_then(|()| {
                self.viewer
                    .save_label_table(&table)
                    .map_err(|e| e.to_string())
            });
        let (text, ok) = match result {
            Ok(()) => {
                self.saved_at = (self.viewer.seg.undo_depth(), self.viewer.seg.redo_depth());
                self.saved_tip = self.viewer.seg.undo_tip();
                self.saved_table = self.viewer.seg.table.clone();
                // Its progress dot turns from red to white (P2 A).
                self.nav.saved_pulse = Some(clock::Instant::now());
                // SAVE goes quiet a quarter beat after the ripple (07′ A).
                self.save_hold();
                if let Some(p) = self.image_path.clone() {
                    self.saved_bloom(&p);
                }
                // Statuses change, and the saved file is now the one loaded.
                self.labels_path = Some(self.save_path.clone());
                let dicom = self.current_entry().is_some_and(|i| {
                    self.nav
                        .ws
                        .as_mut()
                        .is_some_and(|ws| ws.record_dicom_save(i, &self.save_path))
                });
                if !dicom {
                    self.rescan();
                }
                let name = self
                    .save_path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().to_string());
                self.motion
                    .play(vb_app::rhythm::Motif::Cadence, vb_app::dots::seed_of(&name));
                let prefix = self.tr("已保存", "Saved");
                let labels = self.tr("标签表", "label table");
                // DICOM beside a folder that cannot be written: said once.
                static TOLD: std::sync::atomic::AtomicBool =
                    std::sync::atomic::AtomicBool::new(false);
                let fallback = self.nav.ws.as_ref().is_some_and(|ws| {
                    ws.kind == vb_app::files::Kind::Dicom
                        && !self
                            .save_path
                            .starts_with(ws.root.parent().unwrap_or(&ws.root))
                }) && !TOLD.swap(true, std::sync::atomic::Ordering::Relaxed);
                let note = if fallback {
                    self.tr(
                        "（DICOM 文件夹旁不可写，已存到配置目录）",
                        " (the folder beside the DICOM is not writable, saved to the config folder)",
                    )
                } else {
                    ""
                };
                (format!("{prefix} · {name} + {labels}{note}"), true)
            }
            Err(e) => {
                // save.fail: a red dot on SAVE grows once; SAVE stays lit.
                self.motion.play(vb_app::rhythm::Motif::Notice, 0);
                (
                    format!("{}: {e}", self.tr("保存失败", "Save failed")),
                    false,
                )
            }
        };
        self.show_toast(text, ok, cx);
    }

    /// A short message in the corner.
    pub(crate) fn show_toast(&mut self, text: String, ok: bool, cx: &mut Context<Self>) {
        self.toast_serial += 1;
        let serial = self.toast_serial;
        self.toast = Some((text, ok, serial));
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2400))
                .await;
            let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                if this.toast.as_ref().is_some_and(|t| t.2 == serial) {
                    this.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        // Input finishes arriving rows (row.arrive, rule M6).
        self.nav.arrived = None;
        if self.workspace_modal() {
            // Esc on the atlas page goes back to the menu (05‴ A).
            if e.keystroke.key == "escape" && self.workspace_menu_open && self.regions.page {
                self.atlas_page_open(false);
                return true;
            }
            // The sheet (SaveKeep 05 A): ↵ saves all and goes on.
            if e.keystroke.key == "enter" && self.nav.guard.as_ref().is_some_and(|g| g.sheet()) {
                self.proceed_guard(true, cx);
                return true;
            }
            if e.keystroke.key == "escape" {
                self.workspace_menu_open = false;
                self.workspace_menu_hover = None;
                self.nav.guard = None;
                self.nav.pending_layers = None;
                return true;
            }
            return false;
        }
        // A QC figure over the views: ← → turn, Esc goes back (ComputeQC).
        if self.compute.figure.is_some() {
            match e.keystroke.key.as_str() {
                "escape" => {
                    self.qc_perform(vec!["proc".into(), "qc".into(), "close".into()], cx);
                    return true;
                }
                "left" | "right" => {
                    self.qc_turn(if e.keystroke.key == "left" { -1 } else { 1 }, cx);
                    return true;
                }
                _ => {}
            }
        }
        if self.export_3d_menu.is_some() {
            if e.keystroke.key == "escape" {
                self.export_3d_menu = None;
                cx.notify();
                return true;
            }
            return false;
        }
        if self.sides_menu.is_some() {
            if e.keystroke.key == "escape" {
                self.sides_menu = None;
                cx.notify();
                return true;
            }
            return false;
        }
        // A known device knocking: Enter gives it the role it had last
        // (ShareRoles 01′).
        if e.keystroke.key == "enter" && self.share.is_some() {
            let known = self.share_session().and_then(|s| {
                s.knocks.iter().find_map(|k| match k.met {
                    vb_app::known::Met::Known(r) => Some((k.key, r.unwrap_or(vb_sync::Role::View))),
                    _ => None,
                })
            });
            if let Some((key, role)) = known
                && let Some(s) = self.share_session_mut()
            {
                s.admit(key, Some(role));
                cx.notify();
                return true;
            }
        }
        if self.their_menu.is_some() && e.keystroke.key == "escape" {
            self.their_menu = None;
            cx.notify();
            return true;
        }
        if self.nav.file_menu.is_some() {
            if e.keystroke.key == "escape" {
                self.close_file_menu();
                cx.notify();
                return true;
            }
            return false;
        }
        if self.caret_key(e) {
            cx.notify();
            return true;
        }
        if self.map_edit_key(e, cx) {
            return true;
        }
        if self.num_key(e, cx) {
            return true;
        }
        if self.palette_key(e, cx)
            || self.compute_key(e, cx)
            || self.save_name_key(e, cx)
            || self.compose_key(e)
            || self.rename_key(e)
            || self.filter_key(e)
            || self.roi_key(e)
        {
            return true;
        }
        // Idle (board Idle 01 A): ↵ opens the file whose card shows, ⌘↵
        // puts it on screen.
        if e.keystroke.key == "enter"
            && self.idle()
            && let Some(p) = self.nav.peek.as_ref().map(|(p, _)| p.clone())
        {
            if ui::cmd_held(&e.keystroke.modifiers) {
                self.desk_put(vec![p], desk::Put::Side, cx);
            } else {
                self.open_path(&p, cx);
            }
            return true;
        }
        // Rows picked (DeskAdd 02 A): ↵ puts them on screen, Esc lets
        // them go.
        if !self.nav.picked.is_empty() && !ui::cmd_held(&e.keystroke.modifiers) {
            match e.keystroke.key.as_str() {
                "enter" => {
                    self.pick_place(false, cx);
                    return true;
                }
                "escape" => {
                    self.pick_clear();
                    return true;
                }
                _ => {}
            }
        }
        if e.keystroke.key == "escape" && self.pointer_escape() {
            return true;
        }
        if e.keystroke.key == "escape" && self.desk_back(cx) {
            return true;
        }
        if self.fourd_key(e, cx) {
            return true;
        }
        let m = &e.keystroke.modifiers;
        match (m.control || m.platform, e.keystroke.key.as_str()) {
            // ⌘A with the list open: pick every image it shows (DeskAdd
            // 02 A), e.g. after filtering for T1w.
            (true, "a") if self.nav.open && self.nav.ws.is_some() && !m.shift => {
                self.pick_all();
                return true;
            }
            // ⌘C: the readout's line with the region names (Pointer R7).
            (true, "c") if !m.shift && !m.alt && self.copy_readout(cx) => {
                return true;
            }
            // ⌘⇧C: the compute window (ComputeOpen ④ A).
            (true, "c") if m.shift && self.compute.settings.enabled && (!self.start || self.idle_column()) => {
                self.toggle_compute(cx);
                return true;
            }
            // ⌘D: another block like the one with the focus (BrowseKeep
            // 03 A).
            (true, "d") if !m.shift && !m.alt && self.duplicate_block(cx) => {
                return true;
            }
            (true, "k") => {
                self.palette = Some(palette::Palette {
                    query: String::new(),
                    sel: 0,
                });
                self.composing = None;
                self.renaming = None;
                self.leave_file_filter();
                return true;
            }
            // L: the segmentation filled → outlined → hidden (board
            // "Implicit"); with none loaded, the image's own, filled.
            (false, "l") if !m.shift && !m.alt && !self.start => {
                self.cycle_seg_show(cx);
                return true;
            }
            // With a segmentation drawn, holding ` shows the image alone
            // until it is let go; a tap still opens the navigator, on
            // release.
            // ⇧`: the inspector column folds to its rail and back
            // (` is the files panel on the left).
            (false, "`") if m.shift => {
                if !e.is_held {
                    self.toggle_column();
                }
                return true;
            }
            (false, "`")
                if self.has_labels()
                    && (self.viewer.show_labels || self.align_flash == Some(true)) =>
            {
                if !e.is_held {
                    self.align_flash = Some(false);
                } else if self.align_flash == Some(false) && self.viewer.show_labels {
                    self.align_flash = Some(true);
                    self.viewer.show_labels = false;
                    self.changed(cx);
                }
                return true;
            }
            (false, "`") => {
                if !e.is_held {
                    self.toggle_navigator();
                }
                return true;
            }
            (true, "up") => {
                self.step_image(-1, cx);
                return true;
            }
            (true, "down") => {
                self.step_image(1, cx);
                return true;
            }
            (true, "o") => {
                if m.shift {
                    self.open_folder(cx);
                } else {
                    self.open_file_prompt(cx);
                }
                return true;
            }
            // The recent card under the pointer: ⌫ takes it off the list,
            // ⇧⌫ forgets the folder too (board Idle 02 B).
            (false, "backspace")
                if self.start
                    && self.nav.ws.is_none()
                    && let Some(k) = self.nav.recent_hover =>
            {
                let forget = m.shift && self.recents.get(k).is_some_and(|r| r.path.is_dir());
                self.drop_recent(k, forget, cx);
                return true;
            }
            (true, k) if self.start && k.len() == 1 && k.as_bytes()[0].is_ascii_digit() => {
                let n = (k.as_bytes()[0] - b'0') as usize;
                if let Some(r) = n.checked_sub(1).and_then(|i| self.recents.get(i)) {
                    let p = r.path.clone();
                    self.open_path(&p, cx);
                }
                return true;
            }
            _ => {}
        }
        if e.keystroke.key == ";" {
            self.start_note();
            return true;
        }
        match (e.keystroke.key.as_str(), self.menu.is_some()) {
            ("space", false) if !e.is_held => {
                let p = self.pointer;
                self.menu = Some(vb_app::quick::OpenMenu::at(
                    p.0,
                    p.1,
                    self.frame_size.0 as f64 / self.scale,
                    self.frame_size.1 as f64 / self.scale,
                ));
                self.menu_opened = clock::Instant::now();
                return true;
            }
            ("space", true)
                if !e.is_held && self.menu_opened.elapsed() > Duration::from_millis(150) =>
            {
                self.menu = None;
                return true;
            }
            ("escape", true) => {
                self.menu = None;
                return true;
            }
            _ => {}
        }
        if self.layer_key(e, cx) {
            return true;
        }
        let m = &e.keystroke.modifiers;
        let cmd = m.control || m.platform;
        // Following but moved away: F goes back to where they look.
        if !cmd
            && !m.shift
            && e.keystroke.key == "f"
            && let Some(s) = self.session.as_mut()
            && s.following.is_some()
            && s.detached
        {
            s.come_back();
            return true;
        }
        let v = &mut self.viewer;
        match (cmd, m.shift, e.keystroke.key.as_str()) {
            (true, true, "up" | "down") => {
                let delta = if e.keystroke.key == "up" { -1 } else { 1 };
                self.switch_subject(delta, true, cx);
                return true;
            }
            (true, false, "z") => return v.undo(),
            (true, true, "z") | (true, _, "y") => return v.redo(),
            // ⌘Q: with unsaved edits, the sheet first (SaveKeep 05 A).
            (true, false, "q") => {
                if self.may_close(cx) {
                    cx.quit();
                }
                return true;
            }
            (true, true, "s") => {
                self.save_name_begin(cx);
                return true;
            }
            (true, false, "s") if m.alt => {
                self.save_all(cx);
                return true;
            }
            (true, _, "s") => {
                self.save_pressed(cx);
                return true;
            }
            (true, _, _) => return false,
            (_, _, "=" | "+") => v.zoom_step(1),
            (_, _, "-") => v.zoom_step(-1),
            (_, _, "0") => v.reset_view(),
            (_, _, "\\") => {
                // The knife when 3D was the last view pressed, else the
                // slice (one key: the tilt back).
                if v.solo().focused && v.cut_3d() == vb_app::volume3d::Cut::Plane {
                    v.reset_knife();
                } else {
                    let p = v.active_plane;
                    v.reset_tilt(p);
                }
            }
            (_, shift, k @ ("left" | "right" | "up" | "down")) if !m.alt => {
                let (dx, dy) = match k {
                    "left" => (-1, 0),
                    "right" => (1, 0),
                    "up" => (0, -1),
                    _ => (0, 1),
                };
                return v.walk(dx, dy, shift);
            }
            (_, _, k @ ("left" | "right" | "up" | "down")) if m.alt => {
                let step = 5f64.to_radians();
                let (yaw, pitch) = match k {
                    "left" => (-step, 0.0),
                    "right" => (step, 0.0),
                    "up" => (0.0, -step),
                    _ => (0.0, step),
                };
                let p = v.active_plane;
                v.tilt_pane(p, yaw, pitch);
            }
            (_, _, "c") => {
                v.colormap = match v.colormap {
                    Colormap::Gray => Colormap::Hot,
                    Colormap::Hot => Colormap::Gray,
                    Colormap::Rgb => Colormap::Rgb,
                }
            }
            (_, _, "t" | "tab") => v.edit.tool = v.edit.tool.next(),
            (_, _, "v") => v.edit.tool = Tool::Navigate,
            (_, _, "b") => v.edit.tool = Tool::Paint(BrushKind::Sphere),
            (_, _, "a") => v.edit.tool = Tool::Paint(BrushKind::Adaptive),
            (_, _, "g") => v.edit.tool = Tool::Paint(BrushKind::Geodesic),
            (_, _, "o") => v.edit.tool = Tool::Grow,
            (_, _, "i") => v.edit.tool = Tool::Shrink,
            (_, _, "f") => v.edit.tool = Tool::Fill,
            (_, _, "p") => v.edit.tool = Tool::Lasso,
            (_, _, "z") => return v.interpolate_label().is_some() || v.notice.is_some(),
            (_, _, "e") => v.edit.erase = !v.edit.erase,
            (_, _, "d") => v.edit.three_d = !v.edit.three_d,
            // Browsing: K shows the neighbour strip; painting: keep others.
            (_, _, "k") if v.edit.tool == Tool::Navigate => {
                v.strip = !v.strip;
                self.surface_dirty = true;
            }
            (_, _, "k") => v.edit.overwrite = !v.edit.overwrite,
            (_, _, "[") => v.edit.radius_mm = (v.edit.radius_mm / 1.25).max(BRUSH_RADIUS_MIN),
            (_, _, "]") => v.edit.radius_mm = (v.edit.radius_mm * 1.25).min(BRUSH_RADIUS_MAX),
            (_, _, "escape") => {
                // A stroke in progress first; otherwise fold the open page
                // (and the 4D display menu) back.
                if v.cancel_stroke() {
                    return true;
                }
                let folded =
                    self.open_section != 0 || self.fourd.as_ref().is_some_and(|f| f.show_menu);
                self.open_section = 0;
                if let Some(f) = &mut self.fourd {
                    f.show_menu = false;
                }
                return folded;
            }
            (_, _, "y") => v.toggle_layers(),
            (_, _, "s") => {
                self.viewer.surface.shown = !self.viewer.surface.shown;
            }
            (_, _, "r") => v.surface.reset_camera(),
            (_, _, "j") => {
                let next = v.surface_coloring().next();
                v.set_surface_coloring(next);
            }
            (_, _, "q") => return v.next_topology_issue(),
            (_, _, "w") => {
                let full = v.surface.full_detail();
                v.surface.set_full_detail(!full);
            }
            (_, _, "x") => {
                let ids: Vec<u16> = v.label_table().iter().map(|(id, _)| id).collect();
                v.surface.cycle_labels(&ids);
            }
            (_, _, "n") => return v.next_conflict(),
            (_, _, "m") => return v.resolve_conflicts(vb_app::Resolution::KeepMine),
            (_, _, "h") => return v.resolve_conflicts(vb_app::Resolution::AcceptTheirs),
            (_, _, "u") => {
                let mut p = v.layer_params;
                p.method = match p.method {
                    Method::Equivolume => Method::Equidistant,
                    Method::Equidistant => Method::Equivolume,
                };
                v.set_layer_params(p);
            }
            (_, _, k @ ("," | ".")) => {
                let mut p = v.layer_params;
                p.layers = if k == "," {
                    p.layers.saturating_sub(1).max(2)
                } else {
                    (p.layers + 1).min(20)
                };
                v.set_layer_params(p);
            }
            (_, _, k) if k.len() == 1 && ('1'..='9').contains(&k.chars().next().unwrap()) => {
                v.edit.label = k.parse().unwrap();
            }
            _ => return false,
        }
        true
    }

    // --- Panels -------------------------------------------------------------

    /// Start a note at the crosshair (filled in by the notes board).
    /// The 4D frame a note made now belongs to: the one shown, while a
    /// frame (not the mean) is shown (issue #22).
    fn note_frame_now(&self) -> Option<u32> {
        self.fourd
            .as_ref()
            .filter(|f| f.show == fourd::Show::Frame)
            .map(|f| f.frame as u32)
    }

    /// The crosshair on a note, and its frame when it has one.
    fn go_to_note(&mut self, id: vb_seg::OpId) {
        let frame = self.viewer.note_frame(id);
        self.viewer.go_to_note(id);
        if let Some(t) = frame
            && self.fourd.is_some()
        {
            self.fourd_set_frame(t as usize);
        }
    }

    fn start_note(&mut self) {
        // A share role below NOTE writes no notes (ShareRoles 4 B).
        if self.viewer.no_notes {
            return;
        }
        // The readout's line comes along, to keep or delete (Pointer R7).
        self.composing = Some(
            self.readout_line()
                .map(|l| format!("{l} — "))
                .unwrap_or_default(),
        );
        self.renaming = None;
        // The note is written on the notes page: show it (Escape goes back).
        self.note_return = Some(self.open_section);
        self.open_section = 6;
    }

    /// Keys while a note is being written. Returns true if consumed.
    fn compose_key(&mut self, e: &KeyDownEvent) -> bool {
        let Some(text) = &mut self.composing else {
            return false;
        };
        match e.keystroke.key.as_str() {
            "enter" => {
                let t = text.clone();
                self.composing = None;
                self.viewer.add_note_on(&t, self.note_frame_now());
            }
            "escape" => {
                self.composing = None;
                if let Some(n) = self.note_return.take() {
                    self.open_section = n;
                }
            }
            "backspace" => {
                if self.preedit.is_empty() {
                    text.pop();
                }
            }
            _ if e.keystroke.modifiers.control || e.keystroke.modifiers.platform => return false,
            _ => {}
        }
        true
    }

    /// Toast new notes from collaborators.
    fn announce_notes(&mut self, cx: &mut Context<Self>) {
        // Only notes addressed to me interrupt (the header glyph and the
        // board show the rest).
        let me = self.viewer.user_name.clone();
        for (id, n) in self.viewer.take_incoming_notes() {
            if n.to.as_deref() != Some(me.as_str()) {
                continue;
            }
            self.toast_serial += 1;
            let serial = self.toast_serial;
            let text: String = n.text.chars().take(60).collect();
            self.motion.play(vb_app::rhythm::Motif::Notice, serial);
            self.ask = Some((id, n.author_name.clone(), text, serial));
            cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
                cx.background_executor().timer(Duration::from_secs(8)).await;
                let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                    if this.ask.as_ref().is_some_and(|a| a.3 == serial) {
                        this.ask = None;
                        cx.notify();
                    }
                });
            })
            .detach();
            cx.notify();
        }
    }

    /// 06 · Notes board: write, filter (open / @me / resolved), jump,
    /// resolve.
    fn notes_card(&self, cx: &mut Context<Self>) -> Div {
        let v = &self.viewer;
        let now = vb_app::now_secs();
        let me = v.user_name.clone();
        let notes: Vec<(vb_app::OpId, vb_app::Note)> = v
            .notes()
            .into_iter()
            .map(|(id, n)| (id, n.clone()))
            .collect();
        let open = notes.iter().filter(|(_, n)| !n.resolved).count();
        let resolved = notes.len() - open;
        let mut body = div()
            .px(px(14.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(10.0));

        // Composer: label, input, POST.
        let typing = self.composing.as_ref();
        let input = ui::hit("note-input")
            .flex_1()
            .min_w_0()
            .min_h(px(40.0))
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(if typing.is_some() {
                ca(TEXT, 0.55)
            } else {
                line(0.14)
            })
            .bg(c(SURFACE))
            .text_size(px(13.0))
            .cursor_text()
            .child(match typing {
                Some(t) if !t.is_empty() || !self.preedit.is_empty() => div()
                    .text_color(c(TEXT))
                    .child(self.with_caret(t)),
                Some(_) => div().text_color(c(TEXT_4)).child(self.tr(
                    "▏@名字 写下要同事看的地方…",
                    "▏@name Leave a note for a teammate…",
                )),
                None => div().text_color(c(TEXT_4)).child(self.tr(
                    "@名字 写下要同事看的地方…",
                    "@name Leave a note for a teammate…",
                )),
            })
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if this.composing.is_none() {
                    this.start_note();
                }
                cx.notify();
            }));
        let post = ui::hit("note-post")
            .h(px(40.0))
            .px(px(12.0))
            .flex()
            .items_center()
            .rounded(px(4.0))
            .bg(c(TEXT))
            .text_color(c(INK))
            .cursor_pointer()
            .hover(|s| s.bg(c(0xFFFFFF)))
            .child(ui::mono("post >", 11.0))
            .on_click(
                cx.listener(|this, _: &ClickEvent, _, cx| match this.composing.take() {
                    Some(t) if !t.trim().is_empty() => {
                        this.viewer.add_note_on(&t, this.note_frame_now());
                        this.changed(cx);
                    }
                    Some(_) | None => {
                        this.start_note();
                        cx.notify();
                    }
                }),
            );
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(ui::caption("; pin · ↵ post · esc"))
                .child(div().flex().gap(px(6.0)).child(input).child(post)),
        );

        // Filter.
        let for_me = |n: &vb_app::Note| n.to.as_deref() == Some(me.as_str());
        let mine_open = notes
            .iter()
            .filter(|(_, n)| !n.resolved && for_me(n))
            .count();
        let filter = self.note_filter;
        let tab = |id: &'static str, label: String, k: u8| {
            ui::segment(id, &label, filter == k).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    this.note_filter = k;
                    cx.notify();
                },
            ))
        };
        body = body.child(
            ui::segmented()
                .child(tab("nf-open", "OPEN".into(), 0))
                .child(tab("nf-me", format!("@ME · {mine_open}"), 1))
                .child(tab("nf-done", format!("RESOLVED · {resolved}"), 2)),
        );

        let focus = v.focused_note();
        let mut shown = 0;
        for (id, n) in notes.iter() {
            let keep = match filter {
                0 => !n.resolved,
                1 => !n.resolved && for_me(n),
                _ => n.resolved,
            };
            if !keep {
                continue;
            }
            shown += 1;
            if shown > 8 {
                break;
            }
            let id = *id;
            let col = vb_app::peer_color(id.author);
            let rgb = ((col[0] as u32) << 16) | ((col[1] as u32) << 8) | col[2] as u32;
            let mine = for_me(n);
            let dim = n.resolved;
            let who = match &n.to {
                Some(t) if *t == me => format!("{} → @ME", n.author_name),
                Some(t) => format!("{} → @{t}", n.author_name),
                None => n.author_name.clone(),
            };
            let done_id = SharedId(format!("note-done-{}-{}", id.author, id.lamport));
            let row = div()
                .id(SharedId(format!("note-{}-{}", id.author, id.lamport)))
                .p(px(12.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(if focus == Some(id) || (mine && !dim) {
                    ca(TEXT, 0.55)
                } else if dim {
                    line(0.06)
                } else {
                    line(0.10)
                })
                .when(mine && !dim, |d| d.bg(line(0.05)))
                .cursor_pointer()
                .hover(|s| s.bg(line(0.06)))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(ui::dot(if dim { c(TEXT_3) } else { c(rgb) }, 7.0))
                        .child(ui::mono(who, 11.0).text_color(c(if dim {
                            TEXT_3
                        } else if mine {
                            0xFFFFFF
                        } else {
                            TEXT
                        })))
                        .when(mine && !dim, |d| d.child(ui::dot(c(LIVE), 5.0)))
                        .child(div().flex_1())
                        .child(ui::mono(ago_short(n.created, now), 11.0).text_color(c(TEXT_4))),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(19.0))
                        .text_color(c(if dim { TEXT_3 } else { TEXT }))
                        .child(n.text.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            ui::dots(
                                format!("{:.1}  {:.1}  {:.1}", n.at[0], n.at[1], n.at[2]),
                                13.0,
                            )
                            .text_color(c(TEXT_3)),
                        )
                        // The frame it was made on, one-based like the
                        // timeline (issue #22).
                        .children(n.frame.map(|t| {
                            ui::mono(format!("t {}", t + 1), 11.0).text_color(c(TEXT_3))
                        }))
                        .child(div().flex_1())
                        .child(
                            div()
                                .border_b_1()
                                .border_color(c(TEXT))
                                .text_color(c(TEXT))
                                .child(ui::mono("go to", 11.0)),
                        )
                        .child(
                            ui::hit(done_id)
                                .h(px(28.0))
                                .px(px(10.0))
                                .flex()
                                .items_center()
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(line(0.16))
                                .text_color(c(TEXT))
                                .hover(|s| s.bg(line(0.08)))
                                .child(ui::mono(if dim { "reopen" } else { "resolve" }, 10.0))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    let resolved =
                                        this.viewer.seg.notes.get(id).is_some_and(|n| n.resolved);
                                    this.viewer.resolve_note(id, !resolved);
                                    this.changed(cx);
                                })),
                        ),
                )
                .children(
                    n.resolved_by
                        .as_ref()
                        .map(|r| ui::mono(format!("resolved by {r}"), 10.0).text_color(c(TEXT_4))),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.go_to_note(id);
                    this.changed(cx);
                }));
            body = body.child(row);
        }
        if shown == 0 {
            body = body.child(
                div()
                    .text_size(px(12.0))
                    .text_color(c(TEXT_3))
                    .child(ui::prose(match filter {
                        0 => self.tr(
                            "没有待处理的记录 · 发现问题时在十字线处留言，同事会收到提醒",
                            "No open notes. Leave a note at the crosshair to alert teammates.",
                        ),
                        1 => self.tr("没有点名给你的记录", "No notes addressed to you."),
                        _ => self.tr("还没有已解决的记录", "No resolved notes yet."),
                    })),
            );
        }
        ui::card()
            .child(ui::section_head(
                "notes",
                Some(
                    div()
                        .flex()
                        .items_end()
                        .gap(px(6.0))
                        .child(ui::dots(format!("{open:02}"), 26.0).text_color(c(TEXT)))
                        .child(ui::mono("open", 10.0).pb(px(3.0)).text_color(c(TEXT_3)))
                        .into_any_element(),
                ),
            ))
            .child(body)
    }

    // --- Quick menu -----------------------------------------------------------

    fn open_menu(&mut self, p: (f64, f64), window: &Window, cx: &mut Context<Self>) {
        let vp = window.viewport_size();
        self.menu = Some(vb_app::quick::OpenMenu::at(
            p.0,
            p.1,
            f32::from(vp.width) as f64,
            f32::from(vp.height) as f64,
        ));
        self.menu_opened = clock::Instant::now();
        cx.notify();
    }

    /// Run a slot's action (`AddNote` starts a note at the crosshair).
    fn run_quick(&mut self, a: vb_app::quick::QuickAction, cx: &mut Context<Self>) {
        if a == vb_app::quick::QuickAction::AddNote {
            self.start_note();
        } else {
            a.apply(&mut self.viewer);
        }
        self.changed(cx);
    }

    fn menu_down(&mut self, p: (f64, f64), cx: &mut Context<Self>) {
        use vb_app::quick::Hit;
        let palette_hit = self.palette_action_at(p);
        let Some(m) = &mut self.menu else { return };
        match m.hit(p.0, p.1) {
            Hit::Outside => {
                // In edit mode the palette lives outside the ring.
                if m.editing.is_some()
                    && let Some(a) = palette_hit
                {
                    if let Some(Some(i)) = m.editing {
                        self.quick.slots[i] = a;
                        let _ = self.quick.save(&self.quick_path);
                        m.editing = Some(None);
                    }
                } else {
                    self.menu = None;
                }
            }
            Hit::Center => {
                let ids: Vec<u16> = self.viewer.label_table().iter().map(|(id, _)| id).collect();
                if let Some(&next) = ids
                    .iter()
                    .find(|&&id| id > self.viewer.edit.label)
                    .or(ids.first())
                {
                    self.viewer.edit.label = next;
                    self.viewer.edit.erase = false;
                }
            }
            Hit::Dial(t) => {
                m.dialing = true;
                self.viewer.edit.radius_mm = vb_app::quick::dial_radius(t);
            }
            Hit::Settings => {
                m.editing = if m.editing.is_some() {
                    None
                } else {
                    Some(None)
                }
            }
            Hit::Slot(i) => {
                if m.editing.is_some() {
                    m.editing = Some(Some(i));
                } else {
                    let a = self.quick.slots[i];
                    self.menu = None;
                    self.perform_cmd(vb_app::commands::Cmd::Quick(a), cx);
                }
            }
            Hit::Ring => {}
        }
        self.changed(cx);
    }

    fn menu_move(&mut self, p: (f64, f64), cx: &mut Context<Self>) {
        let Some(m) = &mut self.menu else { return };
        m.hover = m.hit(p.0, p.1);
        if m.dialing {
            // Follow the angle anywhere, clamped to the dial's ends.
            let (dx, dy) = (p.0 - m.center.0, p.1 - m.center.1);
            let a = dy.atan2(dx).to_degrees().rem_euclid(360.0);
            let t = (a - vb_app::quick::DIAL_START_DEG).rem_euclid(360.0)
                / vb_app::quick::DIAL_SWEEP_DEG;
            let t = if t > 1.0 {
                if t > 1.0 + (360.0 / vb_app::quick::DIAL_SWEEP_DEG - 1.0) / 2.0 {
                    0.0
                } else {
                    1.0
                }
            } else {
                t
            };
            self.viewer.edit.radius_mm = vb_app::quick::dial_radius(t);
            self.changed(cx);
        } else {
            cx.notify();
        }
    }

    /// Action chips of the edit palette: (action, x, y, w, h) logical px.
    fn palette_layout(&self) -> Vec<(vb_app::quick::QuickAction, f64, f64, f64, f64)> {
        let Some(m) = &self.menu else {
            return Vec::new();
        };
        let (cw, ch, gap, cols) = (100.0, 30.0, 6.0, 3usize);
        let width = cols as f64 * (cw + gap) - gap;
        let win_w = self.frame_size.0 as f64 / self.scale;
        let left = m.center.0 + vb_app::quick::RING_R + 16.0;
        let x0 = if left + width + 24.0 < win_w {
            left
        } else {
            m.center.0 - vb_app::quick::RING_R - 16.0 - width
        };
        let rows = vb_app::quick::QuickAction::ALL.len().div_ceil(cols);
        let y0 = m.center.1 - (rows as f64 * (ch + gap)) / 2.0;
        vb_app::quick::QuickAction::ALL
            .iter()
            .enumerate()
            .map(|(k, a)| {
                (
                    *a,
                    x0 + (k % cols) as f64 * (cw + gap),
                    y0 + (k / cols) as f64 * (ch + gap),
                    cw,
                    ch,
                )
            })
            .collect()
    }

    fn palette_action_at(&self, p: (f64, f64)) -> Option<vb_app::quick::QuickAction> {
        self.palette_layout()
            .into_iter()
            .find(|(_, x, y, w, h)| p.0 >= *x && p.0 < x + w && p.1 >= *y && p.1 < y + h)
            .map(|(a, ..)| a)
    }

    /// The ring, drawn over everything while open: a frosted band with the
    /// slots, an inset well with the brush-size dial, and a readout.
    fn quick_overlay(&self, _window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        use vb_app::quick::{self as q, Hit};
        let m = self.menu.clone()?;
        let v = &self.viewer;
        let (cx0, cy0) = m.center;
        let r = q::RING_R;
        let well_r = q::SLOT_R0 - 3.0;
        let at = |x: f64, y: f64, w: f64, h: f64| {
            div()
                .absolute()
                .left(px(x as f32))
                .top(px(y as f32))
                .w(px(w as f32))
                .h(px(h as f32))
        };
        // Sector under the pointer (or being edited), for the wedge highlight.
        let sector_of = |h: Hit| match h {
            Hit::Slot(i) => Some(q::slot_angle(i)),
            Hit::Settings => Some(q::SETTINGS_ANGLE),
            _ => None,
        };
        let hover_wedge = sector_of(m.hover);
        // Selected slots are paper wedges that follow the ring.
        let mut on_wedges: Vec<f64> = (0..q::SLOTS)
            .filter(|&i| self.quick.slots[i].is_on(v))
            .map(q::slot_angle)
            .collect();
        if m.editing.is_some() {
            on_wedges.push(q::SETTINGS_ANGLE);
        }
        let edit_wedge = m.editing.flatten().map(q::slot_angle);
        let t_now = q::dial_position(v.edit.radius_mm);
        let dial_hot = matches!(m.hover, Hit::Dial(_)) || m.dialing;
        // Band art: hover / edit wedges and sector dividers.
        let art = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let o = bounds.origin;
                let p = |rad: f64, deg: f64| {
                    let a = deg.to_radians();
                    gpui::point(
                        o.x + px((r + rad * a.cos()) as f32),
                        o.y + px((r + rad * a.sin()) as f32),
                    )
                };
                // Annular sector between radii, centred on `deg`, 45° wide.
                let wedge = |deg: f64, r0: f64, r1: f64| {
                    let mut b = gpui::PathBuilder::fill();
                    let n = 24;
                    for k in 0..=n {
                        let d = deg - 21.0 + 42.0 * k as f64 / n as f64;
                        if k == 0 {
                            b.move_to(p(r1, d))
                        } else {
                            b.line_to(p(r1, d))
                        }
                    }
                    for k in (0..=n).rev() {
                        b.line_to(p(r0, deg - 21.0 + 42.0 * k as f64 / n as f64));
                    }
                    b.close();
                    b.build()
                };
                if let Some(d) = hover_wedge
                    && let Ok(path) = wedge(d, well_r + 4.0, r - 5.0)
                {
                    window.paint_path(path, line(0.10));
                }
                if let Some(d) = edit_wedge
                    && let Ok(path) = wedge(d, well_r + 4.0, r - 5.0)
                {
                    window.paint_path(path, line(0.18));
                }
                for &d in &on_wedges {
                    if let Ok(path) = wedge(d, well_r + 4.0, r - 5.0) {
                        window.paint_path(path, c(TEXT));
                    }
                }
                // Hairline dividers between sectors.
                for k in 0..8 {
                    let d = 270.0 + 22.5 + 45.0 * k as f64;
                    let mut b = gpui::PathBuilder::stroke(px(1.0));
                    b.move_to(p(well_r + 8.0, d));
                    b.line_to(p(r - 10.0, d));
                    if let Ok(path) = b.build() {
                        window.paint_path(path, ca(0xFFFFFF, 0.06));
                    }
                }
            },
        );
        // Band: frosted glass disc; well: darker inset disc.
        let band = at(cx0 - r, cy0 - r, 2.0 * r, 2.0 * r)
            .rounded(px(r as f32))
            .bg(c(ui::FROSTED))
            .children(self.ring_backdrop.as_ref().map(|(_, image)| {
                img(image.clone())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded(px(r as f32))
            }))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(r as f32))
                    .border_1()
                    .border_color(line(0.14)),
            )
            .shadow(vec![gpui::BoxShadow {
                color: gpui::Hsla::from(ca(0x000000, 0.55)),
                offset: gpui::point(px(0.0), px(24.0)),
                blur_radius: px(60.0),
                spread_radius: px(0.0),
                inset: false,
            }]);
        let well = at(cx0 - well_r, cy0 - well_r, 2.0 * well_r, 2.0 * well_r)
            .rounded(px(well_r as f32))
            .bg(c(SURFACE))
            .border_1()
            .border_color(line(0.08));
        // Readout: size large, label with its colour dot below.
        let [lr, lg, lb] = v.palette.get(v.edit.label).0;
        let lc = ((lr as u32) << 16) | ((lg as u32) << 8) | lb as u32;
        let cr = q::CENTER_R;
        let name = if v.edit.erase {
            self.tr("擦除", "Erase").to_string()
        } else {
            v.label_name(v.edit.label)
        };
        let readout = at(cx0 - cr, cy0 - cr, 2.0 * cr, 2.0 * cr)
            .rounded(px(cr as f32))
            .when(m.hover == Hit::Center, |d| d.bg(ca(0xFFFFFF, 0.05)))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(3.0))
                    .child(
                        ui::dots(format!("{:.1}", v.edit.radius_mm), 26.0)
                            .text_color(c(if dial_hot { 0xFFFFFF } else { TEXT })),
                    )
                    .child(ui::mono("mm", 9.0).pb(px(3.0)).text_color(c(TEXT_4))),
            )
            // The label: centred while it fits, else from the start with
            // its end fading inside the well (names.md F2; the auto margin
            // gives way instead of cutting both ends).
            .child(
                div()
                    .mt(px(2.0))
                    .w(px(2.0 * cr as f32 - 24.0))
                    .child(ui::cut(
                        div()
                            .mx_auto()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(5.0))
                            .text_size(px(10.0))
                            .text_color(c(TEXT_2))
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(7.0))
                                    .rounded(px(2.0))
                                    .bg(if v.edit.erase { c(TEXT_3) } else { c(lc) }),
                            )
                            .child(name.clone()),
                        {
                            // The swatch and its gap come before the name.
                            let n = ui::need_plain(name, ui::SANS, 10.0);
                            std::rc::Rc::new(move |cx: &gpui::App| n(cx) + 12.0)
                        },
                        c(SURFACE),
                    )),
            );
        let mut out = div()
            .id("quick-menu")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.menu_down(
                        (
                            f32::from(e.position.x) as f64,
                            f32::from(e.position.y) as f64,
                        ),
                        cx,
                    );
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if let Some(m) = &mut this.menu {
                        m.dialing = false;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                this.pointer = (
                    f32::from(e.position.x) as f64,
                    f32::from(e.position.y) as f64,
                );
                this.menu_move(this.pointer, cx);
            }))
            .child(band)
            .child(at(cx0 - r, cy0 - r, 2.0 * r, 2.0 * r).child(art.size_full()))
            .child(well);
        // Dial in the well: a dot-matrix arc, lit up to the value, with a
        // red knob dot (Nothing's dot language).
        let n = 37;
        let knob = (t_now * (n - 1) as f64).round() as usize;
        let dial = ui::field(
            vb_app::dots::DotField::row((0..n).map(|k| match k.cmp(&knob) {
                std::cmp::Ordering::Equal => vb_app::dots::Ink::Live,
                std::cmp::Ordering::Less => vb_app::dots::ON,
                std::cmp::Ordering::Greater => vb_app::dots::OFF,
            }))
            .with_knob(Some(knob)),
        )
        .dot(4.0)
        .knob(if dial_hot { 10.0 } else { 9.0 })
        .arc(
            ui::Arc {
                cx: r as f32,
                cy: r as f32,
                r: ((q::DIAL_R0 + q::DIAL_R1) / 2.0) as f32,
                start_deg: q::DIAL_START_DEG as f32,
                sweep_deg: q::DIAL_SWEEP_DEG as f32,
            },
            (2.0 * r) as f32,
            (2.0 * r) as f32,
        );
        out = out
            .child(at(cx0 - r, cy0 - r, 2.0 * r, 2.0 * r).child(dial))
            .child(readout);
        // Slots: icon and short name on the band; no boxes.
        let slot_el =
            |angle: f64, icon: &'static str, name: &'static str, on: bool, hovered: bool| {
                let a = angle.to_radians();
                let (w, h) = (60.0, 40.0);
                let (x, y) = (
                    cx0 + q::SLOT_R * a.cos() - w / 2.0,
                    cy0 + q::SLOT_R * a.sin() - h / 2.0,
                );
                // Selected = paper with ink (inverted), as on the design.
                let tone = if on {
                    INK
                } else if hovered {
                    0xFFFFFF
                } else {
                    TEXT_2
                };
                at(x, y, w, h)
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(3.0))
                    .child(ui::icon(icon, 15.0, c(tone)))
                    .child(div().text_size(px(10.0)).text_color(c(tone)).child(name))
                    .children(on.then(|| {
                        div()
                            .absolute()
                            .top(px(-1.0))
                            .right(px(9.0))
                            .size(px(5.0))
                            .rounded(px(2.5))
                            .bg(c(LIVE))
                    }))
            };
        for i in 0..q::SLOTS {
            let a = self.quick.slots[i];
            out = out.child(slot_el(
                q::slot_angle(i),
                a.icon(),
                self.quick_name(a),
                a.is_on(v),
                m.hover == Hit::Slot(i),
            ));
        }
        out = out.child(slot_el(
            q::SETTINGS_ANGLE,
            "gear",
            if m.editing.is_some() {
                vb_app::i18n::tr("完成", "Done")
            } else {
                ""
            },
            m.editing.is_some(),
            m.hover == Hit::Settings,
        ));
        // Edit mode: a glass panel with every action.
        if let Some(sel) = m.editing {
            let pal = self.palette_layout();
            if let (Some((_, x0, y0, ..)), Some((_, x1, y1, w1, h1))) =
                (pal.first().copied(), pal.last().copied())
            {
                let right = pal.iter().map(|(_, x, _, w, _)| x + w).fold(0.0, f64::max);
                out = out.child(
                    at(x0 - 12.0, y0 - 40.0, right - x0 + 24.0, y1 + h1 - y0 + 52.0)
                        .rounded(px(8.0))
                        .bg(ca(ui::PANEL, 0.94))
                        .border_1()
                        .border_color(line(0.14))
                        .shadow(vec![gpui::BoxShadow {
                            color: gpui::Hsla::from(ca(0x000000, 0.50)),
                            offset: gpui::point(px(0.0), px(16.0)),
                            blur_radius: px(40.0),
                            spread_radius: px(0.0),
                            inset: false,
                        }])
                        .child(
                            div()
                                .absolute()
                                .left(px(12.0))
                                .top(px(12.0))
                                .text_size(px(12.0))
                                .text_color(c(if sel.is_some() { TEXT } else { TEXT_3 }))
                                .child(match sel {
                                    None => self
                                        .tr(
                                            "自定义 · 先点选环上的一个位置",
                                            "Customise · pick a slot on the ring",
                                        )
                                        .to_string(),
                                    Some(i) if vb_app::i18n::english() => {
                                        format!("Slot {} · choose what goes here", i + 1)
                                    }
                                    Some(i) => format!("位置 {} · 选择要放的功能", i + 1),
                                }),
                        ),
                );
                let _ = (x1, w1);
            }
            let hovered = self.palette_action_at(self.pointer);
            for (a, x, y, w, h) in pal {
                let current = sel.is_some_and(|i| self.quick.slots[i] == a);
                let hot = hovered == Some(a);
                out = out.child(
                    at(x, y, w, h)
                        .rounded(px(4.0))
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .px(px(9.0))
                        .text_size(px(12.0))
                        .text_color(c(if current { INK } else { TEXT }))
                        .border_1()
                        .border_color(if current { c(TEXT) } else { line(0.10) })
                        .bg(if current {
                            c(TEXT)
                        } else if hot {
                            line(0.08)
                        } else {
                            ca(0xFFFFFF, 0.0)
                        })
                        .child(ui::icon(
                            a.icon(),
                            13.0,
                            c(if current { INK } else { TEXT_2 }),
                        ))
                        .child(self.quick_name(a)),
                );
            }
        }
        Some(out.into_any_element())
    }

    /// Restrict painting to an intensity range (e.g. only white matter).
    fn intensity_window(&self, cx: &mut Context<Self>) -> Div {
        let v = &self.viewer;
        let (lo, hi) = v.window;
        let step = ((hi - lo) / 40.0).max(1e-6);
        let mut body =
            div().flex().flex_col().gap(px(8.0)).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .text_size(px(13.0))
                    .child(
                        ui::switch("iwin", v.edit.intensity.is_some()).on_click(Self::act(
                            cx,
                            move |v| {
                                v.edit.intensity = match v.edit.intensity {
                                    Some(_) => None,
                                    // Start around the value under the crosshair.
                                    None => {
                                        let x = v
                                            .cursor_voxel()
                                            .map_or((lo + hi) / 2.0, |c| v.image.value(c));
                                        Some((x - 4.0 * step, x + 4.0 * step))
                                    }
                                }
                            },
                        )),
                    )
                    .child(self.tr("仅绘制强度范围内", "Paint within the intensity range only"))
                    .child(div().flex_1())
                    .children(v.edit.intensity.map(|(a, b)| {
                        ui::dots(format!("{a:.0}–{b:.0}"), 14.0).text_color(c(TEXT))
                    })),
            );
        if v.edit.intensity.is_some() {
            let mut nudge = |id: &'static str, label: &'static str, f: fn(&mut (f32, f32), f32)| {
                ui::raised(id, 7.0)
                    .h(px(26.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .text_size(px(12.0))
                    .text_color(c(TEXT))
                    .child(label)
                    .on_click(Self::act(cx, move |v| {
                        if let Some(w) = &mut v.edit.intensity {
                            f(w, step);
                            if w.0 > w.1 {
                                *w = (w.1, w.0);
                            }
                        }
                    }))
            };
            let (a, b) = (
                nudge("iw-lo-", self.tr("下限 −", "Lower −"), |w, s| {
                    w.0 -= s
                }),
                nudge("iw-lo+", self.tr("下限 +", "Lower +"), |w, s| w.0 += s),
            );
            let (c2, d) = (
                nudge("iw-hi-", self.tr("上限 −", "Upper −"), |w, s| {
                    w.1 -= s
                }),
                nudge("iw-hi+", self.tr("上限 +", "Upper +"), |w, s| w.1 += s),
            );
            body = body.child(
                div()
                    .flex()
                    .gap(px(4.0))
                    .child(a)
                    .child(b)
                    .child(div().flex_1())
                    .child(c2)
                    .child(d),
            );
        }
        body
    }

    /// Interpolate between slices; merge the label under the crosshair.
    fn label_actions(&self, cx: &mut Context<Self>) -> Div {
        let action = |id: &'static str, label: &'static str, key: &'static str| {
            ui::raised(id, 4.0)
                .flex_1()
                .h(px(30.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .text_color(c(TEXT))
                .child(ui::mono(label, 10.0))
                .child(ui::mono(key, 10.0).text_color(c(TEXT_4)))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(ui::caption("label ops"))
            .child(
                action("act-interp", "INTERPOLATE", "Z").on_click(Self::act(cx, |v| {
                    v.interpolate_label();
                })),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(
                        action("act-merge", "MERGE BLOB", "").on_click(Self::act(cx, |v| {
                            v.merge_label_at_cursor(true);
                        })),
                    )
                    .child(
                        action("act-merge-all", "REPLACE ALL", "").on_click(Self::act(cx, |v| {
                            v.merge_label_at_cursor(false);
                        })),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(c(TEXT_3))
                    .child(ui::prose(self.tr("合并/替换：把十字线处的标签改成当前标签（擦除模式下删除）", "Merge or replace the label at the crosshair with the current label. Erase removes it."))),
            )
    }

    /// The label table: select, recolour, show / hide, lock, rename, add,
    /// remove, import and export.
    fn label_list(&self, cx: &mut Context<Self>) -> Div {
        let v = &self.viewer;
        let e = &v.edit;
        let rgb = |c: [u8; 3]| ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32;
        let mut rows = div().flex().flex_col().gap(px(3.0));
        let entries: Vec<(u16, vb_app::LabelInfo)> = v
            .label_table()
            .iter()
            .map(|(id, i)| (id, i.clone()))
            .collect();
        for (id, info) in entries {
            let on = e.label == id && !e.erase;
            let renaming = self
                .renaming
                .as_ref()
                .filter(|(r, _)| *r == id)
                .map(|(_, t)| t.clone());
            let toggle = |name: &'static str, icon: &'static str, active: bool| {
                ui::hit(SharedId(format!("{name}-{id}")))
                    .size(px(22.0))
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(line(0.08)))
                    .child(ui::icon(
                        icon,
                        13.0,
                        c(if active { TEXT_2 } else { TEXT_4 }),
                    ))
            };
            let name: AnyElement = match renaming {
                // One line inside the field, clipped at its edge; Enter
                // (↵) at its end confirms, Esc leaves it as it was.
                Some(t) => div()
                    .flex_1()
                    .min_w_0()
                    .h(px(22.0))
                    .px(px(6.0))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(ca(TEXT, 0.55))
                    .bg(c(SURFACE))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(if t.is_empty() && self.preedit.is_empty() {
                                div().text_color(c(TEXT_3)).child(format!(
                                    "▏{}",
                                    vb_app::i18n::label_name(&info.name)
                                ))
                            } else {
                                // The caret a hairline between the letters,
                                // taking no room of its own.
                                let (before, after) = self.caret_split(&t);
                                div()
                                    .flex()
                                    .items_center()
                                    .child(div().flex_none().child(before))
                                    .child(div().flex_none().w(px(1.0)).h(px(14.0)).bg(c(TEXT)))
                                    .child(div().flex_none().child(after))
                            }),
                    )
                    .child(ui::mono("↵", 10.0).flex_none().text_color(c(TEXT_4)))
                    .into_any_element(),
                None => div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .overflow_hidden()
                    // A long name gives way, fading (names.md F3); the
                    // tag stays whole.
                    .child({
                        let name = vb_app::i18n::label_name(&info.name).to_string();
                        ui::long_name(
                            format!("label-name-{id}"),
                            name.clone(),
                            name,
                            13.0,
                            if on {
                                ui::mix(ui::FROSTED, 0xFFFFFF, 0.08)
                            } else {
                                c(ui::FROSTED)
                            },
                        )
                        .text_color(c(if !info.visible {
                            TEXT_4
                        } else if on {
                            0xFFFFFF
                        } else {
                            TEXT
                        }))
                    })
                    .children(on.then(|| ui::mono("active", 9.0).flex_none().text_color(c(TEXT_4))))
                    .into_any_element(),
            };
            let mut row = ui::hit(SharedId(format!("label-{id}")))
                .relative()
                .h(px(34.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .rounded(px(4.0))
                .border_1()
                .text_size(px(13.0))
                .cursor_pointer()
                .child(
                    div()
                        .w(px(20.0))
                        .font_family(ui::MONO)
                        .text_size(px(11.0))
                        .text_color(c(TEXT_4))
                        .child(format!("{id:02}")),
                )
                .child(
                    ui::hit(SharedId(format!("swatch-{id}")))
                        .child(ui::swatch(rgb(info.color), false))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.viewer.cycle_label_color(id);
                            this.changed(cx);
                        })),
                )
                .child(name)
                .child(
                    toggle(
                        "vis",
                        if info.visible { "eye" } else { "eye-off" },
                        info.visible,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.viewer.edit_label(id, |i| i.visible = !i.visible);
                            this.changed(cx);
                        },
                    )),
                )
                .child(
                    toggle(
                        "lock",
                        if info.locked { "lock" } else { "unlock" },
                        info.locked,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.viewer.edit_label(id, |i| i.locked = !i.locked);
                            this.changed(cx);
                        },
                    )),
                )
                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    // Click selects; clicking the selected label (or a
                    // double click) renames it.
                    let selected = this.viewer.edit.label == id && !this.viewer.edit.erase;
                    if selected || ev.click_count() >= 2 {
                        let name = this
                            .viewer
                            .label_table()
                            .iter()
                            .find(|(i, _)| *i == id)
                            .map(|(_, l)| vb_app::i18n::label_name(&l.name).to_string())
                            .unwrap_or_default();
                        this.renaming = Some((id, name));
                    } else {
                        this.renaming = None;
                    }
                    this.viewer.edit.label = id;
                    this.viewer.edit.erase = false;
                    this.changed(cx);
                }));
            row = if on {
                row.bg(line(0.08)).border_color(line(0.10))
            } else {
                row.border_color(ca(0xFFFFFF, 0.0))
                    .hover(|s| s.bg(ca(0xFFFFFF, 0.05)))
            };
            rows = rows.child(row);
        }
        let action = |id: &'static str, label: &'static str| {
            ui::raised(id, 4.0)
                .flex_1()
                .h(px(30.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .justify_center()
                .text_color(c(TEXT))
                .child(ui::mono(label, 10.0))
        };
        let selected = e.label;
        // Two pairs: edit the table, move it in and out of files.
        rows.child(
            div()
                .mt(px(4.0))
                .flex()
                .gap(px(6.0))
                .child(action("label-add", "+ NEW").on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        if let Some(id) = this.viewer.add_label(None) {
                            this.renaming = Some((id, String::new()));
                        }
                        this.changed(cx);
                    },
                )))
                .child(action("label-del", "DELETE").on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.viewer.remove_label(selected);
                        this.renaming = None;
                        this.changed(cx);
                    },
                ))),
        )
        .child(
            div()
                .flex()
                .gap(px(6.0))
                .child(action("label-import", "IMPORT").on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.import_label_table(cx);
                    },
                )))
                .child(action("label-export", "EXPORT").on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.export_label_table(cx);
                    },
                ))),
        )
    }

    /// Ask for a label table file (ITK-SNAP or FreeSurfer) and merge it in.
    fn import_label_table(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(self.tr("导入标签表", "Import label table").into()),
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                let msg = match this.viewer.load_label_table(&path) {
                    Ok(n) if vb_app::i18n::english() => (format!("Imported {n} labels"), true),
                    Ok(n) => (format!("已导入 {n} 个标签"), true),
                    Err(e) if vb_app::i18n::english() => (format!("Import failed: {e}"), false),
                    Err(e) => (format!("导入失败：{e}"), false),
                };
                this.show_toast(msg.0, msg.1, cx);
                this.changed(cx);
            });
        })
        .detach();
    }

    /// Save the table (ITK-SNAP label description) where the user chooses.
    fn export_label_table(&mut self, cx: &mut Context<Self>) {
        let dir = self
            .save_path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| ".".into());
        let name = vb_app::label_table_path(&self.save_path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "labels.txt".into());
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                let msg = match this.viewer.save_label_table(&path) {
                    Ok(()) if vb_app::i18n::english() => {
                        (format!("Label table exported: {}", path.display()), true)
                    }
                    Ok(()) => (format!("标签表已导出：{}", path.display()), true),
                    Err(e) if vb_app::i18n::english() => (format!("Export failed: {e}"), false),
                    Err(e) => (format!("导出失败：{e}"), false),
                };
                this.show_toast(msg.0, msg.1, cx);
            });
        })
        .detach();
    }

    fn leave_file_filter(&mut self) {
        if std::mem::take(&mut self.nav.filtering) {
            self.preedit.clear();
        }
    }

    fn navigator_reserved(&self) -> bool {
        self.nav.open || self.nav.drawer_run.is_some()
    }

    /// How far the views have made room for the navigator (0 … 1): they
    /// follow the drawer's curve (SETTLE opening, LEAVE closing).
    fn navigator_reveal(&self) -> f64 {
        match &self.nav.drawer_run {
            Some(run) => run.opacity_at(run.elapsed()) as f64,
            None if self.nav.open => 1.0,
            None => 0.0,
        }
    }

    fn toggle_navigator(&mut self) {
        let reserved = self.navigator_reserved();
        self.leave_file_filter();
        let from = self.nav.drawer_run.as_ref().map_or_else(
            || if self.nav.open { 1.0 } else { 0.0 },
            |run| run.opacity_at(run.elapsed()),
        );
        self.nav.open = !self.nav.open;
        self.nav.drawer_run = (!self.motion.reduced).then_some(nav::DrawerRun {
            from,
            opening: self.nav.open,
            since: None,
            finish: false,
        });
        self.dirty |= reserved != self.navigator_reserved();
    }

    fn finish_navigator_motion(&mut self, cx: &mut Context<Self>) {
        if let Some(run) = &mut self.nav.drawer_run {
            // Keep the frame geometry valid for this input event.
            // Release the drawer's space before the next layout.
            run.finish = true;
            cx.notify();
        }
    }

    /// Keys while the navigator's filter has the keyboard.
    fn filter_key(&mut self, e: &KeyDownEvent) -> bool {
        // Out of a folder walked into (board FilesPanel 02″ A).
        if self.nav.open
            && e.keystroke.key == "escape"
            && !self.nav.filtering
            && self.nav.query.is_empty()
            && self.nav.inside.take().is_some()
        {
            return true;
        }
        if self.nav.open
            && e.keystroke.key == "escape"
            && (self.nav.filtering || !self.nav.query.is_empty())
        {
            self.nav.query.clear();
            self.leave_file_filter();
            return true;
        }
        if !self.nav.filtering {
            return false;
        }
        match e.keystroke.key.as_str() {
            "enter" => self.leave_file_filter(),
            "backspace" => {
                if self.preedit.is_empty() {
                    self.nav.query.pop();
                }
            }
            _ if e.keystroke.modifiers.control || e.keystroke.modifiers.platform => return false,
            _ => {}
        }
        true
    }

    /// Keys while a label is being renamed. Returns true if consumed.
    fn rename_key(&mut self, e: &KeyDownEvent) -> bool {
        let Some((id, text)) = &mut self.renaming else {
            return false;
        };
        let id = *id;
        match e.keystroke.key.as_str() {
            "enter" => {
                let name = text.trim().to_string();
                if !name.is_empty() {
                    self.viewer.edit_label(id, |i| i.name = name);
                }
                self.renaming = None;
            }
            "escape" => self.renaming = None,
            "backspace" => {
                if self.preedit.is_empty() {
                    text.pop();
                }
            }
            // Text arrives through the input handler (IME included);
            // other keys must not reach the tool shortcuts while typing.
            _ if e.keystroke.modifiers.control || e.keystroke.modifiers.platform => return false,
            _ => {}
        }
        true
    }

        /// 08 FILE: what the open file is (formats.md §4C). Fixed fields in a
    /// fixed order; PATIENT is always HIDDEN for DICOM.
    fn file_card(&self, cx: &mut Context<Self>) -> Div {
        let Some(info) = &self.file_info else {
            return ui::card().child(ui::section_head("file", None)).child(
                ui::prose(self.tr("体模没有文件。", "The phantom has no file."))
                    .px(px(14.0))
                    .pb(px(12.0))
                    .text_size(px(12.0))
                    .text_color(c(TEXT_3)),
            );
        };
        let mut rows = div()
            .px(px(14.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0));
        rows = rows.child(
            div()
                .text_size(px(15.0))
                .line_height(px(20.0))
                .text_color(c(TEXT))
                .child(info.name.clone()),
        );
        for f in &info.fields {
            rows = rows.child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(
                        ui::mono(f.key, 10.0)
                            .w(px(74.0))
                            .flex_none()
                            .text_color(c(TEXT_4)),
                    )
                    .child(
                        // Long values wrap inside the card.
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(ui::MONO)
                            .text_size(px(11.0))
                            .line_height(px(15.0))
                            .text_color(if f.quiet { c(TEXT_4) } else { c(TEXT) })
                            .child(f.value.clone()),
                    ),
            );
        }
        // KIND: how the file is read; when the guess is wrong (an integer
        // probability map read as labels, labels read as an image) it is
        // changed here (board I3DOutIn 08).
        if !self.viewer.mesh_only && self.session.is_none() && let Some(path) = self.image_path.clone() {
            let as_labels = self.labels_path.as_deref() == Some(path.as_path());
            let as_rgb = !as_labels && self.viewer.colormap == Colormap::Rgb;
            let word = |id: &'static str, w: &'static str, on: bool| {
                ui::probe_button(div(), id)
                    .id(id)
                    .px(px(10.0))
                    .py(px(1.0))
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .child(ui::mono(w, 10.0))
                    .when(on, |d| d.bg(c(TEXT)).text_color(c(INK)))
                    .when(!on, |d| d.text_color(c(TEXT_4)).hover(|s| s.text_color(c(TEXT))))
            };
            let p2 = path.clone();
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    // Not KIND: the card's first row is already that (what
                    // the file is); this one is how it opens.
                    .child(ui::mono("OPEN AS", 10.0).w(px(74.0)).flex_none().text_color(c(TEXT_4)))
                    .child(word("file-kind-image", "IMAGE", !as_labels && !as_rgb).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            if this.viewer.colormap == Colormap::Rgb {
                                this.viewer.colormap = Colormap::Gray;
                                this.changed(cx);
                            }
                            if this.labels_path.as_deref() == this.image_path.as_deref() {
                                this.use_labels(nav::SegChoice::Empty);
                                this.changed(cx);
                            }
                        },
                    )))
                    .child(word("file-kind-labels", "LABELS", as_labels).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            if this.viewer.colormap == Colormap::Rgb {
                                this.viewer.colormap = Colormap::Gray;
                            }
                            this.use_labels(nav::SegChoice::File(p2.clone()));
                            this.changed(cx);
                        },
                    )))
                    // RGB: each value a packed colour (an RGB24 file, or
                    // one read wrong), board I3DOutIn 08.
                    .child(word("file-kind-rgb", "RGB", as_rgb).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            if this.labels_path.as_deref() == this.image_path.as_deref() {
                                this.use_labels(nav::SegChoice::Empty);
                            }
                            this.viewer.colormap = Colormap::Rgb;
                            this.changed(cx);
                        },
                    ))),
            );
        }
        if let Some(issue) = &info.issue {
            rows = rows.child(
                div()
                    .pt(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(ui::dot(c(LIVE), 6.0))
                            .child(ui::mono(issue.word, 10.0).text_color(c(TEXT_3))),
                    )
                    .child(
                        ui::prose(issue.sentence())
                            .text_size(px(13.0))
                            .line_height(px(20.0))
                            .text_color(c(TEXT)),
                    ),
            );
        }
        let theirs_more = self.their_more(cx);
        let more = self.current_entry().map(|i| {
            ui::probe_button(div(), "file-more")
                .id("file-more")
                .w(px(36.0))
                .h(px(26.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .border_1()
                .border_color(line(0.16))
                .cursor_pointer()
                .hover(|s| s.bg(line(0.08)))
                .child(ui::mono("⋯", 12.0).text_color(c(TEXT)))
                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    let p = ev.position();
                    this.open_file_menu(i, (f32::from(p.x) - 200.0, f32::from(p.y) + 14.0), cx);
                }))
        });
        ui::card()
            .child(ui::section_head(
                "file",
                Some(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(ui::mono(info.class, 10.0).text_color(c(TEXT)))
                        .children(more)
                        .children(theirs_more)
                        .into_any_element(),
                ),
            ))
            .child(rows)
    }

    /// The 3D page's card, and its on / off switch: the switch goes over
    /// the page's fold strip (`page_with`), which would otherwise take its
    /// clicks and fold the page away.
    fn qc_card(&self, cx: &mut Context<Self>) -> (Div, AnyElement) {
        let v = &self.viewer;
        // 3D is off by default: the switch is in the head, and while off
        // the card holds only a way to turn it on.
        let shown = v.surface.shown;
        let switch = ui::hit("d3-show")
            .px(px(10.0))
            .h(px(28.0))
            .flex()
            .items_center()
            .rounded(px(4.0))
            .border_1()
            .border_color(line(0.16))
            .cursor_pointer()
            .hover(|s| s.bg(line(0.08)))
            .child(
                ui::mono(
                    if shown {
                        self.tr("关闭 · S", "OFF · S")
                    } else {
                        self.tr("打开 · S", "ON · S")
                    },
                    10.0,
                )
                .text_color(c(TEXT)),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.viewer.surface.shown = !this.viewer.surface.shown;
                this.dirty = true;
                cx.notify();
            }))
            .into_any_element();
        let card = self.qc_card_body(cx);
        (card, switch)
    }

    fn qc_card_body(&self, cx: &mut Context<Self>) -> Div {
        let v = &self.viewer;
        // The card's options open and close on a spring (D3Reveal 01 A).
        let seg_drawn = v.draw_3d() == vb_app::volume3d::Draw::Seg;
        let head = ui::section_head("3d", None);
        let reduced = self.motion.reduced;
        let p = self.d3_fold.eased(reduced);
        let moving = !reduced && self.d3_fold.moving();
        let closed_line = div()
            .px(px(14.0))
            .pb(px(14.0))
            .text_size(px(12.0))
            .line_height(px(17.0))
            .text_color(c(TEXT_3))
            .child(ui::prose(self.tr(
                "3D 没有打开。打开后，有分割时画分割的表面，没有时画影像。",
                "3D is off. Turned on, it draws the segmentation's surface, or the image when there is none.",
            )));
        if !moving && p < 0.5 {
            return ui::card().child(head).child(closed_line);
        }
        let mut items: Vec<AnyElement> = vec![self.view3d_rows(cx).into_any_element()];
        if seg_drawn {
            self.surface_qc_items(cx, &mut items);
        }
        let options = div()
            .px(px(14.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(12.0));
        if !moving {
            return ui::card().child(head).child(options.children(items));
        }
        ui::card()
            .child(head)
            .child(self.d3_folding(p, closed_line, options, items))
    }

    /// The 3D card on its way open or shut: its height between the closed
    /// line and the options, the line fading, the options rising one after
    /// another (going shut, the last first). Heights come from the last
    /// frame's layout.
    fn d3_folding(&self, p: f32, line: Div, options: Div, items: Vec<AnyElement>) -> Div {
        let (shut, open) = self.d3_heights.get();
        let shut = if shut > 0.0 { shut } else { 46.0 };
        let open = if open > 0.0 { open } else { 240.0 };
        let h = shut + (open - shut) * (p / 0.7).min(1.0);
        let n = items.len();
        let step = 0.3 / (n.max(2) - 1) as f32;
        let items = items.into_iter().enumerate().map(|(i, e)| {
            let a = ((p - 0.4 - step * i as f32) / 0.3).clamp(0.0, 1.0);
            div()
                .relative()
                .top(px(6.0 * (1.0 - a)))
                .opacity(a)
                .child(e)
        });
        let heights = self.d3_heights.clone();
        div()
            .relative()
            .h(px(h))
            .overflow_hidden()
            .on_children_prepainted(move |b, _, _| {
                if let [l, o] = b.as_slice() {
                    heights.set((f32::from(l.size.height), f32::from(o.size.height)));
                }
            })
            .child(
                line.absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .opacity((1.0 - p / 0.25).clamp(0.0, 1.0)),
            )
            .child(
                options
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .children(items),
            )
    }

    /// SURFACE QC below the 3D rows when the segmentation is drawn: the
    /// colouring, its scale, the topology check and its issues, the labels
    /// shown in 3D.
    fn surface_qc_items(&self, cx: &mut Context<Self>, items: &mut Vec<AnyElement>) {
        use vb_app::Coloring;
        let v = &self.viewer;
        let mode = v.surface_coloring();
        let mut seg = |id: &'static str, label: &'static str, m: Coloring| {
            ui::segment(id, label, mode == m)
                .on_click(Self::act(cx, move |v| v.set_surface_coloring(m)))
        };
        items.push({
            let (a, b, d) = (
                seg("col-lab", "LABELS", Coloring::Labels),
                seg("col-thick", "THICKNESS", Coloring::Thickness),
                seg("col-curv", "CURVATURE", Coloring::Curvature),
            );
            ui::segmented()
                .child(a)
                .child(b)
                .child(d)
                .into_any_element()
        });
        if let Some((lo, hi, unit)) = mode.range() {
            let rgb = |t: f32| {
                let [r, g, b] = mode.scale(t);
                ((r as u32) << 16) | ((g as u32) << 8) | b as u32
            };
            let (left, right) = match mode {
                Coloring::Curvature if vb_app::i18n::english() => (
                    format!("concave {lo:+.1}"),
                    format!("convex {hi:+.1} {unit}"),
                ),
                Coloring::Curvature => (format!("凹 {lo:+.1}"), format!("凸 {hi:+.1} {unit}")),
                _ => (format!("{lo:.0}"), format!("{hi:.0} {unit}")),
            };
            let here = match mode {
                Coloring::Thickness if self.thickness_busy() => {
                    Some(self.tr("正在计算厚度…", "Computing thickness…").to_string())
                }
                Coloring::Thickness => v.thickness_at_cursor().map(|t| {
                    if vb_app::i18n::english() {
                        format!("{t:.2} mm at the crosshair")
                    } else {
                        format!("十字线处 {t:.2} mm")
                    }
                }),
                _ => None,
            };
            items.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(ui::well(6.0).h(px(12.0)).p(px(2.0)).flex().children(
                        (0..16).map(|i| div().flex_1().h_full().bg(c(rgb(i as f32 / 15.0)))),
                    ))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .text_size(px(11.0))
                            .text_color(c(TEXT_3))
                            .child(left)
                            .children(here.map(|h| div().text_color(c(TEXT_2)).child(h)))
                            .child(right),
                    )
                    .into_any_element(),
            );
        }
        // Topology.
        let result = v.topology();
        let stale = result.is_some_and(|(_, stale)| stale);
        let issues = result.map_or(&[][..], |(t, _)| t.issues.as_slice());
        let stats = result.map_or_else(
            || vec![self.tr("尚未检查", "Unchecked").to_string()],
            |(t, _)| {
                let genus: u32 = t.components.iter().filter_map(|c| c.genus).sum();
                let labels = [
                    self.tr("组件", "components"),
                    self.tr("亏格", "genus"),
                    self.tr("坏边", "bad edges"),
                ];
                let counts = [t.components.len(), genus as usize, t.bad_edges];
                let mut stats: Vec<_> = counts
                    .into_iter()
                    .zip(labels)
                    .map(|(count, label)| format!("{label} {count}"))
                    .collect();
                if stale {
                    stats.push(self.tr("已过期", "out of date").to_string());
                }
                stats
            },
        );
        items.push(
            ui::probe(div(), ui::Probe::Region, "qc-topology")
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(
                            ui::raised("topo-run", 8.0)
                                .h(px(30.0))
                                .px(px(12.0))
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_size(px(12.0))
                                .text_color(c(TEXT))
                                .child(if issues.is_empty() || stale {
                                    "TOPOLOGY"
                                } else {
                                    "NEXT ISSUE"
                                })
                                .child(div().text_size(px(10.0)).text_color(c(TEXT_3)).child("Q"))
                                .on_click(Self::act(cx, |v| {
                                    v.next_topology_issue();
                                })),
                        )
                        .when(result.is_some(), |d| {
                            d.child(
                                ui::raised("topo-clear", 8.0)
                                    .h(px(30.0))
                                    .px(px(10.0))
                                    .flex()
                                    .items_center()
                                    .child(ui::mono("CLEAR CHECK", 10.0))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.viewer.clear_topology();
                                        this.surface_moved(cx);
                                    })),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_x(px(12.0))
                        .gap_y(px(4.0))
                        .text_color(c(if stale { TEXT } else { TEXT_2 }))
                        .children(stats.into_iter().map(|stat| ui::mono(stat, 10.0))),
                )
                .into_any_element(),
        );
        let focus = v.focused_issue();
        let n = issues.len();
        let mut list = div().flex().flex_col().gap(px(2.0));
        for (k, issue) in issues.iter().enumerate().take(6) {
            let on = focus == Some(k);
            list = list.child(
                ui::hit(SharedId(format!("issue-{k}")))
                    .h(px(26.0))
                    .px(px(10.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .cursor_pointer()
                    .when(on, |d| d.bg(ca(0xFFFFFF, 0.08)))
                    .hover(|d| d.bg(ca(0xFFFFFF, 0.05)))
                    .child(ui::dot(c(LIVE), 7.0))
                    .child(vb_app::describe_issue(&issue.kind))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(c(TEXT_3))
                            .child(format!(
                                "{:.0} {:.0} {:.0}",
                                issue.at[0], issue.at[1], issue.at[2]
                            )),
                    )
                    .on_click(Self::act(cx, move |v| {
                        v.go_to_issue(k);
                    })),
            );
        }
        if n > 6 {
            list = list.child(
                div()
                    .px(px(8.0))
                    .text_size(px(11.0))
                    .text_color(c(TEXT_3))
                    .child(if vb_app::i18n::english() {
                        format!("{} more · press Q to step through", n - 6)
                    } else {
                        format!("另有 {} 处 · 按 Q 逐个查看", n - 6)
                    }),
            );
        }
        items.push(list.into_any_element());
        items.push(self.surface_labels(cx).into_any_element());
    }

    /// IN 3D (board Look3D 02 A, 03 A, 04 A): one group per file, the
    /// segmentation's labels under its head. Every row: a swatch, the one
    /// switch (out of 3D and back); a name; eight dots and the opacity as
    /// it shows, dim while it follows the level above. 3D view only; the
    /// slices follow the label table's eye.
    fn surface_labels(&self, cx: &mut Context<Self>) -> Div {
        let v = &self.viewer;
        let solo = v.solo();
        let rgb = |c: [u8; 3]| ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32;
        let entries: Vec<(u16, vb_app::LabelInfo)> = v
            .label_table()
            .iter()
            .map(|(id, i)| (id, i.clone()))
            .collect();
        let has_seg = !entries.is_empty() && !v.mesh_only;
        // (key, name shown): the key is the path (issue #40); two files
        // with one name show their folder too.
        let placed: Vec<&vb_app::meshes::MeshLayer> = v.meshes.iter().filter(|m| m.placed()).collect();
        let meshes: Vec<(String, String)> = placed
            .iter()
            .map(|m| {
                let name = m.file_name();
                let twin = placed.iter().filter(|o| o.file_name() == name).count() > 1;
                let shown = match m.path.parent().and_then(|d| d.file_name()) {
                    Some(d) if twin => format!("{}/{name}", d.to_string_lossy()),
                    _ => name,
                };
                (m.key(), shown)
            })
            .collect();
        // LEVELS: the image's own surfaces, one row a level, beside the
        // segmentation and the meshes (board I3DStructures 01 A).
        let levels = if v.draw_3d() == vb_app::volume3d::Draw::Surface {
            v.levels_3d()
        } else {
            Vec::new()
        };
        let has_levels = !levels.is_empty();
        let files = has_seg as usize + has_levels as usize + meshes.len();
        let mut rows = div().flex().flex_col().gap(px(1.0));
        if has_levels {
            let open = !self.levels_folded;
            let all = levels.iter().any(|l| l.shown);
            let n = levels.len();
            rows = rows.child(self.in3d_row(
                "in3d-levels".into(),
                Some(open),
                None,
                0xD6D8D8,
                all,
                (
                    div().font_family(ui::MONO).text_size(px(10.0)).child("LEVELS"),
                    "LEVELS".into(),
                    ui::need_plain("LEVELS", ui::MONO, 10.0),
                ),
                None,
                true,
                0.0,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.levels_folded = !this.levels_folded;
                    cx.notify();
                }),
                Self::act(cx, move |v| {
                    let ls = v.levels_3d();
                    let to = !ls.iter().any(|l| l.shown);
                    for (i, l) in ls.iter().enumerate() {
                        if l.shown != to {
                            v.toggle_level_3d(i);
                        }
                    }
                }),
                move |v, o| {
                    for i in 0..n {
                        v.set_level_opacity_3d(i, o.unwrap_or(1.0));
                    }
                },
                cx,
            ));
            if open {
                let fmt = |l: f32| if l.abs() >= 100.0 { format!("{l:.0}") } else { format!("{l:.2}") };
                for (i, l) in levels.iter().enumerate() {
                    let name = fmt(l.level);
                    rows = rows.child(self.in3d_row(
                        SharedString::from(format!("in3d-level-{i}")),
                        None,
                        None,
                        rgb(l.color),
                        l.shown,
                        (
                            div().font_family(ui::MONO).text_size(px(10.0)).child(name.clone()),
                            name.clone().into(),
                            ui::need_plain(name, ui::MONO, 10.0),
                        ),
                        l.shown.then_some(l.opacity),
                        false,
                        12.0,
                        |_, _, _| {},
                        Self::act(cx, move |v| v.toggle_level_3d(i)),
                        move |v, o| {
                            if !v.levels_3d().get(i).is_some_and(|l| l.shown) {
                                v.toggle_level_3d(i);
                            }
                            v.set_level_opacity_3d(i, o.unwrap_or(1.0));
                        },
                        cx,
                    ));
                }
            }
        }
        if has_seg {
            let open = !self.seg_folded;
            let shown = !solo.seg_hidden;
            rows = rows.child(self.in3d_row(
                "in3d-seg".into(),
                Some(open),
                None,
                0xD6D8D8,
                shown,
                (
                    div().font_family(ui::MONO).text_size(px(10.0)).child("SEG"),
                    "SEG".into(),
                    ui::need_plain("SEG", ui::MONO, 10.0),
                ),
                shown.then(|| solo.seg_opacity_of()),
                solo.seg_opacity.is_none(),
                0.0,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.seg_folded = !this.seg_folded;
                    cx.notify();
                }),
                Self::act(cx, |v| v.toggle_seg_3d()),
                |v, o| v.set_seg_opacity(o),
                cx,
            ));
            if open {
                for (id, info) in &entries {
                    let id = *id;
                    let eye_off = !info.visible;
                    let shown = shown && !v.surface.hidden_in_3d(id) && !eye_off;
                    let name = vb_app::i18n::label_name(&info.name).to_string();
                    rows = rows.child(self.in3d_row(
                        SharedString::from(format!("in3d-{id}")),
                        None,
                        Some(id),
                        rgb(info.color),
                        shown,
                        (
                            div().child(name.clone()),
                            name.clone().into(),
                            ui::need_plain(name, ui::SANS, 12.0),
                        ),
                        shown.then(|| solo.opacity_of(id)),
                        !solo.label_opacity.contains_key(&id),
                        12.0,
                        |_, _, _| {},
                        Self::act(cx, move |v| v.surface.toggle_3d(id)),
                        move |v, o| {
                            if v.surface.hidden_in_3d(id) {
                                v.surface.toggle_3d(id);
                            }
                            v.set_label_opacity(id, o);
                        },
                        cx,
                    ));
                }
            }
        }
        for (k, (m, name)) in meshes.into_iter().enumerate() {
            let shown = !solo.mesh_hidden.contains(&m);
            let (a, b) = (m.clone(), m.clone());
            rows = rows.child(self.in3d_row(
                SharedString::from(format!("in3d-mesh-{k}")),
                None,
                None,
                0xD6D8D8,
                shown,
                (
                    div().font_family(ui::MONO).text_size(px(10.0)).child(name.to_uppercase()),
                    m.clone().into(),
                    ui::need_plain(name.to_uppercase(), ui::MONO, 10.0),
                ),
                shown.then(|| solo.mesh_opacity_of(&m)),
                !solo.mesh_opacity.contains_key(&m),
                0.0,
                |_, _, _| {},
                Self::act(cx, move |v| v.toggle_mesh_3d(&a)),
                move |v, o| v.set_mesh_opacity(&b, o),
                cx,
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(ui::caption("in 3d"))
                    .child(div().flex_1())
                    .child(
                        ui::mono(
                            if vb_app::i18n::english() {
                                format!("{files} FILES")
                            } else {
                                format!("{files} 个文件")
                            },
                            10.0,
                        )
                        .text_color(c(TEXT_4)),
                    ),
            )
            .child(rows)
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(c(TEXT_4))
                    .child(ui::prose(self.tr(
                        "只影响 3D。色块是开关；双击一条点，回到跟着上一层。",
                        "3D only. The swatch is the switch; double-click a row of dots to follow the level above again.",
                    ))),
            )
    }

    /// One row of IN 3D: a group head (`open`: Some, with its fold) or a
    /// label (`label`: Some, indented by `indent`).
    #[allow(clippy::too_many_arguments)]
    fn in3d_row(
        &self,
        id: SharedString,
        open: Option<bool>,
        label: Option<u16>,
        colour: u32,
        shown: bool,
        (name, full, need): (Div, SharedString, ui::Need),
        value: Option<f32>,
        follows: bool,
        indent: f32,
        fold: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        switch: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        set: impl Fn(&mut vb_app::Viewer, Option<f32>) + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        const N: usize = 8;
        let name_id = format!("{id}-name");
        let at = value.map(|o| ((o * N as f32).round() as usize).clamp(1, N) - 1);
        let num = label.map(|l| format!("{l:02}"));
        let arrow = open.map(|o| if o { "⌄" } else { "›" });
        let strip = self.scrub(
            view3d_ui::Strip {
                id: SharedString::from(format!("{id}-o")),
                n: N,
                at,
                mark: None,
                follows,
                red: false,
                after: false,
                dot: 3.0,
                w: N as f32 * 8.0,
                figure_w: 28.0,
                edit: None,
            },
            value.map_or_else(|| "0".to_string(), |o| format!("{:.0}", o * 100.0)),
            |i| format!("{:.0}", (i + 1) as f32 / N as f32 * 100.0),
            None,
            move |v, i, twice| set(v, (!twice).then_some((i + 1) as f32 / N as f32)),
            cx,
        );
        div()
            .h(px(26.0))
            .pl(px(4.0 + indent))
            .pr(px(4.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(4.0))
            .hover(|s| s.bg(line(0.05)))
            .text_size(px(12.0))
            .text_color(c(if shown { TEXT } else { TEXT_4 }))
            .child(
                ui::hit(SharedString::from(format!("{id}-fold")))
                    .w(px(14.0))
                    .flex_none()
                    .font_family(ui::MONO)
                    .text_size(px(10.0))
                    .text_color(c(TEXT_4))
                    .when(arrow.is_some(), |d| d.cursor_pointer().on_click(fold))
                    .children(arrow.map(|a| a.to_string()).or(num)),
            )
            .child(
                ui::hit(id)
                    .size(px(16.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(line(0.10)))
                    .child(
                        div()
                            .size(px(8.0))
                            .rounded(px(2.0))
                            .border_1()
                            .border_color(c(colour))
                            .when(shown, |d| d.bg(c(colour))),
                    )
                    .on_click(switch),
            )
            // The name fades where its room ends (names.md F3); the whole
            // one is in its tip.
            .child(ui::faded(name_id, name.flex_none(), need, full, c(ui::FROSTED)))
            .child(div().w(px(110.0)).flex_none().flex().child(strip))
    }

    /// Concurrent overwrites: count, jump, keep mine / accept theirs.
    fn conflict_panel(&self, cx: &mut Context<Self>) -> Div {
        let v = &self.viewer;
        let groups = v.conflict_groups();
        let focus = v.focused_conflict();
        let head = div()
            .h(px(30.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .border_t_1()
            .border_color(line(0.08))
            .child(ui::dot(
                if groups.is_empty() {
                    line(0.3)
                } else {
                    c(CONFLICT)
                },
                7.0,
            ))
            .child(
                ui::mono(
                    if groups.is_empty() {
                        "no conflicts".to_string()
                    } else {
                        format!("{} conflicts · {} vox", groups.len(), v.conflict_count())
                    },
                    11.0,
                )
                .text_color(c(if groups.is_empty() { TEXT_3 } else { TEXT })),
            )
            .child(div().flex_1())
            .child(
                ui::mono(
                    match &focus {
                        Some(g) if g.mine_won => "mine wins",
                        Some(_) => "theirs wins",
                        None => "",
                    },
                    10.0,
                )
                .text_color(c(TEXT_3)),
            );
        let mut panel = div().mt(px(6.0)).flex().flex_col().gap(px(6.0)).child(head);
        if groups.is_empty() {
            return panel;
        }
        let scope = if focus.is_some() { "" } else { "all " };
        let button = |id: &'static str, label: String, key: &'static str| {
            ui::raised(id, 4.0)
                .flex_1()
                .h(px(30.0))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .text_color(c(TEXT))
                .child(ui::mono(label, 10.0))
                .child(ui::mono(key, 10.0).text_color(c(TEXT_4)))
        };
        panel = panel.child(
            div()
                .flex()
                .gap(px(6.0))
                .child(
                    button("c-next", "next".into(), "N").on_click(Self::act(cx, |v| {
                        v.next_conflict();
                    })),
                )
                .child(
                    button("c-mine", format!("{scope}mine"), "M").on_click(Self::act(cx, |v| {
                        v.resolve_conflicts(vb_app::Resolution::KeepMine);
                    })),
                )
                .child(
                    button("c-theirs", format!("{scope}theirs"), "H").on_click(Self::act(
                        cx,
                        |v| {
                            v.resolve_conflicts(vb_app::Resolution::AcceptTheirs);
                        },
                    )),
                ),
        );
        panel
    }

    /// The collaboration Glyph (3 × 8 dots) and the sentence it stands for:
    /// row 1 = who is here, row 2 = sync state (dimmer while ops are
    /// queued), row 3 = notes asking for me and overwrites to review (red).
    /// Solo work shows one dot: me.
    fn glyph_state(&self) -> (Vec<Vec<vb_app::dots::Ink>>, String, bool) {
        use vb_app::dots::{Ink, ON};
        let off = Ink::Faint(0.14);
        let mut rows = vec![vec![off; 8]; 3];
        let Some(s) = self.share_session() else {
            rows[0][0] = ON;
            return (rows, "SOLO".into(), true);
        };
        // The shared file may be in the background (ShareScope Z1).
        let people_view = self.share_viewer();
        let pending = s.pending();
        let for_me = self.viewer.notes_for_me();
        let conflicts = self.viewer.conflict_groups().len();
        let live = matches!(s.link, vb_app::Link::Online);
        let people = 1 + people_view.peers.len();
        for slot in rows[0].iter_mut().take(people) {
            *slot = ON;
        }
        let synced = if live && pending == 0 {
            4
        } else {
            pending.min(8)
        };
        for (k, slot) in rows[1].iter_mut().enumerate().take(synced) {
            *slot = Ink::Paper(1.0 - 0.2 * k as f32);
        }
        let key_changed = s.changed_server().is_some();
        let knocks = if self.share.is_some() { s.knocks.len() } else { 0 };
        // Layers waiting for the sharer's yes (ShareFiles 03′: lit until answered).
        let asking = self
            .share
            .as_ref()
            .map_or(0, |sh| sh.asking.len() + sh.asking_files.len());
        for slot in rows[2]
            .iter_mut()
            .take((for_me + conflicts + key_changed as usize + knocks + asking).min(8))
        {
            *slot = Ink::Live;
        }
        let mut words: Vec<String> = Vec::new();
        let names: Vec<String> = people_view
            .peers
            .values()
            .map(|p| p.name.to_uppercase())
            .collect();
        words.push(if self.share.is_some() {
            format!("SHARING · {}", names.len())
        } else if s.knocking.is_some() {
            format!(
                "KNOCKING {}",
                self.joined.as_deref().unwrap_or_default().to_uppercase()
            )
        } else if names.is_empty() {
            "ONLY YOU".into()
        } else {
            format!("{} HERE", names.join(" · "))
        });
        words.push(match (&s.link, pending) {
            (vb_app::Link::Online, 0) => "SYNCED".into(),
            (vb_app::Link::Online, n) => format!("SYNCING {n}"),
            (vb_app::Link::Connecting, _) => "CONNECTING".into(),
            (vb_app::Link::Offline(_), 0) => "OFFLINE".into(),
            (vb_app::Link::Offline(_), n) => format!("OFFLINE · {n} QUEUED"),
        });
        if for_me > 0 {
            words.push(format!("{for_me} FOR YOU"));
        }
        if conflicts > 0 {
            words.push(format!("{conflicts} TO REVIEW · N"));
        }
        if key_changed {
            words.push("SERVER KEY CHANGED".into());
        }
        if knocks > 0 {
            words.push(format!("{knocks} KNOCKING"));
        }
        if asking > 0 {
            words.push(format!("ALSO SHARE · {asking}"));
        }
        if let Some(a) = s.following
            && let Some(p) = self.viewer.peers.get(&a)
        {
            let name = p.name.to_uppercase();
            words.push(if s.detached {
                format!("FOLLOW {name} · F")
            } else if s.followed_away() {
                // Outside the share: no file name (ShareFlow 05).
                if vb_app::i18n::english() {
                    format!("FOLLOW {name} · LOOKING ELSEWHERE")
                } else {
                    format!("FOLLOW {name} · 在看别的")
                }
            } else {
                format!("FOLLOW {name}")
            });
        }
        (rows, words.join(" · "), live)
    }

    /// The header: wordmark; where I am (the full path, dim, the image in
    /// paper); the grid in reference grey; who is here in a few words and
    /// the Glyph; Save with the number of unsaved edits.
    fn header(&self, cx: &mut Context<Self>) -> Div {
        let narrow = f64::from(self.layout().header.w) / self.scale < 804.0;
        let mut parts = self.breadcrumb_parts();
        if narrow && let Some(file) = parts.pop() {
            parts = vec![file];
        }
        let n = parts.len();
        // No image yet: no grid to describe.
        let mut grid = if self.idle() || self.no_image() {
            String::new()
        } else {
            self.geometry.clone()
        };
        if let Some(f) = &self.fourd {
            grid = format!("{grid} · {} vol · tr {:.1} s", f.series.frames, f.series.tr);
        }
        let (rows, sentence, live) = self.glyph_state();
        let swell =
            motion::Motion::playing(&self.motion.notice).map_or(1.0, |(ph, p)| ph.live_scale(p));
        let arrive = motion::Motion::playing(&self.motion.arrive);
        // After a save: one ripple along the header's lower edge, from Save.
        let cadence = motion::Motion::playing(&self.motion.cadence).map(|(ph, p)| {
            let w = self.layout().header.w as f32 / self.scale as f32 - 28.0;
            let n = (w / 8.0).max(1.0) as usize;
            div().absolute().left(px(14.0)).bottom(px(3.0)).child(
                ui::field(motion::cadence_row(ph, p, n))
                    .dot(2.0)
                    .gap(6.0)
                    .animate(),
            )
        });
        // The path, the image's name settling in when it has just arrived.
        // Where it does not fit, its end fades into the ink instead of
        // being cut against the grid beside it.
        let need: f32 = parts
            .iter()
            .map(|p| ui::mono_width(cx, p, 11.0))
            .sum::<f32>()
            + n.saturating_sub(1) as f32 * (2.0 * 8.0 + ui::mono_width(cx, "/", 11.0));
        let have = self.crumbs_w.get();
        let clipped = have > 0.0 && need > have + 0.5;
        let crumbs_w = self.crumbs_w.clone();
        let mut crumbs = ui::probe(div(), ui::Probe::Clip, "crumbs")
            .relative()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_w_0()
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, _, _| crumbs_w.set(f32::from(bounds.size.width)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );
        let mut at = 0usize;
        for (k, p) in parts.into_iter().enumerate() {
            if k > 0 {
                crumbs = crumbs.child(ui::mono("/", 11.0).text_color(c(0x585A5A)));
            }
            let colour = c(if k + 1 == n { TEXT } else { TEXT_4 });
            let start = at;
            at += p.chars().count();
            let leaving = self.motion.leaving().filter(|_| k + 1 == n);
            crumbs = crumbs.child(match (leaving, arrive) {
                // The old file name going out, dot by dot.
                (Some((ph, prog, old)), _) => {
                    ui::mono_settling(old.to_owned(), 11.0, move |i| motion::dissolve(ph, prog, i))
                        .text_color(colour)
                }
                (None, Some((ph, prog))) => {
                    ui::mono_settling(p, 11.0, move |i| motion::settle(ph, prog, start + i))
                        .text_color(colour)
                }
                (None, None) => ui::mono(p, 11.0).text_color(colour),
            });
        }
        if clipped {
            crumbs = crumbs.child(
                div()
                    .absolute()
                    .right_0()
                    .top_0()
                    .bottom_0()
                    .w(px(40.0))
                    .bg(gpui::linear_gradient(
                        90.0,
                        gpui::linear_color_stop(ca(INK, 0.0), 0.0),
                        gpui::linear_color_stop(ca(INK, 1.0), 1.0),
                    )),
            );
        }
        // (The title strips' runs keep redrawing while this settles.)
        ui::probe(div(), ui::Probe::Region, "workspace-header")
            .relative()
            .children(cadence)
            .h_full()
            .w_full()
            .flex()
            .items_center()
            .gap(px(14.0))
            .pl(px(15.0))
            .pr(px(8.0))
            .child(self.wordmark(cx))
            .child(div().w(px(1.0)).h(px(16.0)).bg(line(0.16)).flex_none())
            .child(crumbs)
            .when(!narrow && !grid.is_empty(), |d| {
                d.child(
                    ui::mono(grid, 10.0)
                        .text_color(c(TEXT_4))
                        .whitespace_nowrap(),
                )
            })
            .child(div().flex_1())
            .child(self.layout_bar(cx))
            // Collaboration off: no Glyph (CollabSwitch 02 A).
            .when(self.collab_on(), |d| d.child(
                ui::hit("glyph")
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .h(px(32.0))
                    .px(px(8.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(line(0.06)))
                    .child(
                        ui::mono(sentence, 10.0)
                            .text_color(c(TEXT_3))
                            .whitespace_nowrap(),
                    )
                    .child(
                        ui::glyph(&rows, swell).opacity(if self.session.is_some() && !live {
                            0.4
                        } else {
                            1.0
                        }),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.open_section = if this.open_section == 4 { 0 } else { 4 };
                        this.listen_nearby(cx);
                        cx.notify();
                    })),
            ))
            // Meshes alone have nothing to save (board MeshAlone).
            .when(
                !self.viewer.mesh_only || self.viewer.surface_rois_dirty() > 0,
                |d| d.child(self.save_button(cx)),
            )
    }

    fn rail(&self, cx: &mut Context<Self>) -> Div {
        let e = &self.viewer.edit;
        let tip = |name: &'static str, key: &'static str| {
            move |_: &mut Window, cx: &mut App| -> gpui::AnyView {
                cx.new(|_| ui::Tip(name.into(), key.into())).into()
            }
        };
        let tools: [(&str, &'static str, &'static str, Tool); 8] = [
            ("t-nav", "nav", "V", Tool::Navigate),
            ("t-brush", "brush", "B", Tool::Paint(BrushKind::Sphere)),
            ("t-adapt", "adapt", "A", Tool::Paint(BrushKind::Adaptive)),
            ("t-geo", "geo", "G", Tool::Paint(BrushKind::Geodesic)),
            ("t-grow", "grow", "O", Tool::Grow),
            ("t-shrink", "shrink", "I", Tool::Shrink),
            ("t-fill", "fill", "F", Tool::Fill),
            ("t-lasso", "lasso", "P", Tool::Lasso),
        ];
        // Meshes alone: nothing to paint on, only the navigate tool.
        let paints = !self.viewer.mesh_only;
        // A short rail (a low window, the macOS title bar) takes its tools
        // at 32 px rather than 36, so the quick ring keeps its full circle:
        // files, tools and erase; their hairlines; the spacer, ring and menu.
        let buttons = if paints { 10.0 } else { 2.0 };
        let lines = if paints { 2.0 } else { 1.0 };
        let gaps = buttons + lines + 3.0 - 1.0;
        let need = 12.0 + 36.0 * buttons + 9.0 * lines + 32.0 + 32.0 + 4.0 * gaps;
        let side = if (self.layout().rail.h as f64 / self.scale) < need { 32.0 } else { 36.0 };
        let button = move |id: &'static str, icon: &'static str, on: bool| ui::tool_sized(id, icon, on, side);
        let mut rail = ui::glass(8.0)
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.0))
            .py(px(6.0))
            .child(
                button("t-files", "folder", self.nav.open)
                    .tooltip(tip("files", "`"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.toggle_navigator();
                        cx.notify();
                    })),
            );
        for (i, (id, icon, key, tool)) in tools.into_iter().enumerate() {
            if !paints && i > 0 {
                break;
            }
            // Hairlines between files · view · edit.
            if i < 2 {
                rail = rail.child(div().w(px(20.0)).h(px(1.0)).my(px(4.0)).bg(line(0.12)));
            }
            let name = self.quick_name(vb_app::quick::QuickAction::Tool(tool));
            // A share role that may not paint: the brushes stay, dimmed
            // and inert (ShareRoles 04 B).
            let locked = i > 0 && self.viewer.read_only;
            let t = button(id, icon, e.tool == tool && !locked)
                .tooltip(move |_, cx| cx.new(|_| ui::Tip(name.into(), key.into())).into());
            rail = rail.child(if locked {
                t.opacity(0.3)
            } else {
                t.on_click(Self::act(cx, move |v| v.edit.tool = tool))
            });
        }
        let erasing = e.erase && matches!(e.tool, Tool::Paint(_));
        let ring_tip = self.tr("快捷环", "Quick ring");
        let ring_open = self.menu.is_some();
        let locked = self.viewer.read_only;
        rail.when(paints && locked, |r| {
            r.child(button("t-erase", "erase", false).opacity(0.3))
        })
        .when(paints && !locked, |r| {
            r.child(
                button("t-erase", "erase", erasing)
                    .tooltip(tip(self.tr("擦除", "Erase"), "E"))
                    .on_click(Self::act(cx, |v| {
                        v.edit.erase = !v.edit.erase;
                        if !matches!(v.edit.tool, Tool::Paint(_)) {
                            v.edit.tool = Tool::Paint(BrushKind::Sphere);
                        }
                    })),
            )
        })
        .child(div().flex_1())
        .child(
            // Quick ring: opens over the centre of the active view.
            ui::hit("t-ring")
                .size(px(32.0))
                .rounded(px(16.0))
                .border_1()
                .border_color(if ring_open { c(TEXT) } else { line(0.20) })
                .when(ring_open, |d| d.bg(c(TEXT)))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.border_color(line(0.4)))
                .child(ui::dot(if ring_open { c(INK) } else { c(TEXT) }, 5.0))
                .tooltip(move |_, cx| cx.new(|_| ui::Tip(ring_tip.into(), "SPACE".into())).into())
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    if this.menu.is_some() {
                        this.menu = None;
                        cx.notify();
                        return;
                    }
                    let layout = this.layout();
                    let r = layout
                        .panes
                        .iter()
                        .find(|(p, _)| *p == this.viewer.active_plane)
                        .map_or(layout.surface, |(_, r)| *r);
                    let s = this.scale;
                    let p = (
                        (r.x as f64 + r.w as f64 / 2.0) / s,
                        (r.y as f64 + r.h as f64 / 2.0) / s,
                    );
                    this.open_menu(p, window, cx);
                })),
        )
        .when(!self.start, |rail| {
            rail.child(self.workspace_menu_button(cx))
        })
    }

    fn inspector(&self, cx: &mut Context<Self>) -> Div {
        let v = &self.viewer;
        let e = &v.edit;

        // 02 Tool
        let tool_name = match e.tool {
            Tool::Navigate => self.tr("导航", "Navigate"),
            Tool::Paint(BrushKind::Sphere) => self.tr("球形画笔", "Sphere brush"),
            Tool::Paint(BrushKind::Adaptive) => self.tr("自适应画笔", "Adaptive brush"),
            Tool::Paint(BrushKind::Geodesic) => self.tr("测地线画笔", "Geodesic brush"),
            Tool::Grow => self.tr("边界外推", "Grow boundary"),
            Tool::Shrink => self.tr("边界内收", "Shrink boundary"),
            Tool::Fill => self.tr("填充", "Fill"),
            Tool::Lasso => self.tr("套索填充", "Lasso fill"),
        };
        let tool_name: String =
            if e.erase && matches!(e.tool, Tool::Paint(_) | Tool::Fill | Tool::Lasso) {
                format!("{tool_name} · {}", self.tr("擦除", "Erase"))
            } else {
                tool_name.to_string()
            };
        // Only what the tool uses; the rest under "more" (see palette::vis).
        use palette::{Opt, Vis};
        let more_n = [
            Opt::Size,
            Opt::Scope,
            Opt::Label,
            Opt::Range,
            Opt::Protect,
            Opt::LabelOps,
        ]
        .into_iter()
        .filter(|&o| palette::vis(e.tool, e.erase, o) == Vis::More)
        .count();
        let tool_more = self.tool_more;
        let show = |o: Opt| match palette::vis(e.tool, e.erase, o) {
            Vis::Shown => true,
            Vis::More => tool_more,
            Vis::Hidden => false,
        };
        let stepper =
            |id: &str, value: String, down: Listener<ClickEvent>, up: Listener<ClickEvent>| {
                ui::well(9.0)
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .p(px(2.0))
                    .child(
                        ui::raised(SharedId(format!("{id}-down")), 7.0)
                            .w(px(30.0))
                            .h(px(28.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child("−")
                            .on_click(down),
                    )
                    .child({
                        let (num, unit) = match value.split_once(' ') {
                            Some((n, u)) => (n.to_string(), u.to_string()),
                            None => (value, String::new()),
                        };
                        div()
                            .min_w(px(76.0))
                            .flex()
                            .items_end()
                            .justify_center()
                            .gap(px(4.0))
                            .child(ui::dots(num, 22.0).text_color(c(TEXT)))
                            .child(ui::mono(unit, 10.0).pb(px(3.0)).text_color(c(TEXT_3)))
                    })
                    .child(
                        ui::raised(SharedId(format!("{id}-up")), 7.0)
                            .w(px(30.0))
                            .h(px(28.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child("+")
                            .on_click(up),
                    )
            };
        let mut label_rows = self.label_list(cx);
        if v.label_table().get(e.label).is_none() {
            label_rows = label_rows.child(
                div()
                    .h(px(28.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .text_color(c(TEXT))
                    .child(ui::dot(c(LIVE), 6.0))
                    .child(if vb_app::i18n::english() {
                        format!("Label {} (not in the table; keys 1–9)", e.label)
                    } else {
                        format!("当前标签 {}（不在标签表中，数字键 1–9）", e.label)
                    }),
            );
        }
        let tool_body = div()
            .px(px(14.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .when(e.tool == Tool::Navigate, |d| {
                d.child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(c(TEXT_3))
                        .child(ui::prose(self.tr("导航：点击移动十字线。选一个绘制工具（B\u{a0}/\u{a0}A\u{a0}/\u{a0}G\u{a0}…）开始编辑，或 ⌘K 搜索所有操作。", "Click to move the crosshair. Choose a tool (B\u{a0}/\u{a0}A\u{a0}/\u{a0}G\u{a0}…) to edit, or press ⌘K to search commands."))),
                )
            })
            .when(show(Opt::Size), |d| d.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(ui::caption("radius  [ ]"))
                    .child(stepper(
                        "radius",
                        format!("{:.1} mm", e.radius_mm),
                        Box::new(Self::act(cx, |v| {
                            v.edit.radius_mm = (v.edit.radius_mm / 1.25).max(BRUSH_RADIUS_MIN)
                        })),
                        Box::new(Self::act(cx, |v| {
                            v.edit.radius_mm = (v.edit.radius_mm * 1.25).min(BRUSH_RADIUS_MAX)
                        })),
                    )),
            ))
            .when(show(Opt::Scope), |d| d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(ui::caption("scope  D"))
                    .child(
                        ui::segmented()
                            .child(
                                ui::segment("scope-2d", "2D SLICE", !e.three_d)
                                    .on_click(Self::act(cx, |v| v.edit.three_d = false)),
                            )
                            .child(
                                ui::segment("scope-3d", "3D SPHERE", e.three_d)
                                    .on_click(Self::act(cx, |v| v.edit.three_d = true)),
                            ),
                    ),
            ))
            // In 3D the brush paints a skin under the surface or the
            // whole ball (board I3DDraw3D 09 A); only while 3D is open.
            .when(v.surface.shown && matches!(e.tool, Tool::Paint(_)), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(ui::caption(self.tr("3D 深度", "3D depth")))
                        .child(
                            ui::segmented()
                                .child(
                                    ui::segment("brush-3d-skin", "SKIN", e.skin_3d)
                                        .on_click(Self::act(cx, |v| v.edit.skin_3d = true)),
                                )
                                .child(
                                    ui::segment("brush-3d-ball", "BALL", !e.skin_3d)
                                        .on_click(Self::act(cx, |v| v.edit.skin_3d = false)),
                                ),
                        ),
                )
            })
            // The lasso in 3D: the first structure seen, or everything
            // through to the back (board I3DDraw3D 09 B).
            .when(v.surface.shown && e.tool == Tool::Lasso && !v.mesh_only, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(ui::caption(self.tr("3D 穿过", "3D through")))
                        .child(
                            ui::segmented()
                                .child(
                                    ui::segment("lasso-3d-first", "FIRST", !e.through_all)
                                        .on_click(Self::act(cx, |v| v.edit.through_all = false)),
                                )
                                .child(
                                    ui::segment("lasso-3d-all", "ALL", e.through_all)
                                        .on_click(Self::act(cx, |v| v.edit.through_all = true)),
                                ),
                        ),
                )
            })
            // A surface region chosen: how its dotted edge moves (board
            // I3DConflicts 4 and 16). PEN = only while drawing.
            .when(v.surface_rois.current.is_some() && v.surface.shown, |d| {
                use vb_app::surface_roi::RoiMotion;
                let m = v.surface_rois.motion;
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(ui::caption(self.tr("区域动效", "motion")))
                        .child(
                            ui::segmented()
                                .child(
                                    ui::segment("roi-motion-off", "OFF", m == RoiMotion::Off)
                                        .on_click(Self::act(cx, |v| v.surface_rois.motion = RoiMotion::Off)),
                                )
                                .child(
                                    ui::segment("roi-motion-pen", "PEN", m == RoiMotion::Pen)
                                        .on_click(Self::act(cx, |v| v.surface_rois.motion = RoiMotion::Pen)),
                                )
                                .child(
                                    ui::segment("roi-motion-on", "ON", m == RoiMotion::On)
                                        .on_click(Self::act(cx, |v| v.surface_rois.motion = RoiMotion::On)),
                                ),
                        ),
                )
            })
            .when(show(Opt::Label), |d| d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(ui::caption("labels"))
                    .child(label_rows),
            ))
            .children(self.pinned_chips(cx))
            .when(show(Opt::Protect), |d| d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .text_size(px(13.0))
                    .child(
                        ui::switch("keep", !e.overwrite)
                            .on_click(Self::act(cx, |v| v.edit.overwrite = !v.edit.overwrite)),
                    )
                    .child(self.tr("保护其他标签", "Protect other labels"))
                    .child(div().flex_1())
                    .child(div().text_size(px(11.0)).text_color(c(TEXT_3)).child("K")),
            ))
            .when(show(Opt::Range), |d| d.child(self.intensity_window(cx)))
            .when(show(Opt::LabelOps), |d| d.child(self.label_actions(cx)))
            .when(more_n > 0, |d| {
                d.child(
                    ui::hit("tool-more")
                        .h(px(32.0))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(line(0.20))
                        .text_color(c(TEXT_2))
                        .cursor_pointer()
                        .hover(|s| s.bg(line(0.06)))
                        .child(ui::mono(
                            if tool_more { "− fewer options".to_string() } else { format!("+ {more_n} more options") },
                            10.0,
                        ))
                        .child(div().flex_1())
                        .child(ui::mono("⌘k", 10.0).text_color(c(TEXT_4)))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.tool_more = !this.tool_more;
                            cx.notify();
                        })),
                )
            });
        let tool = ui::card()
            .child(ui::section_head(
                "tool",
                Some(
                    div()
                        .text_size(px(12.0))
                        .text_color(c(TEXT))
                        .child(tool_name)
                        .into_any_element(),
                ),
            ))
            .child(tool_body);

        // 03 Layers
        let lp = v.layer_params;
        let shown = v.layers_shown();
        // While layers compute, the ramp is the progress and the head shows
        // the percentage where `live` sits; nothing is added to the card
        // (board QuietProgress 02 A).
        let progress = self.layers_progress();
        let live: Option<AnyElement> = match progress {
            Some(p) => Some(
                ui::dots(format!("{:.0}%", p * 100.0), 13.0)
                    .text_color(c(TEXT))
                    .into_any_element(),
            ),
            None => shown.then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(ui::dot(c(LIVE), 6.0))
                    .child(ui::mono("live", 10.0).text_color(c(TEXT)))
                    .into_any_element()
            }),
        };
        let ramp = (0..lp.layers).map(|i| {
            let k = (i as usize * (LAYER_RAMP.len() - 1)) / (lp.layers as usize - 1).max(1);
            let lit = progress.map_or(1.0, |p| {
                let at = p * f32::from(lp.layers) - f32::from(i);
                0.22 + 0.78 * at.clamp(0.0, 1.0)
            });
            div().flex_1().h_full().bg(c(LAYER_RAMP[k])).opacity(lit)
        });
        let layers_body = div()
            .px(px(14.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .when(self.has_labels(), |d| d.child(self.cortex_rows(cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .text_size(px(13.0))
                    .child(
                        // The probe says which way it is (the UI lint
                        // turns it on when a key was lost).
                        ui::probe_button(
                            ui::switch("layers", shown),
                            if shown { "layers-on" } else { "layers-off" },
                        )
                        .on_click(Self::act(cx, |v| v.toggle_layers())),
                    )
                    .child(self.tr("显示分层", "Show layers"))
                    .child(div().flex_1())
                    .child(div().text_size(px(11.0)).text_color(c(TEXT_3)).child("Y")),
            )
            .child(
                ui::segmented()
                    .child(
                        ui::segment("ev", "EQUIVOLUME", lp.method == Method::Equivolume).on_click(
                            Self::act(cx, |v| {
                                let mut p = v.layer_params;
                                p.method = Method::Equivolume;
                                v.set_layer_params(p);
                            }),
                        ),
                    )
                    .child(
                        ui::segment("ed", "EQUIDISTANT", lp.method == Method::Equidistant)
                            .on_click(Self::act(cx, |v| {
                                let mut p = v.layer_params;
                                p.method = Method::Equidistant;
                                v.set_layer_params(p);
                            })),
                    ),
            )
            .child(view3d_ui::row("LAYERS").child(self.scrub(
                view3d_ui::Strip {
                    id: "cortex-layers".into(),
                    n: 19,
                    at: Some(usize::from(lp.layers.clamp(2, 20)) - 2),
                    mark: None,
                    follows: false,
                    red: false,
                    after: false,
                    dot: 4.0,
                    w: view3d_ui::STRIP_W,
                    figure_w: view3d_ui::FIGURE_W,
                    edit: None,
                },
                lp.layers.to_string(),
                |i| (i + 2).to_string(),
                None,
                |v, i, twice| {
                    let mut p = v.layer_params;
                    p.layers = if twice { 6 } else { i as u16 + 2 };
                    if p.layers != v.layer_params.layers {
                        v.set_layer_params(p);
                    }
                },
                cx,
            )))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(ui::well(6.0).h(px(12.0)).p(px(2.0)).flex().children(ramp))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .text_size(px(11.0))
                            .text_color(c(TEXT_3))
                            .child(self.tr("WM 侧 · 第 1 层", "WM side · Layer 1"))
                            .child(self.tr("CSF 侧", "CSF side")),
                    ),
            )
            .children(self.depth_section(cx));
        let layers = ui::card()
            .child(ui::section_head("layers", live))
            .child(layers_body);

        // 04 Collaboration
        let collab_body = match (&self.devices, self.share_session()) {
            (Some(view), _) => self.devices_body(view, cx),
            (None, None) if self.fetching.is_some() => self.fetch_body(cx),
            (None, None) if self.nearby_open => self.nearby_body(cx),
            (None, None) => div()
                .px(px(14.0))
                .pb(px(12.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div().text_size(px(12.0)).text_color(c(TEXT_3)).child(self.tr("未连接", "Offline")),
                )
                .children(self.joined_idle_row(cx))
                .when(self.open_section == 4, |d| {
                    d.child(self.share_entries(cx)).child(self.devices_entry(cx))
                }),
            (None, Some(s)) => {
                let mut list = div()
                    .px(px(14.0))
                    .pb(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .text_size(px(13.0))
                    .children(self.changed_server_card(cx))
                    .children(self.knock_cards(cx))
                    .children(self.also_share_card(cx))
                    .children(self.block_ask_card(cx))
                    .children(self.knocking_card(cx));
                // The people of the shared file, also while it is in the
                // background (ShareScope Z1).
                let v = self.share_viewer();
                let me = vb_app::peer_color(s.author());
                list = list.child(
                    div()
                        .h(px(30.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(ui::dot(
                            c(((me[0] as u32) << 16) | ((me[1] as u32) << 8) | me[2] as u32),
                            7.0,
                        ))
                        .child(ui::mono(format!("{} (me)", v.user_name), 11.0).text_color(c(TEXT)))
                        .child(div().flex_1())
                        .child(ui::mono(format!("#{}", s.author()), 10.0).text_color(c(TEXT_4))),
                );
                for (a, p) in &v.peers {
                    let col = vb_app::peer_color(*a);
                    let same = p.cursor.is_some_and(|q| (q[2] - v.cursor[2]).abs() < 0.5);
                    let role = self.role_cell(*a, cx);
                    list =
                        list.child(
                            div()
                                .group(SharedString::from(format!("peer-{a}")))
                                .h(px(30.0))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(ui::dot(
                                    c(((col[0] as u32) << 16)
                                        | ((col[1] as u32) << 8)
                                        | col[2] as u32),
                                    7.0,
                                ))
                                .child(ui::mono(p.name.clone(), 11.0).text_color(c(TEXT)))
                                .child(div().flex_1())
                                .when(role.is_none(), |d| {
                                    d.child(
                                        ui::mono(
                                            if same {
                                                "same slice".to_string()
                                            } else {
                                                format!("#{a}")
                                            },
                                            10.0,
                                        )
                                        .text_color(c(if same { TEXT_2 } else { TEXT_4 })),
                                    )
                                })
                                .children(role),
                        );
                }
                if let vb_app::Link::Offline(why) = &s.link {
                    list = list.child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .text_size(px(12.0))
                            .text_color(c(TEXT))
                            .child(ui::dot(c(LIVE), 6.0).mt(px(5.0)))
                            .child(if vb_app::i18n::english() {
                                format!("Offline: {why} · edits are kept here and sync when back")
                            } else {
                                format!("离线：{why} · 编辑已保存在本地，重连后自动同步")
                            }),
                    );
                }
                if let Some(e) = &s.error {
                    list = list.child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .text_size(px(12.0))
                            .text_color(c(TEXT))
                            .child(ui::dot(c(LIVE), 6.0).mt(px(5.0)))
                            .child(format!("{}{e}", self.tr("服务器：", "Server: "))),
                    );
                }
                list.children(self.follow_row(cx))
                    .children(self.scope_section(cx))
                    .children(self.given_rows(cx))
                    .children(self.cache_row(cx))
                    .children(self.share_end_row(cx))
                    .when(self.open_section == 4, |l| l.child(self.devices_entry(cx)))
                    .child(self.conflict_panel(cx))
            }
        };
        let n_people = self
            .session
            .as_ref()
            .map_or(0, |_| self.viewer.peers.len() + 1);
        let collab = ui::card()
            .child(ui::section_head(
                "collab",
                Some(
                    div()
                        .flex()
                        .items_end()
                        .gap(px(6.0))
                        .child(ui::dots(format!("{n_people:02}"), 20.0).text_color(c(TEXT)))
                        .child(ui::mono("online", 10.0).pb(px(2.0)).text_color(c(TEXT_3)))
                        .into_any_element(),
                ),
            ))
            .child(collab_body);

        // The pen (always), the tabs, then at most one open page.
        let sample = self.fourd.as_ref().is_some_and(|f| f.sample_mode);
        let pages = self.inspector_pages();
        let open = self.open_section;
        let card: Option<AnyElement> = match open {
            2 => Some(self.page(2, tool, cx)),
            3 => Some(self.page(3, layers, cx)),
            5 => {
                let (card, switch) = self.qc_card(cx);
                Some(self.page_with(5, card, Some(switch), cx))
            }
            6 => Some(self.page(6, self.notes_card(cx), cx)),
            4 => Some(self.page(4, collab, cx)),
            8 => Some(self.page(8, self.file_card(cx), cx)),
            11 => Some(self.page(11, self.layers_page(cx), cx)),
            12 if !self.viewer.overlays.is_empty() => {
                Some(self.page(12, self.cluster_page(cx), cx))
            }
            14 if self.has_labels() => Some(self.page(14, self.roi_page(cx), cx)),
            9 if sample => self.course_card().map(|c| self.page(9, c, cx)),
            10 if sample => self.profile_card(cx).map(|c| self.page(10, c, cx)),
            _ => None,
        };
        // The tab highlight: on its tile, or gliding between two tiles
        // (tiles are (W − borders − padding − gaps) / 4 wide, 40 high).
        let inspector_w = vb_app::chrome::INSPECTOR_W as f32;
        let tile_w = (inspector_w - 2.0 - 12.0 - 6.0) / 4.0;
        let tile_at = |i: usize| {
            (
                6.0 + (i % 4) as f32 * (tile_w + 2.0),
                6.0 + (i / 4) as f32 * 42.0,
            )
        };
        let glide = self.tab_run.map(|r| (r.from, r.to, r.progress()));
        // How much tile i is "on" (for its text colour).
        let lit = |i: usize, n: u8| match glide {
            Some((_, to, k)) if i == to => k,
            Some((from, _, k)) if i == from => 1.0 - k,
            Some(_) => 0.0,
            None if n == 13 => (self.compute.open || self.compute.running()) as u8 as f32,
            None => (open == n) as u8 as f32,
        };
        let pill = glide.map(|(from, to, k)| {
            let (a, b) = (tile_at(from), tile_at(to));
            div()
                .absolute()
                .left(px((a.0 + (b.0 - a.0) * k).round()))
                .top(px((a.1 + (b.1 - a.1) * k).round()))
                .w(px(tile_w))
                .h(px(40.0))
                .rounded(px(4.0))
                .bg(c(SURFACE))
                .border_1()
                .border_color(line(0.16))
        });
        let pager = ui::glass(8.0)
            .relative()
            .flex_none()
            .p(px(6.0))
            .grid()
            .grid_cols(4)
            .gap(px(2.0))
            .children(pill)
            .children(pages.into_iter().enumerate().map(|(i, (n, name, alert))| {
                let on = if n == 13 { self.compute.open } else { open == n && glide.is_none() };
                let k = lit(i, n);
                // Running with the window closed: a breathing white dot
                // (ComputeOpen ② A).
                let breathing = n == 13 && self.compute.running() && !self.compute.open;
                ui::hit(SharedId(format!("page-{n}")))
                    .relative()
                    .opacity(self.tile_wake(i, n))
                    .h(px(40.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .cursor_pointer()
                    // On: a sunken tile and a bright name (board "Pager tiles", B).
                    .when(on, |d| d.bg(c(SURFACE)).border_1().border_color(line(0.16)))
                    .when(!on, |d| d.hover(|s| s.bg(line(0.05))))
                    .child(
                        ui::tracked(name.to_uppercase(), ui::MONO, 10.0, 0.04)
                            .text_color(ui::mix(TEXT_4, TEXT, k)),
                    )
                    .when(alert, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(4.0))
                                .right(px(5.0))
                                .child(ui::dot(c(LIVE), 4.0)),
                        )
                    })
                    .when(breathing, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(4.0))
                                .right(px(5.0))
                                .child(ui::dot(c(TEXT), 4.0).opacity(if self.motion.reduced {
                                    1.0
                                } else {
                                    compute_ui::breath()
                                })),
                        )
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if n == 13 {
                            return this.toggle_compute(cx);
                        }
                        let word = if this.open_section == n { "close" } else { name };
                        if let Ok(a) = vb_app::ctl::Action::parse(&["page", word]) {
                            this.perform_ui(a, cx);
                        }
                    }))
            }));
        div()
            .size_full()
            .relative()
            .child(
                ui::probe(div(), ui::Probe::Scroll, "inspector-scroll")
                    .id("inspector-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.inspector_scroll)
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(self.inspector_readouts(cx).opacity(self.readouts_wake()))
                    .child(pager)
                    // A page arrives within one beat (ARRIVE, short form).
                    // A new page's content rises into place (SETTLE).
                    .children(card.map(|card| {
                        // On the shell clock (rule M1), so traces see it.
                        let t = self.page_rise();
                        // Its own height: a long page scrolls rather than
                        // being squeezed into the column and cut off.
                        div()
                            .relative()
                            .flex_none()
                            .child(card)
                            .opacity(t)
                            .top(px(6.0 * (1.0 - t)))
                            .into_any_element()
                    }))
                    // Whatever room is left: the reserve area, never a hole.
                    .child(self.reserve(cx)),
            )
            // Both edges fade wherever there is more beyond.
            .children(ui::scroll_edges(
                &self.inspector_scroll,
                "inspector",
                ui::Under::Flat(INK),
            ))
    }

    /// The inspector's page tabs in order: (page, name, red dot).
    fn inspector_pages(&self) -> Vec<(u8, &'static str, bool)> {
        let v = &self.viewer;
        // Red dots on the page buttons: what needs a look.
        let qc_alert = v.topology().is_some_and(|(t, _)| !t.issues.is_empty());
        let notes_alert = v.notes_for_me() > 0;
        let collab_alert = !v.conflict_groups().is_empty()
            || self
                .session
                .as_ref()
                .is_some_and(|s| s.changed_server().is_some());
        let sample = self.fourd.as_ref().is_some_and(|f| f.sample_mode);
        let mut pages: Vec<(u8, &'static str, bool)> = vec![(11, "layers", false)];
        // Clusters are of a statistic: a scan laid over has none.
        if v.overlays.iter().any(|l| l.kind_word() != "image") {
            pages.push((12, "cluster", false));
        }
        // ROI by label, with a segmentation or atlas (board RoiTable 01 A).
        if self.has_labels() && !v.mesh_only {
            pages.push((14, "roi", false));
        }
        // Meshes alone: their layers and 3D only (board MeshAlone 04 T2).
        if v.mesh_only {
            pages.push((5, "3d", false));
        } else {
            pages.extend([
                (2, "tool", false),
                (5, "3d", qc_alert),
                (6, "notes", notes_alert),
                (4, "collab", collab_alert),
                (8, "file", false),
            ]);
            // Collaboration off: no COLLAB tab (CollabSwitch 02 A).
            if !self.collab_on() {
                pages.retain(|p| p.0 != 4);
            }
            // CORTEX only when there is something to layer (board
            // SegLayer 02 A + C), after TOOL.
            if self.has_labels() && vb_app::cortex::layerable(&self.cortex_present()) {
                let after_tool = pages.iter().position(|p| p.0 == 2).map_or(pages.len(), |k| k + 1);
                pages.insert(after_tool, (3, "cortex", false));
            }
        }
        if sample {
            pages.push((9, "course", false));
            pages.push((10, "depth", false));
        }
        // COMPUTE last; it opens its own window (ComputeOpen ① A).
        if self.compute.settings.enabled && !v.mesh_only {
            pages.push((13, "compute", false));
        }
        pages
    }

    /// The inspector folded away (boards Column A, ColumnRail A″): a rail
    /// as wide as the left one. The pen's label colour and radius, then the
    /// crosshair readings, each a line of the dot font turned 90°
    /// clockwise (it reads top to bottom), the key dim. Short of room the
    /// last readings give way (value, then z, y, x). A click opens the
    /// column again.
    fn column_rail(&self, height: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        use vb_app::dots::{DIM, DotField, Ink, ON};
        let v = &self.viewer;
        let e = &v.edit;
        let pen = !v.mesh_only && !self.only_looking() && !self.browsing_layers();
        let label = pen
            .then(|| v.label_table().get(e.label).map(|info| info.color))
            .flatten();
        let w = v.cursor;
        // Each reading with the widest number it usually takes: its slot
        // is at least that long, so the rail does not jump as the numbers
        // change.
        let mut readings = vec![
            ("X", format!("{:.2}", w[0]), "-000.00"),
            ("Y", format!("{:.2}", w[1]), "-000.00"),
            ("Z", format!("{:.2}", w[2]), "-000.00"),
        ];
        if !v.mesh_only
            && let Some(p) = v.cursor_voxel()
        {
            let value = v.image.value(p);
            readings.push((
                "VAL",
                if value.abs() >= 100.0 {
                    format!("{value:.0}")
                } else {
                    format!("{value:.3}")
                },
                "-00.000",
            ));
        }
        // Key and number together, aligned to the end of the slot (the
        // bottom, as it reads): digits change in place, the key stays next
        // to its number, and a shorter number leaves its room above the
        // key, between it and the reading before.
        let slot = |key: &str, value: &str, template: &str| {
            let blank = || vec![Ink::Clear; 7];
            let number = ui::turned_rows(&[(value, ON)]);
            let want = ui::turned_rows(&[(template, ON)]).len();
            let mut rows: Vec<Vec<Ink>> = (number.len()..want).map(|_| blank()).collect();
            if !key.is_empty() {
                rows.extend(ui::turned_rows(&[(key, DIM)]));
                rows.extend((0..3).map(|_| blank()));
            }
            rows.extend(number);
            let h = rows.len() as f32 * 2.6;
            (ui::field(DotField::rows(&rows)).dot(1.9).gap(0.7), h)
        };
        // What is left under the pen for the readings.
        // Swatch, gap, radius, then the hairline with a gap either side.
        let (radius, radius_h) = slot("", &format!("{:.1}", e.radius_mm), "00.0");
        let pen_h = if pen { 10.0 + 8.0 + radius_h + 14.0 + 1.0 + 14.0 } else { 0.0 };
        let mut room = height - 20.0 - pen_h - self.compute_rail_h();
        let mut shown = Vec::new();
        for (key, value, template) in &readings {
            let (dots, h) = slot(key, value, template);
            if h > room {
                break;
            }
            room -= h + 14.0;
            shown.push(div().flex_none().child(dots));
        }
        div()
            .id("column-rail")
            .size_full()
            .rounded(px(8.0))
            .border_1()
            .border_color(line(0.12))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(14.0))
            .py(px(10.0))
            .cursor_pointer()
            .when(pen, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(8.0))
                        .child(match label {
                            Some([r, g, b]) => ui::swatch(
                                ((r as u32) << 16) | ((g as u32) << 8) | b as u32,
                                false,
                            ),
                            None => div().child(ui::dot(c(LIVE), 6.0)),
                        })
                        .child(div().flex_none().child(radius)),
                )
                .child(div().w(px(20.0)).h(px(1.0)).flex_none().bg(line(0.12)))
            })
            .children(shown)
            .children(self.compute_rail_mark())
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_column();
                cx.notify();
            }))
    }

    /// The handle in the gap beside the inspector: five dim dots in a
    /// column that glow together under the pointer (`column.handle`); a click folds the column or
    /// opens it (board Column A).
    fn column_handle(&self, layout: &Layout, cx: &mut Context<Self>) -> Stateful<Div> {
        let s = self.scale as f32;
        let r = layout.inspector;
        let g = vb_app::chrome::COLUMN_GAP as f32;
        let k = self.column_handle.eased(self.motion.reduced);
        let halo = |blur: f32, o: f32| gpui::BoxShadow {
            color: ca(0xFFFFFF, o * k).into(),
            offset: gpui::point(px(0.0), px(0.0)),
            blur_radius: px(blur),
            spread_radius: px(0.0),
            inset: false,
        };
        ui::probe(div(), ui::Probe::Region, "column-handle")
            .id("column-handle")
            .absolute()
            .left(px(r.x as f32 / s - g))
            .top(px(r.y as f32 / s))
            .w(px(g))
            .h(px(r.h as f32 / s))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            // Five dots in a column (a grip), lit together.
            .child(div().flex().flex_col().gap(px(2.0)).children((0..5).map(|_| {
                div()
                    .size(px(3.0))
                    .rounded_full()
                    .bg(ca(0xFFFFFF, 0.3 + 0.7 * k))
                    .when(k > 0.0, |d| d.shadow(vec![halo(4.0, 0.6), halo(10.0, 0.25)]))
            })))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if this.column_handle.set(*over) {
                    cx.notify();
                }
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_column();
                cx.notify();
            }))
    }

    fn inspector_readouts(&self, cx: &mut Context<Self>) -> Div {
        div()
            .relative()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(8.0))
            .child(if self.browsing_layers() {
                self.layer_card(cx).into_any_element()
            } else if self.viewer.mesh_only {
                self.mesh_card(cx).into_any_element()
            } else if self.only_looking() {
                self.image_card(cx).into_any_element()
            } else {
                self.pen_card(cx).into_any_element()
            })
            .child(self.cursor_card(cx))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .m(px(2.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(line(0.16)),
            )
    }

    /// The reserve area under the inspector's cards (board "Quiet fill",
    /// A): a dot field fading upwards; the pointer disturbs the dots near
    /// it slightly; it breathes when idle. Pure decoration, it gives way to
    /// pages.
    fn reserve(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.reserve_field("reserve", cx)
    }

    /// The reserve's dot ground (board Fill, A) in any empty place: the
    /// inspector's reserve, a navigator with a single file (board Empty).
    pub(crate) fn reserve_field(&self, id: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        let life = motion::touch_life();
        let touches: Vec<(f32, f32, f64)> = self
            .fill_touches
            .iter()
            .map(|(x, y, t)| (*x, *y, t.elapsed().as_secs_f64()))
            .filter(|r| r.2 < life)
            .collect();
        let drift = self.motion.drifting();
        let moving = !touches.is_empty();
        let clock = ui::clock();
        ui::probe(div(), ui::Probe::Region, id)
            .id(id)
            .flex_1()
            .min_h(px(0.0))
            .bg(c(INK))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let pitch = 8.0f32;
                        let dot = 2.2f32;
                        let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                        if h < 24.0 {
                            return;
                        }
                        let (ox, oy) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                        let local: Vec<(f32, f32, f64)> = touches
                            .iter()
                            .map(|(x, y, a)| (x - ox, y - oy, *a))
                            .collect();
                        // Every input of the dots: the image is kept while
                        // none changes (the trembling runs at 12 a second).
                        let mut parts = vec![drift.unwrap_or(-1.0)];
                        if moving {
                            parts.push((clock * 12.0).floor());
                            for (x, y, a) in &local {
                                parts.extend([*x as f64, *y as f64, *a]);
                            }
                        }
                        let key = ui::raster_key(&parts);
                        ui::paint_raster(window, bounds, id, key, c(INK), |raster| {
                            // Preserve alignment with the ground grid across the
                            // boundary. The ink background masks it inside the field.
                            let snap = |o: f32| {
                                let first = o + dot;
                                first + (4.0 - first).rem_euclid(pitch) - o
                            };
                            let (x0, y0) = (snap(ox), snap(oy));
                            let cols = ((w - dot - x0) / pitch).floor().max(0.0) as usize + 1;
                            let rows = ((h - dot - y0) / pitch).floor().max(0.0) as usize + 1;
                            for r in 0..rows {
                                for c in 0..cols {
                                    let (x, y) = (x0 + c as f32 * pitch, y0 + r as f32 * pitch);
                                    let (a, dx, dy) =
                                        motion::fill_dot(x, y, h, r * cols + c, drift, &local, clock);
                                    // Worn away in places, the edges blunt.
                                    let (gx, gy) = (
                                        ((ox + x) / pitch).round() as i64,
                                        ((oy + y) / pitch).round() as i64,
                                    );
                                    let (k, spread) =
                                        motion::wear(gx, gy, (1.0 - y / h.max(1.0)).clamp(0.0, 1.0));
                                    let a = a * k;
                                    if a < 0.004 {
                                        continue;
                                    }
                                    if spread < 0.05 {
                                        raster.circle((x + dx, y + dy), dot, ca(TEXT, a));
                                    } else {
                                        raster.dot(
                                            (x + dx, y + dy),
                                            dot,
                                            vb_app::dots::Form {
                                                spread,
                                                ..Default::default()
                                            },
                                            ca(TEXT, a),
                                        );
                                    }
                                }
                            }
                        });
                        if moving {
                            window.request_animation_frame();
                        }
                    },
                )
                .size_full(),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.motion.reduced {
                    return;
                }
                let p = (f32::from(e.position.x), f32::from(e.position.y));
                // A short trail of where the pointer passed.
                let fresh = this.fill_touches.last().is_none_or(|(x, y, t)| {
                    t.elapsed().as_secs_f64() > 0.05
                        || ((x - p.0).powi(2) + (y - p.1).powi(2)).sqrt() > 8.0
                });
                if fresh {
                    let life = motion::touch_life();
                    this.fill_touches
                        .retain(|r| r.2.elapsed().as_secs_f64() < life);
                    if this.fill_touches.len() >= 12 {
                        this.fill_touches.remove(0);
                    }
                    this.fill_touches.push((p.0, p.1, clock::Instant::now()));
                    cx.notify();
                }
            }))
    }

    /// Where the crosshair is and what is under it, always in view:
    /// x y z, the value, the label and the cortical depth.
    fn cursor_card(&self, cx: &mut Context<Self>) -> Div {
        let v = &self.viewer;
        let w = v.cursor;
        let reduced = self.motion.reduced;
        let glow = |i: usize| self.readout_glow[i].eased(reduced);
        // A reading under the pointer glows (readout.glow): its figures
        // brighten over a soft halo, its key comes up a step.
        let hover = |i: usize, cell: Div| {
            let key = [
                "readout-x",
                "readout-y",
                "readout-z",
                "readout-value",
                "readout-label",
            ][i];
            ui::probe(cell, ui::Probe::Region, key)
                .id(key)
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if this.readout_glow[i].set(*over) {
                        cx.notify();
                    }
                }))
                .into_any_element()
        };
        let key =
            |k: &'static str, g: f32| ui::mono(k, 9.0).text_color(ca(0xFFFFFF, 0.4 + 0.3 * g));
        let axis = |i: usize, k: &'static str, x: f64| {
            hover(
                i,
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(key(k, glow(i)))
                    .child(ui::dots_glow(format!("{x:.2}"), 18.0, TEXT, glow(i))),
            )
        };
        let row = |k: &'static str, body: AnyElement| {
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(12.0))
                .child(
                    div()
                        .w(px(44.0))
                        .flex_none()
                        .child(ui::mono(k, 9.0).text_color(c(TEXT_4))),
                )
                .child(body)
        };
        let mut card = ui::probe(div(), ui::Probe::Region, "cursor-readout")
            .relative()
            .flex_none()
            .px(px(16.0))
            .pt(px(20.0))
            .pb(px(14.0))
            .flex()
            .flex_col()
            .gap(px(9.0))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(16.0))
                    .right(px(16.0))
                    .h(px(1.0))
                    .bg(line(0.15)),
            );
        // One grid of readings under the one line (board Narrow, readout
        // B): x y z, then the value in the same figures, the label beside
        // it as words (names are long).
        let mut grid = div()
            .grid()
            .grid_cols(3)
            .gap_x(px(8.0))
            .gap_y(px(12.0))
            .child(axis(0, "x", w[0]))
            .child(axis(1, "y", w[1]))
            .child(axis(2, "z", w[2]));
        let cell = |k: &'static str, body: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .min_w_0()
                .child(ui::mono(k, 9.0).text_color(c(TEXT_4)))
                .child(body)
        };
        let lit = |i: usize, k: &'static str, body: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .min_w_0()
                .child(key(k, glow(i)))
                .child(body)
        };
        match v.cursor_voxel() {
            // Meshes alone: the vertex under the crosshair (board MeshAlone 04 T2).
            Some(_) if v.mesh_only => {
                let (index, mesh, map) = self.vertex_cells();
                grid = grid
                    .child(cell("vertex", index))
                    .child(cell("mesh", mesh).col_span(2));
                card = card.child(grid);
                if let Some(map) = map {
                    card = card.child(row(
                        "map",
                        div().text_color(c(TEXT_2)).child(map).into_any_element(),
                    ));
                }
            }
            Some(p) => {
                let label = v.labels().label(p);
                let value = v.image.value(p);
                grid = grid.child(hover(
                    3,
                    lit(
                        3,
                        "value",
                        ui::dots_glow(
                            if value.abs() >= 100.0 {
                                format!("{value:.0}")
                            } else {
                                format!("{value:.3}")
                            },
                            18.0,
                            TEXT,
                            glow(3),
                        )
                        .into_any_element(),
                    ),
                ));
                let name =
                    if label == 0 {
                        div()
                            .text_color(ca(0xFFFFFF, 0.3 + 0.5 * glow(4)))
                            .child("—")
                            .into_any_element()
                    } else {
                        let [r, g, b] = v.palette.get(label).0;
                        ui::probe(div(), ui::Probe::Clip, "cursor-label")
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(div().size(px(8.0)).flex_none().rounded(px(2.0)).bg(c(((r
                                as u32)
                                << 16)
                                | ((g as u32) << 8)
                                | b as u32)))
                            .text_color(ca(0xFFFFFF, 0.85 + 0.15 * glow(4)))
                            .child(format!("{label} · {}", v.label_name(label)))
                            .into_any_element()
                    };
                // As tall as the figures beside it.
                let name = div()
                    .h(px(18.0))
                    .flex()
                    .items_center()
                    .text_size(px(12.0))
                    .child(name)
                    .into_any_element();
                grid = grid.child(hover(4, lit(4, "label", name).col_span(2)));
                card = card.child(grid);
                // The space over x y z, MNI ≈ under them (Pointer 03 A).
                card = card.children(self.mni_line()).children(self.space_mark(cx));
                // REGION: what the atlases call this place, its own row
                // under LABEL (board Pointer 05′, 06‴ B).
                if let Some(rows) = self.region_rows(w, cx) {
                    card = card.child(rows);
                }
                // Only once layers are on: without them the row would
                // only ever say "none" (board Walk 02).
                if let Some(f) = v.layer_field() {
                    let depth = match f.depth(p) {
                        Some(d) => {
                            if vb_app::i18n::english() {
                                format!("Layer {} / {} · {:.2}", f.layer(p), f.params().layers, d)
                            } else {
                                format!("第 {} / {} 层 · {:.2}", f.layer(p), f.params().layers, d)
                            }
                        }
                        None => self.tr("不在皮层内", "Outside the cortex").into(),
                    };
                    let depth = match v.thickness_at_cursor() {
                        Some(t) => format!("{depth} · {t:.2} mm"),
                        None => depth,
                    };
                    card = card.child(row(
                        "depth",
                        div().text_color(c(TEXT_2)).child(depth).into_any_element(),
                    ));
                }
            }
            None => {
                card = card.child(grid).child(
                    div()
                        .text_size(px(12.0))
                        .text_color(c(TEXT_3))
                        .child(self.tr("十字线在体积外", "Crosshair outside volume")),
                );
            }
        }
        let layers = self.layer_readout_rows();
        if !layers.is_empty() {
            card = card.child(div().h(px(1.0)).bg(line(0.08))).children(layers);
        }
        card
    }

    /// A slab (one world axis under half the longest: a partial-coverage
    /// run) opens as 1+3 with the plane along its two long axes large, and
    /// zoomed to the data. 0 still returns to the whole field (Walk 04).
    fn fit_slab(&mut self) {
        if !std::mem::take(&mut self.fit_slab_pending) || self.start {
            return;
        }
        let (lo, hi) = self.viewer.world_bounds();
        let size = [0, 1, 2].map(|a| (hi[a] - lo[a]).max(1e-3));
        let thin = (0..3)
            .min_by(|&a, &b| size[a].total_cmp(&size[b]))
            .unwrap_or(2);
        let long = size.iter().cloned().fold(0.0, f64::max);
        if size[thin] * 2.0 >= long || self.arrangement != vb_app::Arrangement::Quad {
            return;
        }
        let (plane, across, down) = match thin {
            0 => (Plane::Sagittal, size[1], size[2]),
            1 => (Plane::Coronal, size[0], size[2]),
            _ => (Plane::Axial, size[0], size[1]),
        };
        self.arrangement = vb_app::Arrangement::Main;
        self.viewer.active_plane = plane;
        self.main_view = vb_app::MainView::Slice(plane);
        let centre = [0, 1, 2].map(|a| (lo[a] + hi[a]) / 2.0);
        self.viewer.pan = centre;
        self.viewer.cursor = centre;
        let layout = self.layout();
        if let Some((_, r)) = layout.panes.iter().find(|(p, _)| *p == plane) {
            let (w, h) = (r.w.max(1) as f64, r.h.max(1) as f64);
            // mm per pixel at zoom 1 is extent / min(w, h).
            let fit = (w / across).min(h / down) * 0.92;
            let zoom = fit * self.viewer.extent() / w.min(h);
            self.viewer.zoom = zoom.clamp(1.0, 64.0);
        }
        self.dirty = true;
    }

    /// The 3D view has a frame: wanted (S). Without a segmentation it
    /// draws the image (board Volume3D).
    fn surface_in_layout(&self) -> bool {
        self.viewer.surface.shown
    }

    /// Only looking: navigating, no segmentation loaded or being drawn.
    /// The pen card then gives its place to the image (board Walk 01).
    fn only_looking(&self) -> bool {
        self.viewer.edit.tool == Tool::Navigate
            && self.labels_path.is_none()
            && self.session.is_none()
            && !self.unsaved()
    }

    /// IMAGE · KIND, the name, the grid and the display window. Opens the
    /// FILE page. The row under the pointer comes closer (Views 01 A): it
    /// grows from its left edge, its neighbours a little, and a line of
    /// detail fades in at its end; every row keeps its slot, so nothing
    /// else moves.
    fn image_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let v = &self.viewer;
        let full = self
            .image_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // A BIDS suffix when there is one, else the format by extension
        // (`.mgz` is not NIfTI, §7.58 16).
        let lower = full.to_ascii_lowercase();
        let format = if lower.ends_with(".mgz") || lower.ends_with(".mgh") {
            "mgh"
        } else if lower.ends_with(".dcm") || self.current_entry().is_some_and(|i| {
            self.nav.ws.as_ref().is_some_and(|ws| ws.images.get(i).is_some_and(|e| e.dicom.is_some()))
        }) {
            "dicom"
        } else {
            "nifti"
        };
        let kind = vb_app::files::Name::parse(&full)
            .and_then(|n| n.suffix)
            .unwrap_or_else(|| format.into());
        let grid = vb_app::fileinfo::grid(v.image.dims(), &v.image.affine(), 1);
        let (lo, hi) = v.window;
        let detail = self.image_details();
        let reduced = self.motion.reduced;
        let lens = &self.image_rows;
        // Slot heights fit each row at its largest.
        const SLOTS: [f32; 4] = [16.0, 22.0, 16.0, 16.0];
        // The row under the pointer is drawn as large as its own text and
        // its detail let it, side by side within the card: its size comes
        // from their measured widths, never beyond LIFT and never below its
        // size at rest; when the detail does not fit even then, the detail
        // gives way (board NameRow, R1). The name row does not grow: its
        // full name opens under it instead (NameRow A + M1).
        let mono_w = |t: &str, size: f32| ui::mono_width(cx, t, size);
        let measured = self.image_card_w.get();
        let room = if measured > 0.0 {
            measured
        } else {
            vb_app::chrome::INSPECTOR_W as f32 - 48.0
        } - 4.0;
        let window_text = format!("{lo:.0} … {hi:.0}");
        let name = vb_app::names::short(&full);
        let rest = [
            mono_w("image", 10.0) + mono_w("·", 10.0) + mono_w(&kind, 10.0) + 16.0,
            ui::plain_width(cx, &name, ui::SANS, 14.0),
            mono_w(&grid, 10.0),
            mono_w("window", 10.0) + 8.0 + mono_w(&window_text, 10.0),
        ];
        let own = [0, 1, 2, 3].map(|i| room - 10.0 - mono_w(&detail[i], 9.0));
        let fits = [0, 1, 2, 3].map(|i| i != 1 && own[i] >= rest[i]);
        let target = [0, 1, 2, 3].map(|i| {
            if fits[i] {
                (own[i] / rest[i].max(1.0)).min(1.0 + rows::LIFT)
            } else {
                1.0
            }
        });
        // The full file name, cut into lines that fill the card (one
        // monospaced character is one fixed step).
        const NAME_PX: f32 = 9.0;
        const NAME_EM: f32 = 0.04;
        const NAME_LINE: f32 = 13.0;
        let step = ui::tracked_width(cx, "00", ui::MONO, NAME_PX, NAME_EM)
            - ui::tracked_width(cx, "0", ui::MONO, NAME_PX, NAME_EM);
        let per_line = ((room + NAME_PX * NAME_EM) / step.max(1.0)).floor().max(8.0) as usize;
        let name_lines: Vec<String> = full
            .chars()
            .collect::<Vec<_>>()
            .chunks(per_line)
            .map(|c| c.iter().collect())
            .collect();
        let reveal = self.name_reveal.eased(reduced);
        let row = |i: usize, content: Div, cx: &mut Context<Self>| {
            let d = if fits[i] { lens.detail(i, reduced) } else { 0.0 };
            div()
                .id(("image-row", i))
                .h(px(SLOTS[i]))
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.0))
                .overflow_hidden()
                .child(content)
                .when(d > 0.0, |r| {
                    r.child(
                        ui::mono(detail[i].clone(), 9.0)
                            .flex_none()
                            .whitespace_nowrap()
                            .text_color(c(TEXT_4))
                            .opacity(d),
                    )
                })
                .on_hover(cx.listener(move |this, inside: &bool, _, cx| {
                    let changed = if i == 1 {
                        // The name: the rows rest; its full name opens on
                        // the hover of the name and the full name together
                        // (below), so moving onto it does not shut it.
                        *inside && this.image_rows.set(None)
                    } else if *inside {
                        this.image_rows.set(Some(i))
                    } else {
                        this.image_rows.leave(i)
                    };
                    if changed {
                        cx.notify();
                    }
                }))
        };
        // How far the row has come (0…1 of LIFT) takes it towards its size.
        let s = |i: usize| {
            let come = (lens.scale(i, reduced) - 1.0) / rows::LIFT;
            1.0 + come * (target[i] - 1.0)
        };
        let r0 = row(
            0,
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.0 * s(0)))
                .text_color(c(TEXT_4))
                .child(ui::mono("image", 10.0 * s(0)))
                .child(ui::mono("·", 10.0 * s(0)))
                .child(ui::mono(kind, 10.0 * s(0))),
            cx,
        );
        // No tooltip in the card: the full name opens under the short one
        // (board NameRow, R2).
        let r1 = row(
            1,
            // One line, its end fading into the card (names.md F2).
            div().flex().flex_1().min_w_0().child(
                ui::probe(div(), ui::Probe::Clip, "image-card-name")
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(14.0))
                    .text_color(c(TEXT))
                    .child(name.clone())
                    .child(ui::name_fade(c(INK), ui::need_plain(name.clone(), ui::SANS, 14.0), 1.0)),
            ),
            cx,
        );
        // Room opens first (0…0.6 of the fold), the name settles into it
        // from 4 px below (0.4…1); closing runs the other way round.
        let room_p = (reveal / 0.6).min(1.0);
        let text_p = ((reveal - 0.4) / 0.6).clamp(0.0, 1.0);
        let name_h = 2.0 + NAME_LINE * name_lines.len() as f32;
        let r1 = div()
            .id("image-card-name-row")
            .flex()
            .flex_col()
            .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                if this.name_reveal.set(*inside) {
                    cx.notify();
                }
            }))
            .child(r1)
            .child(
            div()
                .id("image-card-full-name")
                .h(px(name_h * room_p))
                .overflow_hidden()
                .child(
                    div()
                        .pt(px(2.0 + 4.0 * (1.0 - text_p)))
                        .opacity(text_p)
                        .flex()
                        .flex_col()
                        .children(name_lines.into_iter().map(|line| {
                            ui::tracked(line, ui::MONO, NAME_PX, NAME_EM)
                                .h(px(NAME_LINE))
                                .text_color(c(TEXT_3))
                        })),
                ),
        );
        let r2 = row(
            2,
            ui::mono(grid, 10.0 * s(2))
                .flex_none()
                .text_color(c(TEXT_2)),
            cx,
        );
        // The window is a setting, not a reading: small text, so the
        // crosshair's numbers below are the card's only large figures
        // (board Narrow, readout B).
        let r3 = row(
            3,
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.0 * s(3)))
                .child(ui::mono("window", 10.0 * s(3)).text_color(c(TEXT_4)))
                .child(ui::mono(window_text.clone(), 10.0 * s(3)).text_color(c(TEXT_2))),
            cx,
        );
        let card_w = self.image_card_w.clone();
        let body = div()
            .id("image-card")
            .map(|d| ui::probe_button(d, "image-card"))
            .relative()
            .child(
                canvas(
                    move |bounds, _, _| card_w.set(f32::from(bounds.size.width)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .flex()
            .flex_col()
            .gap(px(4.0))
            .cursor_pointer()
            .child(r0)
            .child(r1)
            .child(r2)
            .child(r3)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.open_section = if this.open_section == 8 { 0 } else { 8 };
                cx.notify();
            }));
        ui::probe(div(), ui::Probe::Region, "image-readout")
            .flex_none()
            .p(px(16.0))
            .pb(px(10.0))
            .child(body)
    }

    /// The image card's row details (T1): the file's format and size, its
    /// full name, its space, how the window was chosen. Read once per
    /// image.
    fn image_details(&self) -> [String; 4] {
        let Some(path) = self.image_path.clone() else {
            return Default::default();
        };
        if let Some((p, d)) = self.image_detail.borrow().as_ref()
            && *p == path
        {
            return d.clone();
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let nifti = name.ends_with(".nii") || name.ends_with(".nii.gz");
        let format = if nifti {
            vb_app::fileinfo::nifti_format(&path)
        } else {
            path.extension()
                .map(|e| e.to_string_lossy().to_uppercase())
                .unwrap_or_else(|| "FOLDER".into())
        };
        let size = std::fs::metadata(&path)
            .ok()
            .filter(|m| m.is_file())
            .map(|m| {
                let mb = m.len() as f64 / 1e6;
                if mb >= 10.0 {
                    format!(" · {mb:.0} MB")
                } else {
                    format!(" · {mb:.1} MB")
                }
            })
            .unwrap_or_default();
        let space = if nifti {
            vb_app::fileinfo::nifti_space(None, &path)
        } else {
            "SCANNER RAS".into()
        };
        let d = [
            format!("{format}{size}"),
            name,
            space,
            "AUTO · 0.5–99.5 %".to_string(),
        ];
        *self.image_detail.borrow_mut() = Some((path, d.clone()));
        d
    }

    /// The pen readout opens the tool page. Its scale adjusts the radius directly.
    fn pen_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let v = &self.viewer;
        let e = &v.edit;
        let erasing = e.erase && matches!(e.tool, Tool::Paint(_) | Tool::Fill | Tool::Lasso);
        // On a FreeSurfer surface in 3D the brush draws a region of the
        // surface, not the segmentation (§7.58 21): the card says which.
        let roi = (v.surface.shown
            && matches!(e.tool, Tool::Paint(_) | Tool::Lasso)
            && v.sources_3d().has(vb_app::source3d::Source::Fs))
        .then(|| {
            v.surface_rois
                .current
                .and_then(|(m, r)| v.meshes.get(m)?.rois.get(r))
                .map(|r| (r.name.strip_suffix(".label").unwrap_or(&r.name).to_string(), r.color))
        });
        let [r, g, b] = match &roi {
            Some(Some((_, c))) => *c,
            _ => v.palette.get(e.label).0,
        };
        let colour = ((r as u32) << 16) | ((g as u32) << 8) | b as u32;
        // The tool and where it acts, in a few letters.
        let mode = format!(
            "{} · {}",
            e.tool.name(),
            if roi.is_some() {
                "surface"
            } else if e.three_d {
                "3d"
            } else {
                "2d"
            }
        );
        let name = match roi {
            _ if erasing => self.tr("擦除", "Erase").to_string(),
            Some(Some((n, _))) => n,
            Some(None) => self.tr("新区域", "New region").to_string(),
            None => v.label_name(e.label),
        };
        let readout = div()
            .id("pen")
            .map(|d| ui::probe_button(d, "pen"))
            .relative()
            .rounded(px(6.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .cursor_pointer()
            .hover(|s| s.bg(line(0.035)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .size(px(14.0))
                            .rounded(px(3.0))
                            .when(erasing, |d| d.border_1().border_color(c(TEXT)))
                            .when(!erasing, |d| d.bg(c(colour))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(15.0))
                            .text_color(c(TEXT))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(name),
                    )
                    .child(ui::mono(mode, 10.0).text_color(c(TEXT_3))),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(6.0))
                    .child(ui::dots(format!("{:.1}", e.radius_mm), 40.0).text_color(c(TEXT)))
                    .child(ui::mono("mm", 10.0).pb(px(5.0)).text_color(c(TEXT_4)))
                    .child(div().flex_1())
                    .when(!e.overwrite, |d| {
                        d.child(
                            ui::mono("keep others", 10.0)
                                .pb(px(5.0))
                                .text_color(c(TEXT_4)),
                        )
                    }),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.open_section = if this.open_section == 2 { 0 } else { 2 };
                cx.notify();
            }));
        ui::probe(div(), ui::Probe::Region, "pen-readout")
            .flex_none()
            .p(px(16.0))
            .pb(px(8.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(readout)
            .child(self.brush_scale(cx))
    }

    fn brush_scale_index(x: gpui::Pixels, left: gpui::Pixels) -> usize {
        ((f32::from(x - left) / BRUSH_SCALE_PITCH).floor() as usize).min(BRUSH_SCALE_POINTS - 1)
    }

    fn set_brush_scale(&mut self, index: usize, cx: &mut Context<Self>) {
        let t = index as f64 / (BRUSH_SCALE_POINTS - 1) as f64;
        let radius = BRUSH_RADIUS_MIN * (BRUSH_RADIUS_MAX / BRUSH_RADIUS_MIN).powf(t);
        if self.viewer.edit.radius_mm != radius {
            self.viewer.edit.radius_mm = radius;
            self.changed(cx);
        }
    }

    fn brush_scale(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use vb_app::dots::{DotField, Ink};

        let t = (self.viewer.edit.radius_mm / BRUSH_RADIUS_MIN).ln()
            / (BRUSH_RADIUS_MAX / BRUSH_RADIUS_MIN).ln();
        let selected = (t.clamp(0.0, 1.0) * (BRUSH_SCALE_POINTS - 1) as f64).round() as usize;
        let hover = self.brush_scale_hover.target();
        let marks = DotField::row((0..BRUSH_SCALE_POINTS).map(|i| {
            if hover.is_some_and(|target| i > selected.min(target) && i <= selected.max(target)) {
                Ink::Faint(0.45)
            } else if i <= selected {
                Ink::Paper(1.0)
            } else {
                Ink::Faint(0.14)
            }
        }))
        .with_knob(Some(selected));
        let left = std::rc::Rc::new(std::cell::Cell::new(px(0.0)));
        let measure = left.clone();
        let hover_left = left.clone();

        ui::probe_button(div(), "brush-scale")
            .id("brush-scale")
            .relative()
            .w(px(BRUSH_SCALE_POINTS as f32 * BRUSH_SCALE_PITCH))
            .h(px(20.0))
            .flex()
            .items_center()
            .pl(px(2.0))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, _, _| measure.set(bounds.origin.x),
                )
                .absolute()
                .inset_0(),
            )
            .child(
                self.brush_scale_hover
                    .draw(marks, 2.25, self.motion.reduced)
                    .dot(4.0)
                    .knob(6.0)
                    .pitch(BRUSH_SCALE_PITCH),
            )
            .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                if !inside && this.brush_scale_hover.set(None) {
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                let index = Self::brush_scale_index(e.position.x, hover_left.get());
                if this.brush_scale_hover.set(Some(index)) {
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.motion.input();
                    // A double click goes back to the default radius
                    // (board DotSliders 02).
                    if e.click_count >= 2 {
                        this.brush_scale_drag = None;
                        this.viewer.edit.radius_mm = vb_app::EditSettings::default().radius_mm;
                        this.changed(cx);
                        return;
                    }
                    this.brush_scale_drag = Some(left.get());
                    let index = Self::brush_scale_index(e.position.x, left.get());
                    this.brush_scale_hover.set(Some(index));
                    this.set_brush_scale(index, cx);
                    cx.notify();
                }),
            )
    }

    /// The status line: quiet facts that change as you work, on the
    /// ground without a panel. Left: the renderer, background work and the
    /// latest notice; right: the current tool's gestures.
    fn status_line(&self) -> Div {
        let v = &self.viewer;
        let m = |t: String| ui::mono(t, 10.0);
        let ready = if self.streaming > 0 {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(ui::dot(ca(TEXT, 0.45), 5.0))
                .child(m(format!("streaming {}", self.streaming)))
        } else {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(ui::dot(c(TEXT), 5.0))
                .child(m(match self.backend.slots() {
                    Some(_) => "ready · gpu".into(),
                    None => "ready · cpu".into(),
                }))
        };
        let job = |name: &'static str, progress: Option<f32>| {
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_color(c(TEXT_2))
                .child(m(name.into()))
                .child(match progress {
                    Some(p) => ui::dot_bar(p, 12, 3.0).gap(3.0).into_any_element(),
                    None => ui::waiting_dots(12, 3.0, 3.0, self.motion.ambient).into_any_element(),
                })
                .children(progress.map(|p| m(format!("{:.0}%", p * 100.0))))
        };
        let mut jobs_named: Vec<(&'static str, Option<f32>)> = Vec::new();
        if let Some(p) = self.layers_progress() {
            jobs_named.push(("layers", Some(p)));
        }
        if self.thickness_busy() {
            jobs_named.push(("thickness", None));
        }
        if self.meshing() {
            jobs_named.push(("mesh", None));
        }
        if let Some(o) = &self.nav.opening {
            let p = o.progress.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0;
            jobs_named.push(("opening", Some(p)));
        }
        if self.fourd.as_ref().is_some_and(|f| f.means_job.is_some()) {
            jobs_named.push(("4d means", None));
        }
        if let Some(p) = self.export_progress() {
            jobs_named.push(("export", Some(p)));
        }
        let jobs: Vec<Div> = jobs_named.iter().map(|(n, p)| job(n, *p)).collect();
        let jobs_w: f32 = jobs_named
            .iter()
            .map(|(name, p)| {
                16.0 + name.chars().count() as f32 * 6.8
                    + 8.0
                    + 69.0
                    + if p.is_some() { 35.0 } else { 0.0 }
            })
            .sum();
        let e = &v.edit;
        let hints: &[(&str, &str)] = match e.tool {
            Tool::Navigate => &[
                ("left", "crosshair"),
                ("wheel", "slice"),
                ("⌘ wheel", "zoom"),
                ("space", "ring"),
            ],
            Tool::Paint(_) => &[
                ("left", "paint"),
                ("[ ]", "size"),
                ("e", "erase"),
                ("space", "ring"),
            ],
            Tool::Grow | Tool::Shrink => {
                &[("left", "push border"), ("[ ]", "size"), ("space", "ring")]
            }
            Tool::Fill => &[("left", "fill"), ("d", "2d / 3d"), ("space", "ring")],
            Tool::Lasso => &[
                ("left drag", "lasso"),
                ("z", "interpolate"),
                ("space", "ring"),
            ],
        };
        // Never wider than the window: background work first, then the
        // version, then as many gestures as fit (from the first).
        let chars = |t: &str| t.chars().count() as f32 * 6.8;
        let mut room = self.layout().footer.w as f32 / self.scale as f32 - 24.0;
        room -= chars("streaming 0000") + 11.0;
        room -= jobs_w;
        if let Some(n) = &v.notice {
            room -= 16.0 + 11.0 + n.chars().count() as f32 * 7.0;
        }
        let version = concat!("v", env!("CARGO_PKG_VERSION"));
        let show_version = room >= 16.0 + 17.0 + chars(version);
        if show_version {
            room -= 16.0 + 17.0 + chars(version);
        }
        room -= 16.0;
        let mut shown = 0;
        for (k, (key, what)) in hints.iter().enumerate() {
            let w = chars(key) + chars(what) + 10.0 + if k > 0 { 27.0 } else { 0.0 };
            if w > room {
                break;
            }
            room -= w;
            shown += 1;
        }
        let mut right = div().flex().items_center().gap(px(10.0));
        for (k, (key, what)) in hints.iter().take(shown).enumerate() {
            if k > 0 {
                right = right.child(m("·".into()).text_color(c(0x585A5A)));
            }
            right = right
                .child(m((*key).into()).text_color(c(TEXT)))
                .child(m((*what).into()));
        }
        ui::probe(div(), ui::Probe::Region, "status-line")
            .size_full()
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(16.0))
            .overflow_hidden()
            .text_color(c(TEXT_4))
            .child(ready)
            .children(jobs)
            .children(v.notice.clone().map(|n| {
                ui::probe(div(), ui::Probe::Clip, "notice")
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(ui::dot(c(TEXT), 5.0))
                    .child(div().text_size(px(11.0)).text_color(c(TEXT)).child(n))
            }))
            .child(div().flex_1())
            .child(right)
            // The version, in the bottom-right corner, quietest grey.
            .when(show_version, |d| {
                d.child(div().w(px(1.0)).h(px(10.0)).bg(line(0.12)))
                    .child(ui::mono(version, 10.0).text_color(c(0x585A5A)))
            })
    }

    /// The four viewport frames: title strip + image (the 4th is the
    /// reserved 3D cell).
    /// The views' images: shown, or (during a scene change) painted
    /// invisibly so they stay alive in the atlas. After a swap each rides
    /// with its frame as it glides (the image already drawn, scaled).
    fn images(&self, visible: bool) -> Vec<AnyElement> {
        let s = self.scale as f32;
        let lp = |v: u32| px(v as f32 / s);
        let layout = self.swap_gliding().then(|| self.layout());
        let one = |i: usize, r: &Rect, image: &Arc<RenderImage>| {
            let r = match &layout {
                Some(l) => self.glide_image(i, l, *r),
                None => *r,
            };
            img(image.clone())
                .absolute()
                .left(lp(r.x))
                .top(lp(r.y))
                .w(lp(r.w))
                .h(lp(r.h))
                .rounded_b(px(5.0))
                .when(!visible, |i| i.opacity(0.0))
                .into_any_element()
        };
        // Over the knife's handles a hand, closed while one is held.
        let hand = if self.viewer.knife_held().is_some() {
            Some(gpui::CursorStyle::ClosedHand)
        } else {
            self.viewer
                .solo()
                .knife_over
                .map(|_| gpui::CursorStyle::OpenHand)
        };
        self.surface
            .iter()
            .map(|(r, i)| {
                let e = one(3, r, i);
                match hand {
                    Some(h) => div().cursor(h).child(e).into_any_element(),
                    None => e,
                }
            })
            .chain(self.panes.iter().map(|(p, r, i)| one(*p as usize, r, i)))
            .collect()
    }

    fn frames(&self, layout: &Layout, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = self.scale as f32;
        let lp = |v: u32| px(v as f32 / s);
        let mut out = Vec::new();
        // The neighbour strip: a view region of its own, each tile's offset
        // in slices above it, HERE lit.
        if layout.strip.w > 0 {
            let r = layout.strip;
            out.push(
                ui::probe(div(), ui::Probe::Panel, "frame-strip")
                    .absolute()
                    .left(lp(r.x))
                    .top(lp(r.y))
                    .w(lp(r.w))
                    .h(lp(r.h))
                    .into_any_element(),
            );
        }
        for (tile, _, off) in self.viewer.strip_tiles(layout) {
            let here = off == 0;
            out.push(
                div()
                    .absolute()
                    .left(lp(tile.x))
                    .top(lp(tile.y) - px(15.0))
                    .child(
                        ui::mono(
                            if here {
                                "here".to_string()
                            } else {
                                format!("{off:+}")
                            },
                            9.0,
                        )
                        .text_color(if here { c(TEXT) } else { c(TEXT_3) }),
                    )
                    .into_any_element(),
            );
        }
        // Drawn over the images (pushed after them below).
        let mut marks: Vec<AnyElement> = Vec::new();
        marks.extend(self.pair_space_line(layout, cx));
        marks.extend(self.window_marks(layout, cx));
        // MOSAIC (board Mosaic 03 B): the crosshair's tile framed in red
        // with a dot, the tile under the pointer in white; both say their
        // slice number, no other tile does.
        if let Some(plane) = layout.montage
            && let Some(r) = layout.panes.iter().find(|p| p.0 == plane).map(|p| p.1)
        {
            let hover = self.viewer.hover;
            for (tile, view) in self.viewer.montage_tiles(plane, r) {
                let here = view.crosshair.is_some();
                let under = hover.is_some_and(|(x, y)| tile.contains(x, y));
                if !here && !under {
                    continue;
                }
                // The slice number, from 1 (the user asked for numbers,
                // not millimetres).
                let Some((n, _)) = self.viewer.slice_number(plane, view.center) else {
                    continue;
                };
                let text = format!("sl {n}");
                marks.push(
                    div()
                        .absolute()
                        .left(lp(tile.x))
                        .top(lp(tile.y))
                        .w(lp(tile.w))
                        .h(lp(tile.h))
                        .rounded(px(2.0))
                        .border_1()
                        .border_color(if here {
                            ui::ca(ui::LIVE, 0.7)
                        } else {
                            ui::line(0.4)
                        })
                        .when(here, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .top(px(5.0))
                                    .right(px(5.0))
                                    .size(px(4.0))
                                    .rounded_full()
                                    .bg(c(ui::LIVE)),
                            )
                        })
                        .into_any_element(),
                );
                marks.push(
                    div()
                        .absolute()
                        .left(lp(tile.x) + px(5.0))
                        .top(lp(tile.y + tile.h) - px(15.0))
                        .child(
                            ui::mono(text, 9.0)
                                .text_color(if here { c(TEXT) } else { c(TEXT_3) }),
                        )
                        .into_any_element(),
                );
            }
        }
        for (i, f) in layout.frames.iter().enumerate() {
            if f.w == 0 || f.h == 0 {
                continue;
            }
            // After a swap the frames glide from where they were.
            let f = &self.glide_rect(i, *f);
            let pair = i == 3 && layout.pair.w > 0;
            let plane = [
                Some(Plane::Axial),
                Some(Plane::Coronal),
                Some(Plane::Sagittal),
                None,
            ][i];
            let active = plane == Some(self.viewer.active_plane);
            let (zh, axis) = match plane {
                Some(Plane::Axial) => (self.tr("轴位", "Axial"), Some(("z", 2))),
                Some(Plane::Coronal) => (self.tr("冠状", "Coronal"), Some(("y", 1))),
                Some(Plane::Sagittal) => (self.tr("矢状", "Sagittal"), Some(("x", 0))),
                None if pair => (self.tr("并排", "Pair"), None),
                None => ("3D", None),
            };
            let pos = match axis {
                Some((n, a)) => format!("{n} {:.2} mm", self.viewer.cursor[a]),
                None if pair => match &self.viewer.pair {
                    Some((name, _)) => name.clone(),
                    None => self
                        .viewer
                        .overlays
                        .get(self.viewer.current_overlay)
                        .map_or_else(String::new, |l| l.name.clone()),
                },
                None => String::new(),
            };
            let busy = match plane {
                Some(_) => self.layers_progress().is_some(),
                None => self.meshing(),
            };
            // At rest: the name, plus a number only when the view is not
            // at its default (zoomed in, tilted). On hover: position,
            // zoom scale and FIT, dropped in that order when narrow.
            let three_d = plane.is_none() && self.viewer.surface.shown;
            let zoomed = if three_d {
                (self.viewer.surface.zoom() - 1.0).abs() > 1e-6
            } else {
                plane.is_some() && (self.viewer.zoom - 1.0).abs() > 1e-6
            };
            let tilt = plane
                .filter(|p| self.viewer.is_oblique(*p))
                .map(|p| format!("{:.0}°", self.viewer.tilt_degrees(p)));
            let fw = f.w as f32 / s;
            // The pane's name, 11 px sans: CJK a full em, Latin about 0.6.
            let name_w: f32 = zh
                .chars()
                .map(|ch| if ch.is_ascii() { 6.6 } else { 11.0 })
                .sum();
            let mut room = fw - 20.0 - 5.0 - 8.0 - name_w - 8.0;
            if let Some(t) = &tilt {
                room -= 8.0 + 9.0 * t.chars().count() as f32;
            }
            // The zoom number goes when the name leaves it no room (a
            // narrow side pane).
            let label = (plane.is_some() || three_d)
                .then(|| self.zoom_label(three_d))
                .filter(|_| room >= 8.0 + ZOOM_SLOT);
            if label.is_some() {
                room -= 8.0 + ZOOM_SLOT;
            }
            let mut fits = |w: f32| {
                let ok = w + 8.0 <= room;
                if ok {
                    room -= w + 8.0;
                }
                ok
            };
            // Position stays (it changes as you work); the zoom controls
            // are on hover and go first when the strip is narrow.
            let show_pos = !pos.is_empty() && fits(7.0 * pos.chars().count() as f32);
            let show_scale = (plane.is_some() || three_d) && fits(ZOOM_STRIP_W + 8.0);
            let show_fit = (plane.is_some() || three_d) && fits(28.0);
            // 3D: one word, the side it is seen from; a click offers the
            // six (board Look3D 07 C). It stays at rest.
            // FLAT is a map: it says so, which hemisphere, and whether it
            // is a FreeSurfer patch or the sphere projected (board FsShapes
            // 03 A); narrower, LH goes first, then the projection becomes
            // ≈, then the word gives way with the rest.
            let fromv: Vec<&'static str> = if !three_d {
                Vec::new()
            } else if self.viewer.on_flat() {
                use vb_app::morph::FlatFrom;
                use vb_app::source3d::Hemi;
                let from = self.viewer.flat_from();
                match (self.viewer.strip_hemi(), from) {
                    (_, None) => vec![self.tr("展平 · 混合", "FLAT · MIXED"), self.tr("展平 ≈", "FLAT ≈")],
                    (Hemi::Lh, Some(FlatFrom::Patch)) => vec![
                        self.tr("展平 · LH · PATCH", "FLAT · LH · PATCH"),
                        self.tr("展平 · PATCH", "FLAT · PATCH"),
                        self.tr("展平", "FLAT"),
                    ],
                    (Hemi::Rh, Some(FlatFrom::Patch)) => vec![
                        self.tr("展平 · RH · PATCH", "FLAT · RH · PATCH"),
                        self.tr("展平 · PATCH", "FLAT · PATCH"),
                        self.tr("展平", "FLAT"),
                    ],
                    (Hemi::Both, Some(FlatFrom::Patch)) => {
                        vec![self.tr("展平 · PATCH", "FLAT · PATCH"), self.tr("展平", "FLAT")]
                    }
                    (Hemi::Lh, Some(FlatFrom::Projected)) => vec![
                        self.tr("展平 · LH · 投影", "FLAT · LH · PROJECTED"),
                        self.tr("展平 · 投影", "FLAT · PROJECTED"),
                        self.tr("展平 ≈", "FLAT ≈"),
                    ],
                    (Hemi::Rh, Some(FlatFrom::Projected)) => vec![
                        self.tr("展平 · RH · 投影", "FLAT · RH · PROJECTED"),
                        self.tr("展平 · 投影", "FLAT · PROJECTED"),
                        self.tr("展平 ≈", "FLAT ≈"),
                    ],
                    (Hemi::Both, Some(FlatFrom::Projected)) => {
                        vec![self.tr("展平 · 投影", "FLAT · PROJECTED"), self.tr("展平 ≈", "FLAT ≈")]
                    }
                }
            } else {
                let (zh, en) = vb_app::solo3d::Side::nearest(&self.viewer.surface.camera).words();
                vec![self.tr(zh, en)]
            };
            let width = |w: &str| 7.0 * w.chars().count() as f32;
            // The first that fits takes its room.
            let from = fromv.iter().copied().find(|w| fits(width(w)));
            let show_from = from.is_some();
            // Its ⋯ (exports, shapes side by side) goes with it in every
            // layout: the 3D pane is never the active slice (issue #43).
            let show_more = show_from && fits(MORE_3D_W);
            let group = SharedString::from(format!("pane-{i}"));
            let on_hover = |d: Div| {
                let g = group.clone();
                d.opacity(0.0).group_hover(g, |s| s.opacity(1.0))
            };
            // Undo / redo changed this pane's slice: one row flashes.
            let pane_k = match plane {
                Some(vb_render::Plane::Axial) => Some(0),
                Some(vb_render::Plane::Coronal) => Some(1),
                Some(vb_render::Plane::Sagittal) => Some(2),
                None => None,
            };
            let flash = self
                .motion
                .reverting()
                .filter(|(_, _, panes, _)| pane_k.is_some_and(|k| panes[k]))
                .map(|(ph, p, _, redo)| {
                    let n = ((fw - 20.0) / 5.0).max(1.0) as usize;
                    div().absolute().left(px(10.0)).bottom(px(1.0)).child(
                        ui::field(motion::revert_row(ph, p, n, redo))
                            .dot(2.0)
                            .gap(3.0),
                    )
                });
            // ARRIVE: a run of dots along the strip's lower edge (never on
            // the image), seeded per pane.
            let run = motion::Motion::playing(&self.motion.arrive).map(|(ph, p)| {
                let n = ((fw - 20.0) / 5.0).max(1.0) as usize;
                let ph = vb_app::rhythm::Phrase {
                    seed: ph.seed.wrapping_add(i as u64),
                    ..ph
                };
                div().absolute().left(px(10.0)).bottom(px(1.0)).child(
                    ui::field(motion::strip_run(ph, p, n))
                        .dot(2.0)
                        .gap(3.0)
                        .animate(),
                )
            });
            // With a large frame, a view's strip can be dragged onto
            // another view to swap them (boards MainView B, SwapMotion A).
            let big = self.big_frame();
            // Each frame's view (the paired image is none).
            let view = match plane {
                Some(p) => Some(vb_app::MainView::Slice(p)),
                None if pair => None,
                None => Some(vb_app::MainView::Surface),
            };
            let drag = view.filter(|_| big.is_some());
            let head = div()
                .id(SharedString::from(format!("pane-head-{i}")))
                // Pressing the strip is never a click on the image: the
                // crosshair stays where it is while the strip is dragged.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        let at = (
                            f64::from(f32::from(e.position.x)),
                            f64::from(f32::from(e.position.y)),
                        );
                        this.strip_pressed(i, at);
                        cx.stop_propagation();
                    }),
                )
                .when(drag.is_some(), |d| d.cursor(gpui::CursorStyle::OpenHand))
                .relative()
                .h(px(25.0))
                .px(px(10.0))
                .rounded_t(px(5.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .overflow_hidden()
                .font_family(ui::MONO)
                .text_size(px(10.0))
                .child(ui::dot(if active { c(LIVE) } else { line(0.28) }, 5.0))
                .child(
                    div()
                        .flex_none()
                        .font_family(ui::SANS)
                        .text_size(px(11.0))
                        .text_color(c(if active { TEXT } else { TEXT_2 }))
                        .child(zh),
                )
                .when(show_pos, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_color(c(TEXT_4))
                            .child(pos.to_uppercase()),
                    )
                })
                .when(show_from, |d| d.children(from.map(|w| self.view3d_from(w, cx))))
                .when(show_more, |d| {
                    let more = div().flex_none().child(self.view3d_more(cx));
                    // Calm at rest: shown on hover, and while its menu is open.
                    d.child(if self.export_3d_menu.is_some() { more } else { on_hover(more) })
                })
                .child(div().flex_1())
                .when(active && plane.is_some(), |d| d.children(self.pointer_chip(cx)))
                .when(show_scale, |d| {
                    d.child(on_hover(self.zoom_scale(i, three_d, cx)))
                })
                .when(show_fit, |d| {
                    d.child(on_hover(div().child(self.zoom_fit(i, three_d, cx))))
                })
                .children(tilt.map(|t| ui::dots(t, 12.0).text_color(c(TEXT)).flex_none()))
                .children(label.map(|l| {
                    // A fixed slot, right-aligned: "1×" and "16×" take the
                    // same room, so the controls to its left never move.
                    div()
                        .w(px(ZOOM_SLOT))
                        .flex_none()
                        .flex()
                        .justify_end()
                        .child(ui::dots(l, 12.0).text_color(c(if zoomed { TEXT } else { TEXT_4 })))
                }))
                .children(run)
                .children(flash)
                .children(self.view_dots(cx))
                .when(busy, |d| {
                    // Computing: one row of dots breathing along the
                    // strip's bottom edge, no words.
                    let n = ((fw - 20.0) / 5.0).max(1.0) as usize;
                    d.child(
                        div()
                            .absolute()
                            .left(px(10.0))
                            .bottom(px(1.0))
                            .child(ui::waiting_dots(n, 2.0, 3.0, self.motion.ambient)),
                    )
                });
            let mut frame = ui::probe(div(), ui::Probe::Panel, format!("frame-{i}"))
                .group(SharedString::from(format!("pane-{i}")))
                .absolute()
                .left(lp(f.x))
                .top(lp(f.y))
                .w(lp(f.w))
                .h(lp(f.h))
                .rounded(px(6.0))
                .border_1()
                .bg(c(SURFACE))
                .opacity(self.lifted(view))
                .child(head);
            // A drop target: its border lights, a landing outline inside.
            let lit = self.target_lit(view);
            frame = if lit > 0.0 {
                frame.border_color(ca(TEXT, 0.08 + 0.52 * lit)).child(
                    div()
                        .absolute()
                        .left(px(6.0))
                        .right(px(6.0))
                        .top(px(31.0))
                        .bottom(px(6.0))
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(line(0.28 * lit)),
                )
            } else if active {
                frame.border_color(ca(TEXT, 0.4))
            } else {
                frame.border_color(line(0.08))
            };
            if plane.is_none() && !self.viewer.surface.shown {
                frame = frame.child(
                    div()
                        .absolute()
                        .left(px(1.0))
                        .right(px(1.0))
                        .bottom(px(1.0))
                        .top(px(26.0))
                        .rounded_b(px(5.0))
                        .bg(c(0x000000))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(c(TEXT_2))
                                .child(self.tr("3D 表面已关闭", "3D surface off")),
                        )
                        .child(ui::mono("S", 10.0).text_color(c(TEXT_4))),
                );
            }
            out.push(self.stage.frames.on(frame).into_any_element());
        }
        out.extend(self.images(self.stage.images));
        out.extend(marks);
        out.extend(self.swap_overlay());
        if ui::probing() {
            let rects = self
                .panes
                .iter()
                .map(|(p, r, _)| (format!("image-{p:?}"), *r))
                .chain(
                    self.surface
                        .as_ref()
                        .map(|(r, _)| ("image-3d".to_string(), *r)),
                );
            for (id, r) in rects {
                out.push(
                    ui::probe(
                        div()
                            .absolute()
                            .left(lp(r.x))
                            .top(lp(r.y))
                            .w(lp(r.w))
                            .h(lp(r.h)),
                        ui::Probe::Image,
                        id,
                    )
                    .into_any_element(),
                );
            }
        }
        out.extend(self.minimaps_overlay(layout, cx));
        out.extend(self.drop_zone_overlay());
        out.extend(self.subjects_captions(layout, cx));
        out.extend(self.shape_captions(layout));
        out
    }

    /// The zoom as a dot-matrix number: 1×, 1.5×, 4×, 16×.
    fn zoom_label(&self, three_d: bool) -> String {
        let z = if three_d {
            self.viewer.surface.zoom()
        } else {
            self.viewer.zoom
        };
        if z >= 10.0 || (z - z.round()).abs() < 1e-6 {
            format!("{z:.0}×")
        } else {
            format!("{z:.1}×")
        }
    }

    /// The zoom in a pane's title strip (on hover): a strip, one dot per
    /// zoom step, lit up to the zoom; press or drag to zoom, double click
    /// to fit (board DotSliders 02 A). Wheel and trackpad zoom as before.
    fn zoom_scale(&self, i: usize, three_d: bool, cx: &mut Context<Self>) -> Div {
        let (z, steps): (f64, &'static [f64]) = if three_d {
            (self.viewer.surface.zoom(), &vb_app::SURFACE_ZOOM_STEPS)
        } else {
            (self.viewer.zoom, &Viewer::ZOOM_STEPS)
        };
        let at = steps.iter().filter(|&&s| s <= z * 1.001).count().checked_sub(1);
        let n = steps.len();
        // 56 px whatever the steps (11 in 2D, 9 in 3D): with the 8 px gap
        // after it, the 64 px the view's bar keeps for the scale.
        let w = ZOOM_STRIP_W;
        let strip = self.scrub(
            view3d_ui::Strip {
                id: SharedString::from(format!("zoom-{i}")),
                n,
                at,
                mark: None,
                follows: false,
                red: false,
                after: false,
                dot: 3.0,
                w,
                figure_w: 0.0,
                edit: None,
            },
            String::new(),
            |_| String::new(),
            None,
            move |v, k, twice| {
                if twice {
                    if three_d {
                        v.home_3d(false)
                    } else {
                        v.reset_view()
                    }
                    return;
                }
                let target = steps[k];
                for _ in 0..2 * n {
                    let z = if three_d { v.surface.zoom() } else { v.zoom };
                    if (z - target).abs() <= target * 1e-3 {
                        break;
                    }
                    let dir = if z < target { 1 } else { -1 };
                    if three_d {
                        v.surface.zoom_step(dir)
                    } else {
                        v.zoom_step(dir)
                    }
                }
            },
            cx,
        );
        // The strip keeps its 8 px gap before the (empty) number column.
        div().flex_none().w(px(w + 8.0)).flex().items_center().child(strip)
    }

    /// FIT: back to the whole slice (paper while already there).
    fn zoom_fit(&self, i: usize, three_d: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let fit = if three_d {
            self.viewer.surface.camera == self.viewer.surface.home()
        } else {
            (self.viewer.zoom - 1.0).abs() < 1e-6
        };
        ui::hit(SharedId(format!("zf-{i}")))
            .flex_none()
            .h(px(16.0))
            .px(px(5.0))
            .flex()
            .items_center()
            .rounded(px(3.0))
            .cursor_pointer()
            .when(fit, |d| d.bg(c(TEXT)).text_color(c(INK)))
            .when(!fit, |d| {
                d.text_color(c(TEXT_2)).hover(|s| s.bg(line(0.08)))
            })
            .child(ui::mono("fit", 9.0))
            .on_click(Self::act(cx, move |v| {
                if three_d {
                    v.home_3d(false)
                } else {
                    v.reset_view()
                }
            }))
    }

    /// Mini maps while zoomed in: the whole slice, the visible part
    /// outlined; drag to pan. Hidden while drawing.
    fn minimaps_overlay(&self, layout: &Layout, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.viewer.zoom <= 1.01 || self.viewer.stroking() {
            return Vec::new();
        }
        let s = self.scale as f32;
        let size_dev = (MINIMAP as f64 * self.scale).round() as u32;
        let mut out = Vec::new();
        for (plane, image) in &self.minimaps {
            // A view the arrangement hides has no room (Single, Pair):
            // its map would sit off the window's corner.
            let Some(&(_, r)) = layout.panes.iter().find(|(p, r)| p == plane && r.w > 0 && r.h > 0) else {
                continue;
            };
            let (x0, y0, x1, y1) = self.viewer.minimap_viewport(*plane, r, size_dev);
            let k = 1.0 / s as f64;
            let plane = *plane;
            let left = (r.x + r.w) as f32 / s - MINIMAP - 10.0;
            let top = (r.y + r.h) as f32 / s - MINIMAP - 10.0;
            let pan = move |this: &mut Self, e_pos: gpui::Point<gpui::Pixels>| {
                let lx = (f32::from(e_pos.x) - left) as f64 * this.scale;
                let ly = (f32::from(e_pos.y) - top) as f64 * this.scale;
                let map = this.viewer.minimap_view(plane, size_dev);
                let w = map.pixel_to_world(lx, ly);
                this.viewer.pan_to(plane, w);
            };
            let pan2 = pan;
            out.push(
                div()
                    .id(SharedId(format!("minimap-{plane:?}")))
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .size(px(MINIMAP))
                    .rounded(px(4.0))
                    .bg(ca(ui::FROSTED, 0.9))
                    .border_1()
                    .border_color(line(0.14))
                    .overflow_hidden()
                    .occlude()
                    .cursor_pointer()
                    .child(img(image.clone()).size_full().opacity(0.65))
                    .child(
                        div()
                            .absolute()
                            .left(px((x0 * k) as f32))
                            .top(px((y0 * k) as f32))
                            .w(px(((x1 - x0) * k).max(3.0) as f32))
                            .h(px(((y1 - y0) * k).max(3.0) as f32))
                            .border_1()
                            .border_color(c(TEXT))
                            .rounded(px(2.0)),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.minimap_drag = true;
                            pan(this, e.position);
                            this.changed(cx);
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                        if this.minimap_drag && e.pressed_button == Some(MouseButton::Left) {
                            pan2(this, e.position);
                            this.changed(cx);
                        }
                    }))
                    .into_any_element(),
            );
        }
        out
    }
}

/// "NOW", "12 MIN", "3 H", "2 D".
fn ago_short(created: u64, now: u64) -> String {
    match now.saturating_sub(created) {
        0..=59 => "now".into(),
        s @ 60..=3599 => format!("{} min", s / 60),
        s @ 3600..=86_399 => format!("{} h", s / 3600),
        s => format!("{} d", s / 86_400),
    }
}

/// An element id from a runtime string.
struct SharedId(String);

impl From<SharedId> for gpui::ElementId {
    fn from(s: SharedId) -> Self {
        gpui::ElementId::Name(s.0.into())
    }
}

impl Render for VoxelBase {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        frames::begin();
        if let Some(s) = self.ctl.as_mut() {
            if s.window.is_none() {
                s.window = screenshot::window_id(window).ok();
                if background_window() {
                    s.unseen = screenshot::native(window);
                }
            }
            s.handle.get_or_insert(window.window_handle());
            let vs = window.viewport_size();
            s.size = (f32::from(vs.width), f32::from(vs.height), window.scale_factor());
        }
        if self.idle() {
            self.settle_peek(window);
        }
        self.idle_wake_step(window);
        self.start_step_pipe(cx);
        self.check_spaces();
        self.keep_notes();
        self.refresh_window_hist();
        self.compare_follow_threshold();
        // Meshes alone have nothing to paint on (board MeshAlone 04 T2).
        if self.viewer.mesh_only {
            self.viewer.edit.tool = Tool::Navigate;
        }
        let now = std::time::Instant::now(); // clock: real
        let (old, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.stale)
            .into_iter()
            .partition(|(t, _)| now.duration_since(*t) > Duration::from_millis(1000));
        self.stale = keep;
        for (_, img) in old {
            window.drop_image(img).ok();
        }
        ui::drop_retired(window);
        let framed = self.surface_in_layout();
        let on_screen = !self.start && !self.panes.is_empty();
        if framed != self.surface_framed {
            self.surface_framed = framed;
            self.dirty = true;
            self.surface_dirty = true;
            // 3D came or went: the frames glide to their new places
            // (D3Reveal 03 A), each image drawn once at its new size and
            // carried along.
            if on_screen && self.last_frames.iter().any(|f| f.w > 0) {
                self.glide_from(self.last_frames);
            }
        }
        if on_screen {
            self.d3_fold.set(self.viewer.surface.shown);
        } else {
            self.d3_fold.snap(self.viewer.surface.shown);
        }
        self.desk_watch(window, cx);
        // Into a folder or back out (folder.step): the list slides in
        // from the side it is going to.
        if self.nav.inside != self.folder_seen {
            let depth = |i: &Option<(PathBuf, Option<String>)>| match i {
                None => 0,
                Some((_, None)) => 1,
                Some((_, Some(_))) => 2,
            };
            let dir = if depth(&self.nav.inside) >= depth(&self.folder_seen) { 1.0 } else { -1.0 };
            if self.motion.transitions() && self.nav.open {
                self.folder_step.push(dir);
            }
            self.folder_seen = self.nav.inside.clone();
        }
        let swapping = self.swap_tick();
        // A carried layer row let go outside the window: nothing lands.
        if self.layer_carry.is_some() && !cx.has_active_drag() {
            self.layer_carry = None;
        }
        let hanging = self.thresh_tick();
        let saving = self.save_tick(cx);
        if !self.regions_started {
            self.regions_started = true;
            self.regions_init(cx);
        }
        self.regions_follow(cx);
        let pointing = self.regions_tick(window);
        self.swap_trace();
        if (self.image_rows.moving()
            || self.layout_bar.moving()
            || self.d3_fold.moving()
            || self.thresh_fold.moving()
            || self.map_fold.moving()
            || self.atlas_fold.moving()
            || self.cortex_list.moving()
            || self.drop_fold.moving()
            || self.name_reveal.moving()
            || self.column_handle.moving()
            || self.folder_step.moving()
            || self.readout_glow.iter().any(|g| g.moving())
            || swapping
            || hanging
            || saving
            || pointing)
            && !self.motion.reduced
        {
            window.request_animation_frame();
        }
        let title = match &self.image_path {
            Some(_) => format!("VoxelBase — {}", self.breadcrumb_parts().join(" / ")),
            None => "VoxelBase".to_string(),
        };
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        // Native frame colours, once the window exists on screen.
        if !self.chrome_applied {
            self.chrome_applied = true;
            chrome::apply(window);
        }
        // Full screen has no title bar: give its strip back to the layout.
        let inset = if window.is_fullscreen() {
            0.0
        } else {
            TITLEBAR_INSET
        };
        if inset != self.top_inset {
            self.top_inset = inset;
            self.dirty = true;
        }
        let scale = window.scale_factor() as f64;
        let vp = window.viewport_size();
        let w = (f32::from(vp.width) as f64 * scale).round().max(1.0) as u32;
        let h = (f32::from(vp.height) as f64 * scale).round().max(1.0) as u32;
        // While FILES or the column moves, the views are redrawn every
        // frame, at 1× (user 2026-12-02, A): a sharp frame costs more than
        // a 120 Hz frame has. Sharp again on the frame they stop.
        let mut views_moving = false;
        if let Some(run) = &self.nav.drawer_run {
            if self.motion.reduced || run.done(run.elapsed()) {
                self.nav.drawer_run = None;
                self.dirty = true;
            } else {
                // The views move with the drawer: redraw them every frame.
                self.dirty = true;
                views_moving = true;
                window.request_animation_frame();
            }
        }
        if self.column.moving() && !self.motion.reduced {
            // The views widen with the column: redraw them every frame.
            self.dirty = true;
            views_moving = true;
            window.request_animation_frame();
        }
        if !views_moving && self.soft_panes {
            self.dirty = true;
        }
        // Whether the workspace fits is decided on the column where it is
        // going, not part-way: a fold under way never flips the window
        // into the compact screen and back.
        let candidate =
            self.layout_with_column(w, h, scale, if self.column.target() { 1.0 } else { 0.0 });
        let landing = self.start && self.nav.ws.is_none() && self.nav.opening.is_none();
        // The window crossing the size limit folds the workspace into the
        // compact screen (or back) at once; a fold under way turns round
        // where it is when the window crosses back.
        let switched = !landing && self.compact.update(&candidate, self.motion.transitions());
        let compact_workspace = !landing && self.compact.active;
        self.fold.aim(
            if compact_workspace { 1.0 } else { 0.0 },
            self.motion.transitions() && !landing && !self.was_on_start,
        );
        let p = self.fold.advance();
        let folding = self.fold.moving();
        if folding {
            self.stage = transition::Stage::folding(p);
            window.request_animation_frame();
        } else if compact_workspace {
            self.stage = transition::Stage::WORKSPACE;
        }
        let show_compact = if folding {
            p >= transition::COMPACT_FROM
        } else {
            compact_workspace
        };
        if compact_workspace && switched {
            self.motion.input();
            self.viewer.end_tilt();
            if self.viewer.pointer_up().is_some() {
                self.changed(cx);
            }
            if let Some(f) = &mut self.fourd {
                f.suspend_input();
            }
            self.brush_scale_hover.set(None);
            self.brush_scale_drag = None;
            self.minimap_drag = false;
            self.menu = None;
            self.workspace_menu_open = false;
            self.workspace_menu_hover = None;
            self.leave_file_filter();
            self.clear_start_glass();
            self.dirty = true;
        }
        if show_compact && !landing {
            self.was_on_start = false;
            self.frame_size = (w, h);
            self.scale = scale;
            // The views are not drawn meanwhile: whatever size the window
            // has when they come back, they are drawn afresh.
            self.dirty = true;
            self.probe_motion();
            return self.compact_screen(window, cx);
        }
        self.fourd_update(cx);
        self.drawer_update(cx);
        if self.compute.open {
            self.compute_refresh_folder(cx);
        }
        if self.workspace_menu_open {
            self.compute_measure(cx);
        }
        let entering_workspace = self.motion.transitions()
            && (self.was_on_start
                || self
                    .scene
                    .is_some_and(|run| run.scene == transition::Scene::Enter));
        let entry_wait = transition::total(transition::Scene::Enter);
        if self.start {
            // The loading panel and status line lay out with the real
            // window size too, before any image is drawn.
            self.frame_size = (w, h);
            self.scale = scale;
        }
        if !self.start
            && (self.dirty
                || self.panes.is_empty()
                || (w, h) != self.frame_size
                || scale != self.scale)
        {
            self.frame_size = (w, h);
            self.scale = scale;
            // Layers computed in the background replace the overlay when ready.
            self.viewer.poll_layers();
            self.backend.sync_labels(&mut self.viewer);
            let layout = self.layout();
            let warm = self.warm_start_slices.take().filter(|cache| {
                cache.display_generation == self.viewer.display_generation
                    && cache.palette_generation == self.viewer.palette_generation
                    && cache.views == self.viewer.views_in(&layout)
            });
            let (panes, missing) = if let Some(cache) = warm {
                let mut images = cache.images.into_iter();
                (
                    self.viewer.compose_panes(&layout, |_| {
                        images.next().expect("one cached image per matched view")
                    }),
                    0,
                )
            } else if views_moving && scale > 1.0 {
                // At 1×: the same views on a layout in points, each image
                // then put in its frame in device pixels.
                let t0 = std::time::Instant::now(); // clock: real (frame timing)
                let soft = self.layout_at(
                    (w as f64 / scale).round() as u32,
                    (h as f64 / scale).round() as u32,
                    1.0,
                );
                let (panes, missing) = self.backend.panes(&self.viewer, &soft, None);
                frames::note("panes", t0); // clock: real (frame timing)
                let panes = panes
                    .into_iter()
                    .filter_map(|(p, _, i)| {
                        let r = layout.panes.iter().find(|(q, _)| *q == p)?.1;
                        Some((p, r, i))
                    })
                    .collect();
                (panes, missing)
            } else {
                let t0 = std::time::Instant::now(); // clock: real (frame timing)
                let r = self.backend.panes(&self.viewer, &layout, None);
                frames::note("panes", t0); // clock: real (frame timing)
                r
            };
            self.soft_panes = views_moving && scale > 1.0;
            self.streaming = missing;
            if missing > 0 {
                // Bricks are still streaming in: redraw shortly.
                self.retry_render(cx, if entering_workspace { entry_wait } else { 0.03 });
            }
            let now = std::time::Instant::now(); // clock: real
            self.stale
                .extend(self.panes.drain(..).map(|(_, _, i)| (now, i)));
            self.raw = panes.iter().map(|(_, r, i)| (*r, i.clone())).collect();
            // Mini maps (CPU, tiny) while zoomed in.
            self.stale
                .extend(self.minimaps.drain(..).map(|(_, i)| (now, i)));
            // Only when shown this frame: GPUI panics when freeing an image
            // it never painted.
            if self.viewer.zoom > 1.01 && !self.viewer.stroking() {
                let n = (MINIMAP as f64 * scale).round() as u32;
                let image = Arc::as_ptr(&self.viewer.image) as *const () as usize;
                let palette = self.viewer.palette_generation;
                let mut cache = Vec::new();
                for (plane, r) in layout.panes {
                    if r.w == 0 || r.h == 0 {
                        continue;
                    }
                    let view = self.viewer.minimap_view(plane, n);
                    let img = match self
                        .minimap_cache
                        .iter()
                        .position(|(v, i, p, _)| *v == view && *i == image && *p == palette)
                    {
                        Some(k) => self.minimap_cache.swap_remove(k).3,
                        None => render_cpu_overview(&*self.viewer.image, &view, &self.viewer.palette),
                    };
                    self.minimaps.push((plane, to_render_image(img.clone())));
                    cache.push((view, image, palette, img));
                }
                self.minimap_cache = cache;
            }
            self.raw_serial += 1;
            let t0 = std::time::Instant::now(); // clock: real (frame timing)
            self.panes = panes
                .into_iter()
                .map(|(p, r, i)| (p, r, to_render_image(i)))
                .collect();
            frames::note("upload", t0); // clock: real (frame timing)
            let t0 = std::time::Instant::now(); // clock: real (frame timing)
            // 3D surface: re-mesh what was edited, render (cached when unchanged).
            self.viewer.update_surface();
            // Side by side: cells still loading are polled, and one that
            // arrived after the slices were drawn draws them again (issue
            // #39: they stayed blank until the plane changed).
            if std::mem::take(&mut self.viewer.subjects_arrived) {
                self.retry_render(cx, 0.0);
            } else if self.viewer.subjects.as_ref().is_some_and(|s| s.cells.iter().any(|c| c.loading())) {
                self.retry_render(cx, if entering_workspace { entry_wait } else { 0.1 });
            }
            if self.viewer.surface.building()
                || self.viewer.thickness_building()
                || self.viewer.layers_progress().is_some()
            {
                // Poll the background mesh build.
                self.retry_render(cx, if entering_workspace { entry_wait } else { 0.1 });
            }
            if let Some((_, old)) = self.surface.take() {
                self.stale.push((now, old));
            }
            self.surface = self.viewer.surface_image(layout.surface).map(|i| {
                let t = vb_mesh::stage::start();
                self.raw.push((layout.surface, i.clone()));
                let img = (layout.surface, to_render_image(i));
                vb_mesh::stage::mark("3d.to_image", t);
                img
            });
            frames::note("surface", t0); // clock: real (frame timing)
            self.dirty = false;
            self.surface_dirty = false;
            if !self.panes.is_empty() {
                self.motion.shown();
            }
        } else if self.surface_dirty && !self.start {
            // Turning or zooming the 3D view: the slices are unchanged.
            self.surface_dirty = false;
            let layout = self.layout();
            if let Some((_, old)) = self.surface.take() {
                self.stale.push((std::time::Instant::now(), old)); // clock: real
            }
            self.raw.retain(|(r, _)| *r != layout.surface);
            self.surface = self.viewer.surface_image(layout.surface).map(|i| {
                let t = vb_mesh::stage::start();
                self.raw.push((layout.surface, i.clone()));
                let img = (layout.surface, to_render_image(i));
                vb_mesh::stage::mark("3d.to_image", t);
                img
            });
            self.raw_serial += 1;
        }
        let layout = self.layout();
        self.last_frames = layout.frames;
        self.update_ring_backdrop(&layout);
        // DRIFT: a slow redraw while idle, and a wake-up when idleness
        // will begin (nothing else would redraw a still window).
        // Back to start: the hand-over happens on the shell clock, when the
        // chrome has left (rule M1; a real-time timer would drift from the
        // animation).
        if self.leaving
            && let Some(run) = self.scene
        {
            let held = transition::frozen().is_some_and(|t| t < transition::leave_swap());
            if run.secs() >= transition::leave_swap() && !held {
                self.leaving = false;
                self.return_to_start(cx);
                if !self.start {
                    self.scene = None;
                }
            } else {
                window.request_animation_frame();
            }
        }
        let on_start = self.start && self.nav.ws.is_none() && self.nav.opening.is_none();
        // Start ⇄ workspace: the scene change (curves: vb_app::ease).
        if self.was_on_start && !on_start && self.motion.transitions() {
            self.scene = Some(transition::SceneRun {
                scene: transition::Scene::Enter,
                since: clock::Instant::now(),
            });
        }
        self.was_on_start = on_start;
        if self.scene.is_some_and(|r| r.done()) {
            self.scene = None;
        }
        // (A fold under way sets the stage itself.)
        if !self.fold.moving() {
            self.stage = self
                .scene
                .map_or(transition::Stage::WORKSPACE, |r| r.stage());
        }
        let show_start = match self.scene {
            Some(_) => self.stage.start,
            None => on_start,
        };
        let entering = self
            .scene
            .is_some_and(|r| r.scene == transition::Scene::Enter && show_start);
        // The page tab: its highlight glides to the new page.
        if self.open_section != self.shown_section {
            let order = self.page_order();
            let at = |n: u8| order.iter().position(|&p| p == n);
            self.tab_run = match (at(self.shown_section), at(self.open_section)) {
                (Some(from), Some(to)) if !self.motion.reduced => Some(transition::TabRun {
                    from,
                    to,
                    since: clock::Instant::now(),
                }),
                _ => None,
            };
            self.shown_section = self.open_section;
            self.page_since = clock::Instant::now();
        }
        if self.page_rise() < 1.0 {
            window.request_animation_frame();
        }
        // The 3D camera on its way to a new view, and the SURFACE strip on
        // its way to another shape. The 3D image was drawn above, before
        // they moved: what they moved is drawn on the next frame, the last
        // step too (issue #47: INFL stayed PIAL until the next input).
        let (camera, at) = (self.viewer.surface.camera, self.viewer.surface_at());
        let turning = self.viewer.step_camera_glide();
        let morphing = self.viewer.step_surface_glide();
        if turning || morphing {
            window.request_animation_frame();
        }
        if self.viewer.surface.camera != camera {
            self.surface_dirty = true;
            window.request_animation_frame();
        }
        // The turn is over: the frame drawn without labels and points is
        // drawn whole again, for picking.
        if !self.viewer.surface_dragging() && self.viewer.surface_picture_only() {
            self.surface_dirty = true;
        }
        if self.viewer.surface_at() != at {
            self.surface_dirty = true;
            // At its end the slices' surface may be another.
            if !morphing {
                self.dirty = true;
            }
            window.request_animation_frame();
        }
        // Regions march and breathe while they move (board I3DRoiMotion).
        self.viewer.surface_rois.reduced = self.motion.reduced;
        if self.viewer.rois_moving() {
            window.request_animation_frame();
        }
        if self.tab_run.is_some_and(|r| r.done()) {
            self.tab_run = None;
        }
        if self.scene.is_some() || self.tab_run.is_some() {
            window.request_animation_frame();
        }
        // An undo or redo: flash the title strips of the panes it changed.
        let (count, panes, redo) = self.viewer.reverted;
        self.motion.reverted(count, panes, redo);
        // A brush picked up fills the segmentation (with none, the
        // image's own comes); put down, the display comes back.
        self.follow_tool();
        self.corr_follow_layers();
        self.update_cortex_counts();
        self.follow_cortex();
        // New FreeSurfer surfaces take the colouring (CURV by default).
        let seen = self.viewer.meshes.len()
            + self.viewer.meshes.iter().map(|m| m.stats.len() << 8).sum::<usize>();
        if seen != self.fs_seen {
            self.fs_seen = seen;
            self.viewer.apply_fs_color();
        }
        // Surface time series follow the one 4D timeline (SurfaceData 03 A).
        let t = self.fourd.as_ref().map_or(0, |f| f.frame);
        let mut turned = false;
        for m in &mut self.viewer.meshes {
            for s in m.stats.iter_mut().filter(|s| s.series) {
                turned |= s.set_frame(t);
            }
        }
        if turned {
            self.viewer.meshes_generation += 1;
        }
        // Surface statistics on the slices, in step with their maps
        // (SurfStats 04 A, R5); a click on a surface goes to the middle of
        // DEPTH (W4).
        self.viewer.sync_surface_slices();
        let (a, b) = self.surface_layers;
        let r = vb_app::meshes::RIBBON;
        self.viewer.surface_depth =
            0.5 * f64::from(r[a.min(r.len() - 1)] + r[b.min(r.len() - 1)]);
        self.remember_laid();
        self.sync_on_surface();
        self.fit_slab();
        self.bring_labels();
        if self.motion.reverting().is_some() {
            window.request_animation_frame();
        }
        // LEAVE in the header, and the ARRIVE waiting for its beat.
        let arrive_later = self
            .motion
            .arrive
            .as_ref()
            .is_some_and(|(t0, _)| *t0 > clock::Instant::now());
        if self.motion.leaving().is_some() || arrive_later {
            window.request_animation_frame();
        }
        if !on_start {
            self.motion.idle_tick();
        }
        if !on_start && !self.motion.drift_scheduled && self.motion.ambient {
            let idle = self.motion.last_input.elapsed().as_secs_f64();
            let wait = if idle >= motion::IDLE_DRIFT {
                motion::DRIFT_FRAME
            } else {
                Duration::from_secs_f64(motion::IDLE_DRIFT - idle + 0.05)
            };
            self.motion.drift_scheduled = true;
            cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                    this.motion.drift_scheduled = false;
                    cx.notify();
                });
            })
            .detach();
        }
        let start_background = if show_start {
            Some(self.start_background(entering, cx))
        } else {
            self.clear_start_glass();
            None
        };
        if let Some(run) = &mut self.nav.drawer_run {
            // Budget the full animation after the drawer's layout is ready.
            run.since.get_or_insert_with(clock::Instant::now);
        }
        let s = scale as f32;
        let place = |r: Rect| {
            div()
                .absolute()
                .left(px(r.x as f32 / s))
                .top(px(r.y as f32 / s))
                .w(px(r.w as f32 / s))
                .h(px(r.h as f32 / s))
        };

        let toast = self.toast.as_ref().map(|(text, ok, serial)| {
            // Over the inspector column, never over the images.
            let right = vb_app::chrome::MARGIN as f32;
            let bottom =
                (vb_app::chrome::MARGIN + vb_app::chrome::FOOTER_H + vb_app::chrome::GAP) as f32;
            div()
                .absolute()
                .right(px(right))
                .bottom(px(bottom))
                .max_w(px(vb_app::chrome::INSPECTOR_W as f32))
                .map(|d| ui::probe(d, ui::Probe::Overlay, "toast"))
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .px(px(14.0))
                        .py(px(11.0))
                        .rounded(px(6.0))
                        .bg(c(TEXT))
                        .shadow(vec![gpui::BoxShadow {
                            color: gpui::hsla(0.0, 0.0, 0.0, 0.55),
                            offset: gpui::point(px(0.0), px(16.0)),
                            blur_radius: px(40.0),
                            spread_radius: px(0.0),
                            inset: false,
                        }])
                        .text_size(px(13.0))
                        .text_color(c(INK))
                        .child(if *ok {
                            ui::icon("check", 14.0, c(INK)).into_any_element()
                        } else {
                            ui::dot(c(LIVE), 7.0).into_any_element()
                        })
                        // Whole, wrapping after _ - . and spaces at the
                        // column's width (names.md F5); measured, so the
                        // wrap has a definite width to break in.
                        .child({
                            let room = vb_app::chrome::INSPECTOR_W as f32 - 52.0;
                            let w = ui::plain_width(cx, text, ui::SANS, 13.0).ceil().min(room);
                            div().w(px(w)).flex_none().child(ui::breakable(text))
                        }),
                )
                .with_animation(
                    gpui::ElementId::NamedInteger("toast".into(), *serial),
                    Animation::new(Duration::from_millis(160)).with_easing(gpui::ease_out_quint()),
                    move |el, t| el.mb(px(-8.0 * (1.0 - t))).opacity(t),
                )
        });

        div()
            .id("voxelbase")
            .size_full()
            .relative()
            .bg(c(INK))
            .font_family(ui::SANS)
            .text_color(c(TEXT))
            .when(!on_start, |d| d.child(ui::dot_grid(self.motion.drifting())))
            .track_focus(&self.focus)
            .capture_any_mouse_down(cx.listener(|this, e: &MouseDownEvent, _, cx| {
                if this.nav.drawer_run.is_none() {
                    return;
                }
                let rail = this.layout().rail;
                let scale = this.scale as f32;
                let button_center = (rail.x as f32 + rail.w as f32 / 2.0) / scale;
                let button_top = rail.y as f32 / scale + 7.0;
                let is_toggle = e.button == MouseButton::Left
                    && (f32::from(e.position.x) - button_center).abs() <= 18.0
                    && (button_top..button_top + 36.0).contains(&f32::from(e.position.y));
                if !is_toggle && this.palette.is_none() {
                    this.finish_navigator_motion(cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    this.motion.input();
                    this.nav.arrived = None;
                    this.strip_held = false;
                    this.strip_press = None;
                    if this.workspace_modal() {
                        return;
                    }
                    let (x, y) = Self::device_pos(window, e.position);
                    // CORTEX's eyedropper: the label under the pointer is
                    // layered (board SegLayer 03 C).
                    if this.cortex_dropper
                        && let Some(v) = this.viewer.world_at_pixel(&this.layout(), x, y)
                    {
                        let label = this.viewer.seg.labels.get(v);
                        this.cortex_drop(label, cx);
                        this.changed(cx);
                        return;
                    }
                    // ⌘-click puts the InstaCorr seed (a plain click only moves
                    // the crosshair).
                    if ui::cmd_held(&e.modifiers)
                        && this.corr.is_some()
                        && let Some(w) = this.viewer.world_under(&this.layout(), x, y)
                    {
                        this.corr_drag = true;
                        this.set_corr_seed(w, cx);
                        return;
                    }
                    let mods = vb_app::Mods {
                        shift: e.modifiers.shift,
                        alt: e.modifiers.alt,
                    };
                    let layout = this.layout();
                    // A double click on a MOSAIC tile: the slice the first
                    // click moved to, alone (the tiles have re-centred, so
                    // the second press does not move it again).
                    if e.click_count >= 2
                        && let Some((plane, r)) = layout.pane_at(x, y)
                        && layout.montage == Some(plane)
                        && this
                            .viewer
                            .montage_tiles(plane, r)
                            .iter()
                            .any(|(t, _)| t.contains(x, y))
                    {
                        this.main_view = vb_app::MainView::Slice(plane);
                        this.set_arrangement(vb_app::Arrangement::Single, cx);
                        return;
                    }
                    // A double click on a cell of the desk: that item alone
                    // in four views; on an item shown so, back (P5 A).
                    if e.click_count >= 2 {
                        if this.desk_in && this.desk_back(cx) {
                            return;
                        }
                        // The paired pane on its own: back to the middle
                        // of its image (board PairView 04 A).
                        if layout.pair.contains(x, y) && this.viewer.reset_pair() {
                            this.changed(cx);
                            return;
                        }
                        if let Some((_, r)) = layout.pane_at(x, y)
                            && let Some((i, _, _)) = this
                                .viewer
                                .subject_tiles(r, layout.scale)
                                .into_iter()
                                .find(|(_, img, band)| img.contains(x, y) || band.contains(x, y))
                        {
                            this.desk_enter(i, cx);
                            return;
                        }
                        // A double click on the 3D surface: the crosshair
                        // there, in the middle of the view (board Solo3D).
                        // On the knife's ring: the knife faces the camera.
                        if this.viewer.knife_double(&layout, x, y) {
                            this.changed(cx);
                            return;
                        }
                        let reduced = this.motion.reduced;
                        if this.viewer.recenter_3d(&layout, x, y, reduced) {
                            this.changed(cx);
                            return;
                        }
                    }
                    if this
                        .viewer
                        .pointer_down_with(&layout, x, y, Button::Primary, mods)
                    {
                        this.changed(cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    this.motion.input();
                    if this.workspace_modal() {
                        return;
                    }
                    let (x, y) = Self::device_pos(window, e.position);
                    // Shift + right drag tilts the pane's plane (oblique slice).
                    let mods = vb_app::Mods {
                        shift: e.modifiers.shift,
                        alt: false,
                    };
                    if this
                        .viewer
                        .pointer_down_with(&this.layout(), x, y, Button::Secondary, mods)
                    {
                        this.changed(cx);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.viewer.end_tilt();
                    // A right drag in 3D moved the view (or tilted the knife).
                    if this.viewer.surface_dragging() {
                        this.viewer.pointer_up();
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.minimap_drag = false;
                    this.corr_drag = false;
                    this.brush_scale_drag = None;
                    this.light_drag = None;
                    this.scrub_drag = None;
                    this.strip_released(cx);
                    // Also ends 3D drags and picks, which commit nothing.
                    this.viewer.pointer_up();
                    this.changed(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.minimap_drag = false;
                    this.corr_drag = false;
                    this.brush_scale_drag = None;
                    this.light_drag = None;
                    this.scrub_drag = None;
                    this.strip_released(cx);
                    // Also ends 3D drags and picks, which commit nothing.
                    this.viewer.pointer_up();
                    this.changed(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    if this.workspace_modal() {
                        return;
                    }
                    let p = (
                        f32::from(e.position.x) as f64,
                        f32::from(e.position.y) as f64,
                    );
                    this.open_menu(p, window, cx);
                }),
            )
            .on_key_up(cx.listener(|this, e: &KeyUpEvent, _, cx| {
                if e.keystroke.key == "`" {
                    match this.align_flash.take() {
                        Some(true) => {
                            this.viewer.show_labels = true;
                            this.changed(cx);
                        }
                        Some(false) => {
                            this.toggle_navigator();
                            cx.notify();
                        }
                        None => {}
                    }
                }
                // Hold space, point at a slot, release: pick it.
                if e.keystroke.key == "space"
                    && this.menu_opened.elapsed() > Duration::from_millis(300)
                    && let Some(m) = &this.menu
                    && let vb_app::quick::Hit::Slot(i) = m.hover
                    && m.editing.is_none()
                {
                    this.perform_cmd(vb_app::commands::Cmd::Quick(this.quick.slots[i]), cx);
                    this.menu = None;
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
                this.motion.moved();
                this.pointer = (
                    f32::from(e.position.x) as f64,
                    f32::from(e.position.y) as f64,
                );
                if this.workspace_modal() {
                    return;
                }
                if this.scrub_drag.is_some() {
                    if e.pressed_button == Some(MouseButton::Left) {
                        if this.scrub_move(e.position.x) {
                            this.changed(cx);
                        }
                        return;
                    }
                    this.scrub_drag = None;
                }
                if let Some(b) = this.light_drag {
                    if e.pressed_button == Some(MouseButton::Left) {
                        this.light_to(e.position, b);
                        this.changed(cx);
                        return;
                    }
                    this.light_drag = None;
                }
                if let Some(left) = this.brush_scale_drag.take()
                    && e.pressed_button == Some(MouseButton::Left)
                {
                    this.brush_scale_drag = Some(left);
                    this.set_brush_scale(Self::brush_scale_index(e.position.x, left), cx);
                    return;
                }
                // A file being dragged: the crosshair stays put (the button
                // is held, but for the drag, not for pointing).
                if cx.has_active_drag() {
                    return;
                }
                if this.drop_zone.is_some() && this.drop_fold.set(false) {
                    cx.notify();
                }
                let (x, y) = Self::device_pos(window, e.position);
                let held = match e.pressed_button {
                    Some(MouseButton::Left) => Some(Button::Primary),
                    Some(MouseButton::Right) => Some(Button::Secondary),
                    _ => None,
                };
                if this.strip_held {
                    if this.strip_moved() {
                        cx.notify();
                    }
                    return;
                }
                if this.minimap_drag {
                    return;
                }
                if this.corr_drag {
                    if e.pressed_button == Some(MouseButton::Left)
                        && let Some(w) = this.viewer.world_under(&this.layout(), x, y)
                    {
                        this.set_corr_seed(w, cx);
                    }
                    return;
                }
                if this.viewer.pointer_move(&this.layout(), x, y, held) {
                    if this.viewer.surface_dragging() {
                        this.surface_moved(cx);
                    } else {
                        this.changed(cx);
                    }
                }
            }))
            // Two fingers spread or pinched on the trackpad: zoom, as ⌘ +
            // the wheel (3D: its camera; slices: about the pointer).
            .on_pinch(cx.listener(|this, e: &gpui::PinchEvent, window, cx| {
                if this.workspace_modal() {
                    return;
                }
                let (x, y) = Self::device_pos(window, e.position);
                let factor = 1.0 + f64::from(e.delta);
                match this.viewer.pinch(&this.layout(), x, y, factor) {
                    vb_app::Pinched::Surface => this.surface_moved(cx),
                    vb_app::Pinched::Slices => this.changed(cx),
                    vb_app::Pinched::No => {}
                }
            }))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, window, cx| {
                this.finish_navigator_motion(cx);
                if this.workspace_modal() {
                    return;
                }
                // One wheel notch = one slice, whatever the platform's line
                // multiplier (X11 reports 3 lines per notch). Trackpad pixel
                // deltas accumulate, one slice per SCROLL_PIXELS.
                let steps = match e.delta {
                    ScrollDelta::Lines(p) => p.y.signum() as i32,
                    ScrollDelta::Pixels(p) => {
                        this.scroll_accum += f32::from(p.y);
                        let n = (this.scroll_accum / SCROLL_PIXELS).trunc();
                        this.scroll_accum -= n * SCROLL_PIXELS;
                        n as i32
                    }
                };
                if steps == 0 {
                    return;
                }
                // MOSAIC (board Mosaic): a notch moves a row, ⇧ a page,
                // ⌘ makes the tiles larger or smaller.
                let (x, y) = Self::device_pos(window, e.position);
                let layout = this.layout();
                if let Some((plane, r)) = layout.pane_at(x, y)
                    && layout.montage == Some(plane)
                {
                    if e.modifiers.control || e.modifiers.platform {
                        if this.viewer.montage_resize(steps) {
                            this.changed(cx);
                        }
                        return;
                    }
                    let per = this.viewer.montage_scroll_slices(r, e.modifiers.shift);
                    if this.viewer.scroll(&layout, x, y, steps * per) {
                        this.changed(cx);
                    }
                    return;
                }
                if e.modifiers.control || e.modifiers.platform {
                    // Around the pointer, as in image viewers.
                    this.viewer
                        .zoom_at(&this.layout(), x, y, 1.1f64.powi(steps));
                    this.changed(cx);
                    return;
                }
                let (x, y) = Self::device_pos(window, e.position);
                let layout = this.layout();
                if this.viewer.scroll(&layout, x, y, steps) {
                    if this.viewer.surface.shown && layout.surface.contains(x, y) {
                        this.surface_moved(cx);
                    } else {
                        this.changed(cx);
                    }
                }
            }))
            .on_modifiers_changed(cx.listener(|this, e: &gpui::ModifiersChangedEvent, window, cx| {
                // ⌥ alone: the region pointer (board Pointer 06″ A).
                if !this.workspace_modal()
                    && this.palette.is_none()
                    && this.composing.is_none()
                    && this.renaming.is_none()
                {
                    this.alt_changed(&e.modifiers, window, cx);
                }
            }))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _window, cx| {
                this.motion.input();
                let key = e.keystroke.key.as_str();
                if key != "`" && !(key == "enter" && this.palette.is_some()) {
                    this.finish_navigator_motion(cx);
                }
                if this.key(e, cx) {
                    this.changed(cx);
                }
            }))
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                this.drop_fold.set(false);
                // An atlas joins the folder's ATLAS group (Pointer 05‴).
                if let [one] = paths.paths()
                    && this.drop_atlas(one, cx)
                {
                    return;
                }
                this.open_dropped(paths.paths(), cx);
            }))
            // A layer row dropped in LAYERS (board ThreshOn): anywhere,
            // so a hung row pulled out lands even off its card.
            // A number being typed lets go when anything else is pressed.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    if this.num_edit.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_drop(cx.listener(|this, d: &thresh_ui::DragLayer, window, cx| {
                this.layer_dropped(d, window, cx);
            }))
            // Rows dragged from the list onto the views: layers (09 A).
            .on_drop(cx.listener(|this, d: &desk::DragFiles, window, cx| {
                this.drop_fold.set(false);
                this.drop_on_views(d, window, cx);
            }))
            .on_drag_move(cx.listener(
                |this, e: &gpui::DragMoveEvent<desk::DragFiles>, _, cx| {
                    this.drop_hover(e.event.position, true, cx);
                },
            ))
            .on_drag_move(cx.listener(
                |this, e: &gpui::DragMoveEvent<gpui::ExternalPaths>, _, cx| {
                    this.drop_hover(e.event.position, false, cx);
                },
            ))
            .map(|root| {
                self.probe_motion();
                if let Some(background) = start_background {
                    // Entering: the new images are already painted (unseen).
                    return root
                        .child(self.start_screen(background, cx))
                        .children(entering.then(|| self.images(false)).into_iter().flatten());
                }
                // Panels first: their drop shadows must never fall on images.
                let st = self.stage;
                // The file drawer; too narrow for it beside the views, it
                // floats over them instead, the views dimmed under it
                // (board Narrow A).
                let floats = layout.drawer_floats;
                let drawer = self.navigator_reserved().then(|| {
                    let (opacity, elapsed) =
                        self.nav.drawer_run.as_ref().map_or((1.0, None), |run| {
                            let t = run.elapsed();
                            (run.opacity_at(t), run.opening.then_some(t))
                        });
                    let panel = place(layout.drawer)
                        .opacity(opacity)
                        .top(px(layout.drawer.y as f32 / s + 6.0 * (1.0 - opacity)))
                        // Floating, it stands over the dimmed views: a
                        // click on its plain parts (a card's name, the
                        // gaps) must not fall through to them and put
                        // the drawer away.
                        .when(floats, |p| {
                            p.occlude().rounded(px(6.0)).shadow(vec![gpui::BoxShadow {
                                color: ca(INK, 0.6).into(),
                                offset: gpui::point(px(0.0), px(12.0)),
                                blur_radius: px(40.0),
                                spread_radius: px(0.0),
                                inset: false,
                            }])
                        })
                        .child(self.navigator(elapsed, cx))
                        .when(!self.nav.open, |panel| {
                            panel.child(div().absolute().inset_0().occlude())
                        });
                    (opacity, panel)
                });
                let (drawer_beside, drawer_over) = match drawer {
                    Some((_, panel)) if !floats => (Some(panel), None),
                    Some((opacity, panel)) => {
                        // The views under it, dimmed to 0.35; a click there
                        // puts the drawer away.
                        let r = layout.drawer;
                        let x1 = layout.inspector.x as f32 / s;
                        let dim = div()
                            .id("drawer-dim")
                            .absolute()
                            .left(px(r.x as f32 / s))
                            .top(px(r.y as f32 / s))
                            .w(px(x1 - r.x as f32 / s))
                            .h(px(r.h as f32 / s))
                            .bg(ca(INK, 0.65 * opacity))
                            .occlude()
                            .when(self.nav.open, |d| {
                                d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    if this.nav.open {
                                        this.toggle_navigator();
                                        cx.notify();
                                    }
                                }))
                            });
                        (
                            None,
                            Some([dim.into_any_element(), panel.into_any_element()]),
                        )
                    }
                    None => (None, None),
                };
                let root = root
                    .child(place(layout.header).child(st.header.on(self.header(cx))))
                    .child(place(layout.rail).child(st.rail.on(self.rail(cx))))
                    .children(drawer_beside)
                    .child(place(layout.footer).child(st.footer.on(self.status_line())));
                // Idle with computing on keeps the column (board ColumnIdle).
                let idle_column = self.idle_column();
                if self.idle() && !idle_column {
                    root.child(self.idle_panel(&layout, cx))
                } else if self.start && !idle_column {
                    root.child(self.loading_panel(&layout))
                } else {
                    // The column at its own width, sliding out to the right
                    // under the views as it folds; the rail in its place
                    // (board Column A).
                    let fold = self.column_fold();
                    let r = layout.inspector;
                    let x1 = (r.x + r.w) as f32 / s;
                    let full_w = vb_app::chrome::INSPECTOR_W as f32;
                    let cards_o = (1.0 - fold / 0.5).clamp(0.0, 1.0);
                    let rail_o = ((fold - 0.5) / 0.5).clamp(0.0, 1.0);
                    let docked = (cards_o > 0.0).then(|| {
                        place(r)
                            .left(px(x1 - full_w + 16.0 * fold))
                            .w(px(full_w))
                            .opacity(cards_o)
                            .child(st.inspector.on(if idle_column {
                                self.idle_inspector(cx)
                            } else {
                                self.inspector(cx)
                            }))
                    });
                    let rail = (rail_o > 0.0).then(|| {
                        place(r)
                            .opacity(rail_o)
                            .child(st.inspector.on(div().size_full().child(if idle_column {
                                self.idle_column_rail(r.h as f32 / s, cx)
                            } else {
                                self.column_rail(r.h as f32 / s, cx)
                            })))
                    });
                    // The views (or the idle overview) over the column, which
                    // slides out under them as it folds.
                    let root = root.children(docked).children(rail);
                    let root = if idle_column && self.idle() {
                        root.child(self.idle_panel(&layout, cx))
                    } else if idle_column {
                        root.child(self.loading_panel(&layout))
                    } else {
                        root.children(self.frames(&layout, cx))
                    };
                    root
                        .child(self.column_handle(&layout, cx))
                        .children(drawer_over.into_iter().flatten())
                }
            })
            // The 4D timeline belongs to the workspace: under every
            // floating card, menu and overlay.
            .children((!self.start).then(|| self.timeline(&layout, cx)).flatten())
            .children(self.qc_figure_layer(&layout, cx))
            .children(toast)
            .children(self.ask_card(cx))
            .children(self.compute_panel(&layout, cx))
            .children(self.workspace_menu_panel(&layout, cx))
            .children(self.file_menu_panel(cx))
            .children(self.their_menu_panel(cx))
            .children(self.recent_menu_panel(cx))
            .children(self.sides_menu_panel(cx))
            .children(self.export_3d_panel(cx))
            .children(self.save_more_card(&layout, cx))
            .children(self.drafts_card(&layout, cx))
            .children(self.leave_sheet(cx))
            .children(self.guard_card(&layout, cx))
            .children(self.quick_overlay(window, cx))
            .children(self.pointer_overlay(window))
            .children(self.palette_overlay(&layout, cx))
            .children(self.text_input(cx))
            .children(self.wordmark_glide(&layout))
            .when(ui::probing(), |d| d.child(ui::probe_flush()))
            .when(frames::on(), |d| d.child(frames::end()))
            .into_any_element()
    }
}

impl VoxelBase {
    /// DATASET / SUB-01 / SES-1 / T1W in a BIDS workspace, else the file.
    fn breadcrumb_parts(&self) -> Vec<String> {
        let mut parts: Vec<String> = Vec::new();
        if let (Some(ws), Some(i)) = (&self.nav.ws, self.current_entry()) {
            let e = &ws.images[i];
            parts.push(
                ws.root
                    .file_name()
                    .map_or_else(|| ws.title(), |n| n.to_string_lossy().to_string()),
            );
            if ws.is_bids() {
                if !e.subject.is_empty() {
                    parts.push(format!("sub-{}", e.subject));
                }
                if !e.session.is_empty() {
                    parts.push(format!("ses-{}", e.session));
                }
                parts.push(e.title());
            } else {
                if !e.group.is_empty() {
                    parts.push(e.group.clone());
                }
                parts.push(e.name.stem.clone());
            }
        } else if let Some(ws) = self.nav.ws.as_ref().filter(|_| self.idle()) {
            // A folder open with no image yet: the header names the folder.
            parts.push(
                ws.root
                    .file_name()
                    .map_or_else(|| ws.title(), |n| n.to_string_lossy().to_string()),
            );
        } else if self.no_image() {
            // Nothing open yet (an image on its way, or none): the folder
            // and what is loading, never the phantom's name.
            if let Some(ws) = &self.nav.ws {
                parts.push(ws.root.file_name().map_or_else(|| ws.title(), |n| n.to_string_lossy().to_string()));
            }
            if let Some(name) = self.nav.opening.as_ref().and_then(|o| o.path.file_name()) {
                parts.push(name.to_string_lossy().to_string());
            }
        } else if self.image_path.is_none() {
            parts.push(self.tr("合成 MP2RAGE 体模", "Synthetic MP2RAGE phantom").into());
        } else {
            parts.push(self.title.clone());
        }
        parts
    }

    /// A scene change or a fold is carrying the wordmark to or from the
    /// header.
    fn mark_gliding(&self) -> bool {
        self.scene.is_some() || self.fold.moving()
    }

    /// The pages in the order their tabs are drawn (the tab highlight
    /// glides between these places, so it is the drawn list itself).
    fn page_order(&self) -> Vec<u8> {
        self.inspector_pages().into_iter().map(|(n, _, _)| n).collect()
    }

    /// During a scene change the wordmark glides between its place on the
    /// start screen and the header (both real ones are hidden meanwhile).
    fn wordmark_glide(&self, layout: &Layout) -> Option<Div> {
        use vb_app::wordmark as wm;
        if !self.mark_gliding() {
            return None;
        }
        let k = self.stage.mark;
        let s = self.scale as f32;
        // The start screen's mark (see `start_screen`): window padding, the
        // left column's padding, the mark's own 6 px.
        let start =
            start::StartLayout::new(self.frame_size.0 as f32 / s, self.frame_size.1 as f32 / s);
        let (from, sp, sd) = if self.fold.moving() {
            // Between the header and the compact screen's mark.
            let g = compact::Geometry::new(
                self.frame_size.0 as f32 / s,
                self.frame_size.1 as f32 / s,
                self.compact_readouts().len(),
            );
            ((g.mark_x, g.top), g.pitch, g.diameter)
        } else {
            (
                (
                    8.0 + start.pad,
                    8.0 + self.top_inset as f32 + start.pad + 6.0,
                ),
                start.pitch,
                start.pitch * 0.76,
            )
        };
        // The header's (see `header`): 15 px in, centred.
        let (hp, hd) = (2.75, 2.0);
        let h = layout.header;
        let mark_h = wm::ROWS as f32 * hp + 12.0;
        let to = (
            h.x as f32 / s + 15.0,
            h.y as f32 / s + (h.h as f32 / s - mark_h) / 2.0 + 6.0,
        );
        let lerp = |a: f32, b: f32| a + (b - a) * k;
        let pitch = lerp(sp, hp);
        let levels: Vec<f32> = wm::letters().into_iter().map(|a| a as u8 as f32).collect();
        let field = wm::styled(
            vb_app::dots::DotField::levels(wm::COLS, wm::ROWS, &levels),
            1.0,
            pitch,
        );
        Some(
            div()
                .absolute()
                .left(px(lerp(from.0, to.0)))
                .top(px(lerp(from.1, to.1)))
                .child(
                    ui::field(field)
                        .dot(lerp(sd, hd))
                        .pitch(pitch)
                        .size(wm::COLS as f32 * pitch, wm::ROWS as f32 * pitch),
                ),
        )
    }

    /// VOXELBASE as a dot matrix; hovering plays a generated animation
    /// (`vb_app::wordmark`): scramble, a few Game of Life steps, resolve.
    fn wordmark(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.wordmark_sized("wordmark", 2.75, 2.0, cx)
    }

    fn wordmark_sized(
        &self,
        id: &'static str,
        pitch: f32,
        dot_size: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use vb_app::wordmark as wm;
        let large = id == "wordmark-big";
        let preview = self
            .start_motion
            .debug_frame()
            .filter(|(phase, _)| large && !self.motion.reduced && *phase < 3.0);
        let resolve_start = wm::RESOLVE_END - 0.3;
        let settle = |time: f64| (time - resolve_start) / (wm::RESOLVE_END - resolve_start);
        let (levels, moving, strength) = if let Some((phase, seed)) = preview {
            let time = phase * wm::RESOLVE_END / 3.0;
            let mut levels = wm::hover_frame(seed, time);
            start_motion::settle_mark(&mut levels, seed, self.start_motion.anchor, settle(time));
            (levels, false, settle(time).clamp(0.0, 1.0) as f32)
        } else {
            match self.logo.filter(|(entered, _, left)| {
                !self.motion.reduced
                    && (self.motion.ambient
                        || left.is_some()
                        || entered.elapsed().as_secs_f64() < wm::RESOLVE_END)
            }) {
                Some((start, seed, left)) => {
                    let t_hover = (left.unwrap_or_else(clock::Instant::now) - start).as_secs_f64();
                    let t_left = left.map(|l| l.elapsed().as_secs_f64());
                    let mut levels = match t_left {
                        None => wm::hover_frame(seed, t_hover),
                        Some(tl) => wm::leave_frame(seed, t_hover, tl),
                    };
                    let progress =
                        t_left.map_or_else(|| settle(t_hover % wm::CYCLE), |t| t / wm::LEAVE);
                    if large && t_hover < wm::RESOLVE_END {
                        start_motion::settle_mark(
                            &mut levels,
                            seed,
                            self.start_motion.anchor,
                            progress,
                        );
                    }
                    (
                        levels,
                        wm::animating(t_left),
                        progress.clamp(0.0, 1.0) as f32,
                    )
                }
                // Idle in the workspace: now and then it rearranges itself
                // once, as on hover (Rhythm, DRIFT).
                None => match self
                    .motion
                    .idle_mark(vb_app::motion::WORDMARK_IDLE.secs())
                    .filter(|_| id == "wordmark")
                {
                    Some((seed, t)) => (
                        wm::hover_frame(seed, t),
                        true,
                        settle(t).clamp(0.0, 1.0) as f32,
                    ),
                    None => (
                        wm::letters().into_iter().map(|a| a as u8 as f32).collect(),
                        false,
                        1.0,
                    ),
                },
            }
        };
        let field = vb_app::dots::DotField::levels(wm::COLS, wm::ROWS, &levels);
        let field = wm::styled(field, strength, pitch);
        let dots = ui::field(field)
            .dot(dot_size)
            .pitch(pitch)
            .size(wm::COLS as f32 * pitch, wm::ROWS as f32 * pitch);
        let dots = if moving { dots.animate() } else { dots };
        ui::probe(div(), ui::Probe::Region, id)
            .id(id)
            .py(px(6.0))
            // Gliding between its two places: drawn by `wordmark_glide`.
            .when(self.mark_gliding(), |d| d.opacity(0.0))
            .child(dots)
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                if this.motion.reduced || (large && this.start_motion.debug_frame().is_some()) {
                    return;
                }
                let now = clock::Instant::now();
                if *hovered {
                    if large {
                        let size = window.viewport_size();
                        let left = 8.0
                            + start::StartLayout::new(size.width.into(), size.height.into()).pad;
                        let x = f32::from(window.mouse_position().x);
                        this.start_motion.anchor =
                            ((x - left) / (wm::COLS as f32 * pitch)).clamp(0.0, 1.0);
                    }
                    let seed = clock::seed();
                    this.logo = Some((now, seed, None));
                } else if let Some((_, _, left)) = &mut this.logo {
                    *left = Some(now);
                }
                cx.notify();
            }))
    }

    /// The design's paper card for a note addressed to me: red dot,
    /// "BEN ASKED YOU TO LOOK", the note, GO >.
    fn ask_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, who, text, serial) = self.ask.clone()?;
        // Over the inspector column, never over the images.
        let right = vb_app::chrome::MARGIN as f32;
        let top = (vb_app::chrome::MARGIN + vb_app::chrome::HEADER_H + vb_app::chrome::GAP) as f32;
        Some(
            div()
                .absolute()
                .right(px(right))
                .top(px(top))
                .w(px(vb_app::chrome::INSPECTOR_W as f32))
                .map(|d| ui::probe(d, ui::Probe::Overlay, "ask-card"))
                .child(
                    div()
                        .id("ask-card")
                        .occlude()
                        .flex()
                        .items_start()
                        .gap(px(12.0))
                        .px(px(14.0))
                        .py(px(12.0))
                        .rounded(px(6.0))
                        .bg(c(TEXT))
                        .text_color(c(INK))
                        .shadow(vec![gpui::BoxShadow {
                            color: gpui::hsla(0.0, 0.0, 0.0, 0.5),
                            offset: gpui::point(px(0.0), px(16.0)),
                            blur_radius: px(40.0),
                            spread_radius: px(0.0),
                            inset: false,
                        }])
                        .child(ui::dot(c(LIVE), 7.0).mt(px(5.0)))
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(ui::mono(format!("{who} asked you to look"), 11.0))
                                .child(div().text_size(px(13.0)).line_height(px(18.0)).child(text)),
                        )
                        .child(
                            ui::hit("ask-go")
                                .border_b_1()
                                .border_color(c(INK))
                                .cursor_pointer()
                                .child(ui::mono("go >", 11.0))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.go_to_note(id);
                                    this.ask = None;
                                    this.changed(cx);
                                })),
                        ),
                )
                .with_animation(
                    gpui::ElementId::NamedInteger("ask".into(), serial),
                    Animation::new(Duration::from_millis(180)).with_easing(gpui::ease_out_quint()),
                    move |el, t| el.mt(px(-8.0 * (1.0 - t))).opacity(t),
                )
                .into_any_element(),
        )
    }

    /// Frosted glass under the quick ring: the panes behind it, blurred
    /// and tinted (GPUI has no backdrop filter; see `vb_app::backdrop`).
    fn update_ring_backdrop(&mut self, layout: &Layout) {
        let Some(m) = &self.menu else {
            if let Some((_, old)) = self.ring_backdrop.take() {
                self.stale.push((std::time::Instant::now(), old)); // clock: real
            }
            return;
        };
        let s = self.scale;
        let key = (
            (m.center.0 * s).round() as i64,
            (m.center.1 * s).round() as i64,
            self.raw_serial,
        );
        if self.ring_backdrop.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let r = vb_app::quick::RING_R * s;
        let region = Rect {
            x: (key.0 as f64 - r).max(0.0) as u32,
            y: (key.1 as f64 - r).max(0.0) as u32,
            w: (2.0 * r).round() as u32,
            h: (2.0 * r).round() as u32,
        };
        let frosted = |r: Rect| (r, ui::rgb8(ui::FROSTED));
        let mut rects = vec![frosted(layout.rail)];
        rects.extend(layout.frames.iter().map(|f| (*f, ui::rgb8(SURFACE))));
        rects.push((layout.surface, [2, 2, 2]));
        let scene = vb_app::backdrop::Scene {
            ground: ui::rgb8(INK),
            rects,
            images: self.raw.iter().map(|(r, i)| (*r, i)).collect(),
        };
        let img = vb_app::backdrop::frosted(
            &scene,
            region,
            24.0 * s,
            ui::RING_TINT,
            (4.0 * s).round() as u32,
        );
        if let Some((_, old)) = self.ring_backdrop.replace((key, to_render_image(img))) {
            self.stale.push((std::time::Instant::now(), old)); // clock: real
        }
    }

    /// Which text is being typed: a note, a label's name, the palette or
    /// the file filter (0 when none).
    fn typing_id(&self) -> u32 {
        if let Some(id) = self.num_typing_id() {
            id
        } else if self.composing.is_some() {
            1
        } else if let Some((id, _)) = &self.renaming {
            100 + *id as u32
        } else if self.palette.is_some() {
            2
        } else if self.nav.filtering {
            3
        } else if self.compute.editing.is_some() {
            7
        } else if self.roi.filtering {
            12
        } else if self.save_ui.naming.is_some() {
            save_keep::NAME_TYPING
        } else {
            0
        }
    }

    /// The caret, in characters from the end of the text being typed.
    fn caret_back(&self) -> usize {
        if self.caret.1 == self.typing_id() {
            self.caret.0
        } else {
            0
        }
    }

    /// `t` either side of the caret, the IME's text on its left.
    fn caret_split(&self, t: &str) -> (String, String) {
        let at = char_byte(t, t.chars().count().saturating_sub(self.caret_back()));
        (format!("{}{}", &t[..at], self.preedit), t[at..].to_string())
    }

    /// `t` as the field shows it: the IME's text and the caret where the
    /// caret is.
    pub(crate) fn with_caret(&self, t: &str) -> String {
        let at = char_byte(t, t.chars().count().saturating_sub(self.caret_back()));
        format!("{}{}▏{}", &t[..at], self.preedit, &t[at..])
    }

    /// Moving and deleting inside the text being typed: ← →, ⌥ by word,
    /// ⌘ (or Home / End) to an end; ⌫ and ⌦ before and after the caret,
    /// ⌥ a word, ⌘⌫ to the start. Returns true if consumed.
    fn caret_key(&mut self, e: &KeyDownEvent) -> bool {
        let key = e.keystroke.key.as_str();
        if !self.preedit.is_empty()
            || !matches!(key, "left" | "right" | "home" | "end" | "backspace" | "delete")
        {
            return false;
        }
        let m = e.keystroke.modifiers;
        let back = self.caret_back();
        let id = self.typing_id();
        let Some(t) = self.typing() else {
            return false;
        };
        let mut chars: Vec<char> = t.chars().collect();
        let n = chars.len();
        let mut at = n - back.min(n);
        let word = |c: char| c.is_alphanumeric();
        let left_word = |chars: &[char], mut i: usize| {
            while i > 0 && !word(chars[i - 1]) {
                i -= 1;
            }
            while i > 0 && word(chars[i - 1]) {
                i -= 1;
            }
            i
        };
        let right_word = |chars: &[char], mut i: usize| {
            while i < chars.len() && !word(chars[i]) {
                i += 1;
            }
            while i < chars.len() && word(chars[i]) {
                i += 1;
            }
            i
        };
        match key {
            "left" if m.platform => at = 0,
            "left" if m.alt => at = left_word(&chars, at),
            "left" => at = at.saturating_sub(1),
            "right" if m.platform => at = n,
            "right" if m.alt => at = right_word(&chars, at),
            "right" => at = (at + 1).min(n),
            "home" => at = 0,
            "end" => at = n,
            "backspace" => {
                let from = if m.platform {
                    0
                } else if m.alt {
                    left_word(&chars, at)
                } else {
                    at.saturating_sub(1)
                };
                chars.drain(from..at);
                at = from;
            }
            _ => {
                let to = if m.alt {
                    right_word(&chars, at)
                } else {
                    (at + 1).min(n)
                };
                chars.drain(at..to);
            }
        }
        *t = chars.iter().collect();
        self.caret = (chars.len() - at, id);
        true
    }

    /// The text being typed (a note or a label name), if any.
    fn typing(&mut self) -> Option<&mut String> {
        if self.num_edit.is_some() {
            return self.num_text();
        }
        if self.save_ui.naming.is_some() {
            return self.save_name_text();
        }
        if let Some((_, t)) = self.compute.editing.as_mut() {
            return Some(t);
        }
        if self.roi.filtering {
            return Some(&mut self.roi.query);
        }
        match (&mut self.composing, &mut self.renaming) {
            (Some(t), _) => Some(t),
            (None, Some((_, t))) => Some(t),
            _ if self.palette.is_some() => self.palette.as_mut().map(|p| {
                p.sel = 0;
                &mut p.query
            }),
            _ if self.nav.filtering => Some(&mut self.nav.query),
            _ => None,
        }
    }

    /// While typing, an invisible element registers the window's text
    /// input: keyboard characters and IME commits arrive through it.
    fn text_input(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.composing.is_none()
            && self.renaming.is_none()
            && !self.nav.filtering
            && self.palette.is_none()
            && self.num_edit.is_none()
            && self.compute.editing.is_none()
            && self.save_ui.naming.is_none()
            && !self.roi.filtering
        {
            return None;
        }
        let entity = cx.entity();
        let focus = self.focus.clone();
        let i = self.layout().inspector;
        let s = self.scale as f32;
        Some(
            div()
                .absolute()
                .left(px(i.x as f32 / s))
                .top(px(i.y as f32 / s))
                .w(px(i.w as f32 / s))
                .h(px(40.0))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, cx| {
                            window.handle_input(
                                &focus,
                                gpui::ElementInputHandler::new(bounds, entity),
                                cx,
                            );
                        },
                    )
                    .size_full(),
                )
                .into_any_element(),
        )
    }
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The byte where the `n`-th character of `s` starts (its length past the end).
fn char_byte(s: &str, n: usize) -> usize {
    s.char_indices().nth(n).map_or(s.len(), |(i, _)| i)
}

impl gpui::EntityInputHandler for VoxelBase {
    fn text_for_range(
        &mut self,
        _range: std::ops::Range<usize>,
        _adjusted: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        self.typing().map(|t| t.clone())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        let back = self.caret_back();
        let t = self.typing()?;
        let at = char_byte(t, t.chars().count().saturating_sub(back));
        let n = utf16_len(&t[..at]);
        Some(gpui::UTF16Selection {
            range: n..n,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        let base = self
            .num_edit
            .as_ref()
            .map(|e| &e.text)
            .or(self.composing.as_ref())
            .or(self.renaming.as_ref().map(|(_, t)| t))
            .or_else(|| self.nav.filtering.then_some(&self.nav.query))
            .or_else(|| self.roi.filtering.then_some(&self.roi.query))?;
        (!self.preedit.is_empty()).then(|| {
            let at = char_byte(base, base.chars().count().saturating_sub(self.caret_back()));
            let n = utf16_len(&base[..at]);
            n..n + utf16_len(&self.preedit)
        })
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.preedit.clear();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preedit.clear();
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        let back = self.caret_back();
        if let Some(t) = self.typing() {
            let at = char_byte(t, t.chars().count().saturating_sub(back));
            t.insert_str(at, &clean);
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        new_text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preedit = new_text.to_string();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        element_bounds: Bounds<gpui::Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<gpui::Pixels>> {
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _: gpui::Point<gpui::Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

/// Slices a DICOM series needs to open in MOSAIC (fewer than a row
/// stay in the usual views).
const MOSAIC_MIN_SLICES: u32 = 8;

/// The plane a DICOM series opens in MOSAIC in (board Mosaic 05 A): its
/// acquisition plane, for a structural series (not 4D) of enough slices;
/// None for anything else.
fn mosaic_plane(entry: Option<&vb_app::files::Entry>, viewer: &vb_app::Viewer) -> Option<Plane> {
    let e = entry?;
    if e.dicom.is_none() || e.class != vb_app::files::Class::Volume || viewer.mesh_only {
        return None;
    }
    let a = viewer.image.affine();
    let (o, k) = (a.apply([0.0; 3]), a.apply([0.0, 0.0, 1.0]));
    let d = [0, 1, 2].map(|i| (k[i] - o[i]).abs());
    let plane = if d[2] >= d[0] && d[2] >= d[1] {
        Plane::Axial
    } else if d[1] >= d[0] {
        Plane::Coronal
    } else {
        Plane::Sagittal
    };
    (viewer.image.dims().0[2] >= MOSAIC_MIN_SLICES).then_some(plane)
}

/// `--author N` (GUI tests): test device N's key, the same in every run.
fn test_device(n: u32) -> std::sync::Arc<vb_sync::DeviceKey> {
    std::sync::Arc::new(vb_sync::DeviceKey::test_device(n))
}

fn main() -> ExitCode {
    // `voxelbase ctl …` talks to the running window and exits (board Ctl).
    if std::env::args().nth(1).as_deref() == Some("ctl") {
        return ctl_client(std::env::args().skip(2).collect());
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("error: {e}\n");
            }
            eprintln!("{USAGE}");
            return ExitCode::from(if e.is_empty() { 0 } else { 2 });
        }
    };
    // 3D on the graphics card when there is one (board GPU3D); the CPU
    // renderer with --cpu or VOXELBASE_3D=cpu.
    vb_mesh::use_gpu(!args.cpu);
    if args.dot_preview {
        let result = if let Some(out) = &args.screenshot {
            dot_preview::screenshot(args.size, args.dot_xyz.as_deref(), out)
        } else {
            dot_preview::run(args.size, args.dot_xyz.as_deref())
        };
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("voxelbase: {e}");
                ExitCode::from(2)
            }
        };
    }
    // With a window, files open after it appears (in the background, with
    // progress); only --screenshot opens synchronously.
    let mut args = args;
    let initial = if args.screenshot.is_none() {
        args.image.take().map(|p| (p, args.labels.take()))
    } else {
        None
    };
    let start_capture = args.screenshot.is_some() && args.image.is_none() && !args.phantom;
    let start_screen = (args.screenshot.is_none() || start_capture) && !args.phantom;
    let (workspace, target) = match args.image.as_deref() {
        Some(path) => match vb_app::files::Workspace::for_input(path) {
            Ok((ws, target)) => (Some(ws), Some(target)),
            Err(error) => {
                eprintln!("error: {error}");
                return ExitCode::FAILURE;
            }
        },
        None => (None, None),
    };
    let mut last = -1i64;
    let mut progress = |f: f64| {
        let pct = (f * 100.0) as i64;
        if pct != last && pct < 100 {
            last = pct;
            eprint!("\rloading … {pct:3}%");
        }
    };
    let opened = match &target {
        // A mesh opens on its own (board MeshAlone).
        Some(target) if vb_app::watch::is_mesh_file(target) => {
            vb_app::open::open_meshes(std::slice::from_ref(target))
        }
        Some(target) => {
            let entry = workspace
                .as_ref()
                .and_then(|ws| ws.find(target).map(|i| &ws.images[i]));
            vb_app::open::open_entry(
                target,
                entry,
                args.labels.as_deref(),
                true,
                args.cache.as_deref(),
                &mut progress,
            )
        }
        // The phantom only for the GUI and rendering tests; behind the start
        // screen nothing is open.
        None if args.phantom => vb_app::open::open(None, None, args.cache.as_deref(), &mut progress),
        None => Ok(vb_app::open::empty()),
    };
    if last >= 0 {
        eprintln!();
    }
    let opened = match opened {
        Ok(o) => o,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    for w in &opened.warnings {
        eprintln!("warning: {w}");
    }
    let source = opened.source;
    let mut viewer = opened.viewer;
    for path in &args.overlays {
        match vb_app::overlays::Layer::open(path) {
            Ok(layer) => viewer.overlays.push(layer),
            Err(e) => eprintln!("warning: {}: {e}", path.display()),
        }
    }
    for path in &args.meshes {
        match vb_app::meshes::MeshLayer::open(path) {
            Ok(mut m) => {
                if !m.placed() {
                    m.set_align(vb_app::meshes::Align::File, &viewer.image.affine());
                }
                viewer.meshes.push(m);
                viewer.meshes_generation += 1;
            }
            Err(e) => eprintln!("warning: {e}"),
        }
    }
    let (image_path, labels_path) = (opened.image, opened.labels);
    // Meshes alone: the 3D page (board MeshAlone 01 A).
    // Otherwise 3D is off until asked for.
    let mesh_only = viewer.mesh_only;
    viewer.surface.shown = mesh_only;
    // A DICOM series opens in MOSAIC, in its acquisition plane.
    let mosaic = mosaic_plane(
        workspace
            .as_ref()
            .zip(target.as_ref())
            .and_then(|(ws, t)| ws.find(t).map(|i| &ws.images[i])),
        &viewer,
    );
    if let Some(p) = mosaic {
        viewer.active_plane = p;
    }
    // Never block the UI on whole-volume computations.
    viewer.compute_in_background = true;
    // Never waits for the network: the session connects in the background.
    // Label names and colours: an explicit table (the one next to the
    // labels is read when opening).
    if let Some(t) = args.label_table.clone() {
        match viewer.load_initial_label_table(&t) {
            Ok(n) => eprintln!("label table: {} ({n} labels)", t.display()),
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    let session_opts = args.join.as_ref().map(|url| vb_app::SessionOptions {
        url: url.clone(),
        name: args.name.clone(),
        key: args.author.map(test_device),
        journal_dir: args
            .journal
            .clone()
            .or_else(|| args.cache.as_ref().map(|c| c.join("sessions"))),
        server_key: None,
    });
    let session = match &args.join {
        // Sessions start with the first real file.
        Some(_) if start_screen => None,
        Some(url) => {
            let opts = vb_app::SessionOptions {
                url: url.clone(),
                name: args.name.clone(),
                key: args.author.map(test_device),
                journal_dir: args
                    .journal
                    .clone()
                    .or_else(|| args.cache.as_ref().map(|c| c.join("sessions"))),
                server_key: None,
            };
            match Session::start(&opts, &*source, &mut viewer) {
                Ok(s) => {
                    eprintln!(
                        "session {url} as #{} ({} edits waiting to sync)",
                        s.author(),
                        s.pending()
                    );
                    Some(s)
                }
                Err(e) => {
                    eprintln!("error: could not start the session: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        None => None,
    };
    let image_source = (!start_screen).then(|| source.clone());
    let my_name = args.name.clone();
    let mut backend = Backend::new(source, &viewer, args.cpu);

    if let Some(out) = &args.screenshot
        && !start_capture
    {
        // Slice views only, on the window background, at scale 1 (a
        // DICOM series in MOSAIC, as it opens).
        let (w, h) = args.size;
        let layout = match mosaic {
            Some(p) => Layout::new(w, h).arranged(vb_app::Arrangement::Montage, p),
            None => Layout::new(w, h),
        };
        let (panes, missing) = backend.panes(&viewer, &layout, Some(Duration::from_secs(120)));
        if missing > 0 {
            eprintln!("warning: {missing} bricks did not load in time");
        }
        let mut frame = Image {
            width: w,
            height: h,
            rgba: vb_app::BACKGROUND.repeat((w * h) as usize),
        };
        for (_, r, pane) in panes {
            for y in 0..r.h {
                let src = (4 * y * r.w) as usize;
                let dst = (4 * ((r.y + y) * w + r.x)) as usize;
                frame.rgba[dst..dst + 4 * r.w as usize]
                    .copy_from_slice(&pane.rgba[src..src + 4 * r.w as usize]);
            }
        }
        return match frame.save_png(out) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        };
    }

    let (title, geometry) = nav::describe(&viewer, image_path.as_deref(), args.phantom);
    let (w, h) = args.size;
    let save_override = None;
    let initial_save = args.save.clone();
    let folders = args.folders.clone();
    let ctl_flag = args.ctl;
    let cache = args.cache.clone();
    let force_cpu = args.cpu;
    let nav = Nav {
        open: workspace.as_ref().is_some_and(|ws| ws.images.len() > 1),
        ws: workspace,
        ..Default::default()
    };
    let capture_path = args.screenshot;
    gpui_platform::application()
        .with_assets(ui::Icons)
        .run(move |cx: &mut App| {
            if let Err(e) = cx.text_system().add_fonts(ui::fonts()) {
                eprintln!("voxelbase: could not load the UI fonts: {e}");
            }
            let bounds = Bounds::centered(None, size(px(w as f32), px(h as f32)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    // Below this the compact screen itself no longer fits.
                    window_min_size: Some(gpui::size(
                        px(compact::MIN_WINDOW.0),
                        px(compact::MIN_WINDOW.1),
                    )),
                    titlebar: Some(TitlebarOptions {
                        title: Some("VoxelBase".into()),
                        // macOS: the window's ink shows through the title bar.
                        appears_transparent: cfg!(target_os = "macos"),
                        traffic_light_position: cfg!(target_os = "macos")
                            .then(|| gpui::point(px(14.0), px(9.0))),
                    }),
                    // The UI lint's windows (VOXELBASE_BACKGROUND): shown,
                    // never taking the keyboard or the front from the
                    // person at the machine.
                    focus: !background_window(),
                    ..Default::default()
                },
                |window, cx| {
                    cx.new(|cx| {
                        let focus = cx.focus_handle();
                        window.focus(&focus, cx);
                        // Closing with unsaved edits asks first (SaveKeep 05 A).
                        let me = cx.weak_entity();
                        window.on_window_should_close(cx, move |_, cx| {
                            me.update(cx, |this: &mut VoxelBase, cx| this.may_close(cx))
                                .unwrap_or(true)
                        });
                        let pumping = session_opts.is_some();
                        if session_opts.is_some() {
                            // Apply what collaborators send, ~30 times a second.
                            cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
                                loop {
                                    cx.background_executor()
                                        .timer(Duration::from_millis(33))
                                        .await;
                                    let alive = this.update(cx, |this: &mut VoxelBase, cx| {
                                        let changed = this
                                            .session
                                            .as_mut()
                                            .is_some_and(|s| s.pump(&mut this.viewer));
                                        this.announce_notes(cx);
                                        if changed {
                                            this.dirty = true;
                                            cx.notify();
                                        }
                                    });
                                    if alive.is_err() {
                                        break;
                                    }
                                }
                            })
                            .detach();
                        }
                        let mut app = VoxelBase {
                            saved_at: (viewer.seg.undo_depth(), viewer.seg.redo_depth()),
                            saved_tip: viewer.seg.undo_tip(),
                            desk_in: false,
                            saved_table: viewer.seg.table.clone(),
                            parked: Default::default(),
                            save_ui: Default::default(),
                            viewer,
                            backend,
                            panes: Vec::new(),
                            surface: None,
                            frame_size: (0, 0),
                            scale: 1.0,
                            dirty: true,
                            soft_panes: false,
                            surface_dirty: false,
                            focus,
                            scroll_accum: 0.0,
                            save_path: PathBuf::new(),
                            title,
                            geometry,
                            phantom: args.phantom && image_path.is_none(),
                            toast: None,
                            renaming: None,
                            composing: None,
                            preedit: String::new(),
                            caret: (0, 0),
                            note_filter: 0,
                            ask: None,
                            quick: vb_app::quick::QuickMenu::load(
                                &vb_app::quick::QuickMenu::default_path(),
                            ),
                            quick_path: vb_app::quick::QuickMenu::default_path(),
                            menu: None,
                            menu_opened: clock::Instant::now(),
                            arrangement: if mesh_only {
                                vb_app::Arrangement::Single
                            } else if mosaic.is_some() {
                                vb_app::Arrangement::Montage
                            } else {
                                vb_app::Arrangement::Quad
                            },
                            mosaic_auto: mosaic.map(|_| vb_app::Arrangement::Quad),
                            mosaic_declined: Default::default(),
                            main_view: if mesh_only {
                                vb_app::MainView::Surface
                            } else {
                                vb_app::MainView::Slice(Plane::Axial)
                            },
                            strip_held: false,
                            prev_main: None,
                            view_dot_hover: None,
                            strip_press: None,
                            strip_drag: None,
                            strip_return: None,
                            swap_glide: None,
                            surface_framed: false,
                            last_frames: [Rect::default(); 4],
                            d3_fold: rows::Fold::new(&vb_app::motion::D3_FOLD).closing_faster(0.6),
                            d3_heights: Default::default(),
                            pointer: (0.0, 0.0),
                            toast_serial: 0,
                            streaming: 0,
                            refresh_scheduled: false,
                            raw: Vec::new(),
                            raw_serial: 0,
                            ring_backdrop: None,
                            logo: None,
                            start_motion: start_motion::StartMotion::new(),
                            session,
                            nav,
                            image_path,
                            spaces: Default::default(),
                            space_anyway: Default::default(),
                            compare: None,
                            file_info: None,
                            labels_path,
                            labels_offered: false,
                            pair_file: None,
                            notes_kept: None,
                            pair_path: None,
                            pair_anyway: false,
                            window_open: false,
                            win_hist: None,
                            win_grab: None,
                            depth_radius: 5.0,
                            on_surface: false,
                            fit_slab_pending: true,
                            surface_layers: (0, vb_app::meshes::RIBBON.len() - 1),
                            surface_combine: vb_app::meshes::Combine::Mean,
                            surface_layers_drag: None,
                            surface_key: None,
                            surface_route: None,
                            align_flash: None,
                            laid_memory: vb_app::laid::Memory::load(
                                &vb_app::laid::Memory::default_path(),
                            ),
                            laid_root: None,
                            seg_before_brush: None,
                            corr: None,
                            corr_drag: false,
                            save_override,
                            cache,
                            session_opts,
                            force_cpu,
                            stale: Vec::new(),
                            start: start_screen,
                            scene: None,
                            stage: transition::Stage::WORKSPACE,
                            was_on_start: false,
                            leaving: false,
                            tab_run: None,
                            shown_section: 0,
                            page_since: clock::Instant::now(),
                            recents: Vec::new(),
                            initial_save,
                            palette: None,
                            commands: vb_app::commands::all(),
                            pins: palette::load_pins(),
                            open_section: 0,
                            roi: Default::default(),
                            devices: None,
                            image_source,
                            share: None,
                            share_bg: Vec::new(),
                            joined: None,
                            fetching: None,
                            remote_title: None,
                            remote: None,
                            cache_open: false,
                            given_open: false,
                            nearby: None,
                            nearby_open: false,
                            share_open: false,
                            joined_share: None,
                            scope_confirm: None,
                            want_entry: None,
                            opening: Vec::new(),
                            their_target: None,
                            their_bg: Vec::new(),
                            their_fetch: Vec::new(),
                            their_scope: None,
                            their_menu: None,
                            their_opening: None,
                            share_error: None,
                            pumping,
                            my_name: my_name.clone(),
                            inspector_scroll: gpui::ScrollHandle::new(),
                            nav_scroll: gpui::ScrollHandle::new(),
                            start_scroll: gpui::ScrollHandle::new(),
                            tool_more: false,
                            preferences: workspace_menu::Preferences::load(),
                            ctl: None,
                            workspace_menu_open: false,
                            workspace_menu_hover: None,
                            brush_scale_hover: ui::DotHover::default(),
                            image_rows: rows::RowLens::default(),
                            image_card_w: std::rc::Rc::new(std::cell::Cell::new(0.0)),
                            crumbs_w: std::rc::Rc::new(std::cell::Cell::new(0.0)),
                            readout_glow: std::array::from_fn(|_| {
                                rows::Fold::new(&vb_app::motion::READOUT_GLOW)
                            }),
                            layout_bar: rows::Fold::new(&vb_app::motion::LAYOUT_BAR),
                            name_reveal: rows::Fold::new(&vb_app::motion::CARD_NAME)
                                .closing_faster(0.6),
                            column: rows::Fold::new(&vb_app::motion::COLUMN_FOLD),
                            compute: compute_ui::Compute::new(),
                            idle_wake: Default::default(),
                            folder_step: rows::Step::new(&vb_app::motion::FOLDER_STEP),
                            folder_seen: None,
                            column_handle: rows::Fold::new(&vb_app::motion::COLUMN_HANDLE),
                            image_detail: Default::default(),
                            brush_scale_drag: None,
                            light_drag: None,
                            sides_menu: None,
                            export_3d_menu: None,
                            scrub_hover: None,
                            scrub_dot: ui::DotHover::default(),
                            scrub_drag: None,
                            fs_seen: 0,
                            drop_zone: None,
                            drop_fold: rows::Fold::new(&vb_app::motion::DROP_TARGET),
                            layer_carry: None,
                            nest: None,
                            cut_fade: None,
                            frame_glide: None,
                            frame_scroll: std::cell::Cell::new((usize::MAX, [(0.0, usize::MAX); 2])),
                            collab_asking_off: false,
                            thresh_open: false,
                            thresh_fold: rows::Fold::new(&vb_app::motion::THRESH_MORE).closing_faster(0.6),
                            thresh_heights: Default::default(),
                            desk_fold: rows::Fold::new(&vb_app::motion::THRESH_MORE)
                                .closing_faster(0.6),
                            desk_heights: Default::default(),
                            map_open: false,
                            map_fold: rows::Fold::new(&vb_app::motion::THRESH_MORE).closing_faster(0.6),
                            map_heights: Default::default(),
                            atlas_fold: {
                                let mut f = rows::Fold::new(&vb_app::motion::THRESH_MORE);
                                f.snap(true);
                                f
                            },
                            atlas_heights: Default::default(),
                            map_peek: None,
                            map_edit: None,
                            colormaps: vb_app::colormaps::Colormaps::load(
                                &vb_app::colormaps::Colormaps::file(),
                            ),
                            num_edit: None,
                            surface_map: None,
                            cortex_list: Default::default(),
                            regions: Default::default(),
                            regions_started: false,
                            cortex_dropper: false,
                            cortex_for: None,
                            cortex_present: Default::default(),
                            seg_folded: false,
                            levels_folded: false,
                            compact: compact::Compact::default(),
                            fold: transition::Fold::default(),
                            warming_start_backend: false,
                            warm_start_slices: None,
                            minimaps: Vec::new(),
                            minimap_cache: Vec::new(),
                            minimap_drag: false,
                            window_title: "VoxelBase".into(),
                            chrome_applied: false,
                            fourd: None,
                            motion: motion::Motion::new(),
                            top_inset: TITLEBAR_INSET,
                            note_return: None,
                            fill_touches: Vec::new(),
                        };
                        app.motion.set_level(app.preferences.motion);
                        app.warm_start_backend(window, cx);
                        if initial.is_none() {
                            // The phantom: --save applies to it.
                            app.save_override = app.initial_save.take();
                        }
                        app.save_path = app.compute_save_path();
                        app.refresh_file_info();
                        if let Some(path) = capture_path {
                            app.recents = VoxelBase::recent_entries();
                            window.on_next_frame(move |window, cx| {
                                let id = screenshot::window_id(window);
                                cx.spawn(async move |cx| {
                                    // Let the first GPUI frame reach the compositor.
                                    cx.background_executor()
                                        .timer(Duration::from_millis(350))
                                        .await;
                                    let outcome = match id {
                                        Ok(id) => {
                                            cx.background_executor()
                                                .spawn(
                                                    async move { screenshot::capture(id, &path) },
                                                )
                                                .await
                                        }
                                        Err(err) => Err(err),
                                    };
                                    // AppKit termination would otherwise discard our CLI exit status.
                                    match outcome {
                                        Ok(()) => std::process::exit(0),
                                        Err(err) => {
                                            eprintln!("error: {err}");
                                            std::process::exit(1);
                                        }
                                    }
                                })
                                .detach();
                            });
                        } else {
                            app.load_recents(cx);
                            app.listen_nearby(cx);
                        }
                        if ctl_flag || app.preferences.ctl {
                            app.ctl_start(cx);
                        }
                        if let Some((p, labels)) = &initial {
                            let seg = labels.clone().map(SegChoice::File);
                            // Named on the command line (a script, the
                            // tests): a folder still opens on an image.
                            app.nav.pick_first = true;
                            // What the command line laid on (--overlay,
                            // --mesh) stays over it: not a new draft in the
                            // browse slot, which would clear it (BrowseKeep).
                            app.nav.open_target = Some(desk::Target::Same);
                            app.open_path_with(p, seg, cx);
                        }
                        app.nav.joining = folders.clone();
                        frames::drive(cx);
                        app
                    })
                },
            )
            .expect("open window");
            if !background_window() {
                cx.activate(true);
            }
        });
    if start_capture {
        eprintln!("error: start window closed before capture");
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// `VOXELBASE_BACKGROUND=1`: the window opens behind, unfocused (tests
/// driving it through `voxelbase ctl input`).
fn background_window() -> bool {
    std::env::var_os("VOXELBASE_BACKGROUND").is_some_and(|v| !v.is_empty() && v != "0")
}

/// The zoom scale's dot strip in a view's bar (board DotSliders).
const ZOOM_STRIP_W: f32 = 56.0;
/// The 3D title's ⋯: its glyph, padding and gap.
const MORE_3D_W: f32 = 20.0;

/// `voxelbase ctl [--json] WORDS…`: send one command, print the answer
/// (text, or with `--json` one JSON object a line), exit with its code.
fn ctl_client(mut words: Vec<String>) -> ExitCode {
    let json = if let Some(i) = words.iter().position(|w| w == "--json") {
        words.remove(i);
        true
    } else {
        false
    };
    let zh = workspace_menu::Preferences::load().language == workspace_menu::Language::Chinese;
    let path = vb_app::ctl_wire::socket_path();
    let print = |r: &vb_app::ctl_wire::Response| {
        if json {
            let mut v = r.json.clone().unwrap_or(serde_json::json!({}));
            if let Some(o) = v.as_object_mut() {
                o.remove("more");
                o.insert("code".into(), r.code.into());
                if !r.text.is_empty() && r.code != 0 {
                    o.insert("error".into(), r.text.clone().into());
                }
            }
            if r.json.is_some() || r.code != 0 {
                println!("{v}");
            }
        } else if !r.text.is_empty() {
            if r.code == 0 {
                println!("{}", r.text);
            } else {
                eprintln!("{}", r.text);
            }
        }
    };
    match vb_app::ctl_wire::send(&path, words, print) {
        Ok(r) => ExitCode::from(r.code),
        Err(e) => {
            let r = vb_app::ctl_wire::Response { code: e.exit_code(), text: e.text(zh), json: None };
            print(&r);
            ExitCode::from(r.code)
        }
    }
}

//! VoxelBase GPUI shell.
//!
//! Slice pixels come from `vb-render` (GPU if available, CPU otherwise) via
//! `Viewer::compose_panes`; this file lays out the glass UI from the design
//! canvas around them and maps input. Behaviour lives in `vb_app::Viewer`.

#[path = "voxelbase/ui.rs"]
mod ui;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Application, Bounds, ClickEvent, Context, Div,
    FocusHandle, Focusable, FontWeight, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, RenderImage, ScrollDelta, ScrollWheelEvent, TitlebarOptions,
    Window, WindowBounds, WindowOptions, canvas, div, img, prelude::*, px, size,
};

use ui::{AMBER, BG, BLUE, GREEN, RED, TEXT, TEXT_2, TEXT_3, c, ca};

/// Conflict hatching colour (matches `vb_app::CONFLICT_COLOR`).
const CONFLICT: u32 = 0xFF40C8;
use vb_app::{BrushKind, Button, Layout, Rect, Session, Tool, Viewer};
use vb_core::{BrickSource, LabelSource};
use vb_layers::Method;
use vb_render::{
    Colormap, DEFAULT_POOL_BYTES, GpuContext, Image, Plane, SliceRenderer, View, render_cpu_palette,
};
use vb_store::MemoryPyramid;

const USAGE: &str = "\
usage: voxelbase [IMAGE.nii[.gz]] [options]

With no IMAGE a synthetic MP2RAGE-like phantom is shown.

options:
  -l, --labels FILE      label / rim image on the same grid
      --cpu              force the CPU renderer
      --screenshot FILE  render the layout to a PNG without opening a window
      --size WxH         window / screenshot size in pixels (default 1200x900)
      --cache DIR        brick cache directory (default: $VOXELBASE_CACHE,
                         $XDG_CACHE_HOME/voxelbase or ~/.cache/voxelbase)
      --join URL         edit together via a voxelbase-server (ws://host:7878/);
                         everyone who opened the same image + labels shares a room
      --name NAME        name shown to collaborators (default: $USER)
      --journal DIR      where offline edits are kept (default: <cache>/sessions)
      --author N         fixed collaborator id (default: kept in the journal)
      --label-table FILE label names / colours (ITK-SNAP or FreeSurfer LUT;
                         default: <labels>.labels.txt next to the labels)
      --save FILE        where ctrl+s writes the labels (and the table)
                         (default: <labels>_edited.nii.gz or labels_edited.nii.gz)
  -h, --help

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

struct Args {
    image: Option<PathBuf>,
    labels: Option<PathBuf>,
    cpu: bool,
    screenshot: Option<PathBuf>,
    save: Option<PathBuf>,
    cache: Option<PathBuf>,
    join: Option<String>,
    name: String,
    journal: Option<PathBuf>,
    author: Option<u32>,
    label_table: Option<PathBuf>,
    size: (u32, u32),
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        image: None,
        labels: None,
        cpu: false,
        screenshot: None,
        save: None,
        cache: None,
        join: None,
        journal: None,
        author: None,
        label_table: None,
        name: std::env::var("USER").unwrap_or_else(|_| "anonymous".into()),
        size: (1200, 900),
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "-h" | "--help" => return Err(String::new()),
            "-l" | "--labels" => a.labels = Some(value(&arg)?.into()),
            "--cpu" => a.cpu = true,
            "--screenshot" => a.screenshot = Some(value(&arg)?.into()),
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
            s => return Err(format!("unexpected argument {s}")),
        }
    }
    Ok(a)
}

fn save_path(args: &Args) -> PathBuf {
    if let Some(p) = &args.save {
        return p.clone();
    }
    match &args.labels {
        Some(l) => {
            let name = l
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let stem = name.trim_end_matches(".gz").trim_end_matches(".nii");
            l.with_file_name(format!("{stem}_edited.nii.gz"))
        }
        None => PathBuf::from("labels_edited.nii.gz"),
    }
}

/// The volume as both a brick source (for the GPU) and an intensity source
/// (for brushes and status), plus the viewer.
type Loaded = (Arc<dyn BrickSource>, Viewer);

fn load(args: &Args) -> Result<Loaded, String> {
    let Some(path) = &args.image else {
        if args.labels.is_some() {
            return Err("--labels needs an IMAGE".into());
        }
        let (img, lab) = vb_core::synthetic::mp2rage_phantom();
        let window = vb_app::auto_window(&img);
        let pyramid = Arc::new(MemoryPyramid::from_volume(img));
        return Ok((
            pyramid.clone(),
            Viewer::with_source(pyramid, window, Some(lab)),
        ));
    };
    // Convert once into the brick cache; later opens reuse it.
    let mut last = -1i64;
    let store = vb_store::open_or_convert(path, args.cache.as_deref(), |p| {
        let pct = (p.fraction() * 100.0) as i64;
        if pct != last {
            last = pct;
            eprint!("\rconverting {} … {pct:3}%", path.display());
        }
    })
    .map_err(|e| format!("{}: {e}", path.display()))?;
    if last >= 0 {
        eprintln!();
    }
    eprintln!("cache: {}", store.root().display());
    let store = Arc::new(store);
    let dims = store.base().dims;
    let labels = match &args.labels {
        Some(p) => {
            let l = vb_core::nifti::read_labels(p).map_err(|e| format!("{}: {e}", p.display()))?;
            if l.dims != dims {
                return Err(format!(
                    "labels {:?} do not match image {:?}",
                    l.dims.0, dims.0
                ));
            }
            Some(l)
        }
        None => None,
    };
    let window = store.window();
    Ok((store.clone(), Viewer::with_source(store, window, labels)))
}

enum Backend {
    /// The renderer, and the viewer's display and palette generations its
    /// labels reflect.
    Gpu(Box<SliceRenderer>, u64, u64),
    Cpu,
}

type Panes = Vec<(Plane, Rect, Image)>;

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
                let res = r.prepare(&viewer.views_in(layout), wait);
                let panes = viewer.compose_panes(layout, |v: &View| {
                    r.render(v).unwrap_or_else(|_| {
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
    for p in bgra.chunks_exact_mut(4) {
        p.swap(0, 2);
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
    focus: FocusHandle,
    scroll_accum: f32,
    save_path: PathBuf,
    /// File name and geometry for the header.
    title: String,
    geometry: String,
    /// (undo, redo) depth at the last save: anything else is unsaved.
    saved_at: (usize, usize),
    /// Feedback toast and its serial (to restart the animation / timer).
    toast: Option<(String, bool, u64)>,
    /// Label being renamed and the text typed so far.
    renaming: Option<(u16, String)>,
    /// A note being written.
    composing: Option<String>,
    /// IME composition (preedit) text, shown but not yet committed.
    preedit: String,
    show_resolved: bool,
    /// Quick (radial) menu: slot assignment, its file, the open ring.
    quick: vb_app::quick::QuickMenu,
    quick_path: PathBuf,
    menu: Option<vb_app::quick::OpenMenu>,
    menu_opened: std::time::Instant,
    /// Last pointer position, logical px.
    pointer: (f64, f64),
    toast_serial: u64,
    /// Bricks still streaming in for the current frame.
    streaming: usize,
    refresh_scheduled: bool,
    session: Option<Session>,
}

impl Focusable for VoxelBase {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

type Listener<E> = Box<dyn Fn(&E, &mut Window, &mut App)>;

impl VoxelBase {
    fn layout(&self) -> Layout {
        Layout::scaled(self.frame_size.0, self.frame_size.1, self.scale)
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

    fn unsaved(&self) -> bool {
        (self.viewer.seg.undo_depth(), self.viewer.seg.redo_depth()) != self.saved_at
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        // Labels, and the table next to them (rim.nii.gz → rim.labels.txt).
        let table = vb_app::label_table_path(&self.save_path);
        let result = self
            .viewer
            .save_labels(&self.save_path)
            .map_err(|e| e.to_string())
            .and_then(|()| {
                self.viewer
                    .save_label_table(&table)
                    .map_err(|e| e.to_string())
            });
        let (text, ok) = match result {
            Ok(()) => {
                self.saved_at = (self.viewer.seg.undo_depth(), self.viewer.seg.redo_depth());
                let name = self
                    .save_path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().to_string());
                (format!("已保存 · {name} + 标签表"), true)
            }
            Err(e) => (format!("保存失败：{e}"), false),
        };
        self.show_toast(text, ok, cx);
    }

    /// A short message in the corner.
    fn show_toast(&mut self, text: String, ok: bool, cx: &mut Context<Self>) {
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
        if self.compose_key(e) || self.rename_key(e) {
            return true;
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
                self.menu_opened = std::time::Instant::now();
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
        let m = &e.keystroke.modifiers;
        let cmd = m.control || m.platform;
        let v = &mut self.viewer;
        match (cmd, m.shift, e.keystroke.key.as_str()) {
            (true, false, "z") => return v.undo(),
            (true, true, "z") | (true, _, "y") => return v.redo(),
            (true, _, "s") => {
                self.save(cx);
                return true;
            }
            (true, _, _) => return false,
            (_, _, "=" | "+") => v.zoom_by(1.25),
            (_, _, "-") => v.zoom_by(0.8),
            (_, _, "0") => v.reset_view(),
            (_, _, "\\") => {
                let p = v.active_plane;
                v.reset_tilt(p);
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
            (_, _, "l") => v.show_labels = !v.show_labels,
            (_, _, "c") => {
                v.colormap = match v.colormap {
                    Colormap::Gray => Colormap::Hot,
                    Colormap::Hot => Colormap::Gray,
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
            (_, _, "k") => v.edit.overwrite = !v.edit.overwrite,
            (_, _, "[") => v.edit.radius_mm = (v.edit.radius_mm / 1.25).max(0.2),
            (_, _, "]") => v.edit.radius_mm = (v.edit.radius_mm * 1.25).min(30.0),
            (_, _, "escape") => return v.cancel_stroke(),
            (_, _, "y") => v.toggle_layers(),
            (_, _, "s") => v.surface.shown = !v.surface.shown,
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
    fn start_note(&mut self) {
        self.composing = Some(String::new());
        self.renaming = None;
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
                self.viewer.add_note(&t);
            }
            "escape" => self.composing = None,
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
        let me = self.viewer.user_name.clone();
        for (_, n) in self.viewer.take_incoming_notes() {
            let text: String = n.text.chars().take(40).collect();
            let msg = match &n.to {
                Some(to) if *to == me => format!("{} 请你看一下：{text}", n.author_name),
                Some(to) => format!("{} → @{to}：{text}", n.author_name),
                None => format!("{} 记录：{text}", n.author_name),
            };
            self.show_toast(msg, true, cx);
        }
    }

    /// 06 · Notes board: write, list, jump, resolve.
    fn notes_card(&self, cx: &mut Context<Self>) -> Div {
        let v = &self.viewer;
        let now = vb_app::now_secs();
        let notes: Vec<(vb_app::OpId, vb_app::Note)> = v
            .notes()
            .into_iter()
            .map(|(id, n)| (id, n.clone()))
            .collect();
        let open = notes.iter().filter(|(_, n)| !n.resolved).count();
        let mut body = div()
            .px(px(12.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(6.0));
        body = body.child(match &self.composing {
            Some(t) => div()
                .min_h(px(32.0))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(ca(AMBER, 0.7))
                .bg(ca(0x000000, 0.35))
                .text_size(px(12.0))
                .child(if t.is_empty() && self.preedit.is_empty() {
                    div()
                        .text_color(c(TEXT_3))
                        .child("▏在十字线处记录…  @名字 可指定同事，回车发布，Esc 取消")
                } else {
                    div()
                        .text_color(c(TEXT))
                        .child(format!("{t}{}▏", self.preedit))
                })
                .into_any_element(),
            None => ui::raised("note-new", 8.0)
                .h(px(30.0))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .text_size(px(12.0))
                .text_color(c(TEXT))
                .child(ui::icon("note").size(px(13.0)).text_color(c(AMBER)))
                .child("在十字线处记录")
                .child(div().text_size(px(10.0)).text_color(c(TEXT_3)).child(";"))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.start_note();
                    cx.notify();
                }))
                .into_any_element(),
        });
        let focus = v.focused_note();
        let mut shown = 0;
        for (id, n) in notes.iter() {
            if n.resolved && !self.show_resolved {
                continue;
            }
            shown += 1;
            if shown > 8 {
                break;
            }
            let id = *id;
            let col = vb_app::peer_color(id.author);
            let rgb = ((col[0] as u32) << 16) | ((col[1] as u32) << 8) | col[2] as u32;
            let me = n.to.as_deref() == Some(v.user_name.as_str());
            let row = div()
                .id(SharedId(format!("note-{}-{}", id.author, id.lamport)))
                .p(px(8.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(if focus == Some(id) {
                    ca(AMBER, 0.6)
                } else {
                    ca(0xFFFFFF, 0.06)
                })
                .bg(if me && !n.resolved {
                    ca(AMBER, 0.08)
                } else {
                    ca(0xFFFFFF, 0.03)
                })
                .cursor_pointer()
                .hover(|s| s.bg(ca(0xFFFFFF, 0.06)))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(px(11.0))
                        .child(div().size(px(7.0)).rounded(px(3.5)).bg(c(rgb)))
                        .child(div().text_color(c(TEXT)).child(n.author_name.clone()))
                        .children(n.to.as_ref().map(|t| {
                            div()
                                .text_color(c(if me { AMBER } else { TEXT_2 }))
                                .child(format!("→ @{t}"))
                        }))
                        .child(div().flex_1())
                        .child(
                            div()
                                .text_color(c(TEXT_3))
                                .child(vb_app::ago(n.created, now)),
                        )
                        .child(
                            div()
                                .id(SharedId(format!("note-done-{}-{}", id.author, id.lamport)))
                                .px(px(6.0))
                                .rounded(px(5.0))
                                .text_color(c(if n.resolved { TEXT_3 } else { GREEN }))
                                .hover(|s| s.bg(ca(0xFFFFFF, 0.08)))
                                .child(if n.resolved { "重开" } else { "✓ 解决" })
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    let resolved =
                                        this.viewer.seg.notes.get(id).is_some_and(|n| n.resolved);
                                    this.viewer.resolve_note(id, !resolved);
                                    this.changed(cx);
                                })),
                        ),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(c(if n.resolved { TEXT_3 } else { TEXT }))
                        .child(n.text.clone()),
                )
                .children(n.resolved_by.as_ref().map(|r| {
                    div()
                        .text_size(px(10.0))
                        .text_color(c(TEXT_3))
                        .child(format!("{r} 已解决"))
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.viewer.go_to_note(id);
                    this.changed(cx);
                }));
            body = body.child(row);
        }
        let resolved = notes.len() - open;
        if resolved > 0 {
            body = body.child(
                div()
                    .id("notes-resolved")
                    .text_size(px(11.0))
                    .text_color(c(TEXT_3))
                    .cursor_pointer()
                    .child(if self.show_resolved {
                        format!("隐藏已解决（{resolved}）")
                    } else {
                        format!("显示已解决（{resolved}）")
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.show_resolved = !this.show_resolved;
                        cx.notify();
                    })),
            );
        }
        if notes.is_empty() && self.composing.is_none() {
            body = body.child(
                div()
                    .text_size(px(11.0))
                    .text_color(c(TEXT_3))
                    .child("还没有记录 · 发现问题时在十字线处留言，同事会收到提醒"),
            );
        }
        ui::card()
            .child(ui::section_head(
                "06",
                "记录板",
                Some(
                    div()
                        .text_size(px(11.0))
                        .text_color(c(if open > 0 { AMBER } else { TEXT_2 }))
                        .child(format!("{open} 待处理"))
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
        self.menu_opened = std::time::Instant::now();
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
                    self.run_quick(a, cx);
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
                    && let Ok(path) = wedge(d, well_r + 3.0, r - 4.0)
                {
                    window.paint_path(path, ca(0xFFFFFF, 0.09));
                }
                if let Some(d) = edit_wedge
                    && let Ok(path) = wedge(d, well_r + 3.0, r - 4.0)
                {
                    window.paint_path(path, ca(AMBER, 0.16));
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
            .bg(ca(0x2A2E33, 0.94))
            .border_1()
            .border_color(ca(0xFFFFFF, 0.12))
            .shadow(vec![
                gpui::BoxShadow {
                    color: gpui::Hsla::from(ca(0x000000, 0.40)),
                    offset: gpui::point(px(0.0), px(12.0)),
                    blur_radius: px(32.0),
                    spread_radius: px(0.0),
                },
                gpui::BoxShadow {
                    color: gpui::Hsla::from(ca(0x000000, 0.25)),
                    offset: gpui::point(px(0.0), px(1.0)),
                    blur_radius: px(2.0),
                    spread_radius: px(0.0),
                },
            ])
            .child(ui::highlight(r as f32));
        let well = at(cx0 - well_r, cy0 - well_r, 2.0 * well_r, 2.0 * well_r)
            .rounded(px(well_r as f32))
            .bg(ca(0x121417, 0.92))
            .border_1()
            .border_color(ca(0x000000, 0.45));
        // Readout: size large, label with its colour dot below.
        let [lr, lg, lb] = v.palette.get(v.edit.label).0;
        let lc = ((lr as u32) << 16) | ((lg as u32) << 8) | lb as u32;
        let cr = q::CENTER_R;
        let name = if v.edit.erase {
            "擦除".to_string()
        } else {
            v.label_name(v.edit.label)
                .chars()
                .take(7)
                .collect::<String>()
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
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(20.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(if dial_hot { AMBER } else { TEXT }))
                            .child(format!("{:.1}", v.edit.radius_mm)),
                    )
                    .child(
                        div()
                            .pb(px(3.0))
                            .text_size(px(10.0))
                            .text_color(c(TEXT_3))
                            .child("mm"),
                    ),
            )
            .child(
                div()
                    .mt(px(2.0))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(10.0))
                    .text_color(c(TEXT_2))
                    .child(div().size(px(7.0)).rounded(px(3.5)).bg(if v.edit.erase {
                        c(TEXT_3)
                    } else {
                        c(lc)
                    }))
                    .child(name),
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
        // Dial in the well: track, quarter ticks, value, knob.
        let t_now2 = t_now;
        let dial = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let o = bounds.origin;
                let dr = (q::DIAL_R0 + q::DIAL_R1) / 2.0;
                let p = |rad: f64, deg: f64| {
                    let a = deg.to_radians();
                    gpui::point(
                        o.x + px((r + rad * a.cos()) as f32),
                        o.y + px((r + rad * a.sin()) as f32),
                    )
                };
                let arc = |t0: f64, t1: f64| {
                    let mut b = gpui::PathBuilder::stroke(px(4.0));
                    let n = 72;
                    for k in 0..=n {
                        let t = t0 + (t1 - t0) * k as f64 / n as f64;
                        let pt = p(dr, q::DIAL_START_DEG + q::DIAL_SWEEP_DEG * t);
                        if k == 0 { b.move_to(pt) } else { b.line_to(pt) }
                    }
                    b.build()
                };
                if let Ok(path) = arc(0.0, 1.0) {
                    window.paint_path(path, ca(0xFFFFFF, 0.09));
                }
                for k in 0..=4 {
                    let d = q::DIAL_START_DEG + q::DIAL_SWEEP_DEG * k as f64 / 4.0;
                    let mut b = gpui::PathBuilder::stroke(px(1.0));
                    b.move_to(p(q::DIAL_R1 - 2.0, d));
                    b.line_to(p(q::DIAL_R1 + 2.0, d));
                    if let Ok(path) = b.build() {
                        window.paint_path(path, ca(0xFFFFFF, 0.25));
                    }
                }
                if let Ok(path) = arc(0.0, t_now2.max(0.003)) {
                    window.paint_path(path, c(AMBER));
                }
                let kp = q::DIAL_START_DEG + q::DIAL_SWEEP_DEG * t_now2;
                let disc = |rad: f64| {
                    let mut b = gpui::PathBuilder::fill();
                    let cpt = p(dr, kp);
                    for k in 0..=24 {
                        let a = k as f64 / 24.0 * std::f64::consts::TAU;
                        let pt = gpui::point(
                            cpt.x + px((rad * a.cos()) as f32),
                            cpt.y + px((rad * a.sin()) as f32),
                        );
                        if k == 0 { b.move_to(pt) } else { b.line_to(pt) }
                    }
                    b.close();
                    b.build()
                };
                if let Ok(path) = disc(if dial_hot { 7.0 } else { 6.0 }) {
                    window.paint_path(path, c(AMBER));
                }
                if let Ok(path) = disc(2.6) {
                    window.paint_path(path, c(0x121417));
                }
            },
        );
        out = out
            .child(at(cx0 - r, cy0 - r, 2.0 * r, 2.0 * r).child(dial.size_full()))
            .child(readout);
        // Slots: icon and short name on the band; no boxes.
        let slot_el =
            |angle: f64, icon: &'static str, name: &'static str, on: bool, hovered: bool| {
                let a = angle.to_radians();
                let (w, h) = (60.0, 38.0);
                let (x, y) = (
                    cx0 + q::SLOT_R * a.cos() - w / 2.0,
                    cy0 + q::SLOT_R * a.sin() - h / 2.0,
                );
                let tone = if on {
                    AMBER
                } else if hovered {
                    TEXT
                } else {
                    TEXT_2
                };
                at(x, y, w, h)
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(3.0))
                    .child(ui::icon(icon).size(px(16.0)).text_color(c(tone)))
                    .child(div().text_size(px(10.0)).text_color(c(tone)).child(name))
                    .children(on.then(|| {
                        div()
                            .absolute()
                            .top(px(0.0))
                            .right(px(14.0))
                            .size(px(4.0))
                            .rounded(px(2.0))
                            .bg(c(AMBER))
                    }))
            };
        for i in 0..q::SLOTS {
            let a = self.quick.slots[i];
            out = out.child(slot_el(
                q::slot_angle(i),
                a.icon(),
                a.name(),
                a.is_on(v),
                m.hover == Hit::Slot(i),
            ));
        }
        out = out.child(slot_el(
            q::SETTINGS_ANGLE,
            "gear",
            if m.editing.is_some() { "完成" } else { "" },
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
                        .rounded(px(14.0))
                        .bg(ca(0x2A2E33, 0.92))
                        .border_1()
                        .border_color(ca(0xFFFFFF, 0.12))
                        .shadow(vec![gpui::BoxShadow {
                            color: gpui::Hsla::from(ca(0x000000, 0.40)),
                            offset: gpui::point(px(0.0), px(10.0)),
                            blur_radius: px(28.0),
                            spread_radius: px(0.0),
                        }])
                        .child(ui::highlight(14.0))
                        .child(
                            div()
                                .absolute()
                                .left(px(12.0))
                                .top(px(12.0))
                                .text_size(px(12.0))
                                .text_color(c(if sel.is_some() { AMBER } else { TEXT_2 }))
                                .child(match sel {
                                    None => "自定义 · 先点选环上的一个位置".to_string(),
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
                        .rounded(px(8.0))
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .px(px(9.0))
                        .text_size(px(12.0))
                        .text_color(c(if current { AMBER } else { TEXT }))
                        .bg(if current {
                            ca(AMBER, 0.14)
                        } else if hot {
                            ca(0xFFFFFF, 0.10)
                        } else {
                            ca(0xFFFFFF, 0.04)
                        })
                        .child(ui::icon(a.icon()).size(px(13.0)).text_color(c(if current {
                            AMBER
                        } else {
                            TEXT_2
                        })))
                        .child(a.name()),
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
        let mut body = div().flex().flex_col().gap(px(8.0)).child(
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
                .child("仅绘制强度范围内")
                .child(div().flex_1())
                .children(v.edit.intensity.map(|(a, b)| {
                    div()
                        .text_size(px(11.0))
                        .text_color(c(AMBER))
                        .child(format!("{a:.0} – {b:.0}"))
                })),
        );
        if v.edit.intensity.is_some() {
            let mut nudge = |id: &'static str, label: &'static str, f: fn(&mut (f32, f32), f32)| {
                ui::raised(id, 7.0)
                    .h(px(26.0))
                    .px(px(8.0))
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
                nudge("iw-lo-", "下限 −", |w, s| w.0 -= s),
                nudge("iw-lo+", "下限 +", |w, s| w.0 += s),
            );
            let (c2, d) = (
                nudge("iw-hi-", "上限 −", |w, s| w.1 -= s),
                nudge("iw-hi+", "上限 +", |w, s| w.1 += s),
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
            ui::raised(id, 7.0)
                .flex_1()
                .h(px(28.0))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .text_size(px(12.0))
                .text_color(c(TEXT))
                .child(label)
                .child(div().text_size(px(10.0)).text_color(c(TEXT_3)).child(key))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(ui::caption("标签操作"))
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(
                        action("act-interp", "层间插值", "Z").on_click(Self::act(cx, |v| {
                            v.interpolate_label();
                        })),
                    )
                    .child(
                        action("act-merge", "合并此块", "").on_click(Self::act(cx, |v| {
                            v.merge_label_at_cursor(true);
                        })),
                    )
                    .child(
                        action("act-merge-all", "全部替换", "").on_click(Self::act(cx, |v| {
                            v.merge_label_at_cursor(false);
                        })),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(c(TEXT_3))
                    .child("合并/替换：把十字线处的标签改成当前标签（擦除模式下删除）"),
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
                div()
                    .id(SharedId(format!("{name}-{id}")))
                    .size(px(22.0))
                    .rounded(px(5.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(ca(0xFFFFFF, 0.08)))
                    .child(ui::icon(icon).size(px(13.0)).text_color(c(if active {
                        TEXT
                    } else {
                        TEXT_3
                    })))
            };
            let name: AnyElement = match renaming {
                Some(t) => div()
                    .flex_1()
                    .h(px(22.0))
                    .px(px(6.0))
                    .rounded(px(5.0))
                    .border_1()
                    .border_color(ca(AMBER, 0.7))
                    .bg(ca(0x000000, 0.35))
                    .flex()
                    .items_center()
                    .child(if t.is_empty() {
                        div()
                            .text_color(c(TEXT_3))
                            .child(format!("{}▏ 输入新名称，回车确认", info.name))
                    } else {
                        div().child(format!("{t}{}▏", self.preedit))
                    })
                    .into_any_element(),
                None => div()
                    .flex_1()
                    .overflow_hidden()
                    .text_color(c(if info.visible { TEXT } else { TEXT_3 }))
                    .child(info.name.clone())
                    .into_any_element(),
            };
            let mut row = div()
                .id(SharedId(format!("label-{id}")))
                .relative()
                .h(px(32.0))
                .px(px(6.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(8.0))
                .border_1()
                .text_size(px(13.0))
                .cursor_pointer()
                .child(
                    div()
                        .w(px(22.0))
                        .text_size(px(11.0))
                        .text_color(c(TEXT_3))
                        .child(id.to_string()),
                )
                .child(
                    div()
                        .id(SharedId(format!("swatch-{id}")))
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
                        this.renaming = Some((id, String::new()));
                    } else {
                        this.renaming = None;
                    }
                    this.viewer.edit.label = id;
                    this.viewer.edit.erase = false;
                    this.changed(cx);
                }));
            row = if on {
                row.bg(ca(0x000000, 0.32))
                    .border_color(ca(0x000000, 0.35))
                    .child(
                        div()
                            .absolute()
                            .left(px(-1.0))
                            .top(px(8.0))
                            .bottom(px(8.0))
                            .w(px(3.0))
                            .rounded(px(2.0))
                            .bg(c(AMBER)),
                    )
            } else {
                row.border_color(ca(0xFFFFFF, 0.0))
                    .hover(|s| s.bg(ca(0xFFFFFF, 0.05)))
            };
            rows = rows.child(row);
        }
        let action = |id: &'static str, label: &'static str| {
            ui::raised(id, 7.0)
                .h(px(26.0))
                .px(px(9.0))
                .flex()
                .items_center()
                .text_size(px(12.0))
                .text_color(c(TEXT))
                .child(label)
        };
        let selected = e.label;
        rows.child(
            div()
                .mt(px(4.0))
                .flex()
                .gap(px(6.0))
                .child(action("label-add", "+ 新标签").on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        if let Some(id) = this.viewer.add_label(None) {
                            this.renaming = Some((id, String::new()));
                        }
                        this.changed(cx);
                    },
                )))
                .child(action("label-del", "删除").on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.viewer.remove_label(selected);
                        this.renaming = None;
                        this.changed(cx);
                    },
                )))
                .child(div().flex_1())
                .child(action("label-import", "导入").on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.import_label_table(cx);
                    },
                )))
                .child(action("label-export", "导出").on_click(cx.listener(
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
            prompt: Some("导入标签表".into()),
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
                    Ok(n) => (format!("已导入 {n} 个标签"), true),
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
                    Ok(()) => (format!("标签表已导出：{}", path.display()), true),
                    Err(e) => (format!("导出失败：{e}"), false),
                };
                this.show_toast(msg.0, msg.1, cx);
            });
        })
        .detach();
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

    /// 05 · 3D QC: surface colouring with legend, topology check and issues.
    fn qc_card(&self, cx: &mut Context<Self>) -> Div {
        use vb_app::Coloring;
        let v = &self.viewer;
        let mode = v.surface_coloring();
        let mut seg = |id: &'static str, label: &'static str, m: Coloring| {
            ui::segment(id, label, mode == m)
                .on_click(Self::act(cx, move |v| v.set_surface_coloring(m)))
        };
        let mut body = div()
            .px(px(12.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child({
                let (a, b, d) = (
                    seg("col-lab", "标签", Coloring::Labels),
                    seg("col-thick", "厚度", Coloring::Thickness),
                    seg("col-curv", "曲率", Coloring::Curvature),
                );
                ui::segmented().child(a).child(b).child(d)
            });
        if let Some((lo, hi, unit)) = mode.range() {
            let rgb = |t: f32| {
                let [r, g, b] = mode.scale(t);
                ((r as u32) << 16) | ((g as u32) << 8) | b as u32
            };
            let (left, right) = match mode {
                Coloring::Curvature => (format!("凹 {lo:+.1}"), format!("凸 {hi:+.1} {unit}")),
                _ => (format!("{lo:.0}"), format!("{hi:.0} {unit}")),
            };
            let here = match mode {
                Coloring::Thickness if v.thickness_building() => Some("正在计算厚度…".to_string()),
                Coloring::Thickness => v
                    .thickness_at_cursor()
                    .map(|t| format!("十字线处 {t:.2} mm")),
                _ => None,
            };
            body = body.child(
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
                    ),
            );
        }
        // Topology.
        let (summary, issues, stale) = match v.topology() {
            None => ("尚未检查".to_string(), Vec::new(), false),
            Some((t, stale)) => {
                let genus: u32 = t.components.iter().filter_map(|c| c.genus).sum();
                (
                    format!(
                        "{} 个组件 · 亏格 {genus} · 坏边 {}",
                        t.components.len(),
                        t.bad_edges
                    ),
                    t.issues.clone(),
                    stale,
                )
            }
        };
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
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
                            "拓扑检查"
                        } else {
                            "下一处"
                        })
                        .child(div().text_size(px(10.0)).text_color(c(TEXT_3)).child("Q"))
                        .on_click(Self::act(cx, |v| {
                            v.next_topology_issue();
                        })),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(c(if stale { AMBER } else { TEXT_2 }))
                        .child(if stale {
                            format!("{summary} · 已过期")
                        } else {
                            summary
                        }),
                ),
        );
        let focus = v.focused_issue();
        let n = issues.len();
        let mut list = div().flex().flex_col().gap(px(2.0));
        for (k, issue) in issues.into_iter().enumerate().take(6) {
            let on = focus == Some(k);
            list = list.child(
                div()
                    .id(SharedId(format!("issue-{k}")))
                    .h(px(26.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .cursor_pointer()
                    .when(on, |d| d.bg(ca(0xFFFFFF, 0.08)))
                    .hover(|d| d.bg(ca(0xFFFFFF, 0.05)))
                    .child(div().size(px(7.0)).rounded(px(3.5)).bg(c(RED)))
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
                    .child(format!("另有 {} 处 · 按 Q 逐个查看", n - 6)),
            );
        }
        ui::card()
            .child(ui::section_head("05", "3D 质控", None))
            .child(body.child(list))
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
            .text_size(px(12.0))
            .child(div().size(px(8.0)).rounded(px(1.5)).bg(c(CONFLICT)))
            .child(if groups.is_empty() {
                "无冲突".to_string()
            } else {
                format!("冲突 {} 处 · {} 体素", groups.len(), v.conflict_count())
            })
            .child(div().flex_1())
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(c(TEXT_3))
                    .child(match &focus {
                        Some(g) if g.mine_won => "我的生效".to_string(),
                        Some(_) => "对方生效".to_string(),
                        None => String::new(),
                    }),
            );
        let mut panel = div().mt(px(6.0)).flex().flex_col().gap(px(6.0)).child(head);
        if groups.is_empty() {
            return panel;
        }
        let scope = if focus.is_some() { "" } else { "全部" };
        let button = |id: &'static str, label: String, key: &'static str| {
            ui::raised(id, 8.0)
                .flex_1()
                .h(px(30.0))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .text_size(px(12.0))
                .text_color(c(TEXT))
                .child(label)
                .child(div().text_size(px(10.0)).text_color(c(TEXT_3)).child(key))
        };
        panel = panel.child(
            div()
                .flex()
                .gap(px(6.0))
                .child(
                    button("c-next", "下一处".into(), "N").on_click(Self::act(cx, |v| {
                        v.next_conflict();
                    })),
                )
                .child(
                    button("c-mine", format!("{scope}保留我的"), "M").on_click(Self::act(
                        cx,
                        |v| {
                            v.resolve_conflicts(vb_app::Resolution::KeepMine);
                        },
                    )),
                )
                .child(
                    button("c-theirs", format!("{scope}接受对方"), "H").on_click(Self::act(
                        cx,
                        |v| {
                            v.resolve_conflicts(vb_app::Resolution::AcceptTheirs);
                        },
                    )),
                ),
        );
        panel
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let logo = div()
            .w(px(62.0))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .border_r_1()
            .border_color(ca(0xFFFFFF, 0.08))
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap(px(2.0))
                    .child(div().size(px(8.0)).rounded(px(1.5)).bg(c(AMBER)))
                    .children((0..3).map(|_| {
                        div()
                            .size(px(8.0))
                            .rounded(px(1.5))
                            .border_1()
                            .border_color(c(TEXT))
                    })),
            );
        let collab =
            self.session.as_ref().map(|s| {
                let pending = s.pending();
                let conflicts = self.viewer.conflict_groups().len();
                let for_me = self.viewer.notes_for_me();
                let (dot, text) = match (&s.link, pending) {
                    (vb_app::Link::Online, 0) => (GREEN, "协作中".to_string()),
                    (vb_app::Link::Online, n) => (AMBER, format!("同步中 {n}")),
                    (vb_app::Link::Connecting, _) => (AMBER, "连接中".to_string()),
                    (vb_app::Link::Offline(_), 0) => (RED, "离线".to_string()),
                    (vb_app::Link::Offline(_), n) => (RED, format!("离线 · {n} 待同步")),
                };
                let mut avatars = vec![(s.author(), "我".to_string())];
                avatars.extend(
                    self.viewer
                        .peers
                        .iter()
                        .map(|(a, p)| (*a, p.name.chars().take(2).collect::<String>())),
                );
                ui::well(16.0)
                    .h(px(32.0))
                    .pl(px(12.0))
                    .pr(px(5.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .text_color(c(TEXT_2))
                    .child(div().size(px(8.0)).rounded(px(4.0)).bg(c(dot)))
                    .child(text)
                    .when(for_me > 0, |d| {
                        d.child(
                            div()
                                .px(px(7.0))
                                .h(px(20.0))
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .rounded(px(10.0))
                                .bg(ca(AMBER, 0.18))
                                .border_1()
                                .border_color(ca(AMBER, 0.6))
                                .text_color(c(TEXT))
                                .child(format!("@我 {for_me}")),
                        )
                    })
                    .when(conflicts > 0, |d| {
                        d.child(
                            div()
                                .px(px(7.0))
                                .h(px(20.0))
                                .flex()
                                .items_center()
                                .rounded(px(10.0))
                                .bg(ca(CONFLICT, 0.22))
                                .border_1()
                                .border_color(ca(CONFLICT, 0.6))
                                .text_color(c(TEXT))
                                .child(format!("冲突 {} · N", conflicts)),
                        )
                    })
                    .child(div().flex().children(avatars.into_iter().enumerate().map(
                        |(i, (a, n))| {
                            let [r, g, b] = vb_app::peer_color(a);
                            div()
                                .size(px(22.0))
                                .rounded(px(11.0))
                                .ml(px(if i == 0 { 0.0 } else { -5.0 }))
                                .border_2()
                                .border_color(c(0x1F2226))
                                .bg(c(((r as u32) << 16) | ((g as u32) << 8) | b as u32))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(10.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(c(0x0F1113))
                                .child(n)
                        },
                    )))
            });
        let status = if self.unsaved() {
            let n = self
                .viewer
                .seg
                .undo_depth()
                .abs_diff(self.saved_at.0)
                .max(1);
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(12.0))
                .text_color(c(AMBER))
                .child(div().size(px(6.0)).rounded(px(1.0)).bg(c(AMBER)))
                .child(format!("{n} 处未保存修改"))
        } else {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(12.0))
                .text_color(c(GREEN))
                .child(ui::icon("check").size(px(12.0)).text_color(c(GREEN)))
                .child("已保存")
        };
        ui::glass(14.0)
            .h_full()
            .w_full()
            .flex()
            .items_center()
            .gap(px(14.0))
            .pr(px(10.0))
            .child(logo)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .overflow_hidden()
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::BOLD)
                            .child("VOXELBASE"),
                    )
                    .child(div().text_size(px(13.0)).text_color(c(TEXT_3)).child("/"))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.title.clone()),
                    )
                    .child(
                        ui::well(6.0)
                            .px(px(8.0))
                            .py(px(2.0))
                            .text_size(px(11.0))
                            .text_color(c(TEXT_2))
                            .child(self.geometry.clone()),
                    ),
            )
            .child(div().flex_1())
            .children(collab)
            .child(status)
            .child(
                ui::raised("undo", 9.0)
                    .h(px(32.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(ui::icon("undo").size(px(16.0)).text_color(c(TEXT)))
                    .child(div().text_size(px(11.0)).text_color(c(TEXT_3)).child("⌘Z"))
                    .on_click(Self::act(cx, |v| {
                        v.undo();
                    })),
            )
            .child(
                ui::raised("redo", 9.0)
                    .h(px(32.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .child(ui::icon("redo").size(px(16.0)).text_color(c(TEXT)))
                    .on_click(Self::act(cx, |v| {
                        v.redo();
                    })),
            )
            .child(
                ui::primary("save")
                    .child("保存")
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ca(0x16120A, 0.7))
                            .child("⌘S"),
                    )
                    .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| this.save(cx))),
            )
    }

    fn rail(&self, cx: &mut Context<Self>) -> Div {
        let e = &self.viewer.edit;
        let group = |t: &'static str| {
            div()
                .text_size(px(9.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c(TEXT_3))
                .mb(px(2.0))
                .child(t)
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
        let mut rail = ui::glass(14.0)
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.0))
            .py(px(12.0))
            .child(group("浏览"));
        for (i, (id, icon, key, tool)) in tools.into_iter().enumerate() {
            if i == 1 {
                rail = rail
                    .child(
                        div()
                            .w(px(34.0))
                            .h(px(1.0))
                            .my(px(6.0))
                            .bg(ca(0xFFFFFF, 0.08)),
                    )
                    .child(group("绘制"));
            }
            rail = rail.child(
                ui::tool(id, icon, key, e.tool == tool)
                    .on_click(Self::act(cx, move |v| v.edit.tool = tool)),
            );
        }
        let erasing = e.erase && matches!(e.tool, Tool::Paint(_));
        rail.child(
            ui::tool("t-erase", "erase", "E", erasing).on_click(Self::act(cx, |v| {
                v.edit.erase = !v.edit.erase;
                if !matches!(v.edit.tool, Tool::Paint(_)) {
                    v.edit.tool = Tool::Paint(BrushKind::Sphere);
                }
            })),
        )
    }

    fn inspector(&self, cx: &mut Context<Self>) -> Div {
        let v = &self.viewer;
        let e = &v.edit;
        let mono = |t: String| div().text_color(c(TEXT)).child(t);

        // 01 Cursor
        let w = v.cursor;
        let voxel = v.cursor_voxel();
        let mut readouts = ui::well(8.0)
            .mx(px(10.0))
            .mb(px(10.0))
            .p(px(10.0))
            .flex()
            .flex_col()
            .gap(px(7.0));
        readouts = readouts.child(ui::readout(
            "世界",
            mono(format!("{:.2}  {:.2}  {:.2} mm", w[0], w[1], w[2])),
        ));
        match voxel {
            Some(p) => {
                let label = v.labels().label(p);
                let (lname, lcol) = if label == 0 {
                    ("—".to_string(), 0x6E757D)
                } else {
                    let [r, g, b] = v.palette.get(label).0;
                    (
                        format!("{label} · {}", v.label_name(label)),
                        ((r as u32) << 16) | ((g as u32) << 8) | b as u32,
                    )
                };
                readouts = readouts
                    .child(ui::readout(
                        "体素",
                        mono(format!("{}  {}  {}", p[0], p[1], p[2])),
                    ))
                    .child(ui::readout(
                        "强度",
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{:.1}", v.image.value(p))),
                    ))
                    .child(ui::readout(
                        "标签",
                        if label == 0 {
                            mono("—".into())
                        } else {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(ui::swatch(lcol, false))
                                .child(lname)
                        },
                    ));
                let depth = match v.layer_field() {
                    Some(f) => match f.depth(p) {
                        Some(d) => {
                            format!("第 {} / {} 层 · {:.2}", f.layer(p), f.params().layers, d)
                        }
                        None => "不在皮层内".into(),
                    },
                    None => "开启分层后显示".into(),
                };
                readouts = readouts.child(ui::readout(
                    "深度",
                    div().text_color(c(TEXT_2)).child(depth),
                ));
            }
            None => {
                readouts = readouts.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(c(TEXT_3))
                        .child("十字线在体积外"),
                )
            }
        }
        let cursor = ui::card()
            .child(ui::section_head("01", "光标", None))
            .child(readouts);

        // 02 Tool
        let tool_name = match e.tool {
            Tool::Navigate => "导航",
            Tool::Paint(BrushKind::Sphere) => "球形画笔",
            Tool::Paint(BrushKind::Adaptive) => "自适应画笔",
            Tool::Paint(BrushKind::Geodesic) => "测地线画笔",
            Tool::Grow => "边界外推",
            Tool::Shrink => "边界内收",
            Tool::Fill => "填充",
            Tool::Lasso => "套索填充",
        };
        let tool_name = if e.erase && matches!(e.tool, Tool::Paint(_) | Tool::Fill | Tool::Lasso) {
            format!("{tool_name} · 擦除")
        } else {
            tool_name.to_string()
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
                    .child(
                        div()
                            .min_w(px(60.0))
                            .flex()
                            .justify_center()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(AMBER))
                            .child(value),
                    )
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
                    .text_size(px(12.0))
                    .text_color(c(AMBER))
                    .child(format!("当前标签 {}（不在标签表中，数字键 1–9）", e.label)),
            );
        }
        let tool_body = div()
            .px(px(12.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(ui::caption("半径  [ ]"))
                    .child(stepper(
                        "radius",
                        format!("{:.1} mm", e.radius_mm),
                        Box::new(Self::act(cx, |v| {
                            v.edit.radius_mm = (v.edit.radius_mm / 1.25).max(0.2)
                        })),
                        Box::new(Self::act(cx, |v| {
                            v.edit.radius_mm = (v.edit.radius_mm * 1.25).min(30.0)
                        })),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(ui::caption("作用范围  D"))
                    .child(
                        ui::segmented()
                            .child(
                                ui::segment("scope-2d", "2D 当前层", !e.three_d)
                                    .on_click(Self::act(cx, |v| v.edit.three_d = false)),
                            )
                            .child(
                                ui::segment("scope-3d", "3D 球体", e.three_d)
                                    .on_click(Self::act(cx, |v| v.edit.three_d = true)),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(ui::caption("目标标签"))
                    .child(label_rows),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .text_size(px(13.0))
                    .child(
                        ui::switch("keep", !e.overwrite)
                            .on_click(Self::act(cx, |v| v.edit.overwrite = !v.edit.overwrite)),
                    )
                    .child("保护其他标签")
                    .child(div().flex_1())
                    .child(div().text_size(px(11.0)).text_color(c(TEXT_3)).child("K")),
            )
            .child(self.intensity_window(cx))
            .child(self.label_actions(cx));
        let tool = ui::card()
            .child(ui::section_head("02", format!("工具 · {tool_name}"), None))
            .child(tool_body);

        // 03 Layers
        let lp = v.layer_params;
        let shown = v.layers_shown();
        let live: Option<AnyElement> = shown.then(|| {
            div()
                .px(px(7.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(ca(AMBER, 0.5))
                .bg(ca(AMBER, 0.12))
                .text_size(px(11.0))
                .text_color(c(AMBER))
                .child("实时")
                .into_any_element()
        });
        let ramp = (0..lp.layers).map(|i| {
            let k = (i as usize * (LAYER_RAMP.len() - 1)) / (lp.layers as usize - 1).max(1);
            div().flex_1().h_full().bg(c(LAYER_RAMP[k]))
        });
        let layers_body = div()
            .px(px(12.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .text_size(px(13.0))
                    .child(
                        ui::switch("layers", shown).on_click(Self::act(cx, |v| v.toggle_layers())),
                    )
                    .child("显示分层")
                    .child(div().flex_1())
                    .child(div().text_size(px(11.0)).text_color(c(TEXT_3)).child("Y")),
            )
            .child(
                ui::segmented()
                    .child(
                        ui::segment("ev", "等体积", lp.method == Method::Equivolume).on_click(
                            Self::act(cx, |v| {
                                let mut p = v.layer_params;
                                p.method = Method::Equivolume;
                                v.set_layer_params(p);
                            }),
                        ),
                    )
                    .child(
                        ui::segment("ed", "等距", lp.method == Method::Equidistant).on_click(
                            Self::act(cx, |v| {
                                let mut p = v.layer_params;
                                p.method = Method::Equidistant;
                                v.set_layer_params(p);
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(ui::caption("层数  , ."))
                    .child(stepper(
                        "count",
                        lp.layers.to_string(),
                        Box::new(Self::act(cx, |v| {
                            let mut p = v.layer_params;
                            p.layers = p.layers.saturating_sub(1).max(2);
                            v.set_layer_params(p);
                        })),
                        Box::new(Self::act(cx, |v| {
                            let mut p = v.layer_params;
                            p.layers = (p.layers + 1).min(20);
                            v.set_layer_params(p);
                        })),
                    )),
            )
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
                            .child("WM 侧 · 第 1 层")
                            .child("CSF 侧"),
                    ),
            );
        let layers = ui::card()
            .child(ui::section_head("03", "皮层分层", live))
            .child(layers_body);

        // 04 Collaboration
        let collab_body = match &self.session {
            None => div()
                .px(px(14.0))
                .pb(px(12.0))
                .text_size(px(12.0))
                .text_color(c(TEXT_3))
                .child("未连接 · 启动时加 --join ws://服务器:7878/"),
            Some(s) => {
                let mut list = div()
                    .px(px(12.0))
                    .pb(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .text_size(px(13.0));
                let me = vb_app::peer_color(s.author());
                list = list.child(
                    div()
                        .h(px(30.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(ui::swatch(
                            ((me[0] as u32) << 16) | ((me[1] as u32) << 8) | me[2] as u32,
                            true,
                        ))
                        .child("我")
                        .child(div().flex_1())
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(c(TEXT_3))
                                .child(format!("#{}", s.author())),
                        ),
                );
                for (a, p) in &v.peers {
                    let col = vb_app::peer_color(*a);
                    let same = p.cursor.is_some_and(|q| (q[2] - v.cursor[2]).abs() < 0.5);
                    list = list.child(
                        div()
                            .h(px(30.0))
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(ui::swatch(
                                ((col[0] as u32) << 16) | ((col[1] as u32) << 8) | col[2] as u32,
                                false,
                            ))
                            .child(p.name.clone())
                            .child(div().flex_1())
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(c(if same { TEXT_2 } else { TEXT_3 }))
                                    .child(if same {
                                        "同层".to_string()
                                    } else {
                                        format!("#{a}")
                                    }),
                            ),
                    );
                }
                if let vb_app::Link::Offline(why) = &s.link {
                    list = list.child(
                        div()
                            .text_size(px(12.0))
                            .text_color(c(RED))
                            .child(format!("离线：{why} · 编辑已保存在本地，重连后自动同步")),
                    );
                }
                if let Some(e) = &s.error {
                    list = list.child(
                        div()
                            .text_size(px(12.0))
                            .text_color(c(RED))
                            .child(format!("服务器：{e}")),
                    );
                }
                list.child(self.conflict_panel(cx))
            }
        };
        let n_people = self
            .session
            .as_ref()
            .map_or(0, |_| self.viewer.peers.len() + 1);
        let collab = ui::card()
            .child(ui::section_head(
                "04",
                "协作",
                Some(
                    div()
                        .text_size(px(11.0))
                        .text_color(c(TEXT_2))
                        .child(format!("{n_people} 人"))
                        .into_any_element(),
                ),
            ))
            .child(collab_body);

        ui::glass(14.0).size_full().pt(px(10.0)).child(
            div()
                .id("inspector-scroll")
                .size_full()
                .overflow_y_scroll()
                .px(px(10.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(cursor)
                .child(tool)
                .child(layers)
                .child(self.qc_card(cx))
                .child(self.notes_card(cx))
                .child(collab),
        )
    }

    fn footer(&self) -> Div {
        let e = &self.viewer.edit;
        let sep = || div().w(px(1.0)).h(px(12.0)).bg(ca(0xFFFFFF, 0.10));
        let key = |k: &'static str| {
            div()
                .text_color(c(TEXT))
                .font_weight(FontWeight::MEDIUM)
                .child(k)
        };
        let stream = if self.streaming > 0 {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(div().size(px(6.0)).rounded(px(3.0)).bg(c(BLUE)))
                .child(format!("流式加载 {} brick", self.streaming))
        } else {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(div().size(px(6.0)).rounded(px(3.0)).bg(c(GREEN)))
                .child("影像已就绪")
        };
        let left = if e.tool == Tool::Navigate {
            "定位"
        } else {
            "绘制"
        };
        ui::glass(11.0)
            .size_full()
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(16.0))
            .text_size(px(11.0))
            .text_color(c(TEXT_2))
            .child(stream)
            .child(sep())
            .child(match self.backend.slots() {
                Some(n) => format!("GPU · {n} 槽"),
                None => "CPU 渲染".to_string(),
            })
            .child(sep())
            .child(format!(
                "撤销 {} · 重做 {}",
                self.viewer.seg.undo_depth(),
                self.viewer.seg.redo_depth()
            ))
            .children(self.viewer.notice.clone().map(|n| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(sep())
                    .child(div().size(px(6.0)).rounded(px(3.0)).bg(c(AMBER)))
                    .child(div().text_color(c(TEXT)).child(n))
            }))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .gap(px(5.0))
                    .child(key("⇧左键"))
                    .child("直线  ·")
                    .child(key("⌥左键"))
                    .child("取色  ·")
                    .child(key("左键"))
                    .child(format!("{left}  ·"))
                    .child(key("右键"))
                    .child("定位  ·")
                    .child(key("滚轮"))
                    .child("换层  ·")
                    .child(key("⌘滚轮"))
                    .child("缩放"),
            )
    }

    /// The four viewport frames: title strip + image (the 4th is the
    /// reserved 3D cell).
    fn frames(&self, layout: &Layout) -> Vec<AnyElement> {
        let s = self.scale as f32;
        let lp = |v: u32| px(v as f32 / s);
        let mut out = Vec::new();
        for (i, f) in layout.frames.iter().enumerate() {
            let plane = [
                Some(Plane::Axial),
                Some(Plane::Coronal),
                Some(Plane::Sagittal),
                None,
            ][i];
            let active = plane == Some(self.viewer.active_plane);
            let (zh, en, axis) = match plane {
                Some(Plane::Axial) => ("轴位", "AXIAL", Some(("z", 2))),
                Some(Plane::Coronal) => ("冠状", "CORONAL", Some(("y", 1))),
                Some(Plane::Sagittal) => ("矢状", "SAGITTAL", Some(("x", 0))),
                None => ("表面 QC", "3D", None),
            };
            let pos = match axis {
                Some((n, a)) => format!("{n} {:.2} mm", self.viewer.cursor[a]),
                None if self.viewer.surface.shown => {
                    let t = self.viewer.surface.triangle_count();
                    let which = match self.viewer.surface.label_set() {
                        vb_app::LabelSet::NonZero => "全部标签".to_string(),
                        vb_app::LabelSet::Only(v) if v.len() == 1 => self.viewer.label_name(v[0]),
                        vb_app::LabelSet::Only(v) => format!("标签 {v:?}"),
                    };
                    let t = if t >= 10_000 {
                        format!("{}k", t / 1000)
                    } else {
                        t.to_string()
                    };
                    let detail = if self.viewer.surface.full_detail() {
                        "全分辨率"
                    } else {
                        "半分辨率"
                    };
                    if self.viewer.surface.building() {
                        format!("{which} · 正在重建网格…")
                    } else {
                        format!("{which} · {detail} {t} 面 · X/W 切换 · R 复位")
                    }
                }
                None => String::new(),
            };
            let head = div()
                .h(px(29.0))
                .px(px(12.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(11.0))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(if active { c(AMBER) } else { c(TEXT) })
                        .child(zh),
                )
                .child(div().text_color(c(TEXT_3)).child(en))
                .children(plane.filter(|p| self.viewer.is_oblique(*p)).map(|p| {
                    div()
                        .px(px(6.0))
                        .rounded(px(5.0))
                        .border_1()
                        .border_color(ca(AMBER, 0.5))
                        .bg(ca(AMBER, 0.12))
                        .text_color(c(AMBER))
                        .child(format!(
                            "斜切 {:.0}° · \\ 复位",
                            self.viewer.tilt_degrees(p)
                        ))
                }))
                .child(div().flex_1())
                .child(div().text_color(c(TEXT_2)).child(pos))
                .children(active.then(|| {
                    div()
                        .text_color(c(TEXT_3))
                        .child(format!("{:.2}×", self.viewer.zoom))
                }));
            let mut frame = div()
                .absolute()
                .left(lp(f.x))
                .top(lp(f.y))
                .w(lp(f.w))
                .h(lp(f.h))
                .rounded(px(12.0))
                .border_1()
                .bg(c(0x232629))
                .child(ui::highlight(12.0))
                .child(head);
            frame = if active {
                frame
                    .border_color(ca(AMBER, 0.75))
                    .shadow(vec![gpui::BoxShadow {
                        color: gpui::Hsla::from(ca(AMBER, 0.12)),
                        offset: gpui::point(px(0.0), px(0.0)),
                        blur_radius: px(0.0),
                        spread_radius: px(4.0),
                    }])
            } else {
                frame.border_color(ca(0xFFFFFF, 0.10))
            };
            if plane.is_none() && !self.viewer.surface.shown {
                frame = frame.child(
                    div()
                        .absolute()
                        .left(px(1.0))
                        .right(px(1.0))
                        .bottom(px(1.0))
                        .top(px(30.0))
                        .rounded_b(px(11.0))
                        .bg(c(0x0C0D0F))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(c(TEXT_2))
                                .child("3D 表面已关闭"),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(c(TEXT_3))
                                .child("按 S 打开 · 增量 Surface Nets"),
                        ),
                );
            }
            out.push(frame.into_any_element());
        }
        if let Some((r, image)) = &self.surface {
            out.push(
                img(image.clone())
                    .absolute()
                    .left(lp(r.x))
                    .top(lp(r.y))
                    .w(lp(r.w))
                    .h(lp(r.h))
                    .rounded_b(px(11.0))
                    .into_any_element(),
            );
        }
        for (_, r, image) in &self.panes {
            out.push(
                img(image.clone())
                    .absolute()
                    .left(lp(r.x))
                    .top(lp(r.y))
                    .w(lp(r.w))
                    .h(lp(r.h))
                    .rounded_b(px(11.0))
                    .into_any_element(),
            );
        }
        out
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
        let scale = window.scale_factor() as f64;
        let vp = window.viewport_size();
        let w = (f32::from(vp.width) as f64 * scale).round().max(1.0) as u32;
        let h = (f32::from(vp.height) as f64 * scale).round().max(1.0) as u32;
        if self.dirty || self.panes.is_empty() || (w, h) != self.frame_size || scale != self.scale {
            self.frame_size = (w, h);
            self.scale = scale;
            self.backend.sync_labels(&mut self.viewer);
            let layout = self.layout();
            let (panes, missing) = self.backend.panes(&self.viewer, &layout, None);
            self.streaming = missing;
            if missing > 0 && !self.refresh_scheduled {
                // Bricks are still streaming in: redraw shortly.
                self.refresh_scheduled = true;
                cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(30))
                        .await;
                    let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                        this.refresh_scheduled = false;
                        this.changed(cx);
                    });
                })
                .detach();
            }
            for (_, _, old) in self.panes.drain(..) {
                window.drop_image(old).ok();
            }
            self.panes = panes
                .into_iter()
                .map(|(p, r, i)| (p, r, to_render_image(i)))
                .collect();
            // 3D surface: re-mesh what was edited, render (cached when unchanged).
            self.viewer.update_surface();
            if (self.viewer.surface.building() || self.viewer.thickness_building())
                && !self.refresh_scheduled
            {
                // Poll the background mesh build.
                self.refresh_scheduled = true;
                cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                        this.refresh_scheduled = false;
                        this.changed(cx);
                    });
                })
                .detach();
            }
            if let Some((_, old)) = self.surface.take() {
                window.drop_image(old).ok();
            }
            self.surface = self
                .viewer
                .surface_image(layout.surface)
                .map(|i| (layout.surface, to_render_image(i)));
            self.dirty = false;
        }
        let layout = self.layout();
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
            let right = (vb_app::chrome::MARGIN
                + vb_app::chrome::INSPECTOR_W
                + 2.0 * vb_app::chrome::GAP) as f32;
            let bottom = (vb_app::chrome::MARGIN
                + vb_app::chrome::FOOTER_H
                + 2.0 * vb_app::chrome::GAP) as f32;
            div()
                .absolute()
                .right(px(right))
                .bottom(px(bottom))
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .px(px(14.0))
                        .py(px(11.0))
                        .rounded(px(12.0))
                        .bg(ca(0xEEF0F3, 0.92))
                        .border_1()
                        .border_color(ca(0xFFFFFF, 0.7))
                        .shadow(vec![gpui::BoxShadow {
                            color: gpui::hsla(0.0, 0.0, 0.0, 0.55),
                            offset: gpui::point(px(0.0), px(16.0)),
                            blur_radius: px(40.0),
                            spread_radius: px(0.0),
                        }])
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(0x0F1113))
                        .child(
                            ui::icon(if *ok { "check" } else { "warn" })
                                .size(px(14.0))
                                .text_color(c(if *ok { 0x0F1113 } else { 0xC2410C })),
                        )
                        .child(text.clone()),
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
            .bg(c(BG))
            .text_color(c(TEXT))
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    let (x, y) = Self::device_pos(window, e.position);
                    let mods = vb_app::Mods {
                        shift: e.modifiers.shift,
                        alt: e.modifiers.alt,
                    };
                    if this
                        .viewer
                        .pointer_down_with(&this.layout(), x, y, Button::Primary, mods)
                    {
                        this.changed(cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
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
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    // Also ends 3D drags and picks, which commit nothing.
                    this.viewer.pointer_up();
                    this.changed(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    // Also ends 3D drags and picks, which commit nothing.
                    this.viewer.pointer_up();
                    this.changed(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    let p = (
                        f32::from(e.position.x) as f64,
                        f32::from(e.position.y) as f64,
                    );
                    this.open_menu(p, window, cx);
                }),
            )
            .on_key_up(cx.listener(|this, e: &KeyUpEvent, _, cx| {
                // Hold space, point at a slot, release: pick it.
                if e.keystroke.key == "space"
                    && this.menu_opened.elapsed() > Duration::from_millis(300)
                    && let Some(m) = &this.menu
                    && let vb_app::quick::Hit::Slot(i) = m.hover
                    && m.editing.is_none()
                {
                    this.run_quick(this.quick.slots[i], cx);
                    this.menu = None;
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
                this.pointer = (
                    f32::from(e.position.x) as f64,
                    f32::from(e.position.y) as f64,
                );
                let (x, y) = Self::device_pos(window, e.position);
                let held = match e.pressed_button {
                    Some(MouseButton::Left) => Some(Button::Primary),
                    Some(MouseButton::Right) => Some(Button::Secondary),
                    _ => None,
                };
                if this.viewer.pointer_move(&this.layout(), x, y, held) {
                    this.changed(cx);
                }
            }))
            .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, window, cx| {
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
                if e.modifiers.control || e.modifiers.platform {
                    this.viewer.zoom_by(1.1f64.powi(steps));
                    this.changed(cx);
                    return;
                }
                let (x, y) = Self::device_pos(window, e.position);
                if this.viewer.scroll(&this.layout(), x, y, steps) {
                    this.changed(cx);
                }
            }))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _window, cx| {
                if this.key(e, cx) {
                    this.changed(cx);
                }
            }))
            // Panels first: their drop shadows must never fall on images.
            .child(place(layout.header).child(self.header(cx)))
            .child(place(layout.rail).child(self.rail(cx)))
            .child(place(layout.inspector).child(self.inspector(cx)))
            .child(place(layout.footer).child(self.footer()))
            .children(self.frames(&layout))
            .children(toast)
            .children(self.quick_overlay(window, cx))
            .children(self.text_input(cx))
    }
}

impl VoxelBase {
    /// The text being typed (a note or a label name), if any.
    fn typing(&mut self) -> Option<&mut String> {
        match (&mut self.composing, &mut self.renaming) {
            (Some(t), _) => Some(t),
            (None, Some((_, t))) => Some(t),
            _ => None,
        }
    }

    /// While typing, an invisible element registers the window's text
    /// input: keyboard characters and IME commits arrive through it.
    fn text_input(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.composing.is_none() && self.renaming.is_none() {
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
        let n = utf16_len(self.typing()?);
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
            .composing
            .as_ref()
            .or(self.renaming.as_ref().map(|(_, t)| t))?;
        (!self.preedit.is_empty()).then(|| {
            let n = utf16_len(base);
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
        if let Some(t) = self.typing() {
            t.push_str(&clean);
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

fn main() -> ExitCode {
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
    let (source, mut viewer) = match load(&args) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    // Never waits for the network: the session connects in the background.
    // Label names and colours: given, or the table saved next to the labels.
    let table = args.label_table.clone().or_else(|| {
        args.labels
            .as_ref()
            .map(|l| vb_app::label_table_path(l))
            .filter(|p| p.exists())
    });
    if let Some(t) = table {
        match viewer.load_initial_label_table(&t) {
            Ok(n) => eprintln!("label table: {} ({n} labels)", t.display()),
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    let session = match &args.join {
        Some(url) => {
            let opts = vb_app::SessionOptions {
                url: url.clone(),
                name: args.name.clone(),
                author: args.author,
                journal_dir: args
                    .journal
                    .clone()
                    .or_else(|| args.cache.as_ref().map(|c| c.join("sessions"))),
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
    let mut backend = Backend::new(source, &viewer, args.cpu);

    if let Some(out) = &args.screenshot {
        // Slice views only, on the window background, at scale 1.
        let (w, h) = args.size;
        let layout = Layout::new(w, h);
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

    let title = args.image.as_ref().and_then(|p| p.file_name()).map_or_else(
        || "合成 MP2RAGE 体模".to_string(),
        |n| n.to_string_lossy().to_string(),
    );
    let sp = viewer.image.spacing();
    let d = viewer.image.dims().0;
    let geometry = format!(
        "{:.2} mm · {}×{}×{}",
        sp.iter().cloned().fold(f64::INFINITY, f64::min),
        d[0],
        d[1],
        d[2]
    );
    let (w, h) = args.size;
    let save_path = save_path(&args);
    Application::new()
        .with_assets(ui::Icons)
        .run(move |cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(w as f32), px(h as f32)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("VoxelBase".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |window, cx| {
                    cx.new(|cx| {
                        let focus = cx.focus_handle();
                        window.focus(&focus);
                        if session.is_some() {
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
                        VoxelBase {
                            saved_at: (viewer.seg.undo_depth(), viewer.seg.redo_depth()),
                            viewer,
                            backend,
                            panes: Vec::new(),
                            surface: None,
                            frame_size: (0, 0),
                            scale: 1.0,
                            dirty: true,
                            focus,
                            scroll_accum: 0.0,
                            save_path,
                            title,
                            geometry,
                            toast: None,
                            renaming: None,
                            composing: None,
                            preedit: String::new(),
                            show_resolved: false,
                            quick: vb_app::quick::QuickMenu::load(
                                &vb_app::quick::QuickMenu::default_path(),
                            ),
                            quick_path: vb_app::quick::QuickMenu::default_path(),
                            menu: None,
                            menu_opened: std::time::Instant::now(),
                            pointer: (0.0, 0.0),
                            toast_serial: 0,
                            streaming: 0,
                            refresh_scheduled: false,
                            session,
                        }
                    })
                },
            )
            .expect("open window");
            cx.activate(true);
        });
    ExitCode::SUCCESS
}

//! VoxelBase GPUI shell.
//!
//! Pixels come from `vb-render` (GPU if available, CPU otherwise) via
//! `Viewer::compose`; this file only displays the frame and maps input.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, Application, Bounds, Context, FocusHandle, Focusable, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, RenderImage, ScrollDelta, ScrollWheelEvent,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, img, prelude::*, px, rgb, size,
};

use vb_app::{Button, Layout, Session, Viewer};
use vb_core::BrickSource;
use vb_layers::Method;
use vb_render::{Colormap, DEFAULT_POOL_BYTES, GpuContext, Image, SliceRenderer, View, render_cpu};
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
      --save FILE        where ctrl+s writes the labels
                         (default: <labels>_edited.nii.gz or labels_edited.nii.gz)
  -h, --help

view:  left click/drag = crosshair (navigate tool), right click/drag = crosshair,
       wheel = slice, ctrl+wheel or +/- = zoom, 0 = reset view,
       l = toggle labels, c = cycle colormap
edit:  t = cycle tool (navigate, brush, adaptive, geodesic, grow, shrink),
       1-9 = label, e = erase, [ / ] = brush size, d = 2D/3D,
       k = keep other labels, esc = cancel stroke,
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
    /// The renderer and the viewer's display generation its labels reflect.
    Gpu(Box<SliceRenderer>, u64),
    Cpu,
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
                Backend::Gpu(Box::new(r), viewer.display_generation)
            }
            Err(e) => {
                eprintln!("renderer: CPU ({e})");
                Backend::Cpu
            }
        }
    }

    /// Render a frame. With `wait`, block until all bricks are resident.
    /// Returns the frame and how many bricks are still streaming in.
    fn frame(&mut self, viewer: &Viewer, w: u32, h: u32, wait: Option<Duration>) -> (Image, usize) {
        match self {
            Backend::Gpu(r, _) => {
                let res = r.prepare(&viewer.views(w, h), wait);
                let img = viewer.compose(w, h, |v: &View| {
                    r.render(v)
                        .unwrap_or_else(|_| render_cpu(&*viewer.image, Some(&*viewer.display()), v))
                });
                (img, res.missing)
            }
            Backend::Cpu => (viewer.compose_cpu(w, h), 0),
        }
    }

    /// Push label changes (edits, previews, undo) to the GPU.
    fn sync_labels(&mut self, viewer: &mut Viewer) {
        let dirty = viewer.take_label_updates();
        let Backend::Gpu(r, generation) = self else {
            return;
        };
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

struct VoxelBase {
    viewer: Viewer,
    backend: Backend,
    frame: Option<Arc<RenderImage>>,
    frame_size: (u32, u32),
    dirty: bool,
    focus: FocusHandle,
    scroll_accum: f32,
    save_path: PathBuf,
    /// Last save result, shown under the status.
    message: Option<String>,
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

impl VoxelBase {
    fn layout(&self) -> Layout {
        Layout::new(self.frame_size.0, self.frame_size.1)
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        // Send local edits and cursor moves right away.
        if let Some(s) = &mut self.session {
            s.pump(&mut self.viewer);
        }
        cx.notify();
    }

    fn device_pos(window: &Window, p: gpui::Point<gpui::Pixels>) -> (f64, f64) {
        let s = window.scale_factor() as f64;
        (f32::from(p.x) as f64 * s, f32::from(p.y) as f64 * s)
    }

    fn key(&mut self, e: &KeyDownEvent) -> bool {
        let m = &e.keystroke.modifiers;
        let cmd = m.control || m.platform;
        let v = &mut self.viewer;
        match (cmd, m.shift, e.keystroke.key.as_str()) {
            (true, false, "z") => return v.undo(),
            (true, true, "z") | (true, _, "y") => return v.redo(),
            (true, _, "s") => {
                self.message = Some(match v.save_labels(&self.save_path) {
                    Ok(()) => format!("saved {}", self.save_path.display()),
                    Err(err) => format!("save failed: {err}"),
                });
                return true;
            }
            (true, _, _) => return false,
            (_, _, "=" | "+") => v.zoom_by(1.25),
            (_, _, "-") => v.zoom_by(0.8),
            (_, _, "0") => v.reset_view(),
            (_, _, "l") => v.show_labels = !v.show_labels,
            (_, _, "c") => {
                v.colormap = match v.colormap {
                    Colormap::Gray => Colormap::Hot,
                    Colormap::Hot => Colormap::Gray,
                }
            }
            (_, _, "t" | "tab") => v.edit.tool = v.edit.tool.next(),
            (_, _, "e") => v.edit.erase = !v.edit.erase,
            (_, _, "d") => v.edit.three_d = !v.edit.three_d,
            (_, _, "k") => v.edit.overwrite = !v.edit.overwrite,
            (_, _, "[") => v.edit.radius_mm = (v.edit.radius_mm / 1.25).max(0.2),
            (_, _, "]") => v.edit.radius_mm = (v.edit.radius_mm * 1.25).min(30.0),
            (_, _, "escape") => return v.cancel_stroke(),
            (_, _, "y") => v.toggle_layers(),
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
}

impl Render for VoxelBase {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let scale = window.scale_factor();
        let vp = window.viewport_size();
        let w = (f32::from(vp.width) * scale).round().max(1.0) as u32;
        let h = (f32::from(vp.height) * scale).round().max(1.0) as u32;
        if self.dirty || self.frame.is_none() || (w, h) != self.frame_size {
            self.backend.sync_labels(&mut self.viewer);
            let (img, missing) = self.backend.frame(&self.viewer, w, h, None);
            self.streaming = missing;
            if missing > 0 && !self.refresh_scheduled {
                // Bricks are still streaming in: redraw shortly.
                self.refresh_scheduled = true;
                _cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(30))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.refresh_scheduled = false;
                        this.changed(cx);
                    });
                })
                .detach();
            }
            let frame = to_render_image(img);
            if let Some(old) = self.frame.replace(frame) {
                window.drop_image(old).ok();
            }
            self.frame_size = (w, h);
            self.dirty = false;
            log::debug!("rendered frame {w}x{h} (scale {scale})");
        }
        let info = self.layout().info;
        let lp = |v: u32| px(v as f32 / scale);

        div()
            .id("voxelbase")
            .size_full()
            .relative()
            .bg(rgb(0x18181c))
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                _cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    let (x, y) = Self::device_pos(window, e.position);
                    if this
                        .viewer
                        .pointer_down(&this.layout(), x, y, Button::Primary)
                    {
                        this.changed(cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                _cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    let (x, y) = Self::device_pos(window, e.position);
                    if this
                        .viewer
                        .pointer_down(&this.layout(), x, y, Button::Secondary)
                    {
                        this.changed(cx);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                _cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.viewer.pointer_up().is_some() {
                        this.changed(cx);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                _cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.viewer.pointer_up().is_some() {
                        this.changed(cx);
                    }
                }),
            )
            .on_mouse_move(_cx.listener(|this, e: &MouseMoveEvent, window, cx| {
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
            .on_scroll_wheel(_cx.listener(|this, e: &ScrollWheelEvent, window, cx| {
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
            .on_key_down(_cx.listener(|this, e: &KeyDownEvent, _window, cx| {
                if this.key(e) {
                    this.changed(cx);
                }
            }))
            .child(
                img(self.frame.clone().expect("frame rendered above"))
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(lp(self.frame_size.0))
                    .h(lp(self.frame_size.1)),
            )
            .child(
                div()
                    .absolute()
                    .left(lp(info.x) + px(16.0))
                    .top(lp(info.y) + px(16.0))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_sm()
                    .text_color(rgb(0xd8d8e0))
                    .child(div().text_color(rgb(0xffcc33)).child("VoxelBase"))
                    .children(
                        self.viewer
                            .status()
                            .lines()
                            .map(|l| div().child(l.to_string())),
                    )
                    .children(
                        self.message
                            .clone()
                            .map(|m| div().text_color(rgb(0x8fd18f)).child(m)),
                    )
                    .children(self.session.as_ref().map(|s| {
                        let (text, color) = match (&s.disconnected, &s.error) {
                            (Some(why), _) => (format!("offline: {why}"), 0xff8080),
                            (None, Some(e)) => {
                                (format!("online as #{} ({e})", s.author()), 0xffcc66)
                            }
                            (None, None) => (format!("online as #{}", s.author()), 0x8fd18f),
                        };
                        div().text_color(rgb(color)).child(text)
                    }))
                    .children((self.streaming > 0).then(|| {
                        div()
                            .text_color(rgb(0x88aaff))
                            .child(format!("streaming {} bricks", self.streaming))
                    })),
            )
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
    let (source, viewer) = match load(&args) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut viewer = viewer;
    let session = match &args.join {
        Some(url) => match Session::join(url, &args.name, &*source, &mut viewer) {
            Ok(s) => {
                eprintln!(
                    "joined {url} as #{} ({} peers)",
                    s.author(),
                    viewer.peers.len()
                );
                Some(s)
            }
            Err(e) => {
                eprintln!("error: could not join {url}: {e}");
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };
    let mut backend = Backend::new(source, &viewer, args.cpu);

    if let Some(out) = &args.screenshot {
        let (w, h) = args.size;
        let (img, missing) = backend.frame(&viewer, w, h, Some(Duration::from_secs(120)));
        if missing > 0 {
            eprintln!("warning: {missing} bricks did not load in time");
        }
        return match img.save_png(out) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        };
    }

    let (w, h) = args.size;
    let save_path = save_path(&args);
    Application::new().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(w as f32), px(h as f32)), cx);
        let window = cx
            .open_window(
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
                            viewer,
                            backend,
                            frame: None,
                            frame_size: (0, 0),
                            dirty: true,
                            focus,
                            scroll_accum: 0.0,
                            save_path,
                            message: None,
                            streaming: 0,
                            refresh_scheduled: false,
                            session,
                        }
                    })
                },
            )
            .expect("open window");
        let _ = window;
        cx.activate(true);
    });
    ExitCode::SUCCESS
}

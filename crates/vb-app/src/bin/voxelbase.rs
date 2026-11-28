//! VoxelBase GPUI shell.
//!
//! Pixels come from `vb-render` (GPU if available, CPU otherwise) via
//! `Viewer::compose`; this file only displays the frame and maps input.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use gpui::{
    App, Application, Bounds, Context, FocusHandle, Focusable, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, RenderImage, ScrollDelta, ScrollWheelEvent,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, img, prelude::*, px, rgb, size,
};

use vb_app::{Button, Layout, Viewer};
use vb_render::{Colormap, GpuContext, Image, SliceRenderer, View, render_cpu};

const USAGE: &str = "\
usage: voxelbase [IMAGE.nii[.gz]] [options]

With no IMAGE a synthetic MP2RAGE-like phantom is shown.

options:
  -l, --labels FILE      label / rim image on the same grid
      --cpu              force the CPU renderer
      --screenshot FILE  render the layout to a PNG without opening a window
      --size WxH         window / screenshot size in pixels (default 1200x900)
      --save FILE        where ctrl+s writes the labels
                         (default: <labels>_edited.nii.gz or labels_edited.nii.gz)
  -h, --help

view:  left click/drag = crosshair (navigate tool), right click/drag = crosshair,
       wheel = slice, ctrl+wheel or +/- = zoom, 0 = reset view,
       l = toggle labels, c = cycle colormap
edit:  t = cycle tool (navigate, brush, adaptive, geodesic, grow, shrink),
       1-9 = label, e = erase, [ / ] = brush size, d = 2D/3D,
       k = keep other labels, esc = cancel stroke,
       ctrl+z = undo, ctrl+shift+z / ctrl+y = redo, ctrl+s = save labels";

/// Trackpad scroll distance (logical px) per slice.
const SCROLL_PIXELS: f32 = 20.0;

struct Args {
    image: Option<PathBuf>,
    labels: Option<PathBuf>,
    cpu: bool,
    screenshot: Option<PathBuf>,
    save: Option<PathBuf>,
    size: (u32, u32),
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        image: None,
        labels: None,
        cpu: false,
        screenshot: None,
        save: None,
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

fn load(args: &Args) -> Result<(vb_core::Volume<f32>, Viewer), String> {
    let Some(path) = &args.image else {
        if args.labels.is_some() {
            return Err("--labels needs an IMAGE".into());
        }
        let (img, lab) = vb_core::synthetic::mp2rage_phantom();
        return Ok((img.clone(), Viewer::new(img, Some(lab))));
    };
    let image =
        vb_core::nifti::read_volume(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let labels = match &args.labels {
        Some(p) => {
            let l = vb_core::nifti::read_labels(p).map_err(|e| format!("{}: {e}", p.display()))?;
            if l.dims != image.dims {
                return Err(format!(
                    "labels {:?} do not match image {:?}",
                    l.dims.0, image.dims.0
                ));
            }
            Some(l)
        }
        None => None,
    };
    Ok((image.clone(), Viewer::new(image, labels)))
}

enum Backend {
    Gpu(Box<SliceRenderer>),
    Cpu,
}

impl Backend {
    fn new(image: &vb_core::Volume<f32>, viewer: &Viewer, force_cpu: bool) -> Self {
        if force_cpu {
            return Backend::Cpu;
        }
        match GpuContext::headless().and_then(|ctx| SliceRenderer::new(ctx, image)) {
            Ok(mut r) => {
                eprintln!(
                    "renderer: GPU {} ({:?})",
                    r.adapter_info().name,
                    r.adapter_info().backend
                );
                r.set_labels(Some(&viewer.labels()));
                Backend::Gpu(Box::new(r))
            }
            Err(e) => {
                eprintln!("renderer: CPU ({e})");
                Backend::Cpu
            }
        }
    }

    fn frame(&self, viewer: &Viewer, w: u32, h: u32) -> Image {
        match self {
            Backend::Gpu(r) => viewer.compose(w, h, |v: &View| {
                r.render(v)
                    .unwrap_or_else(|_| render_cpu(&*viewer.image, Some(&viewer.labels()), v))
            }),
            Backend::Cpu => viewer.compose_cpu(w, h),
        }
    }

    /// Push label changes (edits, previews, undo) to the GPU.
    fn sync_labels(&self, viewer: &mut Viewer) {
        let dirty = viewer.take_label_updates();
        if let Backend::Gpu(r) = self
            && !dirty.is_empty()
        {
            r.update_label_bricks(&viewer.labels(), dirty);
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
            let frame = to_render_image(self.backend.frame(&self.viewer, w, h));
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
                    ),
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
    let (volume, viewer) = match load(&args) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let backend = Backend::new(&volume, &viewer, args.cpu);
    drop(volume);

    if let Some(out) = &args.screenshot {
        let (w, h) = args.size;
        return match backend.frame(&viewer, w, h).save_png(out) {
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

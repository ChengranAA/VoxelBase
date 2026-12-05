//! Standalone native preview for evaluating dots away from the MRI workspace.

use super::clock::Instant;
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::io::{BufRead, BufReader};
use std::path::Path;

use gpui::{
    App, Bounds, Context, FocusHandle, MouseButton, Pixels, Point, Window,
    WindowBounds, WindowOptions, canvas, div, prelude::*, px, size,
};
use vb_app::dots::{DotField, Form, Ink, Shape};
use vb_app::dots3d::{Dot, DotCamera, DotField3d};
use vb_app::rhythm::TEMPO;

use super::ui;

const DOT: f32 = 5.0;
const PITCH: f32 = 12.0;
const PAPER: Ink = Ink::Paper(0.72);
const DEFAULT_VIEW: (f64, f64) = (0.8, 0.45);

#[derive(Clone, Copy)]
enum Motion {
    Wave,
    Assemble,
    Orbit,
}

struct Preview {
    focus: FocusHandle,
    three_d: bool,
    spread: f32,
    shape: Shape,
    scene: DotField3d,
    imported: Option<DotField3d>,
    camera: DotCamera,
    motion: Option<(Motion, Instant)>,
    reduced: bool,
    pointer: Option<Point<Pixels>>,
}

fn dot(position: [f64; 3]) -> Dot {
    Dot {
        position,
        ink: PAPER,
        form: Form::default(),
    }
}

fn scene(n: usize) -> DotField3d {
    let dots = match n {
        0 => (0..32)
            .flat_map(|i| {
                (0..12).map(move |j| {
                    let (u, v) = (i as f64 * TAU / 32.0, j as f64 * TAU / 12.0);
                    let r = 0.72 + 0.26 * v.cos();
                    dot([r * u.cos(), r * u.sin(), 0.26 * v.sin()])
                })
            })
            .collect(),
        1 => (0..360)
            .map(|i| {
                let z = 1.0 - 2.0 * (i as f64 + 0.5) / 360.0;
                let a = i as f64 * PI * (3.0 - 5.0f64.sqrt());
                let r = (1.0 - z * z).sqrt();
                dot([r * a.cos(), r * a.sin(), z])
            })
            .collect(),
        _ => (0..7)
            .flat_map(|i| {
                (0..7).flat_map(move |j| {
                    (0..7).map(move |k| dot([i, j, k].map(|v| (f64::from(v) - 3.0) * 0.19)))
                })
            })
            .collect(),
    };
    DotField3d {
        center: [0.0; 3],
        dots,
    }
}

fn import(path: &Path) -> Result<DotField3d, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut dots = Vec::new();
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for (i, line) in BufReader::new(file).lines().enumerate() {
        let line = line.map_err(|e| e.to_string())?;
        let contents = line.split('#').next().unwrap_or_default().replace(',', " ");
        let mut values = contents.split_whitespace();
        if contents.trim().is_empty() {
            continue;
        }
        let invalid = || format!("XYZ line {} must contain three finite numbers", i + 1);
        let mut position = [0.0_f64; 3];
        for (axis, value) in position.iter_mut().enumerate() {
            *value = values
                .next()
                .and_then(|s| s.parse().ok())
                .filter(|v: &f64| v.is_finite())
                .ok_or_else(invalid)?;
            low[axis] = low[axis].min(*value);
            high[axis] = high[axis].max(*value);
        }
        if values.next().is_some() {
            return Err(invalid());
        }
        if dots.len() == 20_000 {
            return Err("XYZ preview supports at most 20,000 points".into());
        }
        dots.push(dot(position));
    }
    if dots.is_empty() {
        return Err("XYZ file has no points".into());
    }
    // Scale before subtraction so even coordinates near f64 limits fit.
    let magnitude = low
        .iter()
        .chain(&high)
        .map(|n| n.abs())
        .fold(0.0, f64::max)
        .max(f64::MIN_POSITIVE);
    let center =
        std::array::from_fn::<_, 3, _>(|i| (low[i] / magnitude + high[i] / magnitude) * 0.5);
    let mut radius: f64 = 0.0;
    for dot in &mut dots {
        let mut square = 0.0;
        for (coordinate, center) in dot.position.iter_mut().zip(center) {
            *coordinate = *coordinate / magnitude - center;
            square += *coordinate * *coordinate;
        }
        radius = radius.max(square.sqrt());
    }
    if radius > 0.0 {
        for dot in &mut dots {
            dot.position = dot.position.map(|n| n / radius);
        }
    }
    Ok(DotField3d {
        center: [0.0; 3],
        dots,
    })
}

fn spread_field(shape: Shape) -> DotField {
    DotField::from_fn(15, 7, |col, row| {
        if (col + row) % 3 == 0 {
            Ink::Paper(0.35)
        } else {
            PAPER
        }
    })
    .with_shape(shape)
}

impl Preview {
    fn key(&mut self, key: &str) {
        self.motion = None;
        match key {
            "tab" => self.three_d = !self.three_d,
            "left" if !self.three_d => self.spread = (self.spread - 0.5).max(0.0),
            "right" if !self.three_d => self.spread = (self.spread + 0.5).min(5.0),
            "1" | "2" | "3" if !self.three_d => {
                self.shape = match key {
                    "1" => Shape::Circle,
                    "2" => Shape::Square,
                    _ => Shape::Ring,
                };
            }
            "1" | "2" | "3" => {
                self.imported = None;
                self.scene = scene(match key {
                    "1" => 0,
                    "2" => 1,
                    _ => 2,
                });
            }
            "f" if self.three_d => (self.camera.yaw, self.camera.pitch) = (0.0, 0.0),
            "t" if self.three_d => (self.camera.yaw, self.camera.pitch) = (0.0, FRAC_PI_2),
            "i" if self.three_d => (self.camera.yaw, self.camera.pitch) = DEFAULT_VIEW,
            "p" if self.three_d => self.camera.perspective = !self.camera.perspective,
            "w" | "a" | "o" if self.three_d && !self.reduced => {
                let motion = match key {
                    "w" => Motion::Wave,
                    "a" => Motion::Assemble,
                    _ => Motion::Orbit,
                };
                self.motion = Some((motion, Instant::now()));
            }
            _ => {}
        }
    }

    fn frame(&mut self) -> (DotField3d, DotCamera, bool) {
        let source = self.imported.as_ref().unwrap_or(&self.scene);
        let mut field = DotField3d {
            center: source.center,
            dots: source.dots.clone(),
        };
        let mut camera = self.camera;
        if let Some((motion, start)) = self.motion {
            let beats = match motion {
                Motion::Wave | Motion::Assemble => 2.0,
                Motion::Orbit => 8.0,
            };
            let phase = TEMPO.beats(start.elapsed().as_secs_f64()) / beats;
            if phase >= 1.0 {
                self.motion = None;
            } else {
                match motion {
                    Motion::Orbit => camera.yaw += TAU * phase,
                    Motion::Assemble => {
                        let scale = 1.0 - (1.0 - phase).powi(3);
                        for dot in &mut field.dots {
                            for (axis, center) in dot.position.iter_mut().zip(field.center) {
                                *axis = center + (*axis - center) * scale;
                            }
                        }
                    }
                    Motion::Wave => {
                        for dot in &mut field.dots {
                            let z = (dot.position[2] - field.center[2] + 1.0) * 0.5;
                            let crest = (1.0 - (z - (phase * 1.5 - 0.25)).abs() * 4.0).max(0.0);
                            dot.ink = Ink::Paper(0.72 + 0.28 * crest as f32);
                        }
                    }
                }
            }
        }
        (field, camera, self.motion.is_some())
    }
}

impl Render for Preview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let controls = if self.three_d {
            "TAB  2D  ·  1/2/3  SCENE  ·  DRAG  ORBIT  ·  F/T/I  VIEW  ·  P  PROJECTION  ·  W/A/O  MOTION"
        } else {
            "TAB  3D  ·  ←/→  SPREAD  ·  1/2/3  CIRCLE / SQUARE / RING"
        };
        let caption = if self.three_d {
            if self.camera.perspective {
                "3D  /  PERSPECTIVE".to_owned()
            } else {
                "3D  /  ORTHOGRAPHIC".to_owned()
            }
        } else {
            format!("2D  /  SPREAD {:.1} PX", self.spread)
        };
        let content = if self.three_d {
            let (field, camera, animate) = self.frame();
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    for p in
                        camera.project(&field, bounds.size.width.into(), bounds.size.height.into())
                    {
                        let [x, y] = p.position;
                        ui::paint_dot(
                            window,
                            bounds.origin,
                            (x + p.form.dx, y + p.form.dy),
                            (3.5 * p.scale * p.form.size).clamp(0.0, 20.0),
                            p.form,
                            ui::ink(p.ink),
                        );
                    }
                    if animate {
                        window.request_animation_frame();
                    }
                },
            )
            .size_full()
            .into_any_element()
        } else {
            let sharp = spread_field(self.shape);
            let soft = sharp.clone().shaped(|_, _, _, form| Form {
                spread: self.spread,
                ..form
            });
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_6()
                .child(ui::mono("SHARP REFERENCE", 11.0).text_color(ui::c(ui::TEXT_3)))
                .child(ui::field(sharp).dot(DOT).pitch(PITCH))
                .child(ui::mono("SPREAD", 11.0).text_color(ui::c(ui::TEXT_3)))
                .child(ui::field(soft).dot(DOT).pitch(PITCH))
                .into_any_element()
        };
        div()
            .size_full()
            .bg(ui::c(ui::INK))
            .text_color(ui::c(ui::TEXT))
            .p_4()
            .gap_3()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                this.key(&event.keystroke.key);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(ui::mono(caption, 14.0))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                            this.motion = None;
                            this.pointer = this.three_d.then_some(event.position);
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                        if event.pressed_button != Some(MouseButton::Left) {
                            this.pointer = None;
                        }
                        if let Some(previous) = this.pointer {
                            let offset = event.position - previous;
                            this.camera.orbit(
                                f64::from(f32::from(offset.x)),
                                f64::from(f32::from(offset.y)),
                            );
                            cx.notify();
                            this.pointer = Some(event.position);
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.pointer = None),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.pointer = None),
                    )
                    .child(content),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(ui::c(ui::TEXT_3))
                    .child(controls),
            )
    }
}

pub(super) fn run(dimensions: (u32, u32), xyz: Option<&Path>) -> Result<(), String> {
    let imported = xyz.map(import).transpose()?;
    let (w, h) = dimensions;
    let result = std::rc::Rc::new(std::cell::RefCell::new(None));
    let launch_result = result.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        let _ = cx.text_system().add_fonts(ui::fonts());
        let bounds = Bounds::centered(None, size(px(w as f32), px(h as f32)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("VoxelBase · Dot Preview".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| {
                    let focus = cx.focus_handle();
                    window.focus(&focus, cx);
                    Preview {
                        focus,
                        three_d: imported.is_some(),
                        spread: 2.0,
                        shape: Shape::Circle,
                        scene: scene(0),
                        imported,
                        camera: DotCamera {
                            yaw: DEFAULT_VIEW.0,
                            pitch: DEFAULT_VIEW.1,
                            radius: 1.18,
                            perspective: false,
                        },
                        motion: None,
                        reduced: super::motion::Motion::new().reduced,
                        pointer: None,
                    }
                })
            },
        );
        match opened {
            Ok(_) => cx.activate(true),
            Err(e) => {
                *launch_result.borrow_mut() = Some(format!("could not open dot preview: {e}"));
                cx.quit();
            }
        }
    });
    result.borrow_mut().take().map_or(Ok(()), Err)
}

/// An offscreen comparison of the component, like the main viewer's slice
/// screenshot. GPUI paints the same samples on screen with its own AA.
pub(super) fn screenshot(
    (w, h): (u32, u32),
    xyz: Option<&Path>,
    path: &Path,
) -> Result<(), String> {
    if w < 600 || h < 420 || w > 4096 || h > 4096 {
        return Err("dot screenshots need a size between 600x420 and 4096x4096".into());
    }
    let mut image = vb_render::Image {
        width: w,
        height: h,
        rgba: [4, 4, 4, 255].repeat((w * h) as usize),
    };
    let column = w as f32 / 3.0;
    let row = h as f32 / 4.0;
    let label = |image: &mut vb_render::Image, text: &str, x, y| {
        let field = DotField::text(text);
        let [cx, _] = field.center();
        for (k, &ink) in field.ink.iter().enumerate() {
            if ink.visible() {
                let at = (
                    x + (k % field.cols) as f32 * 2.0 - cx * 2.0,
                    y + (k / field.cols) as f32 * 2.0,
                );
                snapshot_dot(image, at, 1.4, Form::default(), ui::ink(PAPER));
            }
        }
    };
    if xyz.is_none() {
        for (i, (name, shape)) in [
            ("CIRCLE", Shape::Circle),
            ("SQUARE", Shape::Square),
            ("RING", Shape::Ring),
        ]
        .into_iter()
        .enumerate()
        {
            let y = row * i as f32;
            let field = spread_field(shape);
            let [cx, cy] = field.center();
            for (j, spread) in [0.0, 2.0, 5.0].into_iter().enumerate() {
                let x = column * (j as f32 + 0.5);
                label(&mut image, &format!("{name}  {spread:.0} PX"), x, y + 8.0);
                let form = Form {
                    spread,
                    ..Form::shape(shape)
                };
                for (k, &ink) in field.ink.iter().enumerate() {
                    let at = (
                        x + ((k % field.cols) as f32 - cx) * PITCH,
                        y + (row + 18.0) * 0.5 + ((k / field.cols) as f32 - cy) * PITCH,
                    );
                    snapshot_dot(&mut image, at, DOT, form, ui::ink(ink));
                }
            }
        }
    }
    let imported = xyz.map(import).transpose()?;
    let (scene_y, scene_h) = if imported.is_some() {
        (0.0, h as f32)
    } else {
        (3.0 * row, row)
    };
    for (i, name) in ["TORUS ORTHO", "SPHERE PERSPECTIVE", "GRID ORTHO"]
        .into_iter()
        .enumerate()
    {
        let (name, yaw, pitch) = if imported.is_some() {
            match i {
                0 => ("XYZ FRONT", 0.0, 0.0),
                1 => ("XYZ PERSPECTIVE", DEFAULT_VIEW.0, DEFAULT_VIEW.1),
                _ => ("XYZ TOP", 0.0, FRAC_PI_2),
            }
        } else {
            (name, DEFAULT_VIEW.0, DEFAULT_VIEW.1)
        };
        let default_scene;
        let field = match &imported {
            Some(field) => field,
            None => {
                default_scene = scene(i);
                &default_scene
            }
        };
        let x = i as f32 * column;
        label(&mut image, name, x + column * 0.5, scene_y + 8.0);
        let camera = DotCamera {
            yaw,
            pitch,
            radius: 1.25,
            perspective: i == 1,
        };
        for p in camera.project(field, column, scene_h - 27.0) {
            let at = (
                x + p.position[0] + p.form.dx,
                scene_y + 26.0 + p.position[1] + p.form.dy,
            );
            snapshot_dot(
                &mut image,
                at,
                (3.5 * p.scale * p.form.size).clamp(0.0, 20.0),
                p.form,
                ui::ink(p.ink),
            );
        }
    }
    image.save_png(path).map_err(|e| e.to_string())
}

fn snapshot_dot(
    image: &mut vb_render::Image,
    at: (f32, f32),
    d: f32,
    form: Form,
    colour: gpui::Rgba,
) {
    ui::dot_samples(at, form.spread, colour.a, |(cx, cy), alpha| {
        let r = d * 0.5;
        let lo_x = ((cx - r - 1.0).floor() as i32).max(0);
        let lo_y = ((cy - r - 1.0).floor() as i32).max(0);
        let hi_x = ((cx + r + 1.0).ceil() as i32).min(image.width as i32);
        let hi_y = ((cy + r + 1.0).ceil() as i32).min(image.height as i32);
        for y in lo_y..hi_y {
            for x in lo_x..hi_x {
                let u = (x as f32 + 0.5 - cx).abs();
                let v = (y as f32 + 0.5 - cy).abs();
                let distance = match form.shape {
                    Shape::Square => {
                        let corner = d * 0.12;
                        let (qx, qy) = (u - r + corner, v - r + corner);
                        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - corner
                    }
                    Shape::Ring => {
                        let rho = u.hypot(v);
                        (rho - r).max(r - (d * 0.2).max(1.0) - rho)
                    }
                    _ => u.hypot(v) - r,
                };
                let a = alpha * (0.5 - distance).clamp(0.0, 1.0);
                let index = 4 * (y as usize * image.width as usize + x as usize);
                for (byte, channel) in image.rgba[index..index + 3]
                    .iter_mut()
                    .zip([colour.r, colour.g, colour.b])
                {
                    *byte = (f32::from(*byte) * (1.0 - a) + 255.0 * channel * a).round() as u8;
                }
            }
        }
    });
}

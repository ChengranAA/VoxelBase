//! Headless UI test kit.
//!
//! The GPUI shell maps input to [`Viewer`] calls and draws what the viewer
//! composes; everything in between is here, UI-free. This kit drives a
//! viewer exactly as the shell does (pointer down / move / up in device
//! pixels, wheel, zoom, keys' actions, window resizes and display scale
//! changes) and checks **invariants** after every step:
//!
//! * the crosshair, pan and zoom are finite and in range;
//! * every pane's view is finite and maps the crosshair to a finite pixel;
//! * oblique pane frames stay orthonormal;
//! * the 3D camera stays finite, in range, with an orthonormal basis, and
//!   moves **continuously**: a drag of a few pixels turns the view by at
//!   most a proportional angle (no sudden flips near the poles);
//! * composed frames have the window's size;
//! * undoing everything restores the labels exactly.
//!
//! [`Scenario`] generates random action sequences from a seed, biased
//! towards edges (pane borders, outside the window, tiny windows, huge
//! drags, extreme zoom). A failure is shrunk to a short sequence and
//! reported with its seed, so it can be replayed as a regression test.

use std::fmt;

use vb_core::{BrickCoord, LabelSource};

use crate::{Button, Layout, Mods, Tool, Viewer};
use vb_render::Plane;

/// One thing a user can do.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    /// Window resized and / or moved to a display with another scale.
    Resize {
        w: u32,
        h: u32,
        scale: f64,
    },
    Down {
        x: f64,
        y: f64,
        button: Button,
        shift: bool,
        alt: bool,
    },
    Move {
        x: f64,
        y: f64,
        held: Option<Button>,
    },
    Up,
    Wheel {
        x: f64,
        y: f64,
        steps: i32,
    },
    Zoom(f64),
    /// Wheel zoom at a point (ctrl / cmd + wheel).
    ZoomAt {
        x: f64,
        y: f64,
        factor: f64,
    },
    /// − / + buttons.
    ZoomStep(i32),
    ResetView,
    Tool(Tool),
    Erase(bool),
    Radius(f64),
    ThreeD(bool),
    Undo,
    Redo,
    ToggleSurface,
    ResetSurface,
    ResetTilts,
    EndTilt,
}

/// A violated invariant, with the step that broke it.
#[derive(Debug, Clone)]
pub struct Violation {
    pub step: usize,
    pub act: Option<Act>,
    pub what: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "step {}: {:?}: {}", self.step, self.act, self.what)
    }
}

/// Order-independent digest of every label brick.
pub fn labels_digest(labels: &dyn LabelSource) -> u64 {
    let d = labels.dims().0;
    let n = d.map(|x| x.div_ceil(vb_core::BRICK_SIZE));
    let mut buf = vec![0u16; vb_core::BRICK_VOXELS];
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for z in 0..n[2] {
        for y in 0..n[1] {
            for x in 0..n[0] {
                labels.copy_brick(BrickCoord([x, y, z]), &mut buf);
                for &l in &buf {
                    h = (h ^ l as u64).wrapping_mul(0x100_0000_01b3);
                }
            }
        }
    }
    h
}

fn finite3(v: [f64; 3]) -> bool {
    v.iter().all(|x| x.is_finite())
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn orthonormal(f: ([f64; 3], [f64; 3], [f64; 3]), tol: f64) -> Result<(), String> {
    let (a, b, c) = f;
    for (name, v) in [("u", a), ("v", b), ("n", c)] {
        if !finite3(v) || (dot(v, v) - 1.0).abs() > tol {
            return Err(format!("{name} = {v:?} is not a unit vector"));
        }
    }
    for (name, x, y) in [("u·v", a, b), ("u·n", a, c), ("v·n", b, c)] {
        if dot(x, y).abs() > tol {
            return Err(format!("{name} = {} (not orthogonal)", dot(x, y)));
        }
    }
    Ok(())
}

/// Angle (radians) between unit vectors.
fn angle(a: [f64; 3], b: [f64; 3]) -> f64 {
    dot(a, b).clamp(-1.0, 1.0).acos()
}

/// A viewer driven like the shell drives it.
pub struct Harness {
    pub v: Viewer,
    pub layout: Layout,
    /// Compose a frame every this many steps (0 = never) to check that
    /// rendering survives every state.
    pub compose_every: usize,
    step: usize,
    initial_labels: u64,
}

/// 3D zoom (camera radius) is kept within this factor of the volume
/// extent either way.
pub const CAMERA_RANGE: f64 = 50.0;
/// Radians the 3D view may turn per pixel of drag (orbit uses 0.01), with
/// slack for rounding.
const TURN_PER_PIXEL: f64 = 0.0101;

impl Harness {
    pub fn new(v: Viewer, w: u32, h: u32, scale: f64) -> Self {
        let initial_labels = labels_digest(&v.seg.labels);
        Self {
            v,
            layout: Layout::scaled(w, h, scale),
            compose_every: 0,
            step: 0,
            initial_labels,
        }
    }

    /// Apply one action, as the shell would.
    pub fn act(&mut self, a: &Act) {
        let l = self.layout;
        let v = &mut self.v;
        match *a {
            Act::Resize { w, h, scale } => self.layout = Layout::scaled(w, h, scale),
            Act::Down {
                x,
                y,
                button,
                shift,
                alt,
            } => {
                v.pointer_down_with(&l, x, y, button, Mods { shift, alt });
            }
            Act::Move { x, y, held } => {
                v.pointer_move(&l, x, y, held);
            }
            Act::Up => {
                v.end_tilt();
                v.pointer_up();
            }
            Act::Wheel { x, y, steps } => {
                v.scroll(&l, x, y, steps);
            }
            Act::Zoom(f) => v.zoom_by(f),
            Act::ZoomAt { x, y, factor } => v.zoom_at(&l, x, y, factor),
            Act::ZoomStep(d) => v.zoom_step(d),
            Act::ResetView => v.reset_view(),
            Act::Tool(t) => v.edit.tool = t,
            Act::Erase(e) => v.edit.erase = e,
            Act::Radius(r) => v.edit.radius_mm = r.clamp(0.2, 30.0),
            Act::ThreeD(on) => v.edit.three_d = on,
            Act::Undo => {
                v.undo();
            }
            Act::Redo => {
                v.redo();
            }
            Act::ToggleSurface => v.surface.shown = !v.surface.shown,
            Act::ResetSurface => v.surface.reset_camera(),
            Act::ResetTilts => v.reset_all_tilts(),
            Act::EndTilt => v.end_tilt(),
        }
        // The shell brings overlays up to date every frame.
        v.take_label_updates();
    }

    /// Apply `a` and check every invariant, including continuity with the
    /// state before.
    pub fn step(&mut self, a: &Act) -> Result<(), Violation> {
        let before = self.v.surface.camera.basis();
        self.v.surface.last_delta = (0.0, 0.0);
        // Wheel zoom must keep the point under the pointer in place.
        let anchor = match *a {
            Act::ZoomAt { x, y, .. } => self.layout.pane_at(x, y).map(|(p, r)| {
                let w = self
                    .v
                    .view(p, r)
                    .pixel_to_world((x - r.x as f64).floor(), (y - r.y as f64).floor());
                (p, r, x, y, w)
            }),
            _ => None,
        };
        self.act(a);
        self.step += 1;
        let fail = |what: String| Violation {
            step: self.step,
            act: Some(a.clone()),
            what,
        };
        self.check().map_err(fail)?;
        // Continuity of the 3D view: a drag turns it by at most a
        // proportional angle.
        if let Act::Move { .. } = a {
            let after = self.v.surface.camera.basis();
            let budget = self.last_drag_pixels() * TURN_PER_PIXEL * 2.0 + 1e-6;
            for (name, x, y) in [
                ("right", before.0, after.0),
                ("up", before.1, after.1),
                ("forward", before.2, after.2),
            ] {
                let t = angle(x, y);
                if t > budget {
                    return Err(fail(format!(
                        "3D view jumped: {name} turned {:.1}° for a drag allowing {:.1}°",
                        t.to_degrees(),
                        budget.to_degrees()
                    )));
                }
            }
        }
        if let Some((p, r, x, y, w)) = anchor {
            let (px, py) = self.v.view(p, r).world_to_pixel(w);
            let (ex, ey) = (
                (x - r.x as f64).floor() as i64,
                (y - r.y as f64).floor() as i64,
            );
            if (px - ex).abs() > 1 || (py - ey).abs() > 1 {
                return Err(fail(format!(
                    "wheel zoom moved the point under the pointer from ({ex}, {ey}) to ({px}, {py})"
                )));
            }
        }
        if self.compose_every > 0 && self.step.is_multiple_of(self.compose_every) {
            self.check_frame().map_err(fail)?;
        }
        Ok(())
    }

    fn last_drag_pixels(&self) -> f64 {
        self.v
            .surface
            .last_drag_delta()
            .map_or(0.0, |(dx, dy)| dx.abs() + dy.abs())
    }

    /// Run actions, stopping at the first violation.
    pub fn run(&mut self, acts: &[Act]) -> Result<(), Violation> {
        for a in acts {
            self.step(a)?;
        }
        Ok(())
    }

    /// Check every state invariant.
    pub fn check(&self) -> Result<(), String> {
        let v = &self.v;
        if !finite3(v.cursor) {
            return Err(format!("crosshair not finite: {:?}", v.cursor));
        }
        // The crosshair stays within the volume.
        let (lo, hi) = v.world_bounds();
        let e = v.extent();
        for a in 0..3 {
            if v.cursor[a] < lo[a] - 1e-6 || v.cursor[a] > hi[a] + 1e-6 {
                return Err(format!(
                    "crosshair {:?} far outside the volume {lo:?}..{hi:?}",
                    v.cursor
                ));
            }
        }
        if !finite3(v.pan) {
            return Err(format!("pan not finite: {:?}", v.pan));
        }
        if !(v.zoom.is_finite() && (0.5..=64.0).contains(&v.zoom)) {
            return Err(format!("zoom {} out of range", v.zoom));
        }
        if !(v.edit.radius_mm.is_finite() && v.edit.radius_mm > 0.0) {
            return Err(format!("brush radius {}", v.edit.radius_mm));
        }
        for plane in [Plane::Axial, Plane::Coronal, Plane::Sagittal] {
            orthonormal(v.pane_frame(plane), 1e-6).map_err(|e| format!("{plane:?} frame: {e}"))?;
            let tilt = v.tilt_degrees(plane);
            if !tilt.is_finite() {
                return Err(format!("{plane:?} tilt {tilt}"));
            }
        }
        for (plane, r) in self.layout.panes {
            let view = v.view(plane, r);
            let (px, py) = view.world_to_pixel(v.cursor);
            // i64 pixels: finite if not saturated.
            if px.abs() > i64::MAX / 4 || py.abs() > i64::MAX / 4 {
                return Err(format!("{plane:?}: crosshair maps to pixel ({px}, {py})"));
            }
        }
        // 3D camera.
        let cam = &v.surface.camera;
        if !(finite3(cam.target) && cam.yaw.is_finite() && cam.pitch.is_finite()) {
            return Err(format!("3D camera not finite: {cam:?}"));
        }
        // The view turns on over the top: pitch wraps in (−π, π].
        if cam.pitch.abs() > std::f64::consts::PI + 1e-9 {
            return Err(format!("3D camera pitch {} not wrapped", cam.pitch));
        }
        if !(cam.radius.is_finite()
            && cam.radius >= e / CAMERA_RANGE
            && cam.radius <= e * CAMERA_RANGE)
        {
            return Err(format!("3D camera radius {} (extent {e})", cam.radius));
        }
        orthonormal(cam.basis(), 1e-6).map_err(|e| format!("3D camera basis: {e}"))?;
        Ok(())
    }

    /// Compose a CPU frame at the current window size.
    pub fn check_frame(&self) -> Result<(), String> {
        let (w, h) = (self.layout.width, self.layout.height);
        let img = self.v.compose_cpu(w, h);
        if (img.width, img.height) != (w, h) || img.rgba.len() != (w * h * 4) as usize {
            return Err(format!(
                "frame {}×{} for a {w}×{h} window",
                img.width, img.height
            ));
        }
        if self.v.surface.shown {
            let _ = self.v.surface_image(self.layout.surface);
        }
        Ok(())
    }

    /// Undo everything; the labels must be back to the start.
    pub fn check_undo_all(&mut self) -> Result<(), String> {
        self.v.pointer_up();
        while self.v.undo() {}
        self.v.take_label_updates();
        let now = labels_digest(&self.v.seg.labels);
        if now != self.initial_labels {
            return Err("undoing everything did not restore the labels".into());
        }
        Ok(())
    }
}

/// Small, fast, seedable RNG (xorshift64*), so scenarios replay exactly.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// Uniform in [0, 1).
    pub fn f(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
    pub fn chance(&mut self, p: f64) -> bool {
        self.f() < p
    }
}

/// Random action sequences, biased towards the edges of the input space.
pub struct Scenario {
    pub seed: u64,
    pub steps: usize,
    /// Starting window (device px) and scale.
    pub size: (u32, u32, f64),
}

impl Scenario {
    pub fn new(seed: u64, steps: usize) -> Self {
        Self {
            seed,
            steps,
            size: (1200, 900, 1.0),
        }
    }

    /// The actions this scenario plays.
    pub fn acts(&self) -> Vec<Act> {
        let mut rng = Rng::new(self.seed);
        let mut layout = Layout::scaled(self.size.0, self.size.1, self.size.2);
        let mut out = Vec::with_capacity(self.steps);
        let mut held: Option<Button> = None;
        let mut pos = (0.0, 0.0);
        while out.len() < self.steps {
            // A point: inside a pane, on its border, in the 3D pane,
            // anywhere in the window, or outside it.
            let point = |rng: &mut Rng| -> (f64, f64) {
                let (w, h) = (layout.width as f64, layout.height as f64);
                match rng.below(6) {
                    0..=1 => {
                        let (_, r) = layout.panes[rng.below(3)];
                        (
                            r.x as f64 + rng.f() * r.w as f64,
                            r.y as f64 + rng.f() * r.h as f64,
                        )
                    }
                    2 => {
                        let (_, r) = layout.panes[rng.below(3)];
                        let edge = [r.x as f64, (r.x + r.w) as f64 - 0.5];
                        (edge[rng.below(2)], r.y as f64 + rng.f() * r.h as f64)
                    }
                    3 => {
                        let r = layout.surface;
                        (
                            r.x as f64 + rng.f() * r.w as f64,
                            r.y as f64 + rng.f() * r.h as f64,
                        )
                    }
                    4 => (rng.f() * w, rng.f() * h),
                    _ => ((rng.f() - 0.5) * 4.0 * w, (rng.f() - 0.5) * 4.0 * h),
                }
            };
            let a = if let Some(b) = held {
                // While held: mostly small moves, sometimes huge jumps, then up.
                match rng.below(10) {
                    0..=5 => {
                        let s = if rng.chance(0.15) { 2000.0 } else { 25.0 };
                        pos = (pos.0 + (rng.f() - 0.5) * s, pos.1 + (rng.f() - 0.5) * s);
                        Act::Move {
                            x: pos.0,
                            y: pos.1,
                            held: Some(b),
                        }
                    }
                    6 => {
                        pos = point(&mut rng);
                        Act::Move {
                            x: pos.0,
                            y: pos.1,
                            held: Some(b),
                        }
                    }
                    7 => Act::Wheel {
                        x: pos.0,
                        y: pos.1,
                        steps: rng.below(7) as i32 - 3,
                    },
                    8 if rng.chance(0.3) => {
                        // Resize mid-drag.
                        let (w, h, s) = random_window(&mut rng);
                        layout = Layout::scaled(w, h, s);
                        Act::Resize { w, h, scale: s }
                    }
                    _ => {
                        held = None;
                        Act::Up
                    }
                }
            } else {
                match rng.below(20) {
                    0..=5 => {
                        pos = point(&mut rng);
                        let button = if rng.chance(0.7) {
                            Button::Primary
                        } else {
                            Button::Secondary
                        };
                        held = Some(button);
                        Act::Down {
                            x: pos.0,
                            y: pos.1,
                            button,
                            shift: rng.chance(0.25),
                            alt: rng.chance(0.1),
                        }
                    }
                    6..=7 => {
                        pos = point(&mut rng);
                        Act::Move {
                            x: pos.0,
                            y: pos.1,
                            held: None,
                        }
                    }
                    8..=9 => {
                        pos = point(&mut rng);
                        let steps = match rng.below(4) {
                            0 => 500,
                            1 => -500,
                            _ => rng.below(9) as i32 - 4,
                        };
                        Act::Wheel {
                            x: pos.0,
                            y: pos.1,
                            steps,
                        }
                    }
                    10 => match rng.below(3) {
                        0 => Act::Zoom([0.01, 0.5, 0.8, 1.25, 2.0, 100.0][rng.below(6)]),
                        1 => {
                            let (x, y) = point(&mut rng);
                            Act::ZoomAt {
                                x,
                                y,
                                factor: [0.5, 0.9, 1.1, 2.0][rng.below(4)],
                            }
                        }
                        _ => Act::ZoomStep(if rng.chance(0.5) { 1 } else { -1 }),
                    },
                    11 => {
                        let tools = [
                            Tool::Navigate,
                            Tool::Paint(crate::BrushKind::Sphere),
                            Tool::Paint(crate::BrushKind::Adaptive),
                            Tool::Paint(crate::BrushKind::Geodesic),
                            Tool::Grow,
                            Tool::Shrink,
                            Tool::Fill,
                            Tool::Lasso,
                        ];
                        Act::Tool(tools[rng.below(tools.len())])
                    }
                    12 => Act::Radius([0.0, 0.2, 1.0, 3.0, 30.0, 1e9][rng.below(6)]),
                    13 => Act::ThreeD(rng.chance(0.5)),
                    14 => Act::Erase(rng.chance(0.3)),
                    15 => {
                        if rng.chance(0.5) {
                            Act::Undo
                        } else {
                            Act::Redo
                        }
                    }
                    16 => {
                        let (w, h, s) = random_window(&mut rng);
                        layout = Layout::scaled(w, h, s);
                        Act::Resize { w, h, scale: s }
                    }
                    17 => {
                        [Act::ResetView, Act::ResetSurface, Act::ResetTilts][rng.below(3)].clone()
                    }
                    18 => Act::ToggleSurface,
                    _ => Act::EndTilt,
                }
            };
            out.push(a);
        }
        out
    }
}

fn random_window(rng: &mut Rng) -> (u32, u32, f64) {
    let scale = [1.0, 1.25, 1.5, 2.0, 3.0][rng.below(5)];
    match rng.below(5) {
        0 => (rng.below(40) as u32, rng.below(40) as u32, scale),
        1 => (
            320 + rng.below(200) as u32,
            240 + rng.below(200) as u32,
            scale,
        ),
        _ => (
            ((800 + rng.below(2000)) as f64 * scale / 1.5) as u32,
            ((600 + rng.below(1200)) as f64 * scale / 1.5) as u32,
            scale,
        ),
    }
}

/// Shrink a failing action list: drop chunks while it still fails, then
/// single actions (keeping each Down's Up is not required: the harness
/// tolerates unpaired input, as the shell must).
pub fn shrink(acts: Vec<Act>, fails: impl Fn(&[Act]) -> bool) -> Vec<Act> {
    let mut cur = acts;
    let mut chunk = cur.len() / 2;
    while chunk >= 1 {
        let mut i = 0;
        let mut progressed = false;
        while i < cur.len() {
            let end = (i + chunk).min(cur.len());
            let mut cand = cur[..i].to_vec();
            cand.extend_from_slice(&cur[end..]);
            if !cand.is_empty() && fails(&cand) {
                cur = cand;
                progressed = true;
            } else {
                i += chunk;
            }
        }
        if !progressed {
            chunk /= 2;
        }
    }
    cur
}

/// Run `scenario` on a fresh viewer from `make`; on failure, shrink it and
/// return the minimal failing actions with the violation.
pub fn check_scenario(
    scenario: &Scenario,
    make: &dyn Fn() -> Viewer,
    compose_every: usize,
) -> Result<(), (Violation, Vec<Act>)> {
    let size = scenario.size;
    let run = |acts: &[Act]| -> Result<(), Violation> {
        let mut h = Harness::new(make(), size.0, size.1, size.2);
        h.compose_every = compose_every;
        h.run(acts)?;
        h.check_undo_all().map_err(|what| Violation {
            step: acts.len(),
            act: None,
            what,
        })
    };
    let acts = scenario.acts();
    match run(&acts) {
        Ok(()) => Ok(()),
        Err(_) => {
            let small = shrink(acts, |a| run(a).is_err());
            let v = run(&small).expect_err("shrunk scenario still fails");
            Err((v, small))
        }
    }
}

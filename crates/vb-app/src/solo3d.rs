//! The 3D view on its own (board Solo3D, all A): moving freely about the
//! crosshair, looking from a side, the light, a knife at any angle and
//! see-through labels.
//!
//! The board's rules: on the image the pointer only moves things through
//! space (the camera, the crosshair); the 3D strip says where we look
//! from; the 3D card holds what the scene is (light, knife, opacity). The
//! crosshair is the centre of it all: the camera turns about it and the
//! knife goes through it. No new keys: a right drag moves the view, a
//! double click recentres on a point, ⇧ right drag tilts the knife as it
//! tilts a slice, \ puts the tilt back.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use vb_mesh::Camera;

use crate::layout::Layout;
use crate::viewer::Viewer;
use crate::volume3d::Cut;

/// Radians per pixel of a tilting drag (as a slice's tilt).
const TILT_RATE: f64 = 0.006;

/// Where the light comes from. With the camera, `dir` is in the camera's
/// own axes (right, up, toward the eye); held by the head, in world axes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    pub dir: [f64; 3],
    pub with_camera: bool,
    /// SOFT and GLOSS, 0..1 (board Look3D 05 A).
    pub soft: f32,
    pub gloss: f32,
}

/// The key light: upper left, in front.
pub const KEY: [f64; 3] = [-0.52, 0.5, 0.69];

impl Default for Light {
    fn default() -> Self {
        Light {
            dir: unit(KEY),
            with_camera: true,
            soft: vb_mesh::render::SOFT,
            gloss: vb_mesh::render::GLOSS,
        }
    }
}

impl Light {
    /// Toward the light, in world axes, for this camera.
    pub fn world(&self, cam: &Camera) -> [f64; 3] {
        if !self.with_camera {
            return self.dir;
        }
        let (r, u, f) = cam.basis();
        let d = self.dir;
        unit([0, 1, 2].map(|k| r[k] * d[0] + u[k] * d[1] - f[k] * d[2]))
    }

    /// Toward the light in the camera's axes (right, up, toward the eye):
    /// where the bright point sits on the light ball.
    pub fn on_ball(&self, cam: &Camera) -> [f64; 3] {
        if self.with_camera {
            return self.dir;
        }
        let (r, u, f) = cam.basis();
        let d = self.dir;
        let dt = |a: [f64; 3]| a[0] * d[0] + a[1] * d[1] + a[2] * d[2];
        [dt(r), dt(u), -dt(f)]
    }

    /// Set from a point on the light ball (camera axes).
    pub fn set_on_ball(&mut self, p: [f64; 3], cam: &Camera) {
        let p = unit(p);
        if self.with_camera {
            self.dir = p;
        } else {
            let (r, u, f) = cam.basis();
            self.dir = unit([0, 1, 2].map(|k| r[k] * p[0] + u[k] * p[1] - f[k] * p[2]));
        }
    }

    /// Hold the light by the camera or by the head, keeping it where it
    /// is now.
    pub fn set_with_camera(&mut self, on: bool, cam: &Camera) {
        if on == self.with_camera {
            return;
        }
        let ball = self.on_ball(cam);
        let world = self.world(cam);
        self.with_camera = on;
        self.dir = if on { ball } else { world };
    }
}

/// A point on the light ball from a pointer position (`x`, `y` in −1..1
/// across the ball, y down). Inside the disc: the front half. Out to
/// twice the radius: round the rim onto the back (a light from behind).
pub fn ball_point(x: f64, y: f64) -> [f64; 3] {
    let (x, y) = (x, -y);
    let r = (x * x + y * y).sqrt();
    if r <= 1.0 {
        return [x, y, (1.0 - r * r).max(0.0).sqrt()];
    }
    let back = (2.0 - r).clamp(0.0, 1.0);
    let k = back / r;
    [x * k, y * k, -(1.0 - back * back).max(0.0).sqrt()]
}

/// The six sides the 3D view can look from (world RAS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    R,
    L,
    A,
    P,
    S,
    I,
}

impl Side {
    pub const ALL: [Side; 6] = [Side::R, Side::L, Side::A, Side::P, Side::S, Side::I];

    pub fn letter(self) -> &'static str {
        match self {
            Side::R => "R",
            Side::L => "L",
            Side::A => "A",
            Side::P => "P",
            Side::S => "S",
            Side::I => "I",
        }
    }

    /// "From the right" in both languages (board Look3D 07 C).
    pub fn words(self) -> (&'static str, &'static str) {
        match self {
            Side::R => ("从右看", "FROM RIGHT"), // i18n: pair
            Side::L => ("从左看", "FROM LEFT"), // i18n: pair
            Side::A => ("从前看", "FROM FRONT"), // i18n: pair
            Side::P => ("从后看", "FROM BACK"), // i18n: pair
            Side::S => ("从上看", "FROM ABOVE"), // i18n: pair
            Side::I => ("从下看", "FROM BELOW"), // i18n: pair
        }
    }

    /// (yaw, pitch) of a camera looking from this side; from above and
    /// below the front of the head is up on screen.
    pub(crate) fn angles(self) -> (f64, f64) {
        use std::f64::consts::{FRAC_PI_2, PI};
        match self {
            Side::R => (0.0, 0.0),
            Side::L => (PI, 0.0),
            Side::A => (FRAC_PI_2, 0.0),
            Side::P => (-FRAC_PI_2, 0.0),
            Side::S => (-FRAC_PI_2, FRAC_PI_2),
            Side::I => (FRAC_PI_2, -FRAC_PI_2),
        }
    }

    /// The side the camera looks from most.
    pub fn nearest(cam: &Camera) -> Side {
        let e = cam.eye();
        let a = (0..3)
            .max_by(|&a, &b| e[a].abs().total_cmp(&e[b].abs()))
            .unwrap_or(0);
        match (a, e[a] >= 0.0) {
            (0, true) => Side::R,
            (0, false) => Side::L,
            (1, true) => Side::A,
            (1, false) => Side::P,
            (_, true) => Side::S,
            (_, false) => Side::I,
        }
    }
}

/// The camera on its way to a new view (motion card `view3d.glide`).
#[derive(Debug, Clone, Copy)]
pub struct Glide {
    pub from: Camera,
    pub to: Camera,
    pub at: Instant,
}

/// What a press in the 3D pane drags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Grip {
    /// Turn about the crosshair.
    #[default]
    Turn,
    /// Move the view.
    Pan,
    /// Tilt the knife.
    Tilt,
    /// Push the knife along its normal (its needle).
    Push,
    /// FLAT is handled like a slice: the press and the drag put the
    /// crosshair on the map (board I3DConflicts 12).
    Point,
    /// The brush on a surface: paints a region (board I3DFlatmap 02).
    Paint,
    /// The lasso on a surface: rings vertices for a region.
    Lasso,
    /// The brush on the segmentation's or the image's surface: paints the
    /// segmentation (board I3DDraw3D 09 A).
    SegPaint,
    /// The lasso over the segmentation's surface: rings what is seen,
    /// along the view (board I3DDraw3D 09 B).
    SegLasso,
}

/// The 3D view's own state for all this.
#[derive(Debug, Clone, Default)]
pub struct Solo {
    pub light: Light,
    /// SHADED, LINE or DOTS (board I3DCutLook 06).
    pub look: crate::look3d::Look,
    /// What is drawn (board Source3D); None: the default.
    pub sources: Option<crate::source3d::Sources>,
    /// FS: which surface, hemisphere and colouring (None: the default).
    pub fs_surface: Option<crate::source3d::FsSurface>,
    pub hemi: crate::source3d::Hemi,
    pub fs_color: Option<crate::source3d::FsColor>,
    /// None: the plain headlight (nothing set yet is the key light; this
    /// is for tests and the gallery's old look).
    pub plain: bool,
    /// Opacity of everything in 3D, 0..1 (None: solid). Board Look3D
    /// 04 A: the most specific value set wins, a file's over this one, a
    /// label's over its file's.
    pub opacity: Option<f32>,
    /// The segmentation's own (its group head in IN 3D).
    pub seg_opacity: Option<f32>,
    /// The segmentation's surface left out of 3D (its swatch).
    pub seg_hidden: bool,
    /// Each mesh's own, by its file name.
    pub mesh_opacity: BTreeMap<String, f32>,
    /// Meshes left out of 3D (their swatch), by file name.
    pub mesh_hidden: BTreeSet<String>,
    /// Per label of the segmentation.
    pub label_opacity: BTreeMap<u16, f32>,
    /// The knife: its normal (toward the side taken away), and the one it
    /// had when set from the camera (\ goes back to it).
    pub knife: [f64; 3],
    pub knife_base: [f64; 3],
    /// The knife along a slice's plane, and which way it faces (board
    /// Look3D 06 B).
    pub knife_along: Option<(vb_render::Plane, f64)>,
    /// The pointer is near the crosshair: the knife's handles show.
    pub knife_near: bool,
    /// The handle under the pointer, and the pointer across the pane
    /// (0..1 each way): it lights as a dot strip does (board Look3D 06 A).
    pub knife_over: Option<crate::knife::KnifeHit>,
    pub knife_pointer: (f64, f64),
    pub glide: Option<Glide>,
    /// Where the SURFACE strip is (0..=4, PIAL to FLAT; None: on the
    /// chosen surface), and its glide (board I3DFlatmap 03 A).
    pub surface_at: Option<f32>,
    pub surface_glide: Option<crate::morph::SurfaceGlide>,
    /// The shapes side by side in the 3D pane (board I3DConflicts 16).
    pub shapes_side: bool,
    pub(crate) grip: Grip,
    /// The last press in the views was in 3D (\ tilts the knife back).
    pub focused: bool,
}

impl Solo {
    /// The segmentation's opacity as it shows (its own, else all's).
    pub fn seg_opacity_of(&self) -> f32 {
        self.seg_opacity.or(self.opacity).unwrap_or(1.0)
    }

    /// The opacity of `label` of the segmentation (1 = solid).
    pub fn opacity_of(&self, label: u16) -> f32 {
        if label == 0 {
            return 1.0;
        }
        self.label_opacity
            .get(&label)
            .copied()
            .unwrap_or_else(|| self.seg_opacity_of())
    }

    /// The opacity of the mesh from the file `name`.
    pub fn mesh_opacity_of(&self, name: &str) -> f32 {
        self.mesh_opacity
            .get(name)
            .copied()
            .or(self.opacity)
            .unwrap_or(1.0)
    }

    /// Whether anything is see-through.
    pub fn see_through(&self) -> bool {
        let thin = |o: &f32| *o < 1.0;
        self.opacity.as_ref().is_some_and(thin)
            || self.seg_opacity.as_ref().is_some_and(thin)
            || self.label_opacity.values().any(thin)
            || self.mesh_opacity.values().any(thin)
    }
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt().max(1e-12);
    a.map(|x| x / l)
}

fn rotate(v: [f64; 3], axis: [f64; 3], angle: f64) -> [f64; 3] {
    // Rodrigues.
    let k = unit(axis);
    let (c, s) = (angle.cos(), angle.sin());
    let kv = k[0] * v[0] + k[1] * v[1] + k[2] * v[2];
    let x = [
        k[1] * v[2] - k[2] * v[1],
        k[2] * v[0] - k[0] * v[2],
        k[0] * v[1] - k[1] * v[0],
    ];
    [0, 1, 2].map(|i| v[i] * c + x[i] * s + k[i] * kv * (1.0 - c))
}

impl Viewer {
    /// The 3D state of board Solo3D.
    pub fn solo(&self) -> &Solo {
        &self.surface.solo
    }

    pub fn solo_mut(&mut self) -> &mut Solo {
        &mut self.surface.solo
    }

    /// The look the 3D surfaces are drawn with.
    pub(crate) fn mesh_look<'a>(
        &self,
        camera: &Camera,
        opacity: &'a (dyn Fn(usize, u16) -> f32 + Sync),
    ) -> vb_mesh::Look<'a> {
        let s = &self.surface.solo;
        vb_mesh::Look {
            light: (!s.plain).then(|| s.light.world(camera)),
            opacity: s.see_through().then_some(opacity),
            soft: s.light.soft,
            gloss: s.light.gloss,
            colours: None,
            picture_only: false,
            ribbon: None,
        }
    }

    /// Glide the camera to `to` (at once with reduced motion).
    pub fn glide_camera(&mut self, to: Camera, reduced: bool) {
        if reduced {
            self.surface.solo.glide = None;
            self.surface.camera = to;
            return;
        }
        self.surface.solo.glide = Some(Glide {
            from: self.surface.camera,
            to,
            at: Instant::now(),
        });
    }

    /// Move a glide on to now. Returns whether it is still under way.
    pub fn step_camera_glide(&mut self) -> bool {
        let Some(g) = self.surface.solo.glide else {
            return false;
        };
        let t = (g.at.elapsed().as_secs_f64() / crate::motion::VIEW3D_GLIDE.secs()).min(1.0);
        self.surface.camera = g.from.lerp(&g.to, crate::ease::GLIDE.at(t));
        if t >= 1.0 {
            self.surface.camera = g.to;
            self.surface.solo.glide = None;
            return false;
        }
        true
    }

    /// Input during a glide: it jumps to its end.
    pub fn finish_camera_glide(&mut self) {
        if let Some(g) = self.surface.solo.glide.take() {
            self.surface.camera = g.to;
        }
    }

    /// A double click on the 3D surface: the crosshair there, brought to
    /// the middle of the view; the view turns about it from now on.
    /// Returns whether a surface was under the pointer.
    pub fn recenter_3d(&mut self, layout: &Layout, x: f64, y: f64, reduced: bool) -> bool {
        let r = layout.surface;
        if !self.surface.shown || !r.contains(x, y) || self.subjects_shown().is_some() {
            return false;
        }
        self.finish_camera_glide();
        let hit = self.last_frame_pick(r, x, y);
        let Some(p) = hit else {
            return false;
        };
        self.cursor = p;
        let mut to = self.surface.camera;
        to.target = p;
        self.glide_camera(to, reduced);
        true
    }

    /// Look from `side`, keeping what is in the middle and the size.
    pub fn look_from(&mut self, side: Side, reduced: bool) {
        self.finish_camera_glide();
        let (yaw, pitch) = side.angles();
        let mut to = self.surface.camera;
        to.yaw = yaw;
        to.pitch = pitch;
        self.glide_camera(to, reduced);
    }

    /// Back to the camera the 3D view started with.
    pub fn home_3d(&mut self, reduced: bool) {
        self.finish_camera_glide();
        let home = self.surface.home();
        self.glide_camera(home, reduced);
    }

    /// CUT: PLANE takes the camera's direction (again, if already on).
    pub(crate) fn aim_knife(&mut self) {
        let n = self.surface.camera.eye();
        let s = &mut self.surface.solo;
        s.knife = n;
        s.knife_base = n;
    }

    /// The knife's normal (toward the side taken away).
    pub fn knife(&self) -> [f64; 3] {
        if let Some((p, sign)) = self.surface.solo.knife_along {
            return self.plane_normal(p).map(|v| v * sign);
        }
        let k = self.surface.solo.knife;
        if k == [0.0; 3] {
            self.surface.camera.eye()
        } else {
            k
        }
    }

    /// ⇧ right drag in 3D: tilt the knife about the screen's axes, as a
    /// slice tilts.
    pub fn tilt_knife(&mut self, dx: f64, dy: f64) {
        self.own_knife();
        let (r, u, _) = self.surface.camera.basis();
        let n = self.knife();
        let n = rotate(n, u, dx * TILT_RATE);
        let n = rotate(n, r, dy * TILT_RATE);
        self.surface.solo.knife = unit(n);
    }

    /// \ in 3D: the knife back to the direction it was set with.
    pub fn reset_knife(&mut self) {
        let s = &mut self.surface.solo;
        s.knife = s.knife_base;
    }

    /// The knife is tilted away from where it was set.
    pub fn knife_tilted(&self) -> bool {
        let s = &self.surface.solo;
        let d: f64 = (0..3).map(|k| s.knife[k] * s.knife_base[k]).sum();
        d < 0.9999
    }

    /// DEPTH: where the crosshair is along the knife's normal, from the
    /// middle of the volume (mm), and the span either way.
    pub fn knife_depth(&self) -> (f64, f64) {
        let n = self.knife();
        let (c, half) = self.volume_centre_and_half();
        let d: f64 = (0..3).map(|k| (self.cursor[k] - c[k]) * n[k]).sum();
        let span: f64 = (0..3).map(|k| (half[k] * n[k]).abs()).sum();
        (d, span.max(1.0))
    }

    /// DEPTH − / +: move the crosshair (and so the knife) `steps` mm along
    /// the knife's normal (+ deeper into the side kept).
    pub fn nudge_knife(&mut self, steps: i32) {
        let n = self.knife();
        let p = [0, 1, 2].map(|k| self.cursor[k] - n[k] * steps as f64);
        self.cursor = self.clamp_to_volume(p);
    }

    /// Put the crosshair (and so the knife) at depth `d` mm along the
    /// knife's normal, as [`Self::knife_depth`] counts it: a dot of the
    /// DEPTH strip.
    pub fn set_knife_depth(&mut self, d: f64) {
        let n = self.knife();
        let (now, _) = self.knife_depth();
        let p = [0, 1, 2].map(|k| self.cursor[k] + n[k] * (d - now));
        self.cursor = self.clamp_to_volume(p);
    }

    /// The volume's middle and half its extent along each world axis.
    fn volume_centre_and_half(&self) -> ([f64; 3], [f64; 3]) {
        let a = self.image.affine();
        let d = self.image.dims().0;
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for i in 0..8 {
            let v = [0, 1, 2].map(|k| if i >> k & 1 == 1 { d[k] as f64 - 1.0 } else { 0.0 });
            let w = a.apply(v);
            for k in 0..3 {
                lo[k] = lo[k].min(w[k]);
                hi[k] = hi[k].max(w[k]);
            }
        }
        (
            [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0),
            [0, 1, 2].map(|k| (hi[k] - lo[k]) / 2.0),
        )
    }

    /// The cut for the 3D view, PLANE aimed when it is first chosen.
    pub fn set_cut_3d(&mut self, c: Cut) {
        if c == Cut::Plane {
            self.surface.solo.knife_along = None;
            self.aim_knife();
        }
        self.surface.vol.cut = c;
    }

    /// LOOK: SHADED, LINE or DOTS (board I3DCutLook 06).
    pub fn set_look_3d(&mut self, l: crate::look3d::Look) {
        self.surface.solo.look = l;
        // The frame is reused by key; drop it so the new look shows.
        self.surface.last.replace(None);
    }

    /// OPACITY for every label (None: solid).
    pub fn set_opacity_3d(&mut self, o: Option<f32>) {
        self.surface.solo.opacity = o.map(|o| o.clamp(0.0, 1.0)).filter(|&o| o < 1.0);
    }

    /// The segmentation's own opacity (None: as all).
    pub fn set_seg_opacity(&mut self, o: Option<f32>) {
        self.surface.solo.seg_opacity = o.map(|o| o.clamp(0.0, 1.0));
        self.surface.solo.seg_hidden = false;
    }

    /// Leave the segmentation's surface out of 3D, or bring it back.
    pub fn toggle_seg_3d(&mut self) {
        let s = &mut self.surface.solo;
        s.seg_hidden = !s.seg_hidden;
    }

    /// Leave a mesh out of 3D, or bring it back (by its key, the path).
    pub fn toggle_mesh_3d(&mut self, name: &str) {
        let h = &mut self.surface.solo.mesh_hidden;
        if !h.remove(name) {
            h.insert(name.to_string());
        }
    }

    /// A mesh's own opacity (None: as all), by its key.
    pub fn set_mesh_opacity(&mut self, name: &str, o: Option<f32>) {
        let m = &mut self.surface.solo.mesh_opacity;
        match o {
            Some(o) => {
                m.insert(name.to_string(), o.clamp(0.0, 1.0));
            }
            None => {
                m.remove(name);
            }
        }
        self.surface.solo.mesh_hidden.remove(name);
    }

    /// One label's own opacity (None: the one for all).
    pub fn set_label_opacity(&mut self, label: u16, o: Option<f32>) {
        match o {
            Some(o) => {
                self.surface.solo.label_opacity.insert(label, o.clamp(0.0, 1.0));
            }
            None => {
                self.surface.solo.label_opacity.remove(&label);
            }
        }
    }

    /// Something to key the 3D frame on: the light, the knife, opacity.
    pub(crate) fn key_solo(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let s = &self.surface.solo;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for x in s.light.dir.iter().chain(&s.knife) {
            x.to_bits().hash(&mut h);
        }
        (s.light.with_camera, s.plain).hash(&mut h);
        s.knife_along.map(|(p, d)| (p as u8, d.to_bits())).hash(&mut h);
        (s.light.soft.to_bits(), s.light.gloss.to_bits()).hash(&mut h);
        s.opacity.map(f32::to_bits).hash(&mut h);
        for (l, o) in &s.label_opacity {
            (l, o.to_bits()).hash(&mut h);
        }
        (s.seg_opacity.map(f32::to_bits), s.seg_hidden, &s.mesh_hidden).hash(&mut h);
        for (m, o) in &s.mesh_opacity {
            (m, o.to_bits()).hash(&mut h);
        }
        h.finish()
    }
}

/// The 3D view as a folder remembers it (in `laid.json`): only what is not
/// as it starts.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Memory3d {
    /// `corner`, `half` or `plane`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cut: Option<String>,
    /// The knife's normal, and the one it tilts from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub knife: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub knife_base: Option<[f64; 3]>,
    /// The knife along a slice: `ax`, `cor` or `sag`, and the side cut away.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub along: Option<Along>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light: Option<LightMemory>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soft: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gloss: Option<f32>,
    /// Total, segmentation and each label's opacity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seg_opacity: Option<f32>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub seg_hidden: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub label_opacity: BTreeMap<u16, f32>,
    /// Surface meshes by path ([`MeshLayer::key`](crate::meshes::MeshLayer::key)).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub mesh_opacity: BTreeMap<String, f32>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub mesh_hidden: BTreeSet<String>,
    /// What is drawn (`seg`, `fs`, `seg+fs`, `image`), and for FS the
    /// surface, hemisphere and colouring (board Source3D 04).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hemi: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// IMAGE: ISO, MIP or GLASS.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draw: Option<String>,
    /// LOOK: `line` or `dots` (board I3DCutLook 06).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub look: Option<String>,
    /// SPHERE: radius (mm) and whether only its inside stays.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sphere: Option<(f64, bool)>,
    /// The LEVELs after the first: value and opacity; and the first's
    /// opacity (board I3DStructures 01 A).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub levels: Vec<(f32, f32)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_opacity: Option<f32>,
    /// CLEAN: `off`, `largest` or the MIN in voxels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clean: Option<String>,
    /// GLASS FROM / TO.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glass: Option<(f32, f32)>,
    /// GLASS's colour ramp, by its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glass_map: Option<String>,
    /// Tissue is the darker part (true) or the brighter (false), when
    /// set by hand (board WhiteBg 01 A).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark: Option<bool>,
    /// DETAIL chosen by hand: every this many voxels (board Detail3D).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Along {
    pub plane: String,
    /// 1 or -1.
    pub side: i8,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LightMemory {
    pub dir: [f64; 3],
    /// Turns with the camera (else held by the head).
    pub with_camera: bool,
}

impl Viewer {
    /// The 3D view's cut, light and opacity for `laid.json` (None: all as
    /// they start).
    pub fn memory_3d(&self) -> Option<Memory3d> {
        let s = &self.surface.solo;
        let r3 = |a: [f64; 3]| a.map(|x| (x * 1000.0).round() / 1000.0);
        let mut m = Memory3d::default();
        let cut = self.surface.vol.cut;
        if cut != Cut::Off {
            m.cut = Some(cut.word().to_lowercase());
        }
        if cut == Cut::Plane {
            m.knife = Some(r3(s.knife));
            m.knife_base = Some(r3(s.knife_base));
            m.along = s.knife_along.map(|(p, d)| Along {
                plane: match p {
                    vb_render::Plane::Axial => "ax",
                    vb_render::Plane::Coronal => "cor",
                    vb_render::Plane::Sagittal => "sag",
                }
                .into(),
                side: if d < 0.0 { -1 } else { 1 },
            });
        }
        let key = Light::default();
        if (s.light.dir, s.light.with_camera) != (key.dir, key.with_camera) {
            m.light = Some(LightMemory {
                dir: r3(s.light.dir),
                with_camera: s.light.with_camera,
            });
        }
        if s.light.soft != key.soft {
            m.soft = Some(s.light.soft);
        }
        if s.light.gloss != key.gloss {
            m.gloss = Some(s.light.gloss);
        }
        m.opacity = s.opacity;
        m.seg_opacity = s.seg_opacity;
        m.seg_hidden = s.seg_hidden;
        m.label_opacity = s.label_opacity.clone();
        m.mesh_opacity = s.mesh_opacity.clone();
        m.mesh_hidden = s.mesh_hidden.clone();
        m.source = s.sources.map(|x| x.code());
        m.surface = if s.surface_at.is_some_and(|a| (a - crate::morph::Stop::Flat.at()).abs() < 1e-4) {
            Some("flat".to_owned())
        } else {
            s.fs_surface.map(|k| k.word().to_lowercase())
        };
        m.hemi = (s.hemi != crate::source3d::Hemi::Both).then(|| s.hemi.word().to_lowercase());
        m.color = s.fs_color.map(|k| k.word().to_lowercase());
        m.draw = self
            .surface
            .vol
            .draw
            .filter(|d| *d != crate::volume3d::Draw::Seg)
            .map(|d| d.word().to_lowercase());
        m.look = (s.look != crate::look3d::Look::Shaded).then(|| s.look.word().to_lowercase());
        let v = &self.surface.vol;
        m.sphere = (cut == Cut::Sphere).then_some(v.sphere);
        m.levels = v.extra.iter().map(|l| (l.level, l.opacity)).collect();
        m.first_opacity = (v.first.0 < 1.0).then_some(v.first.0);
        m.clean = match v.clean {
            c if c == crate::volume3d::Clean::default() => None,
            crate::volume3d::Clean::Off => Some("off".into()),
            crate::volume3d::Clean::Largest => Some("largest".into()),
            crate::volume3d::Clean::Min(n) => Some(n.to_string()),
        };
        m.glass = v.glass;
        m.glass_map = v.glass_map.map(|m| m.name());
        m.dark = v.dark;
        m.detail = v.detail;
        (m != Memory3d::default()).then_some(m)
    }

    /// Back from [`memory_3d`](Self::memory_3d); what it does not say is
    /// as it starts.
    pub fn restore_3d(&mut self, m: Option<&Memory3d>) {
        let d = Memory3d::default();
        let m = m.unwrap_or(&d);
        let mut solo = Solo::default();
        let cut = m
            .cut
            .as_deref()
            .and_then(|w| Cut::ALL.into_iter().find(|c| c.word().eq_ignore_ascii_case(w)))
            .unwrap_or(Cut::Off);
        solo.knife = m.knife.map(unit).unwrap_or_default();
        solo.knife_base = m.knife_base.map(unit).unwrap_or_default();
        solo.knife_along = m.along.as_ref().and_then(|a| {
            let p = match a.plane.as_str() {
                "ax" => vb_render::Plane::Axial,
                "cor" => vb_render::Plane::Coronal,
                "sag" => vb_render::Plane::Sagittal,
                _ => return None,
            };
            Some((p, if a.side < 0 { -1.0 } else { 1.0 }))
        });
        if let Some(l) = &m.light {
            solo.light.dir = unit(l.dir);
            solo.light.with_camera = l.with_camera;
        }
        if let Some(v) = m.soft {
            solo.light.soft = v.clamp(0.0, 1.0);
        }
        if let Some(v) = m.gloss {
            solo.light.gloss = v.clamp(0.0, 1.0);
        }
        solo.opacity = m.opacity;
        solo.seg_opacity = m.seg_opacity;
        solo.seg_hidden = m.seg_hidden;
        solo.label_opacity = m.label_opacity.clone();
        solo.mesh_opacity = m.mesh_opacity.clone();
        solo.mesh_hidden = m.mesh_hidden.clone();
        {
            use crate::source3d::{FsColor, FsSurface, Hemi, Sources};
            let find = |w: &Option<String>, words: &[(&'static str, u8)]| {
                w.as_deref()
                    .and_then(|w| words.iter().find(|(x, _)| x.eq_ignore_ascii_case(w)))
                    .map(|(_, k)| *k)
            };
            solo.sources = m
                .source
                .as_deref()
                .map(Sources::from_code)
                .filter(|s| !s.is_empty());
            solo.fs_surface = find(
                &m.surface,
                &FsSurface::ALL.map(|k| (k.word(), k as u8)),
            )
            .map(|k| FsSurface::ALL[k as usize]);
            solo.surface_at = m
                .surface
                .as_deref()
                .filter(|w| w.eq_ignore_ascii_case("flat"))
                .map(|_| crate::morph::Stop::Flat.at());
            solo.hemi = find(&m.hemi, &Hemi::ALL.map(|k| (k.word(), k as u8)))
                .map_or(Hemi::Both, |k| Hemi::ALL[k as usize]);
            solo.fs_color = m.color.as_deref().and_then(|w| {
                FsColor::ALL.into_iter().find(|k| k.word().eq_ignore_ascii_case(w))
            });
            self.surface.vol.draw = m.draw.as_deref().and_then(|w| {
                crate::volume3d::Draw::ALL
                    .into_iter()
                    .find(|d| d.word().eq_ignore_ascii_case(w))
            });
        }
        solo.look = m
            .look
            .as_deref()
            .and_then(|w| crate::look3d::Look::ALL.into_iter().find(|l| l.word().eq_ignore_ascii_case(w)))
            .unwrap_or_default();
        solo.focused = self.surface.solo.focused;
        self.surface.solo = solo;
        self.surface.vol.cut = cut;
        {
            use crate::volume3d::Clean;
            if self.surface.vol.dark != m.dark {
                self.set_dark_3d(m.dark);
            }
            let v = &mut self.surface.vol;
            v.detail = m.detail;
            v.sphere = m.sphere.unwrap_or((32.0, false));
            v.first = (m.first_opacity.unwrap_or(1.0), true);
            v.extra = m
                .levels
                .iter()
                .take(crate::view3d::MAX_LEVELS - 1)
                .enumerate()
                .map(|(i, &(level, opacity))| crate::view3d::Level3d {
                    level,
                    opacity,
                    shown: true,
                    color: crate::view3d::level_grey(i),
                })
                .collect();
            v.clean = match m.clean.as_deref() {
                None => Clean::default(),
                Some("off") => Clean::Off,
                Some("largest") => Clean::Largest,
                Some(n) => n.parse().map_or(Clean::default(), Clean::Min),
            };
            v.glass = m.glass;
            v.glass_map = m
                .glass_map
                .as_deref()
                .and_then(|n| vb_render::OverlayMap::all().into_iter().find(|o| o.name() == n));
        }
        if cut == Cut::Plane && self.surface.solo.knife == [0.0; 3] {
            self.aim_knife();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cam() -> Camera {
        Camera {
            target: [0.0; 3],
            yaw: 0.7,
            pitch: 0.3,
            radius: 50.0,
        }
    }

    #[test]
    fn the_light_stays_put_when_it_changes_hands() {
        let c = cam();
        let mut l = Light::default();
        let w = l.world(&c);
        l.set_with_camera(false, &c);
        assert!((0..3).all(|k| (l.world(&c)[k] - w[k]).abs() < 1e-9));
        // Held by the head, it does not turn with the camera.
        let mut c2 = c;
        c2.orbit(80.0, 0.0);
        assert!((0..3).all(|k| (l.world(&c2)[k] - w[k]).abs() < 1e-9));
        let b = l.on_ball(&c);
        l.set_with_camera(true, &c);
        assert!((0..3).all(|k| (l.dir[k] - b[k]).abs() < 1e-9));
    }

    #[test]
    fn the_ball_goes_round_the_rim_onto_the_back() {
        let front = ball_point(0.0, 0.0);
        assert!((front[2] - 1.0).abs() < 1e-9);
        let rim = ball_point(1.0, 0.0);
        assert!(rim[2].abs() < 1e-9 && (rim[0] - 1.0).abs() < 1e-9);
        let back = ball_point(1.6, 0.0);
        assert!(back[2] < -0.5 && back[0] > 0.0);
        // Up on screen is up.
        assert!(ball_point(0.0, -0.8)[1] > 0.7);
    }

    #[test]
    fn each_side_is_its_own_nearest() {
        for s in Side::ALL {
            let mut c = cam();
            let (y, p) = s.angles();
            c.yaw = y;
            c.pitch = p;
            assert_eq!(Side::nearest(&c), s);
        }
    }

    fn viewer() -> (Viewer, Layout) {
        let mut v = crate::viewer::tests::viewer();
        v.update_surface();
        (v, Layout::new(1200, 900))
    }

    fn centre(l: &Layout) -> (f64, f64) {
        let r = l.surface;
        ((r.x + r.w / 2) as f64, (r.y + r.h / 2) as f64)
    }

    #[test]
    fn a_drag_turns_about_the_crosshair_and_a_right_drag_moves_the_view() {
        use crate::{Button, Mods};
        let (mut v, l) = viewer();
        let (x, y) = centre(&l);
        let r = l.surface;
        let at = |v: &Viewer| {
            let (px, py, _) = v.surface.camera.project(v.cursor, r.w, r.h);
            (px, py)
        };
        let before = at(&v);
        v.surface_down(&l, x, y, Button::Primary, Mods::default());
        v.surface_drag(x + 60.0, y + 300.0);
        v.surface_up();
        let after = at(&v);
        assert!((after.0 - before.0).abs() < 1e-6 && (after.1 - before.1).abs() < 1e-6);
        assert!(v.surface.camera.pitch.cos() < 0.0, "turned on over the top");
        // A right drag moves the crosshair's point with the pointer and
        // leaves the crosshair where it is.
        let cur = v.cursor;
        v.surface_down(&l, x, y, Button::Secondary, Mods::default());
        v.surface_drag(x + 40.0, y - 10.0);
        assert_eq!(v.surface_up(), Some(true));
        let moved = at(&v);
        assert!((moved.0 - after.0 - 40.0).abs() < 1e-6 && (moved.1 - after.1 + 10.0).abs() < 1e-6);
        assert_eq!(v.cursor, cur);
    }

    #[test]
    fn a_double_click_brings_the_point_to_the_middle() {
        let (mut v, l) = viewer();
        let _ = v.surface_image(l.surface);
        let (x, y) = centre(&l);
        let (x, y) = (x + 30.0, y - 20.0);
        assert!(v.recenter_3d(&l, x, y, true));
        let r = l.surface;
        let (px, py, _) = v.surface.camera.project(v.cursor, r.w, r.h);
        assert!((px - r.w as f64 / 2.0).abs() < 1e-6 && (py - r.h as f64 / 2.0).abs() < 1e-6);
        // Off the surface: nothing.
        let _ = v.surface_image(l.surface);
        assert!(!v.recenter_3d(&l, (r.x + 2) as f64, (r.y + 2) as f64, true));
    }

    #[test]
    fn looking_from_a_side_glides_there() {
        let (mut v, _) = viewer();
        v.look_from(Side::S, false);
        assert!(v.surface.solo.glide.is_some());
        v.finish_camera_glide();
        assert_eq!(Side::nearest(&v.surface.camera), Side::S);
        v.look_from(Side::L, true);
        assert!(v.surface.solo.glide.is_none());
        assert_eq!(Side::nearest(&v.surface.camera), Side::L);
        v.home_3d(true);
        assert_eq!(v.surface.camera, v.surface.home());
    }

    #[test]
    fn the_plane_knife_is_set_from_the_camera_tilts_and_comes_back() {
        use crate::{Button, Mods};
        let (mut v, l) = viewer();
        let whole = v.surface_image(l.surface).unwrap();
        v.set_cut_3d(Cut::Plane);
        v.wait_volume3d();
        let eye = v.surface.camera.eye();
        assert_eq!(v.knife(), eye);
        let cut = v.surface_image(l.surface).unwrap();
        assert_ne!(whole.rgba, cut.rgba, "the knife takes the front away");
        // Held by the head: turning the camera leaves it.
        v.surface.camera.orbit(50.0, 0.0);
        assert_eq!(v.knife(), eye);
        // ⇧ right drag tilts it, \ puts it back.
        let (x, y) = centre(&l);
        let shift = Mods {
            shift: true,
            alt: false,
        };
        v.surface_down(&l, x, y, Button::Secondary, shift);
        v.surface_drag(x + 50.0, y);
        v.surface_up();
        assert!(v.knife_tilted());
        v.reset_knife();
        assert!(!v.knife_tilted());
        // DEPTH moves the crosshair along the knife.
        let (d0, _) = v.knife_depth();
        v.nudge_knife(5);
        let (d1, _) = v.knife_depth();
        assert!((d0 - d1 - 5.0).abs() < 1e-6, "{d0} {d1}");
    }

    #[test]
    fn see_through_labels_change_the_picture() {
        let (mut v, l) = viewer();
        let solid = v.surface_image(l.surface).unwrap();
        v.set_opacity_3d(Some(0.3));
        let glass = v.surface_image(l.surface).unwrap();
        assert_ne!(solid.rgba, glass.rgba);
        v.set_opacity_3d(Some(1.0));
        assert!(!v.solo().see_through());
    }

    #[test]
    fn the_3d_look_is_remembered_and_comes_back() {
        let (mut v, _) = viewer();
        assert_eq!(v.memory_3d(), None);
        v.set_cut_3d(Cut::Plane);
        v.tilt_knife(30.0, 0.0);
        v.set_opacity_3d(Some(0.4));
        v.set_label_opacity(3, Some(0.75));
        let cam = v.surface.camera;
        v.solo_mut().light.set_with_camera(false, &cam);
        let m = v.memory_3d().unwrap();
        let json = serde_json::to_string(&m).unwrap();
        let back: Memory3d = serde_json::from_str(&json).unwrap();
        let (mut w, _) = viewer();
        w.restore_3d(Some(&back));
        assert_eq!(w.memory_3d(), Some(m));
        assert_eq!(w.cut_3d(), Cut::Plane);
        assert!(w.knife_tilted());
        w.restore_3d(None);
        assert_eq!(w.memory_3d(), None);
    }

    #[test]
    fn opacity_per_label_overrides_the_one_for_all() {
        let mut s = Solo::default();
        assert!(!s.see_through());
        s.opacity = Some(0.4);
        s.label_opacity.insert(7, 1.0);
        assert_eq!(s.opacity_of(3), 0.4);
        assert_eq!(s.opacity_of(7), 1.0);
        assert_eq!(s.opacity_of(0), 1.0);
        assert!(s.see_through());
    }
}

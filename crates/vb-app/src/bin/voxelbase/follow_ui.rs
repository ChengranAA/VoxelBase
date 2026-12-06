//! Following someone in a share (board ShareScope 04 A, 05 A): what of
//! our view goes to followers beyond the crosshair, centre and zoom (the
//! layout, the large view, the 4D frame, the window and colour map, and
//! which shared layers are shown), and taking theirs when we follow.
//! Tools, strokes and panels are never followed.

use super::*;

/// The view beyond the crosshair, as followers get it.
#[derive(Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct ViewLook {
    /// `Arrangement::name`.
    arrangement: String,
    /// `MainView::frame` (0–2 the slices, 3 the 3D view).
    main: usize,
    /// The active plane: 0 axial, 1 coronal, 2 sagittal.
    plane: usize,
    /// 4D: the frame shown, and whether it plays.
    frame: Option<usize>,
    playing: bool,
    window: (f32, f32),
    /// The window was set by hand: followers write W/L too (WindowLevel W5).
    window_set: bool,
    hot: bool,
    /// Shared layers by item id, and whether each is shown.
    layers: Vec<(u32, bool)>,
    /// The paired pane's own crosshair and centre when it is not linked
    /// (board PairView P6: followers take this, they do not judge again).
    pair_own: Option<([f64; 3], [f64; 3])>,
    /// The 3D view: whether it is on, its camera (target, yaw, pitch,
    /// radius) and what `laid.json` keeps of it (cut, light, opacity…).
    shown3d: bool,
    camera: Option<[f64; 6]>,
    view3d: Option<vb_app::solo3d::Memory3d>,
}

fn plane_index(p: Plane) -> usize {
    match p {
        Plane::Axial => 0,
        Plane::Coronal => 1,
        Plane::Sagittal => 2,
    }
}

fn plane_of(i: usize) -> Plane {
    match i {
        1 => Plane::Coronal,
        2 => Plane::Sagittal,
        _ => Plane::Axial,
    }
}

impl VoxelBase {
    /// The 3D camera: target, yaw, pitch, radius.
    pub(crate) fn camera_3d(&self) -> [f64; 6] {
        let c = self.viewer.surface.camera;
        [c.target[0], c.target[1], c.target[2], c.yaw, c.pitch, c.radius]
    }

    /// Our view beyond the crosshair, for followers.
    pub(crate) fn my_view_look(&self) -> String {
        let v = &self.viewer;
        // A layer shared from here has its item id; one shared with us, the
        // id it came in as.
        let layers = v
            .overlays
            .iter()
            .filter_map(|l| {
                let id = l
                    .given
                    .or_else(|| self.share.as_ref().and_then(|sh| sh.given_id(l.uid)))?;
                Some((id, l.visible))
            })
            .collect();
        let look = ViewLook {
            arrangement: self.arrangement.name().to_string(),
            main: self.main_view.frame(),
            plane: plane_index(v.active_plane),
            frame: self.fourd.as_ref().map(|f| f.frame),
            playing: self.fourd.as_ref().is_some_and(|f| f.playing),
            window: v.window,
            window_set: v.window_set,
            hot: v.colormap == Colormap::Hot,
            layers,
            pair_own: v.pair_own.map(|o| (o.cursor, o.pan)),
            shown3d: v.surface.shown,
            camera: v.surface.shown.then(|| self.camera_3d()),
            view3d: v.surface.shown.then(|| v.memory_3d()).flatten(),
        };
        serde_json::to_string(&look).unwrap_or_default()
    }

    /// Take the view of the one we follow.
    pub(crate) fn apply_view_look(&mut self, text: &str, cx: &mut Context<Self>) {
        let Ok(look) = serde_json::from_str::<ViewLook>(text) else {
            return;
        };
        if let Some(a) = vb_app::Arrangement::ALL
            .into_iter()
            .find(|a| a.name() == look.arrangement)
        {
            self.set_arrangement(a, cx);
        }
        let plane = plane_of(look.plane);
        self.viewer.active_plane = plane;
        self.main_view = if look.main == 3 {
            vb_app::MainView::Surface
        } else {
            vb_app::MainView::Slice(plane_of(look.main))
        };
        if let Some(t) = look.frame
            && self.fourd.as_ref().is_some_and(|f| f.frame != t)
        {
            self.fourd_set_frame(t);
        }
        if let Some(f) = &mut self.fourd {
            f.playing = look.playing;
        }
        if look.window.1 > look.window.0 {
            self.viewer.window = look.window;
            self.viewer.window_set = look.window_set;
        }
        self.viewer.colormap = if look.hot { Colormap::Hot } else { Colormap::Gray };
        if self.viewer.pair.is_some() {
            self.viewer.pair_own = look
                .pair_own
                .map(|(cursor, pan)| vb_app::PairOwn { cursor, pan });
        }
        for (id, shown) in look.layers {
            if let Some(l) = self.viewer.overlays.iter_mut().find(|l| l.given == Some(id)) {
                l.visible = shown;
            }
        }
        // 3D: on or off, then what it shows and from where; set only what
        // differs, so a follower's 3D is not rebuilt every frame.
        self.viewer.surface.shown = look.shown3d;
        if look.shown3d {
            if self.viewer.memory_3d() != look.view3d {
                self.viewer.restore_3d(look.view3d.as_ref());
            }
            if let Some([x, y, z, yaw, pitch, radius]) = look.camera {
                // A glide of ours would carry the camera off theirs.
                self.viewer.finish_camera_glide();
                let c = &mut self.viewer.surface.camera;
                c.target = [x, y, z];
                c.yaw = yaw;
                c.pitch = pitch;
                c.radius = radius;
            }
        }
        // What we took, to tell our own 3D moves from it (they stop the
        // following, as in the slices).
        let taken = look.shown3d.then(|| self.camera_3d()).filter(|_| look.camera.is_some());
        if let Some(s) = self.session.as_mut() {
            s.applied_camera = taken;
        }
        self.dirty = true;
        self.surface_dirty = true;
        cx.notify();
    }
}

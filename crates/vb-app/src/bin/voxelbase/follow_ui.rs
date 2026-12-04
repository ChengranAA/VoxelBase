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
        self.dirty = true;
        self.surface_dirty = true;
        cx.notify();
    }
}

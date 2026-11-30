//! The radial quick menu: a ring that opens at the pointer with a brush
//! size dial and user-chosen action slots.
//!
//! Geometry (logical px from the ring's centre, angles clockwise from +x
//! with y down, as on screen):
//!
//! * centre disc (r < [`CENTER_R`]): the active label; click = next label
//! * dial ([`DIAL_R0`]..[`DIAL_R1`]), a 270° arc open at the bottom: brush
//!   radius on a log scale from [`MIN_RADIUS`] to [`MAX_RADIUS`] mm
//! * slot ring ([`SLOT_R0`]..[`SLOT_R1`]): 8 sectors of 45° starting at the
//!   top; the bottom one is the settings gear, the other 7 are slots
//!
//! The model is UI-free; the shell draws it and forwards pointer positions.

use std::path::{Path, PathBuf};

use crate::edit::{BrushKind, Tool};
use crate::viewer::Viewer;

pub const RING_R: f64 = 128.0;
pub const CENTER_R: f64 = 44.0;
pub const DIAL_R0: f64 = 50.0;
pub const DIAL_R1: f64 = 72.0;
pub const SLOT_R0: f64 = 76.0;
pub const SLOT_R1: f64 = RING_R;
/// Slot centres sit here.
pub const SLOT_R: f64 = 101.0;
pub const SLOTS: usize = 7;
pub const MIN_RADIUS: f64 = 0.2;
pub const MAX_RADIUS: f64 = 15.0;
/// The dial starts bottom-left and sweeps 270° clockwise.
pub const DIAL_START_DEG: f64 = 135.0;
pub const DIAL_SWEEP_DEG: f64 = 270.0;

/// What a slot does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickAction {
    Tool(Tool),
    ToggleErase,
    ToggleThreeD,
    ToggleKeepOthers,
    Undo,
    Redo,
    Interpolate,
    NewLabel,
    ToggleLayers,
    ToggleLabels,
    ToggleSurface,
    ResetTilt,
    ResetView,
    NextConflict,
    TopologyCheck,
    AddNote,
}

impl QuickAction {
    pub const ALL: [QuickAction; 23] = [
        QuickAction::Tool(Tool::Navigate),
        QuickAction::Tool(Tool::Paint(BrushKind::Sphere)),
        QuickAction::Tool(Tool::Paint(BrushKind::Adaptive)),
        QuickAction::Tool(Tool::Paint(BrushKind::Geodesic)),
        QuickAction::Tool(Tool::Grow),
        QuickAction::Tool(Tool::Shrink),
        QuickAction::Tool(Tool::Fill),
        QuickAction::Tool(Tool::Lasso),
        QuickAction::ToggleErase,
        QuickAction::ToggleThreeD,
        QuickAction::ToggleKeepOthers,
        QuickAction::Undo,
        QuickAction::Redo,
        QuickAction::Interpolate,
        QuickAction::NewLabel,
        QuickAction::ToggleLayers,
        QuickAction::ToggleLabels,
        QuickAction::ToggleSurface,
        QuickAction::ResetTilt,
        QuickAction::ResetView,
        QuickAction::NextConflict,
        QuickAction::TopologyCheck,
        QuickAction::AddNote,
    ];

    /// Stable name used in the settings file.
    pub fn code(self) -> &'static str {
        match self {
            QuickAction::Tool(Tool::Navigate) => "navigate",
            QuickAction::Tool(Tool::Paint(BrushKind::Sphere)) => "brush",
            QuickAction::Tool(Tool::Paint(BrushKind::Adaptive)) => "adaptive",
            QuickAction::Tool(Tool::Paint(BrushKind::Geodesic)) => "geodesic",
            QuickAction::Tool(Tool::Grow) => "grow",
            QuickAction::Tool(Tool::Shrink) => "shrink",
            QuickAction::Tool(Tool::Fill) => "fill",
            QuickAction::Tool(Tool::Lasso) => "lasso",
            QuickAction::ToggleErase => "erase",
            QuickAction::ToggleThreeD => "3d",
            QuickAction::ToggleKeepOthers => "keep-others",
            QuickAction::Undo => "undo",
            QuickAction::Redo => "redo",
            QuickAction::Interpolate => "interpolate",
            QuickAction::NewLabel => "new-label",
            QuickAction::ToggleLayers => "layers",
            QuickAction::ToggleLabels => "labels",
            QuickAction::ToggleSurface => "surface",
            QuickAction::ResetTilt => "reset-tilt",
            QuickAction::ResetView => "reset-view",
            QuickAction::NextConflict => "next-conflict",
            QuickAction::TopologyCheck => "topology",
            QuickAction::AddNote => "note",
        }
    }

    pub fn parse(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.code() == code)
    }

    pub fn name(self) -> &'static str {
        match self {
            QuickAction::Tool(Tool::Navigate) => "导航",
            QuickAction::Tool(Tool::Paint(BrushKind::Sphere)) => "画笔",
            QuickAction::Tool(Tool::Paint(BrushKind::Adaptive)) => "自适应",
            QuickAction::Tool(Tool::Paint(BrushKind::Geodesic)) => "测地线",
            QuickAction::Tool(Tool::Grow) => "外推",
            QuickAction::Tool(Tool::Shrink) => "内收",
            QuickAction::Tool(Tool::Fill) => "填充",
            QuickAction::Tool(Tool::Lasso) => "套索",
            QuickAction::ToggleErase => "擦除",
            QuickAction::ToggleThreeD => "2D/3D",
            QuickAction::ToggleKeepOthers => "保护",
            QuickAction::Undo => "撤销",
            QuickAction::Redo => "重做",
            QuickAction::Interpolate => "插值",
            QuickAction::NewLabel => "新标签",
            QuickAction::ToggleLayers => "分层",
            QuickAction::ToggleLabels => "标签层",
            QuickAction::ToggleSurface => "3D",
            QuickAction::ResetTilt => "复位斜切",
            QuickAction::ResetView => "复位视图",
            QuickAction::NextConflict => "下一冲突",
            QuickAction::TopologyCheck => "拓扑",
            QuickAction::AddNote => "记录",
        }
    }

    /// The short English name (the ring has room for a word or two).
    pub fn english(self) -> &'static str {
        match self {
            QuickAction::Tool(Tool::Navigate) => "Navigate",
            QuickAction::Tool(Tool::Paint(BrushKind::Sphere)) => "Brush",
            QuickAction::Tool(Tool::Paint(BrushKind::Adaptive)) => "Adaptive",
            QuickAction::Tool(Tool::Paint(BrushKind::Geodesic)) => "Geodesic",
            QuickAction::Tool(Tool::Grow) => "Grow",
            QuickAction::Tool(Tool::Shrink) => "Shrink",
            QuickAction::Tool(Tool::Fill) => "Fill",
            QuickAction::Tool(Tool::Lasso) => "Lasso",
            QuickAction::ToggleErase => "Erase",
            QuickAction::ToggleThreeD => "2D/3D",
            QuickAction::ToggleKeepOthers => "Protect",
            QuickAction::Undo => "Undo",
            QuickAction::Redo => "Redo",
            QuickAction::Interpolate => "Interpolate",
            QuickAction::NewLabel => "New label",
            QuickAction::ToggleLayers => "Layers",
            QuickAction::ToggleLabels => "Labels",
            QuickAction::ToggleSurface => "3D",
            QuickAction::ResetTilt => "Untilt",
            QuickAction::ResetView => "Reset view",
            QuickAction::NextConflict => "Conflict",
            QuickAction::TopologyCheck => "Topology",
            QuickAction::AddNote => "Note",
        }
    }

    /// Icon (see the shell's icon set).
    pub fn icon(self) -> &'static str {
        match self {
            QuickAction::Tool(Tool::Navigate) => "nav",
            QuickAction::Tool(Tool::Paint(BrushKind::Sphere)) => "brush",
            QuickAction::Tool(Tool::Paint(BrushKind::Adaptive)) => "adapt",
            QuickAction::Tool(Tool::Paint(BrushKind::Geodesic)) => "geo",
            QuickAction::Tool(Tool::Grow) => "grow",
            QuickAction::Tool(Tool::Shrink) => "shrink",
            QuickAction::Tool(Tool::Fill) => "fill",
            QuickAction::Tool(Tool::Lasso) => "lasso",
            QuickAction::ToggleErase => "erase",
            QuickAction::ToggleThreeD => "dim",
            QuickAction::ToggleKeepOthers => "lock",
            QuickAction::Undo => "undo",
            QuickAction::Redo => "redo",
            QuickAction::Interpolate => "interp",
            QuickAction::NewLabel => "plus",
            QuickAction::ToggleLayers => "layers",
            QuickAction::ToggleLabels => "labels",
            QuickAction::ToggleSurface => "cube",
            QuickAction::ResetTilt => "tilt",
            QuickAction::ResetView => "fit",
            QuickAction::NextConflict => "conflict",
            QuickAction::TopologyCheck => "topology",
            QuickAction::AddNote => "note",
        }
    }

    /// Whether the action is a mode that is currently on (drawn highlighted).
    pub fn is_on(self, v: &Viewer) -> bool {
        match self {
            QuickAction::Tool(t) => v.edit.tool == t,
            QuickAction::ToggleErase => v.edit.erase,
            QuickAction::ToggleThreeD => v.edit.three_d,
            QuickAction::ToggleKeepOthers => !v.edit.overwrite,
            QuickAction::ToggleLayers => v.layers_shown(),
            QuickAction::ToggleLabels => v.show_labels,
            QuickAction::ToggleSurface => v.surface.shown,
            _ => false,
        }
    }

    /// Do it. Returns whether the viewer changed. `AddNote` is handled by
    /// the shell (it needs text input) and returns false here.
    pub fn apply(self, v: &mut Viewer) -> bool {
        match self {
            QuickAction::Tool(t) => v.edit.tool = t,
            QuickAction::ToggleErase => v.edit.erase = !v.edit.erase,
            QuickAction::ToggleThreeD => v.edit.three_d = !v.edit.three_d,
            QuickAction::ToggleKeepOthers => v.edit.overwrite = !v.edit.overwrite,
            QuickAction::Undo => return v.undo(),
            QuickAction::Redo => return v.redo(),
            QuickAction::Interpolate => {
                return v.interpolate_label().is_some() || v.notice.is_some();
            }
            QuickAction::NewLabel => return v.add_label(None).is_some(),
            QuickAction::ToggleLayers => v.toggle_layers(),
            QuickAction::ToggleLabels => v.show_labels = !v.show_labels,
            QuickAction::ToggleSurface => v.surface.shown = !v.surface.shown,
            QuickAction::ResetTilt => v.reset_all_tilts(),
            QuickAction::ResetView => v.reset_view(),
            QuickAction::NextConflict => return v.next_conflict(),
            QuickAction::TopologyCheck => return v.next_topology_issue(),
            QuickAction::AddNote => return false,
        }
        true
    }
}

/// Where a point falls on the ring.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hit {
    Center,
    /// Position along the dial, 0 (start) to 1 (end).
    Dial(f64),
    Slot(usize),
    Settings,
    /// Inside the ring but on no control.
    Ring,
    Outside,
}

/// Angle (degrees, 0..360, clockwise from +x on screen) of slot `i`'s centre.
/// Sectors go clockwise from the top; the bottom sector (index 4 of 8) is
/// the settings gear.
pub fn slot_angle(i: usize) -> f64 {
    let sector = if i < 4 { i } else { i + 1 };
    (270.0 + 45.0 * sector as f64) % 360.0
}

pub const SETTINGS_ANGLE: f64 = 90.0;

pub fn hit(dx: f64, dy: f64) -> Hit {
    let d = dx.hypot(dy);
    let a = dy.atan2(dx).to_degrees().rem_euclid(360.0);
    if d < CENTER_R {
        return Hit::Center;
    }
    if (DIAL_R0..=DIAL_R1).contains(&d) {
        let t = (a - DIAL_START_DEG).rem_euclid(360.0) / DIAL_SWEEP_DEG;
        return if t <= 1.0 { Hit::Dial(t) } else { Hit::Ring };
    }
    if (SLOT_R0..=SLOT_R1).contains(&d) {
        // Nearest of the 8 sector centres.
        let sector = ((a - 270.0).rem_euclid(360.0) / 45.0).round() as usize % 8;
        return match sector {
            4 => Hit::Settings,
            s if s < 4 => Hit::Slot(s),
            s => Hit::Slot(s - 1),
        };
    }
    if d <= RING_R { Hit::Ring } else { Hit::Outside }
}

/// Brush radius (mm) at dial position `t` (log scale).
pub fn dial_radius(t: f64) -> f64 {
    MIN_RADIUS * (MAX_RADIUS / MIN_RADIUS).powf(t.clamp(0.0, 1.0))
}

/// Dial position of brush radius `r`.
pub fn dial_position(r: f64) -> f64 {
    ((r.clamp(MIN_RADIUS, MAX_RADIUS) / MIN_RADIUS).ln() / (MAX_RADIUS / MIN_RADIUS).ln())
        .clamp(0.0, 1.0)
}

/// The user's slot assignment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickMenu {
    pub slots: [QuickAction; SLOTS],
}

impl Default for QuickMenu {
    fn default() -> Self {
        Self {
            slots: [
                QuickAction::Tool(Tool::Paint(BrushKind::Sphere)),
                QuickAction::Tool(Tool::Paint(BrushKind::Adaptive)),
                QuickAction::Tool(Tool::Fill),
                QuickAction::ToggleThreeD,
                QuickAction::ToggleErase,
                QuickAction::Undo,
                QuickAction::Tool(Tool::Navigate),
            ],
        }
    }
}

impl QuickMenu {
    /// One action code per line; unknown lines are ignored, missing slots
    /// keep their defaults.
    pub fn parse(text: &str) -> Self {
        let mut m = Self::default();
        for (slot, line) in m.slots.iter_mut().zip(
            text.lines()
                .filter(|l| !l.trim().is_empty() && !l.starts_with('#')),
        ) {
            if let Some(a) = QuickAction::parse(line.trim()) {
                *slot = a;
            }
        }
        m
    }

    pub fn to_text(&self) -> String {
        let mut s =
            String::from("# VoxelBase quick menu: one action per slot, clockwise from the top\n");
        for a in &self.slots {
            s += a.code();
            s.push('\n');
        }
        s
    }

    /// Settings file: `$VOXELBASE_CONFIG`, `$XDG_CONFIG_HOME/voxelbase`
    /// or `~/.config/voxelbase`, then `quick-menu.txt`.
    pub fn default_path() -> PathBuf {
        let dir = std::env::var_os("VOXELBASE_CONFIG")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("XDG_CONFIG_HOME").map(|p| PathBuf::from(p).join("voxelbase"))
            })
            .or_else(|| {
                std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/voxelbase"))
            })
            .unwrap_or_else(|| PathBuf::from("."));
        dir.join("quick-menu.txt")
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .map(|t| Self::parse(&t))
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(path, self.to_text())
    }
}

/// An open ring: where it is and what the pointer is doing.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenMenu {
    /// Centre, logical px in the window.
    pub center: (f64, f64),
    pub hover: Hit,
    /// Dragging the dial.
    pub dialing: bool,
    /// Customising: the slot being reassigned, if any.
    pub editing: Option<Option<usize>>,
}

impl OpenMenu {
    /// Open at `(x, y)`, kept fully inside a `w`×`h` window.
    pub fn at(x: f64, y: f64, w: f64, h: f64) -> Self {
        let m = RING_R + 4.0;
        Self {
            center: (x.clamp(m, (w - m).max(m)), y.clamp(m, (h - m).max(m))),
            hover: Hit::Center,
            dialing: false,
            editing: None,
        }
    }

    pub fn hit(&self, x: f64, y: f64) -> Hit {
        hit(x - self.center.0, y - self.center.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_of_the_ring() {
        assert_eq!(hit(0.0, 0.0), Hit::Center);
        assert_eq!(hit(0.0, -SLOT_R), Hit::Slot(0), "top");
        assert_eq!(hit(SLOT_R, 0.0), Hit::Slot(2), "right");
        assert_eq!(hit(0.0, SLOT_R), Hit::Settings, "bottom");
        assert_eq!(hit(-SLOT_R, 0.0), Hit::Slot(5), "left");
        assert_eq!(hit(500.0, 0.0), Hit::Outside);
        for i in 0..SLOTS {
            let a = slot_angle(i).to_radians();
            assert_eq!(
                hit(SLOT_R * a.cos(), SLOT_R * a.sin()),
                Hit::Slot(i),
                "slot {i} centre"
            );
        }
        // Dial: starts bottom-left, passes the left at a third, ends bottom-right.
        let r = (DIAL_R0 + DIAL_R1) / 2.0;
        let at = |deg: f64| hit(r * deg.to_radians().cos(), r * deg.to_radians().sin());
        match at(135.5) {
            Hit::Dial(t) => assert!(t < 0.01),
            h => panic!("{h:?}"),
        }
        match at(225.0) {
            Hit::Dial(t) => assert!((t - 1.0 / 3.0).abs() < 1e-9),
            h => panic!("{h:?}"),
        }
        match at(44.5) {
            Hit::Dial(t) => assert!(t > 0.99),
            h => panic!("{h:?}"),
        }
        assert_eq!(at(90.0), Hit::Ring, "the dial is open at the bottom");
    }

    #[test]
    fn dial_is_logarithmic_and_invertible() {
        assert!((dial_radius(0.0) - MIN_RADIUS).abs() < 1e-12);
        assert!((dial_radius(1.0) - MAX_RADIUS).abs() < 1e-9);
        for r in [0.2, 0.7, 1.5, 4.0, 15.0] {
            assert!((dial_radius(dial_position(r)) - r).abs() < 1e-9);
        }
        // Equal steps multiply the radius by the same factor.
        let (a, b, c) = (dial_radius(0.2), dial_radius(0.4), dial_radius(0.6));
        assert!((b / a - c / b).abs() < 1e-9);
    }

    #[test]
    fn settings_roundtrip_and_tolerate_junk() {
        let mut m = QuickMenu::default();
        m.slots[3] = QuickAction::Interpolate;
        m.slots[6] = QuickAction::AddNote;
        assert_eq!(QuickMenu::parse(&m.to_text()), m);
        let partial = QuickMenu::parse("# hi\nlasso\nnonsense\n");
        assert_eq!(partial.slots[0], QuickAction::Tool(Tool::Lasso));
        assert_eq!(
            partial.slots[1],
            QuickMenu::default().slots[1],
            "unknown codes keep the default"
        );
        for a in QuickAction::ALL {
            assert_eq!(QuickAction::parse(a.code()), Some(a));
        }
        let dir = std::env::temp_dir().join(format!("vb-quick-{}", std::process::id()));
        let p = dir.join("q.txt");
        m.save(&p).unwrap();
        assert_eq!(QuickMenu::load(&p), m);
        assert_eq!(QuickMenu::load(&dir.join("missing")), QuickMenu::default());
    }

    #[test]
    fn opening_stays_inside_the_window() {
        let m = OpenMenu::at(5.0, 890.0, 1200.0, 900.0);
        assert!(m.center.0 - RING_R >= 0.0 && m.center.1 + RING_R <= 900.0);
        let m = OpenMenu::at(600.0, 400.0, 1200.0, 900.0);
        assert_eq!(m.center, (600.0, 400.0));
        assert_eq!(m.hit(600.0, 400.0 - SLOT_R), Hit::Slot(0));
    }

    #[test]
    fn actions_change_the_viewer() {
        let mut v = crate::viewer::tests::viewer();
        assert!(QuickAction::Tool(Tool::Lasso).apply(&mut v));
        assert!(QuickAction::Tool(Tool::Lasso).is_on(&v));
        assert!(QuickAction::ToggleThreeD.apply(&mut v));
        assert!(v.edit.three_d && QuickAction::ToggleThreeD.is_on(&v));
        assert!(QuickAction::NewLabel.apply(&mut v));
        assert_eq!(v.edit.label, 4);
        assert!(!QuickAction::Undo.apply(&mut v), "nothing to undo");
        assert!(!QuickAction::AddNote.apply(&mut v), "handled by the shell");
        assert!(QuickAction::ToggleSurface.apply(&mut v));
        assert!(!v.surface.shown);
    }
}

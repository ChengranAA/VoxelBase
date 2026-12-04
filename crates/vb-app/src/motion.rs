//! The motion catalog: one spec card for every animation in the interface
//! (docs/design/motion.md §1), and the checks that hold animations to it.
//!
//! The shell takes its lengths and curves from these cards, so the table
//! in motion.md (generated from [`CATALOG`] by `tests/motion_catalog.rs`)
//! cannot drift from what runs. The checks ([`jumps`], [`last_change`])
//! work on any function of time, so the same code tests a pure `look(t)`
//! now and a recorded frame trace later.

use crate::ease::{Curve, GLIDE, LEAVE, SETTLE, STAGGER};
use crate::rhythm::{Motif, TEMPO};

/// What an animation is for; decides which curve it may use (rule M3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Something appears: SETTLE.
    Enter,
    /// Something goes: LEAVE.
    Exit,
    /// Something changes place: GLIDE.
    Move,
    /// A whole screen changes: a sequence of the three curves, or a fold.
    Scene,
    /// Direct feedback to the pointer (hover, touch).
    Respond,
    /// A rhythm motif marking an event (ARRIVE, CADENCE, NOTICE, BREATH).
    Phrase,
    /// Runs on its own while nobody works; gives way to any input.
    Ambient,
}

/// How progress runs over time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// One of the three speed curves.
    Curve(Curve),
    /// Progress at a steady pace (reversible from anywhere), each piece
    /// on its own window of it with this curve (the standard form of a
    /// reversible animation; user 2026-11-30).
    Fold(Curve),
    /// Follows its target as a critically damped spring that settles in
    /// the card's length: turned round part-way it keeps its position and
    /// speed (no jump, no hard stop), for feedback that the pointer can
    /// interrupt often (user 2026-12-01: the row lens stuttered).
    Follow,
    /// Several pieces, each on a standard curve, staggered.
    Sequence,
    /// A rhythm motif (`vb_app::rhythm`).
    Motif(Motif),
    /// Its own function of time (named for the record).
    Custom(&'static str),
}

/// What input does to it while it runs (rule M6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interrupt {
    /// Jumps to its end state.
    Finish,
    /// Turns round from where it is, through the same states.
    Reverse,
    /// Starts over towards the new target (the visible state jumps).
    Restart,
    /// Plays on; input neither stops it nor waits for it.
    Runs,
    /// Input is ignored until (part of) it has played.
    Blocks,
    /// Ambient: fades away at once.
    GiveWay,
}

/// What it does when motion is reduced or off (rule M11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reduced {
    /// Shows the end state at once.
    End,
    /// Does not appear at all.
    Off,
}

/// A spec card.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spec {
    pub id: &'static str,
    pub role: Role,
    pub shape: Shape,
    /// Length in beats (for a loop: one cycle).
    pub beats: f64,
    pub looping: bool,
    /// What moves, from what to what.
    pub props: &'static str,
    pub interrupt: Interrupt,
    pub reduced: Reduced,
    /// What starts it.
    pub trigger: &'static str,
}

impl Spec {
    /// Length in seconds.
    pub fn secs(&self) -> f64 {
        self.beats * TEMPO.beat()
    }
}

/// Seconds as beats (for cards whose length was first set in seconds).
const fn beats(secs: f64) -> f64 {
    secs / 0.625
}

const S: f64 = 1.0 / 16.0; // STAGGER in beats

pub const SCENE_ENTER: Spec = Spec {
    id: "scene.enter",
    role: Role::Scene,
    shape: Shape::Sequence,
    // Start content leaves (LEAVE), then four pieces arrive a stagger
    // apart (SETTLE).
    beats: LEAVE.beats + 3.0 * S + SETTLE.beats,
    looping: false,
    props: "start content o 1>0 + offset; chrome o 0>1 from its side; images cut in",
    interrupt: Interrupt::Runs,
    reduced: Reduced::End,
    trigger: "open an image from the start screen",
};

pub const SCENE_LEAVE: Spec = Spec {
    id: "scene.leave",
    role: Role::Scene,
    shape: Shape::Sequence,
    beats: LEAVE.beats + 2.0 * S + 2.0 * S + SETTLE.beats,
    looping: false,
    props: "chrome o 1>0 to its side; images cut out; start content o 0>1",
    interrupt: Interrupt::Blocks,
    reduced: Reduced::End,
    trigger: "workspace menu: back to start",
};

pub const MARK_GLIDE: Spec = Spec {
    id: "mark.glide",
    role: Role::Move,
    shape: Shape::Curve(GLIDE),
    beats: 5.0 / 8.0,
    looping: false,
    props: "wordmark place and size, start screen <> header",
    interrupt: Interrupt::Runs,
    reduced: Reduced::End,
    trigger: "scene.enter / scene.leave",
};

pub const TAB_GLIDE: Spec = Spec {
    id: "tab.glide",
    role: Role::Move,
    shape: Shape::Curve(GLIDE),
    beats: GLIDE.beats,
    looping: false,
    props: "page tab highlight x, old tab > new tab; both labels' colour",
    interrupt: Interrupt::Restart,
    reduced: Reduced::End,
    trigger: "open another inspector page",
};

pub const ROW_ARRIVE: Spec = Spec {
    id: "row.arrive",
    role: Role::Enter,
    shape: Shape::Curve(SETTLE),
    beats: SETTLE.beats,
    looping: false,
    props: "new navigator row o 0>1, dy 6>0 px; rows a quarter beat apart",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "a rescan finds new files",
};

pub const PAGE_RISE: Spec = Spec {
    id: "page.rise",
    role: Role::Enter,
    shape: Shape::Curve(SETTLE),
    beats: SETTLE.beats,
    looping: false,
    props: "page content o 0>1, dy 6>0 px",
    interrupt: Interrupt::Runs,
    reduced: Reduced::End,
    trigger: "open an inspector page",
};

pub const FILES_OPEN: Spec = Spec {
    id: "files.open",
    role: Role::Enter,
    shape: Shape::Curve(SETTLE),
    // The panel settles in half a beat; the seeded status dots take the
    // rest of the beat.
    beats: 1.0,
    looping: false,
    props: "files panel o 0>1, dy 6>0 px; group dots brighten and fall back",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "toggle the files panel",
};

pub const FILES_CLOSE: Spec = Spec {
    id: "files.close",
    role: Role::Exit,
    shape: Shape::Curve(LEAVE),
    beats: LEAVE.beats,
    looping: false,
    props: "files panel o 1>0, dy 0>6 px",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "toggle the files panel",
};

pub const FOLD: Spec = Spec {
    id: "fold.compact",
    role: Role::Scene,
    shape: Shape::Fold(GLIDE),
    beats: beats(0.3),
    looping: false,
    props: "workspace chrome o 1>0 to its side; images cut at 0.35; compact screen from 0.5",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "window crosses the workspace's minimum size",
};

pub const COMPACT_ARRIVE: Spec = Spec {
    id: "compact.arrive",
    role: Role::Scene,
    shape: Shape::Sequence,
    beats: beats(0.75),
    looping: false,
    props: "wordmark dots gather along seeded 3D paths (GLIDE), then settle (SETTLE)",
    interrupt: Interrupt::Runs,
    reduced: Reduced::End,
    trigger: "workspace opens already too small",
};

pub const COMPACT_WAIT: Spec = Spec {
    id: "compact.wait",
    role: Role::Ambient,
    shape: Shape::Custom("linear fade in 0.6 s after 1.2 s quiet; out 0.15 s"),
    beats: 2.0,
    looping: true,
    props: "light running along the missing scale dots; a sweep across the wordmark",
    interrupt: Interrupt::GiveWay,
    reduced: Reduced::Off,
    trigger: "1.2 s without input on the compact screen",
};

pub const DOT_HOVER: Spec = Spec {
    id: "dots.hover",
    role: Role::Respond,
    shape: Shape::Custom("cubic ease-out 1-(1-p)^3"),
    beats: beats(0.12),
    looping: false,
    props: "hovered row of dots gain 0.45>1, spread",
    interrupt: Interrupt::Restart,
    reduced: Reduced::End,
    trigger: "pointer over a row of dots",
};

pub const MENU_DOTS: Spec = Spec {
    id: "menu.dots",
    role: Role::Respond,
    shape: Shape::Custom("linear per dot, 0.28 s each, 0.06 s apart"),
    beats: beats(0.42),
    looping: false,
    props: "workspace menu item dots' form",
    interrupt: Interrupt::Restart,
    reduced: Reduced::Off,
    trigger: "pointer over a workspace menu item",
};

pub const WORDMARK_HOVER: Spec = Spec {
    id: "wordmark.hover",
    role: Role::Respond,
    shape: Shape::Custom("scramble, Life, resolve; letters back in 0.35 s"),
    beats: beats(crate::wordmark::CYCLE),
    looping: true,
    props: "wordmark dots",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::Off,
    trigger: "pointer over the wordmark",
};

pub const FILL_TOUCH: Spec = Spec {
    id: "fill.touch",
    role: Role::Respond,
    shape: Shape::Custom("gaussian nudge decaying over its life"),
    beats: 1.0,
    looping: false,
    props: "reserve-area dots nudged up to 2.4 px and brightened near the pointer",
    interrupt: Interrupt::Runs,
    reduced: Reduced::Off,
    trigger: "pointer moves over the reserve area",
};

pub const START_WAVES: Spec = Spec {
    id: "start.waves",
    role: Role::Ambient,
    shape: Shape::Custom("seeded ripples from the wordmark's last dots"),
    beats: 4.0,
    looping: true,
    props: "start screen surface dots' brightness",
    interrupt: Interrupt::Runs,
    reduced: Reduced::Off,
    trigger: "start screen shown",
};

pub const ARRIVE: Spec = Spec {
    id: "motif.arrive",
    role: Role::Phrase,
    shape: Shape::Motif(Motif::Arrive),
    beats: 2.0,
    looping: false,
    props: "dots light from the centre by seeded delays; title strip run",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "a new image first on screen",
};

pub const CADENCE: Spec = Spec {
    id: "motif.cadence",
    role: Role::Phrase,
    shape: Shape::Motif(Motif::Cadence),
    beats: 3.0,
    looping: false,
    props: "one ripple outwards from the trigger, then quiet",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "save, commit, export",
};

pub const NOTICE: Spec = Spec {
    id: "motif.notice",
    role: Role::Phrase,
    shape: Shape::Motif(Motif::Notice),
    beats: 2.0,
    looping: false,
    props: "one red dot grows once and falls back",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "@mention, conflict, error",
};

pub const BREATH: Spec = Spec {
    id: "motif.breath",
    role: Role::Phrase,
    shape: Shape::Motif(Motif::Breath),
    // The shell's waiting wave passes once every two beats.
    beats: 2.0,
    looping: true,
    props: "a slow wave along a strip; the front is the progress when known",
    interrupt: Interrupt::Runs,
    reduced: Reduced::End,
    trigger: "waiting for a computation",
};

pub const DRIFT: Spec = Spec {
    id: "motif.drift",
    role: Role::Ambient,
    shape: Shape::Motif(Motif::Drift),
    beats: 8.0,
    looping: true,
    props: "background dots drift by 5-20 %",
    interrupt: Interrupt::GiveWay,
    reduced: Reduced::Off,
    trigger: "30 s without input",
};

pub const CRUMB_LEAVE: Spec = Spec {
    id: "crumb.leave",
    role: Role::Phrase,
    shape: Shape::Motif(Motif::Leave),
    beats: 1.0,
    looping: false,
    props: "old file name's letters in the header o 1>0 in a seeded order; then ARRIVE",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "another file replaces the open one",
};

pub const REVERT: Spec = Spec {
    id: "revert.flash",
    role: Role::Phrase,
    shape: Shape::Custom("undo: lit row goes out dot by dot; redo: in dot by dot, then out"),
    beats: 1.0,
    looping: false,
    props: "a row of 2 px dots on the title strip of each pane whose slice changed",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "undo or redo",
};

pub const WORDMARK_IDLE: Spec = Spec {
    id: "wordmark.idle",
    role: Role::Ambient,
    shape: Shape::Custom("the hover animation once, up to its resolve"),
    // The hover animation resolves at 3.2 beats; on the sixteenth after.
    beats: 3.25,
    looping: false,
    props: "header wordmark dots",
    interrupt: Interrupt::GiveWay,
    reduced: Reduced::Off,
    trigger: "4 beats into the idle drift, then every 96 beats",
};

pub const CARD_ROWS: Spec = Spec {
    id: "card.rows",
    role: Role::Respond,
    shape: Shape::Follow,
    beats: SETTLE.beats,
    looping: false,
    props: "image card: row under the pointer scale 1>1.28 from its left edge, neighbours 1>1.08; its detail o 0>1",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "pointer over a row of the image card",
};

pub const LAYOUT_BAR: Spec = Spec {
    id: "layout.bar",
    role: Role::Respond,
    shape: Shape::Follow,
    beats: SETTLE.beats,
    looping: false,
    props: "layout bar: the other layouts' glyphs open leftwards from the current one, width 0>26 px, o 0>1; the hairline frame o 0>0.12",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "pointer over the layout glyph in the header",
};

pub const SWAP_LIFT: Spec = Spec {
    id: "swap.lift",
    role: Role::Respond,
    shape: Shape::Follow,
    beats: 2.0 * S,
    looping: false,
    props: "a view's strip picked up: its frame o 1>0.45; the name tag at the pointer o 0>1",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "a view's title strip pressed and moved 4 px",
};

pub const SWAP_TARGET: Spec = Spec {
    id: "swap.target",
    role: Role::Respond,
    shape: Shape::Follow,
    beats: 2.0 * S,
    looping: false,
    props: "the frame the strip would swap with: border 0.08>0.6, landing outline o 0>1",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "a dragged strip over a frame it swaps with",
};

pub const SWAP_GLIDE: Spec = Spec {
    id: "swap.glide",
    role: Role::Move,
    shape: Shape::Curve(GLIDE),
    beats: GLIDE.beats,
    looping: false,
    props: "the two frames slide to each other's place and size, each carrying the image it has, scaled (soft when enlarged, never dark); drawn sharp on landing",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "a strip dropped on a frame it swaps with; 3D turned on or off (its frame grows from the bottom, the others make room)",
};

pub const SWAP_RETURN: Spec = Spec {
    id: "swap.return",
    role: Role::Exit,
    shape: Shape::Curve(LEAVE),
    beats: LEAVE.beats,
    looping: false,
    props: "the name tag slides back to its strip, o 1>0; the frame o 0.45>1",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "a strip dropped where it swaps with nothing",
};

pub const D3_FOLD: Spec = Spec {
    id: "d3.fold",
    role: Role::Respond,
    shape: Shape::Follow,
    beats: SETTLE.beats,
    looping: false,
    props: "3D card: its height between the closed line and the options; the line o 1>0; the options o 0>1, dy 6>0 px, one after another; closing on a stiffer spring",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "3D turned on or off (S, or the switch on the 3D card)",
};

/// The threshold's details opening under THRESHOLD (board ThreshMore 05
/// A): the thin line grows first, the rows drop in one after another.
pub const THRESH_MORE: Spec = Spec {
    id: "thresh.more",
    role: Role::Respond,
    shape: Shape::Follow,
    beats: SETTLE.beats,
    looping: false,
    props: "LAYERS details: height 0>rows, the thin line 0>rows; each row o 0>1, dy -4>0 px, one after another; closing on a stiffer spring",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "THRESHOLD pressed on the LAYERS page",
};

/// The inspector column folding to its rail and back (board Column A):
/// its cards leave first, then the views glide wider; the rail settles in
/// last. A spring, so a second press turns it round where it is.
pub const COLUMN_FOLD: Spec = Spec {
    id: "column.fold",
    role: Role::Respond,
    shape: Shape::Follow,
    beats: 0.75,
    looping: false,
    props: "inspector cards o 1>0, dx 0>16 px (first 0.5); views widen to the rail; rail o 0>1 (from 0.5)",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "⇧`, the dot in the gap beside the inspector, or a click on the folded rail (board Column A)",
};

/// The fold handle in the gap beside the inspector under the pointer: the
/// dot brightens over a soft halo (board Column A).
pub const COLUMN_HANDLE: Spec = Spec {
    id: "column.handle",
    role: Role::Respond,
    shape: Shape::Follow,
    beats: SETTLE.beats,
    looping: false,
    props: "fold handle, five dots: colour 0.3>1 white, halo o 0>1",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "pointer over the gap between the views and the inspector",
};

/// The 3D camera on its way to a new view (board Solo3D 01 A).
pub const VIEW3D_GLIDE: Spec = Spec {
    id: "view3d.glide",
    role: Role::Move,
    shape: Shape::Curve(GLIDE),
    beats: GLIDE.beats,
    looping: false,
    props: "3D camera: what is in the middle, the size and the turn, from where they are to the new view, the turn the short way round",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "a double click on the 3D surface; R L A P S I or FIT on the 3D strip",
};

/// The SURFACE strip gliding from one shape to another (board
/// I3DFlatmap 03 A): the vertices' positions blend; user-started, like
/// the camera's glide, the written exception to "no motion on images".
pub const SURFACE_MORPH: Spec = Spec {
    id: "surface.morph",
    role: Role::Move,
    shape: Shape::Curve(GLIDE),
    beats: 2.0,
    looping: false,
    props: "FreeSurfer surface: every vertex from its place on one shape (pial, white, inflated, sphere, flat) to the same vertex on the next",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "a click on a word of the SURFACE strip in the 3D card",
};

/// A chosen surface region's dotted edge marching, one dot pitch a beat
/// (board I3DRoiMotion): the third written exception to "no motion on
/// images", off unless asked (MOTION PEN draws, ON always).
pub const ROI_MARCH: Spec = Spec {
    id: "roi.march",
    role: Role::Phrase,
    shape: Shape::Custom("linear: one dot pitch per beat"),
    beats: 1.0,
    looping: true,
    props: "the chosen region's dotted edge on the surface",
    interrupt: Interrupt::Runs,
    reduced: Reduced::Off,
    trigger: "MOTION PEN with a brush or the lasso held, or MOTION ON",
};

/// Outside the chosen region dims to 62 % and back every 4 beats, so the
/// coverage reads while drawing (board I3DRoiMotion).
pub const ROI_BREATHE: Spec = Spec {
    id: "roi.breathe",
    role: Role::Phrase,
    shape: Shape::Custom("cosine: 100 % → 62 % → 100 %"),
    beats: 4.0,
    looping: true,
    props: "surface colour outside the chosen region",
    interrupt: Interrupt::Runs,
    reduced: Reduced::Off,
    trigger: "as roi.march",
};

pub const CARD_NAME: Spec = Spec {
    id: "card.name",
    role: Role::Respond,
    shape: Shape::Follow,
    beats: SETTLE.beats,
    looping: false,
    props: "image card: room for the full file name opens under the name (first 0.6), then the name o 0>1, dy 4>0 px (from 0.4); closing faster, the name first",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "pointer over the image card's name (board NameRow, A + M1)",
};

/// The CORTEX card's label list opening in the card (board SegLayer
/// 03′ A2): its height springs out a little past and back, pushing the
/// rows below down; the labels come in one after another; it closes on
/// LEAVE, the labels first.
pub const LABEL_LIST: Spec = Spec {
    id: "label.list",
    role: Role::Respond,
    shape: Shape::Curve(crate::ease::SPRING_OUT),
    beats: crate::ease::SPRING_OUT.beats,
    looping: false,
    props: "label list: height 0>H on SPRING_OUT (about 3 % past); rows below dy with it; labels o 0>1, dy 4>0 px, STAGGER apart, from 0.4; closing on LEAVE in half the length, the labels first; ▾ turns to ▴",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "a click on LABEL in the CORTEX card",
};

/// A file dragged over a view (board SegLayer 04 A): the drop zone, a
/// dashed frame and what dropping does, comes in on a spring; the
/// crosshair stays where it is meanwhile.
pub const DROP_TARGET: Spec = Spec {
    id: "drop.target",
    role: Role::Respond,
    shape: Shape::Follow,
    beats: SETTLE.beats,
    looping: false,
    props: "drop zone over the view under the pointer: o 0>1, inset 16>10 px, the words dy 4>0 px; leaving or dropping on the same spring back",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "a file dragged from the list, WORKSPACE or the Finder over a view",
};

pub const READOUT_GLOW: Spec = Spec {
    id: "readout.glow",
    role: Role::Respond,
    shape: Shape::Follow,
    beats: SETTLE.beats,
    looping: false,
    props: "cursor readout: the figure under the pointer brightens to white and a soft halo of its dots o 0>1; its key 0.4>0.7",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "pointer over a reading of the cursor card (x, y, z, value, label)",
};

/// Walking into a folder or back out of it in FILES (board FilesPanel
/// 02″ A): the list slides in from the side it is going to, on a spring,
/// so a step back part-way turns round where it is.
pub const FOLDER_STEP: Spec = Spec {
    id: "folder.step",
    role: Role::Respond,
    shape: Shape::Follow,
    beats: SETTLE.beats,
    looping: false,
    props: "FILES list: dx 24>0 px going in (-24>0 coming out), o 0.2>1",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "a double click on a folder's or a subject's name, ‹ or Esc",
};

/// A layer row picked up in LAYERS to hang under another (board
/// ThreshOn 02): it lifts off, its place dims.
pub const NEST_LIFT: Spec = Spec {
    id: "nest.lift",
    role: Role::Respond,
    shape: Shape::Follow,
    beats: 2.0 * S,
    looping: false,
    props: "LAYERS row picked up: a lifted copy at the pointer (shadow o 0>1); its place o 1>0.3, a hung row's place a dashed slot",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "a layer row (or a hung row) pressed and moved",
};

pub const NEST_SLOT: Spec = Spec {
    id: "nest.slot",
    role: Role::Respond,
    shape: Shape::Curve(crate::ease::SPRING_OUT),
    beats: crate::ease::SPRING_OUT.beats,
    looping: false,
    props: "the row a carried layer would hang under: border o 0>0.6; a dashed 24 px slot opens under it, the rows below move down; closing back the same way",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "a carried layer row over another layer row",
};

pub const NEST_SETTLE: Spec = Spec {
    id: "nest.settle",
    role: Role::Move,
    shape: Shape::Curve(GLIDE),
    beats: GLIDE.beats,
    looping: false,
    props: "dropped in: the row indents 0>22 px, height 28>24; pulled out, in place: indent 22>0, height 24>28 (the rows below move 4 px); “on …” on the row above o 0>1 or 1>0",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "a layer dropped on another, or a hung layer pulled out (dragged, or its cut button)",
};

pub const NEST_LINE: Spec = Spec {
    id: "nest.line",
    role: Role::Enter,
    shape: Shape::Curve(SETTLE),
    beats: 4.0 * S,
    looping: false,
    props: "the thin line from the row above down to the hung row: scaleY 0>1, from 1/8 beat",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "a layer hung under another",
};

pub const NEST_CUT: Spec = Spec {
    id: "nest.cut",
    role: Role::Enter,
    shape: Shape::Curve(SETTLE),
    beats: SETTLE.beats,
    looping: false,
    props: "the views: the look before o 1>0 while the look after o 0>1 (voxels cut away fade out, put back fade in)",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "a layer hung under another or taken out",
};

pub const FRAME_GLIDE: Spec = Spec {
    id: "frame.glide",
    role: Role::Move,
    shape: Shape::Curve(GLIDE),
    beats: 4.0 * S,
    looping: false,
    props: "frame pair list: the lit frame name slides to the new one, the link line with it",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: ", . or a click on a frame name in the frame pair list (board ThreshOn 03 A)",
};

/// The region pointer opening (board Pointer 06′ A): twelve dots open
/// round the pointer and close onto it, the name tag coming out of them.
pub const POINT_RING: Spec = Spec {
    id: "point.ring",
    role: Role::Respond,
    shape: Shape::Custom("12 dots out to r 16 px in 80 ms on SPRING_OUT, back to the point in 100 ms on SETTLE"),
    beats: 5.0 * S,
    looping: false,
    props: "ring of 12 dots: r 0>16>0 px, o 1>0 while closing; the tag and the region edge start as it closes",
    interrupt: Interrupt::Finish,
    reduced: Reduced::Off,
    trigger: "⌥ pressed over a slice when the place can be named",
};

/// The pointer cannot say where this is (board Pointer 06′ B, chosen):
/// the ring opens, shakes once, half closes and fades; a hollow ring is
/// left, and the reason shows once.
pub const POINT_SHAKE: Spec = Spec {
    id: "point.shake",
    role: Role::Respond,
    shape: Shape::Custom("open 80 ms SPRING_OUT; x −3 / +3 / −2 / 0 px over 150 ms, linear; r 16>8 px and o 1>0 in 100 ms"),
    beats: 8.0 * S,
    looping: false,
    props: "ring: open, shake, half close and fade; hollow ring 16 px stays while ⌥ is held; reason card o 0>1 120 ms, 1.6 s, o 1>0 120 ms (once per file)",
    interrupt: Interrupt::Finish,
    reduced: Reduced::Off,
    trigger: "⌥ pressed where no source can name the place (space unknown, no atlas)",
};

/// The name tag by the pointer (board Pointer 06 point.tag).
pub const POINT_TAG: Spec = Spec {
    id: "point.tag",
    role: Role::Enter,
    shape: Shape::Curve(SETTLE),
    beats: 3.0 * S,
    looping: false,
    props: "name tag: o 0>1, slides 4 px out from the pointer; follows the pointer unanimated; leaves in 90 ms",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "the pointer opened (⌥ held or latched)",
};

/// Another region under the pointer: the name changes (point.swap).
pub const POINT_SWAP: Spec = Spec {
    id: "point.swap",
    role: Role::Respond,
    shape: Shape::Curve(SETTLE),
    beats: 3.0 * S,
    looping: false,
    props: "tag name: the new one o 0>1, dy 4>0 px; a region crossed in under 60 ms shows no name",
    interrupt: Interrupt::Restart,
    reduced: Reduced::End,
    trigger: "the pointer enters another region",
};

/// A region's edge drawn on the slices (point.edge).
pub const POINT_EDGE: Spec = Spec {
    id: "point.edge",
    role: Role::Enter,
    shape: Shape::Curve(SETTLE),
    beats: 6.0 * S,
    looping: false,
    props: "white 1 px edge of the region on the slices: o 0>0.9; dashed for the nearest region outside every region",
    interrupt: Interrupt::Restart,
    reduced: Reduced::End,
    trigger: "a region under the pointer, or reached from ⌘K",
};

/// ⌘K ↵ on a region: the crosshair glides to its innermost point
/// (point.go), the region washes white, then only its edge stays.
pub const POINT_GO: Spec = Spec {
    id: "point.go",
    role: Role::Move,
    shape: Shape::Curve(GLIDE),
    beats: 8.0 * S,
    looping: false,
    props: "crosshair to the region's innermost point, 200–420 ms by distance; then a 0.10 white wash 0.6 s and the edge 2 s",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "↵ (⇧↵ the other side) on a region in ⌘K",
};

/// The readout's REGION row arriving, and its sources list opening
/// (board Pointer 06‴ B, list A): the card grows on SPRING_OUT and pushes
/// the tabs and page down as one block; the rows rise one after another;
/// closing on LEAVE, the words first.
pub const REGION_ROW: Spec = Spec {
    id: "region.row",
    role: Role::Respond,
    shape: Shape::Curve(crate::ease::SPRING_OUT),
    beats: crate::ease::SPRING_OUT.beats,
    looping: false,
    props: "readout: height +26 px (REGION) or +rows × 23 px (sources) on SPRING_OUT; rows o 0>1, dy 6>0 px, STAGGER apart; closing on LEAVE in half the length",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "the first atlas arrives; a click on REGION",
};

/// The workspace menu turning to its atlas page (board Pointer 05‴ A).
pub const ATLAS_PAGE: Spec = Spec {
    id: "atlas.page",
    role: Role::Move,
    shape: Shape::Curve(GLIDE),
    beats: 6.0 * S,
    looping: false,
    props: "menu content x 0>−w, the atlas page x w>0; the float's width 260>400 with it",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "a click on Atlases › in the workspace menu; ‹ or Esc back",
};

// --- Saving (board SaveKeep 07, 07′ A) --------------------------------------

/// SAVE between quiet and lit (03 A): lit while the open file has unsaved
/// edits; after a save it turns back from a quarter beat in, so the
/// ripple shows first that it was pressed.
pub const SAVE_STATE: Spec = Spec {
    id: "save.state",
    role: Role::Respond,
    shape: Shape::Follow,
    beats: 0.5,
    looping: false,
    props: "SAVE: yellow ground o 0>1, thin frame o 1>0; the count's place width 0>w, then its figures o 0>1; after a save the other way, from 1/4 beat in",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "the first edit after a save; undo back to what was saved; a save",
};

/// A file's red dots coming on (02 A): every block of that file and its
/// row in the tree together (MR3).
pub const EDIT_DOT: Spec = Spec {
    id: "edit.dot",
    role: Role::Enter,
    shape: Shape::Curve(SETTLE),
    beats: 0.25,
    looping: false,
    props: "the file's red dots (each block, its row in the tree) together: o 0>1, scale 0.6>1",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "the first edit after a save",
};

/// The same dots on a save (R6, P2 A): they open once and turn white,
/// then fade.
pub const SAVED_BLOOM: Spec = Spec {
    id: "saved.bloom",
    role: Role::Phrase,
    shape: Shape::Curve(SETTLE),
    beats: 2.0,
    looping: false,
    props: "the file's red dots: r 1>1.6>1, red>white; in the second beat o 1>0",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "a save",
};

/// The +N list growing down from SAVE (04 A).
pub const SAVE_MORE: Spec = Spec {
    id: "save.more",
    role: Role::Respond,
    shape: Shape::Follow,
    beats: 0.5,
    looping: false,
    props: "the list under SAVE: height 0>rows; each row o 0>1, dy -4>0 px, STAGGER apart; closing on a stiffer spring (as thresh.more)",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "a click on +N beside SAVE",
};

/// A row of the +N list going once saved or dropped (04 A).
pub const SAVE_ROW: Spec = Spec {
    id: "save.row",
    role: Role::Exit,
    shape: Shape::Curve(LEAVE),
    beats: 0.25,
    looping: false,
    props: "the row: its dot red>white when saved; height row>0, o 1>0; the +N figure changes at once",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "save / discard on a row of the list",
};

/// SAVE turning into a name field in place (03′).
pub const SAVE_NAME: Spec = Spec {
    id: "save.name",
    role: Role::Respond,
    shape: Shape::Follow,
    beats: 0.5,
    looping: false,
    props: "SAVE widens leftwards to the name field (its right edge stays); SAVE o 1>0, the name and caret o 0>1; Esc back the same way",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "⌥-click on SAVE, ⇧⌘S",
};

/// The sheet asking before leaving with unsaved edits (05 A).
pub const LEAVE_SHEET: Spec = Spec {
    id: "leave.sheet",
    role: Role::Enter,
    shape: Shape::Curve(SETTLE),
    beats: 0.5,
    looping: false,
    props: "the sheet o 0>1, dy 6>0 px, the interface behind dims to 0.4; it goes o 1>0 on LEAVE in 1/4 beat",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "closing a folder, going to the start page or quitting with unsaved edits",
};

/// Save all and go (05 A ↵): row by row, then the sheet leaves.
pub const LEAVE_SAVEALL: Spec = Spec {
    id: "leave.saveall",
    role: Role::Phrase,
    shape: Shape::Sequence,
    beats: 1.0,
    looping: false,
    props: "rows saved one after another, STAGGER apart, each dot red>white; after the last the sheet leaves (LEAVE 1/4), then the leaving goes on (scene.leave …)",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "↵ on the sheet",
};

/// The browse slot's × asking in place (05 A, P3).
pub const BROWSE_ASK: Spec = Spec {
    id: "browse.ask",
    role: Role::Respond,
    shape: Shape::Follow,
    beats: 0.25,
    looping: false,
    props: "the browse slot's × o 1>0; “save · discard” o 0>1, dx 4>0 px; back when the pointer leaves",
    interrupt: Interrupt::Reverse,
    reduced: Reduced::End,
    trigger: "× on the browse slot while its file has unsaved edits",
};

/// A save that could not be written.
pub const SAVE_FAIL: Spec = Spec {
    id: "save.fail",
    role: Role::Phrase,
    shape: Shape::Motif(Motif::Notice),
    beats: 2.0,
    looping: false,
    props: "a red dot on SAVE grows once and falls back (NOTICE); SAVE stays lit; the toast in red",
    interrupt: Interrupt::Finish,
    reduced: Reduced::End,
    trigger: "a file could not be written",
};

/// Every animation in the interface.
pub const CATALOG: &[Spec] = &[
    SCENE_ENTER,
    SCENE_LEAVE,
    MARK_GLIDE,
    TAB_GLIDE,
    PAGE_RISE,
    ROW_ARRIVE,
    FILES_OPEN,
    FILES_CLOSE,
    FOLD,
    COMPACT_ARRIVE,
    COMPACT_WAIT,
    DOT_HOVER,
    MENU_DOTS,
    WORDMARK_HOVER,
    FILL_TOUCH,
    START_WAVES,
    ARRIVE,
    CADENCE,
    NOTICE,
    BREATH,
    DRIFT,
    CRUMB_LEAVE,
    REVERT,
    WORDMARK_IDLE,
    CARD_ROWS,
    LAYOUT_BAR,
    SWAP_LIFT,
    SWAP_TARGET,
    SWAP_GLIDE,
    SWAP_RETURN,
    D3_FOLD,
    THRESH_MORE,
    COLUMN_FOLD,
    COLUMN_HANDLE,
    VIEW3D_GLIDE,
    CARD_NAME,
    LABEL_LIST,
    DROP_TARGET,
    READOUT_GLOW,
    FOLDER_STEP,
    NEST_LIFT,
    NEST_SLOT,
    NEST_SETTLE,
    NEST_LINE,
    NEST_CUT,
    FRAME_GLIDE,
    POINT_RING,
    POINT_SHAKE,
    POINT_TAG,
    POINT_SWAP,
    POINT_EDGE,
    POINT_GO,
    REGION_ROW,
    ATLAS_PAGE,
    SAVE_STATE,
    EDIT_DOT,
    SAVED_BLOOM,
    SAVE_MORE,
    SAVE_ROW,
    SAVE_NAME,
    LEAVE_SHEET,
    LEAVE_SAVEALL,
    BROWSE_ASK,
    SAVE_FAIL,
    SURFACE_MORPH,
    ROI_MARCH,
    ROI_BREATHE,
];

/// The card with this id.
pub fn spec(id: &str) -> Option<&'static Spec> {
    CATALOG.iter().find(|s| s.id == id)
}

/// Where a card breaks a rule of the standard, as (rule, explanation).
/// Rules checked from the card alone: M3 (curve fits the role), M6 (input
/// finishes or reverses it; ambient motion gives way), and the advice that
/// lengths be whole sixteenths of a beat.
pub fn card_problems(s: &Spec) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let want = match s.role {
        Role::Enter => Some(SETTLE),
        Role::Exit => Some(LEAVE),
        Role::Move => Some(GLIDE),
        _ => None,
    };
    if let Some(want) = want
        && !matches!(s.shape, Shape::Curve(c) if c.x1 == want.x1 && c.y1 == want.y1 && c.x2 == want.x2 && c.y2 == want.y2)
    {
        out.push((
            "M3",
            format!("{:?} should use {}", s.role, curve_name(&want)),
        ));
    }
    match (s.role, s.shape) {
        (Role::Scene, Shape::Curve(_) | Shape::Fold(_) | Shape::Sequence) => {}
        (Role::Scene, _) => {
            out.push(("M3", "a scene change should be a sequence or a fold".into()))
        }
        (Role::Respond, Shape::Custom(how)) => {
            out.push(("M3", format!("feedback runs on its own curve ({how})")))
        }
        _ => {}
    }
    let ok = match s.role {
        Role::Ambient => s.interrupt == Interrupt::GiveWay || s.interrupt == Interrupt::Runs,
        _ => {
            matches!(s.interrupt, Interrupt::Finish | Interrupt::Reverse)
            // A loop that shows work in progress plays on by design.
            || (s.looping && s.interrupt == Interrupt::Runs)
        }
    };
    if !ok {
        out.push(("M6", format!("input: {:?}", s.interrupt)));
    }
    let sixteenths = s.beats / S;
    if (sixteenths - sixteenths.round()).abs() > 1e-9 {
        out.push((
            "beat",
            format!("{:.3} beats is not a whole number of sixteenths", s.beats),
        ));
    }
    out
}

pub fn curve_name(c: &Curve) -> &'static str {
    let same = |o: &Curve| c.x1 == o.x1 && c.y1 == o.y1 && c.x2 == o.x2 && c.y2 == o.y2;
    if same(&SETTLE) {
        "SETTLE"
    } else if same(&LEAVE) {
        "LEAVE"
    } else if same(&GLIDE) {
        "GLIDE"
    } else {
        "custom curve"
    }
}

/// Step between samples when checking a function of time: a quarter of a
/// 60 Hz frame.
pub const SAMPLE: f64 = 1.0 / 240.0;

/// Jumps (rule M5) in `f` over `from..=to`: (time, channel) where a
/// channel changes by a step that does not shrink when the time step
/// does. Smooth motion over a quarter frame changes about 8× less over
/// an eighth of it; a jump changes the same. Changes under `eps` are
/// ignored.
pub fn jumps(f: impl Fn(f64) -> Vec<f32>, from: f64, to: f64, eps: f32) -> Vec<(f64, usize)> {
    let mut out = Vec::new();
    let n = ((to - from) / SAMPLE).ceil() as usize;
    let mut a = f(from);
    for i in 0..n {
        let t = from + i as f64 * SAMPLE;
        let b = f(t + SAMPLE);
        for ch in 0..a.len() {
            let big = (b[ch] - a[ch]).abs();
            if big > eps && jumps_within(&f, t, SAMPLE, ch, (a[ch], b[ch]), 3) {
                out.push((t, ch));
            }
        }
        a = b;
    }
    out
}

/// Whether the change from `va` (at `t`) to `vb` (at `t + h`) stays as
/// large over one of eight sub-steps, `depth` levels down. The ends are
/// passed in, not re-evaluated, so a jump exactly on a sample boundary is
/// not lost to rounding in `t + h`.
fn jumps_within(
    f: &impl Fn(f64) -> Vec<f32>,
    t: f64,
    h: f64,
    ch: usize,
    (va, vb): (f32, f32),
    depth: u32,
) -> bool {
    if depth == 0 {
        return true;
    }
    let big = (vb - va).abs();
    let k = h / 8.0;
    let v: Vec<f32> = (0..=8)
        .map(|j| match j {
            0 => va,
            8 => vb,
            _ => f(t + j as f64 * k)[ch],
        })
        .collect();
    let (j, most) = (0..8)
        .map(|j| (j, (v[j + 1] - v[j]).abs()))
        .fold((0, 0.0f32), |a, b| if b.1 > a.1 { b } else { a });
    most > 0.5 * big && jumps_within(f, t + j as f64 * k, k, ch, (v[j], v[j + 1]), depth - 1)
}

/// The last moment in `from..=to` at which `f` still changes (by more
/// than `eps` over a sample step): the measured length (rule M2).
pub fn last_change(f: impl Fn(f64) -> Vec<f32>, from: f64, to: f64, eps: f32) -> f64 {
    let n = ((to - from) / SAMPLE).ceil() as usize;
    let mut last = from;
    let mut a = f(from);
    for i in 0..n {
        let t = from + (i + 1) as f64 * SAMPLE;
        let b = f(t);
        if a.iter().zip(&b).any(|(x, y)| (x - y).abs() > eps) {
            last = t;
        }
        a = b;
    }
    last
}

/// A staggered piece's delay in seconds (`n` sixteenths of a beat).
pub fn stagger(n: f64) -> f64 {
    n * STAGGER
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique() {
        for (i, a) in CATALOG.iter().enumerate() {
            assert!(CATALOG[i + 1..].iter().all(|b| b.id != a.id), "{}", a.id);
            assert_eq!(spec(a.id), Some(a));
        }
    }

    #[test]
    fn the_checks_tell_motion_from_jumps() {
        let smooth = |t: f64| vec![SETTLE.at(t / SETTLE.secs()) as f32];
        assert!(jumps(smooth, 0.0, 0.5, 0.001).is_empty());
        let step = |t: f64| vec![if t < 0.2 { 0.3 } else { 0.0 }];
        let j = jumps(step, 0.0, 0.5, 0.001);
        assert_eq!(j.len(), 1);
        assert!((j[0].0 - 0.2).abs() <= 1.5 * SAMPLE, "{j:?}");
        let end = last_change(smooth, 0.0, 1.0, 1e-6);
        assert!((end - SETTLE.secs()).abs() <= SAMPLE * 1.01, "{end}");
    }

    #[test]
    fn motif_cards_match_the_rhythm() {
        for s in CATALOG {
            if let Shape::Motif(m) = s.shape {
                assert_eq!(s.looping, m.looping(), "{}", s.id);
                // Breath is drawn at half its motif length (one pass per
                // two beats).
                if m != Motif::Breath {
                    assert_eq!(s.beats, m.beats(), "{}", s.id);
                }
            }
        }
    }
}

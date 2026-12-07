//! File navigator: the workspace drawer, opening images in the background,
//! the unsaved-edits guard, and choosing the segmentation to open with.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use vb_app::files::{Entry, Workspace};
use vb_app::open::Opened;

/// Which segmentation to open an image with.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SegChoice {
    /// The image only (Flows A); a painting tool brings our edits, else
    /// the first segmentation found, in place.
    Default,
    File(PathBuf),
    /// No segmentation: start a new one.
    Empty,
}

pub(super) enum Guard {
    /// Past the number of files whose edits are kept (SaveKeep 02 A).
    Open(PathBuf, SegChoice),
    /// Leaving (SaveKeep 05 A, the sheet): to the start page, closing a
    /// folder, quitting.
    Start,
    Unload(PathBuf),
    Quit,
}

impl Guard {
    /// Whether it asks with the sheet (05 A) rather than the card.
    pub(super) fn sheet(&self) -> bool {
        !matches!(self, Guard::Open(..))
    }
}

/// An image being opened on a worker thread.
pub(crate) struct Opening {
    pub path: PathBuf,
    /// Conversion progress, ‰.
    pub progress: Arc<AtomicU32>,
    rx: std::sync::mpsc::Receiver<Result<OpenedWorkspace, String>>,
}

struct OpenedWorkspace {
    document: Result<(Opened, Backend), String>,
    workspace: Option<Workspace>,
    /// A folder never opened before, of several images: it opens with no
    /// image (board Idle 01).
    idle: bool,
}

#[derive(Default)]
pub(crate) struct Nav {
    /// A run opened to show one frame (PROC's FD peak, board MaskFD 04):
    /// that frame once it is open.
    pub frame_after_open: Option<(PathBuf, usize)>,
    /// `open PATH --overlay F… --mesh F`: these go on once PATH is in.
    pub layers_after_open: Option<(PathBuf, Vec<PathBuf>)>,
    /// A run opened from PROC's QC: its FD is PROC's, and where it came
    /// from (board FDSource F4).
    pub fd_prov_after_open: Option<(PathBuf, super::fourd::FdProv)>,
    /// The folder of the open image (board Folders: several folders sit
    /// in the sidebar; the one holding the open image is this one).
    pub ws: Option<Workspace>,
    /// The other open folders.
    pub more: Vec<Workspace>,
    /// Every open folder's root, in sidebar order.
    pub order: Vec<PathBuf>,
    /// Folders whose section is folded.
    pub folded: BTreeSet<PathBuf>,
    /// The folder being unloaded, once the image that replaces its own
    /// is open.
    pub unloading: Option<PathBuf>,
    /// Folders from the command line, joining once the first is open.
    pub joining: Vec<PathBuf>,
    /// The image last open in each folder.
    pub last: std::collections::BTreeMap<PathBuf, PathBuf>,
    /// Idle (board Idle 01 A): the file row under the pointer, and the card
    /// shown for it.
    pub peek_hover: Option<PathBuf>,
    pub peek: Option<(PathBuf, vb_app::peek::Peek)>,
    /// The card fading in or out, and a new row's words coming in.
    pub peek_fade: Option<super::idle::Fade>,
    pub peek_swap: Option<super::clock::Instant>,
    /// The start page: the recent card whose menu is open, and where
    /// (board Idle 02 B); the card under the pointer.
    pub recent_menu: Option<(usize, (f32, f32))>,
    pub recent_hover: Option<usize>,
    /// The next folder opened picks its image as before, never idle (a
    /// folder named on the command line).
    pub pick_first: bool,
    pub open: bool,
    pub drawer_run: Option<DrawerRun>,
    /// Expanded groups (subjects / folders).
    pub expanded: BTreeSet<String>,
    /// 0 all, 1 to do, 2 edited and not saved, 3 done (FilesPicks P2 A).
    pub filter: u8,
    pub query: String,
    /// The filter field has the keyboard.
    pub filtering: bool,
    pub opening: Option<Opening>,
    /// Open waiting for a decision about unsaved edits.
    pub(super) guard: Option<Guard>,
    /// The secondary menu of a row (formats.md §4E).
    pub file_menu: Option<super::file_menu::FileMenu>,
    /// The folder watch of the open workspace: its root and a stop flag.
    pub watch: Option<(PathBuf, Arc<std::sync::atomic::AtomicBool>)>,
    /// Rows found by the last rescan, arriving a quarter beat apart.
    pub arrived: Option<(super::clock::Instant, Vec<PathBuf>)>,
    /// Layers of a subject switch, waiting for the underlay to open.
    pub pending_layers: Option<super::layers_ui::PendingLayers>,
    /// More meshes dropped with the one being opened (board MeshAlone 03 A).
    pub pending_meshes: Vec<PathBuf>,
    pub exporting: Option<super::file_menu::Exporting>,
    /// The segmentation dropdown under the open image is down (Picks 01).
    pub seg_menu: bool,
    /// The + menu at the top of the drawer is down (FilesPanel 05 A).
    pub add_menu: bool,
    /// The folder walked into (board FilesPanel 02″ A): an open folder's
    /// root, and a subfolder of it (a tree key, or a BIDS subject). The
    /// list shows only it, ⌘↑↓ walk only in it; ‹ or Esc come back.
    pub inside: Option<(PathBuf, Option<String>)>,
    /// LAYERS' "can go on" section folded (board FilesOnly 05).
    pub stack_folded: bool,
    /// When the open image was last saved: its progress dot blooms white
    /// and settles (FilesPicks P2 A, ⌘S).
    pub saved_pulse: Option<super::clock::Instant>,
    /// Rows picked with ⌘ / ⇧ click, in the order picked (DeskAdd 02 A):
    /// they go on screen together from the bar at the drawer's foot.
    pub picked: Vec<PathBuf>,
    /// Where a ⇧ click's range starts.
    pub pick_anchor: Option<PathBuf>,
    /// The slot the image being opened goes into (board BrowseKeep 01 A);
    /// None: the slot it is already, or the browse slot for another file.
    pub open_target: Option<super::desk::Target>,
    /// WORKSPACE folded to its title line (BrowseKeep 06 A).
    pub desk_folded: bool,
    /// The file opened becomes the current block's base and the old base
    /// stays in the block with its eye closed (board FilesOnly 02 A, 03).
    pub keep_base: bool,
    /// The segmentation goes along to the next image, if it is on the
    /// same grid (LAYERS' UNDER: the same brain in another contrast).
    pub carry_seg: bool,
    /// The desk as last drawn, and when each item came on it.
    pub desk_seen: Vec<u64>,
    pub desk_arrivals: std::collections::HashMap<u64, super::clock::Instant>,
    /// Something carried has been over the folded WORKSPACE line since
    /// then: after half a beat it opens (BrowseKeep 06 A).
    pub desk_drag_over: Option<super::clock::Instant>,
    /// The browse slot just kept as this block (BrowseKeep 05): it turns
    /// solid and glides to the end of the row.
    pub desk_kept: Option<(u64, super::clock::Instant)>,
    /// The marks' breathing (DeskAdd 01 A) has a redraw coming.
    pub desk_tick: bool,
    /// Segmentations loaded from elsewhere, per image: kept as candidates.
    pub seg_extra: std::collections::BTreeMap<PathBuf, Vec<PathBuf>>,
    /// Candidates taken off the list (× in the dropdown; files untouched).
    pub seg_hidden: BTreeSet<PathBuf>,
}

/// The drawer keeps its final width throughout a run. Reversing starts
/// from its current opacity, which also determines its vertical offset.
pub(crate) struct DrawerRun {
    pub from: f32,
    pub opening: bool,
    pub since: Option<super::clock::Instant>,
    pub finish: bool,
}

impl DrawerRun {
    fn curve(&self) -> vb_app::ease::Curve {
        if self.opening {
            vb_app::ease::SETTLE
        } else {
            vb_app::ease::LEAVE
        }
    }

    pub fn elapsed(&self) -> f64 {
        transition::frozen().unwrap_or_else(|| {
            self.since
                .map_or(0.0, |since| since.elapsed().as_secs_f64())
        })
    }

    pub fn opacity_at(&self, secs: f64) -> f32 {
        let target = if self.opening { 1.0 } else { 0.0 };
        self.from + (target - self.from) * self.curve().after(secs, 0.0) as f32
    }

    pub fn done(&self, secs: f64) -> bool {
        self.finish
            || secs
                >= if self.opening {
                    // Leave time for the seeded status dots after the panel settles.
                    vb_app::motion::FILES_OPEN.secs()
                } else {
                    vb_app::motion::FILES_CLOSE.secs()
                }
    }
}


/// `~/…` for paths under the home directory.
pub(crate) fn short_path(p: &Path) -> String {
    let s = p.display().to_string();
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && s.starts_with(&h) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}

/// Status of an image: 2 edited by us, 1 has a segmentation, 0 none.
fn status(e: &Entry) -> u8 {
    if e.edited().is_some() {
        2
    } else if !e.segmentations.is_empty() {
        1
    } else {
        0
    }
}

fn status_ink(s: u8) -> vb_app::dots::Ink {
    use vb_app::dots::{DIM, OFF, ON};
    match s {
        2 => ON,
        1 => DIM,
        _ => OFF,
    }
}

/// The work state each filter keeps (`nav.filter` 1, 2, 3).
pub(crate) const FILTER_STATE: [u8; 4] = [0, 0, 1, 2];

/// Height of a file name's line: the dot and the words at the row's end
/// sit centred on the first.
const NAME_LEAD: f32 = 18.0;

/// A name that wraps only after `_`, `-`, `.` or a space (FilesPicks
/// P1 A): every part of a BIDS name stays whole, no ellipsis.
pub(crate) fn wrapped(name: &str, size: f32) -> Div {
    let parts = breaks(name);
    div()
        .min_w_0()
        .flex()
        .flex_wrap()
        .text_size(px(size))
        .line_height(px(NAME_LEAD))
        .children(parts.into_iter().map(|p| div().flex_none().child(p)))
}

/// A row's ground under the pointer: the frosted panel with the hover's
/// 6 % white over it (what the size and OPEN > hint fades into).
const HOVER_GROUND: u32 = 0x212121;

/// An entity longer than this many characters may break inside.
const LONG_WORD: usize = 22;

/// Where a group's sessions start and its files' rail runs (02′ B).
const RAIL_X: f32 = 34.0;

/// The rail files hang on under their group: a hairline at [`RAIL_X`],
/// the rows a little in from it.
fn rail() -> Div {
    div()
        .flex_none()
        .ml(px(RAIL_X))
        .pl(px(4.0))
        .flex()
        .flex_col()
        .border_l_1()
        .border_color(line(0.10))
}

/// A name in the pieces a line may break between: after `_`, `-`, `.`
/// or a space, and inside a long run of letters before a capital
/// (`anteriorVersus` → `anterior`, `Versus`), so nothing runs past the
/// drawer's edge and nothing is cut.
pub(crate) fn breaks(name: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for ch in name.chars() {
        if ch.is_uppercase() && prev_lower && cur.chars().count() >= 4 {
            parts.push(std::mem::take(&mut cur));
        }
        cur.push(ch);
        prev_lower = ch.is_lowercase();
        if matches!(ch, '_' | '-' | '.' | ' ') {
            parts.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    parts
}

/// The grid every row hung under the open file shares (board SubRows
/// 02), from the row's left edge: the guide under the open row's dot, the
/// key, the name (each of its lines, and the line under it), and the
/// state's column on the right; key and state sit on the name's first line.
pub(crate) const SUB_G: f32 = 13.0;
pub(crate) const SUB_K: f32 = 24.0;
pub(crate) const SUB_N: f32 = 60.0;
pub(crate) const SUB_R: f32 = 40.0;
pub(crate) const SUB_LEAD: f32 = 17.0;

/// A value longer than this breaks inside (at a capital) in a sub-row.
const SUB_LONG: usize = 16;

/// Words that wrap between them, whole; a long one breaks at a capital
/// (03 A). Flat, so it is measured at the width it is drawn at. Two lines
/// at most (names.md N8): what is left is cut, the second line's end
/// fading into `ground`, the whole name in the row's tip.
pub(crate) fn sub_words(text: &str, ground: gpui::Rgba) -> Div {
    let words: Vec<&str> = text.split(' ').filter(|w| !w.is_empty()).collect();
    // Past two lines' worth (words and their gaps), the second line fades.
    let need = {
        let (text, gaps) = (text.to_string(), 5.0 * words.len() as f32);
        std::rc::Rc::new(move |cx: &gpui::App| ui::plain_width(cx, &text, ui::SANS, 12.0) + gaps)
    };
    let mut items = Vec::new();
    for w in words {
        let parts = if w.chars().count() > SUB_LONG {
            breaks(w)
        } else {
            vec![w.to_string()]
        };
        let last = parts.len() - 1;
        for (k, p) in parts.into_iter().enumerate() {
            items.push(div().flex_none().when(k == last, |d| d.mr(px(5.0))).child(p));
        }
    }
    div()
        .relative()
        .w_full()
        .min_w_0()
        .max_h(px(2.0 * SUB_LEAD))
        .overflow_hidden()
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .text_size(px(12.0))
                .line_height(px(SUB_LEAD))
                .children(items),
        )
        .child(ui::name_fade(ground, need, 2.0))
}

/// One row hung under the open file (board SubRows A): key, name (and a
/// small line under it), state.
pub(crate) fn sub_row(
    id: &'static str,
    key: &'static str,
    name: AnyElement,
    under: Option<AnyElement>,
    state: Option<AnyElement>,
) -> gpui::Stateful<Div> {
    ui::hit(id)
        .flex()
        .py(px(5.0))
        .pr(px(4.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(|s| s.bg(line(0.05)))
        .child(div().w(px(SUB_K)).flex_none())
        .child(
            div()
                .w(px(SUB_N - SUB_K))
                .h(px(SUB_LEAD))
                .flex_none()
                .flex()
                .items_center()
                .child(ui::mono(key, 9.0).text_color(c(TEXT_4))),
        )
        .child(div().flex_1().min_w_0().flex().flex_col().child(name).children(under))
        .child(
            div()
                .w(px(SUB_R))
                .h(px(SUB_LEAD))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .children(state),
        )
}

/// A layer's state: lit when it is laid on, a hollow ring when it can be.
pub(crate) fn layer_dot(on: bool) -> Div {
    if on {
        ui::dot(c(TEXT), 6.0)
    } else {
        div()
            .size(px(6.0))
            .flex_none()
            .rounded(px(3.0))
            .border_1()
            .border_color(line(0.35))
    }
}

/// The rows under the open file, on a hairline under its dot.
pub(crate) fn hung_subs(rows: Vec<AnyElement>) -> Div {
    div()
        .relative()
        .flex_none()
        .mb(px(4.0))
        .flex()
        .flex_col()
        .child(
            div()
                .absolute()
                .left(px(SUB_G))
                .top_0()
                .bottom(px(6.0))
                .w(px(1.0))
                .bg(line(0.14)),
        )
        .children(rows)
}

/// A segmentation's name without what the open row already says (board
/// SubRows 03 A): the entities it shares with the image, `desc-` before
/// its value, and the seldom-read space / res unless another choice
/// differs in them (names.md H1, N8); the pipeline comes back apart.
pub(crate) fn seg_short(label: &str, image: &Path, choices: &[String]) -> (String, String) {
    let img = image
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let others: Vec<&str> = choices
        .iter()
        .map(String::as_str)
        .filter(|o| *o != label)
        .collect();
    vb_app::names::seg(label, &img, &others)
}

/// What the names of a folder's rows all start with, up to and with a
/// `_` or `-` (P1 C): at least four characters, two rows or more, and
/// something left of every name.
pub(crate) fn shared_prefix<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let names: Vec<&str> = names.into_iter().collect();
    if names.len() < 2 {
        return String::new();
    }
    let first = names[0];
    let mut n = first.len();
    let boundary = |mut n: usize| {
        while !first.is_char_boundary(n) {
            n -= 1;
        }
        n
    };
    for o in &names[1..] {
        n = n.min(
            first
                .bytes()
                .zip(o.bytes())
                .take_while(|(a, b)| a == b)
                .count(),
        );
    }
    let n = boundary(n);
    let cut = first[..n].rfind(['_', '-']).map_or(0, |k| k + 1);
    if cut < 4 || names.iter().any(|o| o.len() <= cut) {
        return String::new();
    }
    first[..cut].to_string()
}

/// The shared start of a folder's file rows (not DICOM series, whose
/// names are descriptions).
pub(crate) fn rows_prefix(ws: &Workspace, rows: &[usize]) -> String {
    if rows.iter().any(|&i| ws.images[i].dicom.is_some()) {
        return String::new();
    }
    shared_prefix(rows.iter().map(|&i| ws.images[i].name.stem.as_str()))
}

/// Whether `e` lies in the subfolder `key` of its folder: a BIDS
/// subject, or a folder of the tree and everything below it.
pub(crate) fn in_folder(ws: &Workspace, e: &Entry, key: &str) -> bool {
    if ws.is_bids() {
        e.subject == key
    } else {
        e.group == key || e.group.starts_with(&format!("{key}/"))
    }
}

/// ⌕ in dots: a ring and a short handle of two dots (no icon font).
fn find_glyph(colour: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let o = b.origin;
            let ring = gpui::Bounds::new(o + gpui::point(px(2.0), px(2.0)), size(px(8.5), px(8.5)));
            window.paint_quad(gpui::quad(
                ring,
                px(4.25),
                gpui::transparent_black(),
                px(1.4),
                colour,
                gpui::BorderStyle::Solid,
            ));
            for k in [0.0f32, 2.4] {
                let d = gpui::Bounds::new(
                    o + gpui::point(px(10.0 + k), px(10.0 + k)),
                    size(px(2.2), px(2.2)),
                );
                window.paint_quad(gpui::fill(d, colour).corner_radii(px(1.1)));
            }
        },
    )
    .size(px(15.0))
    .flex_none()
}

impl VoxelBase {
    /// PAIR after a document is installed (issue #19): the file compared
    /// beside this image comes back; with nothing to show beside it (no
    /// such file, no layer), the four views instead of an empty pane.
    pub(crate) fn restore_pair(&mut self) {
        // The start screen (no image) keeps PAIR for the image that comes
        // back (issue #19: Return to Start, then Recent).
        if self.arrangement != vb_app::Arrangement::Pair || self.viewer.pair.is_some() || self.image_path.is_none() {
            return;
        }
        if let Some((image, file, name)) = self.pair_file.clone()
            && self.image_path.as_ref() == Some(&image)
            && let Ok(v) = vb_app::volumes::read_frame(&file, 0)
        {
            self.show_pair(name, std::sync::Arc::new(v), Some(file));
            return;
        }
        if self.viewer.overlays.is_empty() {
            self.arrangement = vb_app::Arrangement::Quad;
        }
    }

    /// The open image's index in the workspace.
    pub(crate) fn current_entry(&self) -> Option<usize> {
        let ws = self.nav.ws.as_ref()?;
        ws.find(self.image_path.as_deref()?)
    }

    /// Where an image stands (board FilesPicks P2 A): 2 done (our edits
    /// saved), 1 edited and not saved (open or kept in memory), 0 to do.
    pub(crate) fn work_state(&self, e: &Entry) -> u8 {
        if self.file_edited(&e.path) {
            1
        } else if e.edited().is_some() {
            2
        } else {
            0
        }
    }

    /// Indices of images that pass the filter, in tree order.
    fn visible(&self) -> Vec<usize> {
        match &self.nav.ws {
            Some(ws) => self.visible_in(ws),
            None => Vec::new(),
        }
    }

    /// Indices of a folder's images that pass the filter.
    pub(crate) fn visible_in(&self, ws: &Workspace) -> Vec<usize> {
        let terms: Vec<String> = self
            .nav
            .query
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        // BIDS: within a subject, source by source, as the rows are drawn.
        let order = |v: Vec<usize>| -> Vec<usize> {
            if !ws.is_bids() {
                return v;
            }
            let mut v = v;
            let first: std::collections::HashMap<&str, usize> = ws
                .images
                .iter()
                .enumerate()
                .rev()
                .map(|(i, e)| (e.subject.as_str(), i))
                .collect();
            v.sort_by_key(|&i| {
                let e = &ws.images[i];
                (first[e.subject.as_str()], e.source.clone())
            });
            v
        };
        let scope = match &self.nav.inside {
            Some((root, Some(k))) if *root == ws.root => Some(k.as_str()),
            _ => None,
        };
        order(
            (0..ws.images.len())
                .filter(|&i| {
                    let e = &ws.images[i];
                    let ok = match self.nav.filter {
                        0 => true,
                        k => self.work_state(e) == FILTER_STATE[k as usize % 4],
                    };
                    let rel = e.rel.to_string_lossy().to_lowercase();
                    ok && terms.iter().all(|t| rel.contains(t.as_str()))
                        && scope.is_none_or(|k| in_folder(ws, e, k))
                })
                .collect(),
        )
    }

    /// Open `path`, asking first if there are unsaved edits.
    pub(crate) fn request_open(&mut self, path: PathBuf, seg: SegChoice, cx: &mut Context<Self>) {
        if self.nav.opening.as_ref().is_some_and(|o| o.path == path) {
            return;
        }
        // The same image again, with unsaved edits: they would have
        // nowhere to go (they are kept by image), so the open file stays as
        // it is, or — another segmentation asked for — the question first.
        if self.unsaved() && self.image_path.as_deref() == Some(path.as_path()) {
            if !matches!(seg, SegChoice::Default) {
                self.ask(Guard::Open(path, seg));
            }
            cx.notify();
            return;
        }
        // The edits stay with their file (SaveKeep 02 A); only past the
        // number kept in memory is there a question.
        if self.unsaved()
            && self
                .image_path
                .as_ref()
                .is_some_and(|p| !self.parked.contains_key(p))
            && self.kept_count() >= super::save_keep::KEEP_LIMIT
        {
            self.ask(Guard::Open(path, seg));
            cx.notify();
            return;
        }
        self.nav.guard = None;
        self.start_open(path, seg, cx);
    }

    pub(super) fn request_start(&mut self, cx: &mut Context<Self>) {
        self.workspace_menu_open = false;
        self.workspace_menu_hover = None;
        self.leave_file_filter();
        // Every file with unsaved edits, asked once (SaveKeep 05 A).
        if !self.edited_files().is_empty() {
            self.ask(Guard::Start);
            cx.notify();
        } else {
            self.leave_to_start(cx);
        }
    }

    /// Back to the start screen: the workspace's chrome leaves first
    /// (design board "Transitions"), then the start screen arrives.
    fn leave_to_start(&mut self, cx: &mut Context<Self>) {
        if self.start || !self.motion.transitions() {
            self.return_to_start(cx);
            return;
        }
        if self.leaving {
            return;
        }
        self.leaving = true;
        self.scene = Some(super::transition::SceneRun {
            scene: super::transition::Scene::Leave,
            since: super::clock::Instant::now(),
        });
        // The hand-over to the start screen happens in `render`, on the
        // shell clock, once the chrome has left.
        cx.notify();
    }

    pub(super) fn return_to_start(&mut self, cx: &mut Context<Self>) {
        self.nav = Nav::default();
        self.install_document(vb_app::open::empty(), None, true, cx);
        // The sheet saved or dropped them all (SaveKeep 05 A).
        self.parked.clear();
        self.toast = None;
        self.open_section = 0;
        self.tool_more = false;
        self.palette = None;
        self.logo = None;
        self.motion.input();
        self.fill_touches.clear();
        self.note_return = None;
        self.brush_scale_hover.set(None);
        self.brush_scale_drag = None;
        self.minimap_drag = false;
        self.load_recents(cx);
        self.listen_nearby(cx);
    }

    pub(crate) fn proceed_guard(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some(guard) = self.nav.guard.as_ref() else {
            return;
        };
        if guard.sheet() {
            // Every file it lists, saved or dropped; then the sheet goes
            // and the leaving goes on (leave.saveall).
            let files = self.sheet_files();
            if save {
                let mut ok = true;
                for e in &files {
                    ok &= self.save_file(&e.image, cx);
                }
                if !ok {
                    return;
                }
            } else {
                for e in &files {
                    self.drop_edits(&e.image);
                }
            }
            if let Some(g) = self.nav.guard.take() {
                self.sheet_away(files, save, g);
            }
            cx.notify();
            return;
        }
        // Opening past the limit: the open file.
        if save {
            self.save(cx);
            if self.unsaved() {
                return;
            }
        } else if let Some(p) = self.image_path.clone() {
            self.drop_edits(&p);
        }
        if let Some(g) = self.nav.guard.take() {
            self.continue_guard(g, cx);
        }
    }

    /// What was waiting on the question happens.
    pub(crate) fn continue_guard(&mut self, guard: Guard, cx: &mut Context<Self>) {
        match guard {
            Guard::Open(path, seg) => self.start_open(path, seg, cx),
            Guard::Start => self.leave_to_start(cx),
            Guard::Unload(root) => self.unload_folder(root, cx),
            Guard::Quit => {
                self.save_ui.may_close = true;
                cx.quit();
            }
        }
    }

    fn start_open(&mut self, path: PathBuf, seg: SegChoice, cx: &mut Context<Self>) {
        // In any open folder (board Folders).
        let entry = self
            .nav
            .ws
            .iter()
            .chain(&self.nav.more)
            .find_map(|ws| ws.find(&path).map(|i| ws.images[i].clone()));
        let progress = Arc::new(AtomicU32::new(0));
        let (tx, rx) = std::sync::mpsc::channel();
        let (p, cache, prog) = (path.clone(), self.cache.clone(), progress.clone());
        let force_cpu = self.force_cpu;
        let memory = self.laid_memory.clone();
        let may_idle = !std::mem::take(&mut self.nav.pick_first);
        // A mesh opens on its own (board MeshAlone), with any others
        // dropped beside it.
        let meshes = vb_app::watch::is_mesh_file(&path).then(|| {
            let mut all = vec![path.clone()];
            all.append(&mut self.nav.pending_meshes);
            all
        });
        self.nav.pending_meshes.clear();
        std::thread::spawn(move || {
            let result = (|| {
                if let Some(paths) = meshes {
                    let workspace = Workspace::for_input(&p).ok().map(|(ws, _)| ws);
                    let document = vb_app::open::open_meshes(&paths).map(|document| {
                        let backend = Backend::new(document.source.clone(), &document.viewer, true);
                        (document, backend)
                    });
                    return Ok(OpenedWorkspace {
                        document,
                        workspace,
                        idle: false,
                    });
                }
                let (workspace, target) = if let Some(e) = &entry {
                    (None, e.path.clone())
                } else {
                    let (ws, mut target) = Workspace::for_input(&p)?;
                    // A folder opens where it was left; one never opened
                    // (or left long ago) with more than one image opens
                    // idle, with none chosen for it (board Idle R1, Q1).
                    if p.is_dir() {
                        let last = memory.get(&ws.root).last.filter(|l| ws.find(l).is_some());
                        let images = ws
                            .images
                            .iter()
                            .filter(|e| e.issue().is_none() && e.class.opens())
                            .count();
                        match last {
                            Some(l) => target = l,
                            None if may_idle && images > 1 => {
                                return Ok(OpenedWorkspace {
                                    document: Err(String::new()),
                                    workspace: Some(ws),
                                    idle: true,
                                });
                            }
                            None => {}
                        }
                    }
                    (Some(ws), target)
                };
                let selected = entry.as_ref().or_else(|| {
                    let ws = workspace.as_ref()?;
                    ws.find(&target).map(|i| &ws.images[i])
                });
                let document = vb_app::open::open_entry(
                    &target,
                    selected,
                    match &seg {
                        SegChoice::File(p) => Some(p.as_path()),
                        _ => None,
                    },
                    false, // Flows A: the image only; a brush brings labels in
                    cache.as_deref(),
                    |f| prog.store((f * 1000.0) as u32, Ordering::Relaxed),
                )
                .map(|document| {
                    // GPU initialization can compile pipelines or allocate buffers.
                    // Do it on the same worker as the image read.
                    let backend = Backend::new(
                        document.source.clone(),
                        &document.viewer,
                        force_cpu || document.series.is_some(),
                    );
                    (document, backend)
                });
                Ok(OpenedWorkspace {
                    document,
                    workspace,
                    idle: false,
                })
            })();
            let _ = tx.send(result);
        });
        self.nav.opening = Some(Opening { path, progress, rx });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                let more = this.update(cx, |this: &mut VoxelBase, cx| this.poll_open(cx));
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Returns whether to keep polling.
    fn poll_open(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(o) = &self.nav.opening else {
            return false;
        };
        match o.rx.try_recv() {
            Ok(result) => {
                let requested = o.path.clone();
                self.nav.opening = None;
                let (document, workspace, idle) = match result {
                    Ok(opened) => (opened.document, opened.workspace, opened.idle),
                    Err(error) => (Err(error), None, false),
                };
                if idle && let Some(ws) = workspace {
                    self.enter_idle(ws, cx);
                    return false;
                }
                let new_workspace = workspace.is_some();
                if let Some(ws) = workspace
                    && (document.is_ok() || self.start)
                {
                    self.take_workspace(ws);
                }
                if document.is_ok() {
                    self.follow_image(&requested);
                    let joining = std::mem::take(&mut self.nav.joining);
                    if !joining.is_empty() {
                        self.join_folders(joining, cx);
                    }
                } else {
                    self.nav.unloading = None;
                }
                match document {
                    Ok((viewer, backend)) => {
                        self.install_document(viewer, Some(backend), false, cx);
                        if new_workspace && !requested.is_dir() {
                            self.remember(&requested);
                        }
                        // A folder opened where it was left: its workspace
                        // comes back too (board Idle R1, BrowseKeep 03 A).
                        if new_workspace
                            && requested.is_dir()
                            && let Some(root) = self.nav.ws.as_ref().map(|w| w.root.clone())
                            && let Some(id) = self.restore_blocks(&root)
                        {
                            // Where the focus was: that block again.
                            self.open_block(id, cx);
                        }
                    }
                    Err(error) => {
                        // A slot asked for this open is not left for the next.
                        self.nav.open_target = None;
                        let failed = self.tr("打开失败：", "Could not open: ");
                        self.show_toast(format!("{failed}{error}"), false, cx);
                    }
                }
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                cx.notify();
                true
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.nav.opening = None;
                false
            }
        }
    }

    /// A folder open with no image yet (board Idle 01): FILES holds it, the
    /// views wait, and the file under the pointer shows its card.
    fn enter_idle(&mut self, ws: Workspace, cx: &mut Context<Self>) {
        if !self.start {
            self.install_document(vb_app::open::empty(), None, true, cx);
        }
        let root = ws.root.clone();
        self.take_workspace(ws);
        // The folder's blocks wait in WORKSPACE (BrowseKeep 01′).
        let focus = self.restore_blocks(&root);
        self.nav.unloading = None;
        self.nav.peek = None;
        self.nav.peek_hover = None;
        self.nav.peek_fade = None;
        self.nav.peek_swap = None;
        // Nothing of this folder is laid on yet: nothing to write down.
        self.laid_root = None;
        // FILES is where the choice is made: open.
        if !self.nav.open {
            self.toggle_navigator();
        }
        self.remember(&root);
        let _ = self.laid_memory.touch(
            &vb_app::laid::Memory::default_path(),
            &root,
            vb_app::now_secs(),
        );
        // Where the focus was: that block again.
        if let Some(id) = focus {
            self.open_block(id, cx);
        }
        cx.notify();
    }

    /// Swap in a freshly opened image: new viewer, renderer and session.
    pub(crate) fn install_document(
        &mut self,
        o: Opened,
        backend: Option<Backend>,
        start: bool,
        cx: &mut Context<Self>,
    ) {
        // Leaving a colleague's block that stays on screen: it stays
        // connected (ShareJoin J3).
        if !start {
            self.rest_their_block(self.nav.open_target);
        }
        // Sharing and leaving one of the share's files (ShareScope Z1): it
        // is pinned; its segmentation is kept and its session goes on in
        // the background, each file in its own room. Coming back to one,
        // its session comes back.
        let covers = |p: Option<&PathBuf>| {
            p.is_some_and(|p| self.share.as_ref().is_some_and(|sh| sh.covers(p)))
        };
        let next_in = !start && covers(o.image.as_ref());
        let now_in = covers(self.image_path.as_ref());
        let leaving = self
            .image_path
            .clone()
            .filter(|p| now_in && !start && o.image.as_ref() != Some(p));
        let back = if next_in {
            self.share_bg
                .iter()
                .position(|b| o.image.as_ref() == Some(&b.path))
                .map(|i| self.share_bg.remove(i))
        } else {
            None
        };
        // The open file's unsaved edits stay in memory (SaveKeep 02 A);
        // a shared file's always (its room may change it meanwhile).
        let grid = (o.viewer.image.dims(), o.viewer.image.affine());
        let carry_seg = (std::mem::take(&mut self.nav.carry_seg)
            && !start
            && self.has_labels()
            && !self.viewer.mesh_only
            && self.viewer.image.dims() == grid.0
            && (0..3).all(|r| {
                (0..4).all(|c| (self.viewer.image.affine().0[r][c] - grid.1.0[r][c]).abs() < 1e-3)
            }))
        .then(|| self.take_edits());
        if carry_seg.is_none() {
            self.park_open_edits(o.image.as_deref(), leaving.is_some());
        }
        if let Some(path) = leaving
            && let Some(mut session) = self.session.take()
        {
            let mut bg = Viewer::with_source(self.viewer.image.clone(), self.viewer.window, None);
            bg.peers = std::mem::take(&mut self.viewer.peers);
            bg.user_name = self.viewer.user_name.clone();
            session.away = !next_in;
            self.share_bg.push(super::share_ui::ShareBg {
                path,
                viewer: bg,
                session,
            });
        }
        self.warming_start_backend = false;
        self.warm_start_slices = None;
        let mut viewer = o.viewer;
        viewer.compute_in_background = true;
        // 3D is off until asked for (S, or the 3D card's switch), opening
        // a segmentation included; once turned on it stays on for the next
        // image. Meshes alone are the 3D page.
        let had_image = self.image_path.is_some() && !self.viewer.mesh_only;
        viewer.surface.shown =
            viewer.mesh_only || (!start && had_image && self.viewer.surface.shown);
        // From meshes alone to an image under them (board MeshAlone 02 A):
        // the 3D camera stays, and the layout comes back to 1+3.
        let from_meshes = self.viewer.mesh_only && !viewer.mesh_only && !start;
        if from_meshes {
            viewer.surface.camera = self.viewer.surface.camera;
        }
        // Layers stay over whatever image opens next (not on the start
        // screen); meshes alone bring their own. Which slot keeps them is
        // decided below (BrowseKeep).
        let mut carried = false;
        if viewer.mesh_only && !viewer.meshes.is_empty() {
            self.nav.pending_layers = None;
        } else if !start && let Some(p) = self.nav.pending_layers.take() {
            carried = true;
            viewer.overlays = p.overlays;
            viewer.meshes = p.meshes;
            viewer.meshes_generation = self.viewer.meshes_generation + 1;
            viewer.cursor = p.cursor;
            viewer.pan = p.pan;
        } else if !start {
            viewer.overlays = std::mem::take(&mut self.viewer.overlays);
            viewer.meshes = std::mem::take(&mut self.viewer.meshes);
            viewer.meshes_generation = self.viewer.meshes_generation + 1;
            viewer.current_overlay = self
                .viewer
                .current_overlay
                .min(viewer.overlays.len().saturating_sub(1));
        }
        // The same subject's next image (another run, the T1 beside the
        // BOLD): the crosshair stays where it was in scanner space, if that
        // is inside the new image. Comparing runs is looking at the same
        // place; it used to jump back to the middle on every image.
        if !start && !carried && had_image && !viewer.mesh_only {
            let subject = |p: Option<&std::path::Path>| {
                let ws = self.nav.ws.as_ref()?;
                let s = &ws.images[ws.find(p?)?].subject;
                (!s.is_empty()).then(|| s.clone())
            };
            let same = subject(self.image_path.as_deref()).is_some_and(|a| subject(o.image.as_deref()) == Some(a));
            if same && viewer.voxel_at(self.viewer.cursor).is_some() {
                viewer.cursor = self.viewer.cursor;
            }
        }
        let mut warnings = o.warnings;
        let back_peers = back.as_ref().map(|b| b.viewer.peers.clone());
        let scope_room = if back.is_none() && next_in {
            let name = self.my_name.clone();
            self.share
                .as_mut()
                .zip(o.image.as_ref())
                .map(|(sh, p)| (sh.offer_file(p, o.source.clone(), &viewer), sh.own_session(&name)))
        } else {
            None
        };
        let session = if let Some(b) = back {
            let mut s = b.session;
            s.away = false;
            s.looking_at = None;
            Some(s)
        } else if let Some((room, opts)) = scope_room {
            match Session::start_in(&opts, Some(&room), &*o.source, &mut viewer) {
                Ok(s) => Some(s),
                Err(e) => {
                    warnings.push(format!("{}{e}", vb_app::i18n::tr("协作：", "Collaboration: ")));
                    None
                }
            }
        } else {
            self
            .session_opts
            .as_ref()
            .filter(|_| !start)
            .and_then(|opts| match Session::start(opts, &*o.source, &mut viewer) {
                Ok(s) => Some(s),
                Err(e) => {
                    warnings.push(format!(
                        "{}{e}",
                        vb_app::i18n::tr("协作：", "Collaboration: ")
                    ));
                    None
                }
            })
        };
        self.image_source = (!start).then(|| o.source.clone());
        // Series swap frames constantly: the CPU renderer takes any image.
        self.backend = backend.unwrap_or_else(|| {
            Backend::new(o.source, &viewer, self.force_cpu || o.series.is_some())
        });
        if session.is_some()
            && let Backend::Gpu(_, generation, _) = &mut self.backend
        {
            // Joining can apply pending journal edits before the first frame.
            *generation = u64::MAX;
        }
        let frames = 1;
        self.fourd = o.series.map(fourd::FourD::new);
        if let (Some(f), Some(p)) = (&mut self.fourd, &o.image) {
            f.tables = vb_app::tables::for_run(p, f.series.frames, f.series.tr);
            warnings.extend(f.tables.fd_note());
            if let Some((_, prov)) = self.nav.fd_prov_after_open.take().filter(|(q, _)| q == p) {
                f.tables.prefer_fd("proc");
                f.fd_prov = Some(prov);
            }
        }
        self.saved_at = (viewer.seg.undo_depth(), viewer.seg.redo_depth());
        self.saved_tip = viewer.seg.undo_tip();
        self.saved_table = viewer.seg.table.clone();
        // The workspace stays. What opens goes into a slot (board BrowseKeep
        // 01 A): the browse slot as a new draft (a file from the list), a
        // block with its own items, or the slot it is already (its base
        // changed, or the browse slot back to its file).
        let desk = if start {
            None
        } else {
            self.viewer.subjects.take()
        };
        // How the brush is set (size, range, KEEP OTHERS…) stays from image
        // to image; the tool in hand only when the segmentation came along
        // or the same file opened again.
        if !start && !self.viewer.mesh_only {
            let mut edit = self.viewer.edit.clone();
            if carry_seg.is_none() && self.image_path != o.image {
                edit.tool = viewer.edit.tool;
            }
            viewer.edit = edit;
        }
        self.viewer = viewer;
        if let Some((p, k)) = self.nav.frame_after_open.take()
            && o.image.as_ref() == Some(&p)
        {
            self.fourd_set_frame(k);
        }
        let old_base = self.image_path.clone();
        let same = old_base.is_some() && old_base == o.image;
        let target =
            self.nav
                .open_target
                .take()
                .unwrap_or(if same || carried || self.nav.keep_base {
                    super::desk::Target::Same
                } else {
                    super::desk::Target::Browse
                });
        if let Some(mut s) = desk {
            let to = match target {
                super::desk::Target::Block(id) if s.by_id(id).is_some() => Some(id),
                super::desk::Target::Same => s.at,
                _ => None,
            };
            self.swap_slot(&mut s, to, old_base.clone());
            // A block whose base changed (LAYERS' UNDER) is on the new one.
            if let (Some(k), Some(new)) = (s.current(), o.image.as_ref())
                && s.cells[k].path != *new
            {
                let name = self.block_name_of(new);
                let mut cell = super::desk::open_cell_of(self, name, new);
                cell.id = s.cells[k].id;
                s.cells[k] = cell;
            }
            if let Some(new) = &o.image {
                s.open = new.clone();
            }
            self.viewer.subjects = (!s.cells.is_empty()).then_some(s);
        }
        if target == super::desk::Target::Browse && !start && !self.viewer.mesh_only {
            // A new file in the browse slot: the draft laid on the one
            // before goes with it.
            self.viewer.overlays.clear();
            self.viewer.meshes.clear();
            self.viewer.meshes_generation += 1;
            self.viewer.current_overlay = 0;
        }
        // The old base stays in the block, its eye closed (02 A, 03); the
        // new base is no longer one of its items.
        if std::mem::take(&mut self.nav.keep_base) && !start {
            let new = o.image.clone();
            self.viewer.overlays.retain(|l| l.path.is_none() || l.path != new);
            if let Some(old) = old_base.filter(|p| Some(p) != new.as_ref())
                && !self.viewer.overlays.iter().any(|l| l.path.as_ref() == Some(&old))
                && let Some(l) = super::desk::image_item(&old, false)
            {
                self.viewer.overlays.push(l);
            }
            self.viewer.current_overlay =
                self.viewer.current_overlay.min(self.viewer.overlays.len().saturating_sub(1));
        }
        // A share is pinned to its file (ShareScope Z1): another file
        // leaves it running in the background; the start page, or the
        // same file opened again, ends it. Another file leaves a share
        // joined.
        let reloaded = self.share.is_some() && same && back_peers.is_none();
        if start || reloaded {
            self.share_bg.clear();
            self.share = None;
        }
        // A joined share stays joined over another file (ShareJoin J1):
        // their blocks stay in WORKSPACE; only the start page leaves it.
        if start && self.joined.is_some() {
            self.drop_theirs();
            self.joined = None;
            self.joined_share = None;
        }
        if start || reloaded || self.joined.is_some() {
            self.viewer.peers.clear();
            self.viewer.read_only = false;
            self.viewer.no_notes = false;
        }
        self.session = session;
        if next_in
            && let (Some(sh), Some(p)) = (self.share.as_mut(), o.image.as_ref())
        {
            sh.pin(p);
        }
        // Back on the shared file: the people in it are here again.
        if let Some(p) = back_peers {
            self.viewer.peers = p;
        }
        self.remote = None;
        self.cache_open = false;
        self.given_open = false;
        // The old file name leaves the header as the new one comes (LEAVE).
        if !start && self.image_path.is_some() && self.image_path != o.image {
            let name = self.breadcrumb_parts().pop().unwrap_or_default();
            let seed = o
                .image
                .as_ref()
                .map_or(0, |p| vb_app::dots::seed_of(&p.to_string_lossy()));
            self.motion.leave(name, seed);
        }
        self.image_path = o.image;
        self.phantom = false;
        self.labels_path = o.labels;
        if self.viewer.mesh_only {
            // Meshes alone: the 3D page, slices when asked (board MeshAlone 01 A).
            self.viewer.surface.shown = true;
            self.arrangement = vb_app::Arrangement::Single;
            self.main_view = vb_app::MainView::Surface;
            self.viewer.edit.tool = vb_app::Tool::Navigate;
        } else if from_meshes {
            self.arrangement = vb_app::Arrangement::Main;
            self.main_view = vb_app::MainView::Slice(self.viewer.active_plane);
        } else if !start {
            self.mosaic_default();
        }
        self.fit_slab_pending = !start;
        self.labels_offered = false;
        // Around the new image (never on it), the interface plays ARRIVE.
        if let Some(p) = &self.image_path {
            self.motion
                .queue_arrive(vb_app::dots::seed_of(&p.to_string_lossy()));
        } else if let Some(t) = &self.remote_title {
            // A colleague's file (ShareJoin 01: moving between theirs).
            self.motion.queue_arrive(vb_app::dots::seed_of(t));
        }
        self.save_override = self.initial_save.take();
        self.save_path = self.compute_save_path();
        // …and come back when their file does.
        match carry_seg {
            Some(p) => self.put_edits(p),
            None => self.unpark_edits(),
        }
        self.start = start;
        // NEARBY lives on the start page (Share 03): listen there only.
        self.listen_nearby(cx);
        self.workspace_menu_open = false;
        self.workspace_menu_hover = None;
        // Meshes alone are remembered by the mesh, not its folder (whose
        // first image would open instead).
        let remembered = if self.viewer.mesh_only {
            self.image_path.clone()
        } else {
            self.nav.ws.as_ref().map(|ws| ws.root.clone())
        };
        if let Some(p) = remembered.or(self.image_path.clone()) {
            self.remember(&p)
        }
        // Opening is using: both of the folder's clocks start again
        // (board Idle 04 B).
        if let Some(root) = self.nav.ws.as_ref().map(|w| w.root.clone()) {
            let _ = self.laid_memory.touch(
                &vb_app::laid::Memory::default_path(),
                &root,
                vb_app::now_secs(),
            );
        }
        let (title, geometry) = describe(&self.viewer, self.image_path.as_deref(), self.phantom);
        self.title = self
            .nav
            .ws
            .as_ref()
            .and_then(|ws| {
                self.current_entry()
                    .and_then(|i| ws.images[i].dicom.as_ref())
            })
            .map_or(title, |s| s.title.clone());
        self.geometry = geometry;
        // Opened from a share: the sharer's file name.
        if let Some(t) = self.remote_title.take() {
            self.title = t;
        }
        let _ = frames;
        self.refresh_file_info();
        // GPU images of the old file are dropped at the next frame.
        let now = std::time::Instant::now(); // clock: real
        self.stale
            .extend(self.panes.drain(..).map(|(_, _, i)| (now, i)));
        self.stale
            .extend(self.surface.take().map(|(_, i)| (now, i)));
        self.stale
            .extend(self.ring_backdrop.take().map(|(_, i)| (now, i)));
        self.stale
            .extend(self.minimaps.drain(..).map(|(_, i)| (now, i)));
        self.raw.clear();
        self.renaming = None;
        self.composing = None;
        self.menu = None;
        self.ask = None;
        self.expand_to_current();
        self.dirty = true;
        let came_with_labels = self.labels_path.is_some();
        self.bring_back_notes();
        self.restore_laid(cx);
        // After the folder is laid: it may name the file compared beside.
        self.restore_pair();
        // A segmentation asked for and turned down, then the folder's own
        // laid on again: say which is shown (issue #23).
        if !came_with_labels
            && !warnings.is_empty()
            && let Some(name) = self.labels_path.as_ref().and_then(|p| p.file_name())
        {
            let name = name.to_string_lossy();
            warnings.push(if vb_app::i18n::english() {
                format!("showing this folder's segmentation {name}")
            } else {
                format!("现在显示的是文件夹里的分割 {name}")
            });
        }
        if !start {
            if warnings.is_empty() {
                let prefix = self.tr("已打开", "Opened");
                self.show_toast(format!("{prefix} {}", self.title), true, cx);
            } else {
                self.show_toast(warnings.join(" · "), false, cx);
            }
        }
        if start {
            if let Some((_, stop)) = self.nav.watch.take() {
                stop.store(true, Ordering::Relaxed);
            }
        } else {
            self.ensure_watch(cx);
        }
        if let Some((p, files)) = self.nav.layers_after_open.take()
            && self.image_path.as_ref() == Some(&p)
        {
            for f in files {
                self.add_layer_file(&f, super::layers_ui::layer_class(&f), cx);
            }
        }
        cx.notify();
    }

    /// The 08 FILE page for the open image.
    pub(crate) fn refresh_file_info(&mut self) {
        let frames = self.fourd.as_ref().map_or(1, |f| f.series.frames);
        let mesh_only = self.viewer.mesh_only;
        self.file_info = self.image_path.as_ref().filter(|_| !mesh_only).map(|p| {
            let ws = self.nav.ws.as_ref();
            let entry = ws.and_then(|ws| self.current_entry().map(|i| &ws.images[i]));
            vb_app::fileinfo::describe(
                ws,
                entry,
                p,
                Some((self.viewer.image.dims(), self.viewer.image.affine(), frames)),
            )
        });
    }

    /// Where Save writes: our derivative (BIDS) or next to the image; a
    /// `--save` path given at start wins for the first file.
    /// Flows A: opening shows the image only. Picking up a painting tool
    /// with no segmentation loaded brings the image's own in place (our
    /// edits first), so the view stays and saving never writes an empty
    /// volume over earlier edits. Once per image; never in a shared room.
    pub(crate) fn bring_labels(&mut self) {
        if self.viewer.edit.tool == vb_app::Tool::Navigate {
            return;
        }
        self.bring_labels_now();
    }

    /// The same, whatever tool is in hand (a region copied from an atlas
    /// into the segmentation, board Pointer 05′).
    pub(crate) fn bring_labels_now(&mut self) {
        if self.labels_offered || self.labels_path.is_some() || self.session.is_some() {
            return;
        }
        self.labels_offered = true;
        let Some(path) = self
            .nav
            .ws
            .as_ref()
            .zip(self.image_path.as_ref())
            .and_then(|(ws, img)| ws.find(img).map(|i| &ws.images[i]))
            .and_then(|e| e.default_segmentation())
            .map(|s| s.path.clone())
        else {
            return;
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.viewer.notice = Some(
            match vb_app::open::load_labels_into(&mut self.viewer, &path) {
                Ok(warnings) => {
                    self.labels_path = Some(path);
                    self.save_path = self.compute_save_path();
                    warnings.into_iter().next().unwrap_or_else(|| {
                        format!(
                            "{}{name}",
                            vb_app::i18n::tr("已载入分割 · ", "Segmentation loaded · ")
                        )
                    })
                }
                Err(e) => e,
            },
        );
    }

    /// Load a segmentation under the open image in place, or none (then a
    /// brush starts a new one rather than bringing the saved one in).
    pub(crate) fn use_labels(&mut self, choice: SegChoice) {
        self.labels_offered = true;
        // In a session (a share, a lab server) the room stays: the new
        // segmentation goes to everyone as one op (ShareFiles 5 A).
        if self.session.is_some() {
            let empty = || {
                vb_core::Volume::filled(self.viewer.image.dims(), self.viewer.image.affine(), 0u16)
            };
            let done = match &choice {
                SegChoice::File(path) => vb_app::open::swap_labels_shared(&mut self.viewer, path),
                SegChoice::Default | SegChoice::Empty => {
                    let e = empty();
                    self.viewer.swap_labels_shared(&e, None)
                }
            };
            match done {
                Ok(_) => {
                    self.labels_path = match choice {
                        SegChoice::File(p) => Some(p),
                        _ => None,
                    };
                }
                Err(e) => self.viewer.notice = Some(e),
            }
            self.save_path = self.compute_save_path();
            self.dirty = true;
            return;
        }
        match choice {
            SegChoice::File(path) => {
                match vb_app::open::load_labels_into(&mut self.viewer, &path) {
                    Ok(warnings) => {
                        self.labels_path = Some(path);
                        self.viewer.notice = warnings.into_iter().next();
                    }
                    Err(e) => self.viewer.notice = Some(e),
                }
            }
            SegChoice::Default | SegChoice::Empty => {
                if self.viewer.replace_labels(None).is_ok() {
                    self.labels_path = None;
                }
            }
        }
        self.save_path = self.compute_save_path();
    }

    pub(crate) fn compute_save_path(&self) -> PathBuf {
        if let Some(p) = &self.save_override {
            return p.clone();
        }
        if let (Some(ws), Some(i)) = (&self.nav.ws, self.current_entry()) {
            return ws.save_target(i);
        }
        match (&self.labels_path, &self.image_path) {
            // Our own output (saved before): keep writing it.
            (Some(l), _)
                if l.file_name().is_some_and(|n| {
                    vb_core::nifti::file_stem(&n.to_string_lossy())
                        .is_some_and(|stem| stem.ends_with("_edited"))
                }) || l.to_string_lossy().contains(vb_app::files::PIPELINE) =>
            {
                l.clone()
            }
            (Some(l), _) => {
                let name = l
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let stem = vb_core::nifti::file_stem(&name).unwrap_or(&name);
                l.with_file_name(format!("{stem}_edited.nii.gz"))
            }
            (None, Some(img)) => {
                let name = img
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let stem = vb_core::nifti::file_stem(&name).unwrap_or(&name);
                img.with_file_name(format!("{stem}_{}_dseg.nii.gz", vb_app::files::PIPELINE))
            }
            (None, None) => PathBuf::from("labels_edited.nii.gz"),
        }
    }

    /// How far a newly found row has arrived (0..1), if it is new.
    pub(crate) fn row_arrival(&self, path: &Path) -> Option<f32> {
        let (since, rows) = self.nav.arrived.as_ref()?;
        let k = rows.iter().position(|p| p == path)?;
        // Input finishes it (rule M6).
        if !self.motion.transitions() {
            return None;
        }
        let beat = vb_app::rhythm::TEMPO.beat();
        let t = since.elapsed().as_secs_f64() - k as f64 * beat / 4.0;
        let d = vb_app::motion::ROW_ARRIVE.beats * beat;
        Some(vb_app::ease::SETTLE.at((t / d).clamp(0.0, 1.0)) as f32)
    }

    /// Watch the open workspace's folder; a change rescans it once the
    /// folder has been quiet for two beats.
    pub(crate) fn ensure_watch(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.nav.ws.as_ref().map(|ws| ws.root.clone()) else {
            return;
        };
        if self.nav.watch.as_ref().is_some_and(|(r, _)| *r == root) {
            return;
        }
        if let Some((_, stop)) = self.nav.watch.take() {
            stop.store(true, Ordering::Relaxed);
        }
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.nav.watch = Some((root.clone(), stop.clone()));
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let watching = stop.clone();
        std::thread::spawn(move || {
            let mut w = vb_app::watch::Watch::default();
            let start = std::time::Instant::now(); // clock: real
            while !watching.load(Ordering::Relaxed) {
                if w.observe(
                    vb_app::watch::snapshot(&root),
                    start.elapsed().as_secs_f64(),
                ) && tx.send(()).is_err()
                {
                    break;
                }
                std::thread::sleep(Duration::from_secs_f64(vb_app::watch::POLL));
            }
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs_f64(vb_app::watch::POLL))
                    .await;
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let due = rx.try_recv().is_ok();
                let alive = this.update(cx, |this: &mut VoxelBase, cx| {
                    if due {
                        this.rescan_arriving(cx);
                    }
                    // Keep drawing while rows arrive.
                    if this.nav.arrived.as_ref().is_some_and(|(t, rows)| {
                        let beat = vb_app::rhythm::TEMPO.beat();
                        t.elapsed().as_secs_f64()
                            < (rows.len() as f64 / 4.0 + vb_app::motion::ROW_ARRIVE.beats) * beat
                    }) {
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

    /// Rescan; rows that are new arrive in data order.
    pub(crate) fn rescan_arriving(&mut self, cx: &mut Context<Self>) {
        let before: BTreeSet<PathBuf> = self
            .nav
            .ws
            .as_ref()
            .map(|ws| ws.images.iter().map(|e| e.path.clone()).collect())
            .unwrap_or_default();
        self.rescan();
        let new: Vec<PathBuf> = self
            .nav
            .ws
            .as_ref()
            .map(|ws| {
                ws.images
                    .iter()
                    .map(|e| e.path.clone())
                    .filter(|p| !before.contains(p))
                    .collect()
            })
            .unwrap_or_default();
        if !new.is_empty() {
            self.nav.arrived = Some((super::clock::Instant::now(), new));
        }
        self.dirty = true;
        cx.notify();
    }

    /// Re-read the workspace (after a save, or on request).
    pub(crate) fn rescan(&mut self) {
        if let Some(ws) = &self.nav.ws {
            self.nav.ws = Some(ws.rescan());
        }
        self.save_path = self.compute_save_path();
    }

    /// Open the previous / next visible image. Rows that are not one (an
    /// events.tsv beside its run, a file that cannot be read) are passed
    /// over: stepping used to stop on the events table, failing there
    /// again on every press, so run-02 was never reached.
    pub(crate) fn step_image(&mut self, delta: i32, cx: &mut Context<Self>) {
        let ws = self.nav.ws.as_ref();
        let current = self.current_entry();
        let vis: Vec<usize> = self
            .visible()
            .into_iter()
            .filter(|&i| {
                Some(i) == current
                    || ws.is_some_and(|ws| {
                        let e = &ws.images[i];
                        e.class != vb_app::files::Class::Table && e.unreadable.is_none()
                    })
            })
            .collect();
        if vis.is_empty() {
            return;
        }
        let at = self
            .current_entry()
            .and_then(|c| vis.iter().position(|&i| i == c));
        let next = match at {
            Some(k) => (k as i64 + delta as i64).clamp(0, vis.len() as i64 - 1) as usize,
            None => 0,
        };
        if Some(next) == at {
            return;
        }
        let path = self.nav.ws.as_ref().unwrap().images[vis[next]].path.clone();
        self.request_open(path, SegChoice::Default, cx);
    }

    /// Choose a folder to browse.
    pub(crate) fn open_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(self.tr("打开文件夹", "Open a folder").into()),
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this: &mut VoxelBase, cx| this.open_path(&dir, cx));
        })
        .detach();
    }

    // --- Drawing --------------------------------------------------------------

    pub(crate) fn navigator(&self, elapsed: Option<f64>, cx: &mut Context<Self>) -> Div {
        let panel = ui::glass(8.0)
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden();
        let Some(ws) = &self.nav.ws else {
            // Joined without a folder of our own: their group and source
            // above the empty page (ShareJoin J1–J2).
            return panel
                .children(self.desk_map(cx))
                .children(self.their_source(cx))
                .child(self.nav_empty(cx));
        };
        // Folders dropped on the sidebar join it (board Folders 04); files
        // open as anywhere else.
        let panel = panel.on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
            let dirs: Vec<PathBuf> = paths
                .paths()
                .iter()
                .filter(|p| p.is_dir())
                .cloned()
                .collect();
            if !dirs.is_empty() && dirs.len() == paths.paths().len() {
                cx.stop_propagation();
                this.join_folders(dirs, cx);
            }
        }));
        let current = self.current_entry();
        let head = self.files_top(cx);
        // Tree.
        let visible: BTreeSet<usize> = self.visible().into_iter().collect();
        let filtered = self.nav.filter != 0 || !self.nav.query.is_empty();
        let mut tree = ui::probe(div(), ui::Probe::Scroll, "nav-tree")
            .id("nav-tree")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.nav_scroll)
            .px(px(8.0))
            .py(px(6.0))
            .flex()
            .flex_col()
            .gap(px(2.0));
        let folders = self.folders();
        let several = folders.len() > 1;
        // Walked into a folder (02″ A): only it; a stale root (the folder
        // went) counts as not inside.
        let inside = self
            .nav
            .inside
            .clone()
            .filter(|(r, _)| folders.iter().any(|(_, w, _)| w.root == *r));
        for (slot, fws, active) in folders {
            if inside.as_ref().is_some_and(|(r, _)| *r != fws.root) {
                continue;
            }
            let vis: BTreeSet<usize> = if active {
                visible.clone()
            } else {
                self.visible_in(fws).into_iter().collect()
            };
            // Every folder wears its head, one alone too (board FilesPanel
            // 02 A): the head holds its ×, its progress and its filters.
            if several && vis.is_empty() && filtered {
                continue;
            }
            let cur = if active { current } else { None };
            if let Some((_, Some(key))) = &inside {
                // A subfolder: a path to come back by, then its rows.
                tree = tree
                    .child(self.crumb(fws, key, vis.len(), cx))
                    .child(self.inside_rows(fws, slot, active, key, &vis, cur, elapsed, cx));
                continue;
            }
            tree = tree.child(self.folder_head(fws, slot, active, cx));
            if self.nav.folded.contains(&fws.root) && !filtered && inside.is_none() {
                continue;
            }
            let rows = if fws.is_tree() {
                self.tree_rows(fws, slot, active, &vis, filtered, cur, cx)
            } else {
                self.flat_rows(fws, slot, active, &vis, filtered, cur, elapsed, cx)
            };
            tree = tree.child(super::folders::hang(rows, 0.0));
        }
        // A single file (board Empty, 02 A): say why, under its row.
        if ws.images.len() == 1 && !filtered && !several {
            tree = tree.child(
                div()
                    .flex_none()
                    .px(px(6.0))
                    .pt(px(6.0))
                    .text_size(px(12.0))
                    .line_height(px(17.0))
                    .text_color(c(TEXT_3))
                    .child(ui::prose(self.tr(
                        "同一文件夹里没有其他影像。",
                        "No other images in this folder.",
                    ))),
            );
        }

        // Foot.
        // Inside the workspace: relative; beside it (DICOM → P0142-voxelbase):
        // `../P0142-voxelbase`; elsewhere (the config folder) the short path.
        let save_rel = self
            .saves_dir(ws)
            .as_deref()
            .map(|p| {
                if let Ok(r) = p.strip_prefix(&ws.root) {
                    r.display().to_string()
                } else if let Some(r) = ws.root.parent().and_then(|up| p.strip_prefix(up).ok()) {
                    format!("../{}", r.display())
                } else {
                    short_path(p)
                }
            })
            .unwrap_or_default();
        // The opened folder itself by its name, not `./`.
        let save_rel = if save_rel.is_empty() {
            ws.root
                .file_name()
                .map_or_else(|| ".".into(), |n| n.to_string_lossy().to_string())
        } else {
            save_rel
        };
        // Foot (board FilesPanel 05 A): where edits go, and the keys that
        // walk the list. Adding and rescanning live behind + at the top.
        let foot = div()
            .flex_none()
            .px(px(14.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(line(0.08))
            .child(
                div()
                    .id("nav-saves")
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(ui::mono("saves to", 10.0).flex_none().text_color(c(TEXT_4)))
                    // A long path fades out at its end (names.md F1),
                    // whole a hover away in the tip.
                    .child({
                        let shown = format!("{save_rel}/");
                        ui::probe(div(), ui::Probe::Clip, "nav-saves-path")
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .font_family(ui::MONO)
                            .text_size(px(10.0))
                            .text_color(c(TEXT_2))
                            .child(shown.clone())
                            .child(ui::name_fade(c(INK), ui::need_plain(shown, ui::MONO, 10.0), 1.0))
                    })
                    .when(ws.skipped > 0, |d| {
                        d.child(
                            ui::mono(format!("{} skipped", ws.skipped), 10.0)
                                .flex_none()
                                .text_color(c(TEXT_4)),
                        )
                    })
                    .child(
                        div()
                            .flex_none()
                            .ml(px(6.0))
                            .flex()
                            .gap(px(4.0))
                            .child(ui::mono("⌘↑↓", 10.0).text_color(c(TEXT)))
                            .child(ui::mono("prev/next", 10.0).text_color(c(TEXT_4))),
                    ),
            );
        // Stepping into a folder or out (folder.step): the list slides
        // in from that side.
        let step = if self.motion.transitions() { self.folder_step.offset() } else { 0.0 };
        // Both edges fade wherever there is more beyond.
        let tree = div()
            .relative()
            .flex_1()
            .min_h_0()
            .left(px(24.0 * step))
            .opacity(1.0 - 0.8 * step.abs().min(1.0))
            .child(tree)
            .children(ui::scroll_edges(
                &self.nav_scroll,
                "nav-tree",
                ui::Under::Flat(ui::FROSTED),
            ));
        // What is on screen, above where it comes from (FilesFlow 08 A).
        panel
            .child(head)
            .children(self.desk_map(cx))
            .children(self.their_source(cx))
            .child(tree)
            // Rows picked: the foot gives way to the bar that puts them on
            // screen (DeskAdd 02 A).
            .child(if self.nav.picked.is_empty() {
                foot
            } else {
                self.pick_bar(cx)
            })
    }

    /// The top of the drawer (board FilesPanel 02 A): FILES, then ⌕ to
    /// find a file and + for everything that adds to the list. The filter
    /// field shows only while it has the keyboard or holds words.
    fn files_top(&self, cx: &mut Context<Self>) -> Div {
        let corner = |id: &'static str| {
            ui::hit(id)
                .size(px(26.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(|s| s.bg(line(0.08)))
        };
        let find = corner("nav-find")
            .child(find_glyph(c(if self.nav.filtering { TEXT } else { TEXT_3 })))
            .tooltip(|_, cx| cx.new(|_| ui::Tip("find".into(), "".into())).into())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.nav.add_menu = false;
                this.nav.filtering = true;
                this.composing = None;
                this.renaming = None;
                this.preedit.clear();
                this.focus.focus(window, cx);
                cx.notify();
            }));
        let add = corner("nav-add")
            .when(self.nav.add_menu, |d| d.bg(line(0.10)))
            .child(ui::mono("+", 15.0).text_color(c(if self.nav.add_menu {
                TEXT
            } else {
                TEXT_3
            })))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.nav.add_menu = !this.nav.add_menu;
                cx.notify();
            }));
        let mut top = div()
            .flex_none()
            .px(px(14.0))
            .pt(px(10.0))
            .pb(px(8.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .border_b_1()
            .border_color(line(0.08))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(ui::mono("files", 11.0).text_color(c(TEXT_3)))
                    .child(div().flex_1())
                    .child(find)
                    .child(add),
            );
        if self.nav.filtering || !self.nav.query.is_empty() {
            top = top.child(self.filter_field(cx));
        }
        if self.nav.add_menu {
            top = top.child(self.add_menu(cx));
        }
        top
    }

    /// The filter field under the top line, and its ×.
    fn filter_field(&self, cx: &mut Context<Self>) -> Div {
        let field = ui::probe_button(div(), "nav-filter")
            .id("nav-filter")
            .flex_1()
            .min_w_0()
            .h(px(30.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .rounded(px(4.0))
            .border_1()
            .border_color(if self.nav.filtering {
                ca(TEXT, 0.55)
            } else {
                line(0.14)
            })
            .bg(c(SURFACE))
            .font_family(ui::MONO)
            .text_size(px(11.0))
            .cursor_text()
            .child(if self.nav.query.is_empty() && self.preedit.is_empty() {
                div()
                    .flex()
                    .child(div().text_color(c(TEXT)).child("▏"))
                    .child(div().text_color(c(TEXT_4)).child("sub-0…  T1w"))
            } else {
                div()
                    .min_w_0()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_color(c(TEXT))
                    .child(if self.nav.filtering {
                        self.with_caret(&self.nav.query)
                    } else {
                        self.nav.query.clone()
                    })
            })
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.nav.filtering = true;
                this.composing = None;
                this.renaming = None;
                this.preedit.clear();
                this.focus.focus(window, cx);
                cx.notify();
            }))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                if this.nav.filtering {
                    this.leave_file_filter();
                    cx.notify();
                }
            }));
        let clear = (!self.nav.query.is_empty()).then(|| {
            ui::probe_button(div(), "nav-filter-clear")
                .id("nav-filter-clear")
                .size(px(30.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(|s| s.bg(line(0.08)))
                .child(ui::mono("×", 15.0).text_color(c(TEXT_3)))
                .tooltip(|_, cx| {
                    cx.new(|_| ui::Tip("clear filter".into(), "ESC".into()))
                        .into()
                })
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.nav.query.clear();
                    this.leave_file_filter();
                    cx.notify();
                }))
        });
        div()
            .flex()
            .gap(px(6.0))
            .child(field)
            .children(clear)
    }

    /// What + offers (board FilesPanel 05 A): add a folder or a file beside
    /// these, open a folder in their place, look for new files.
    fn add_menu(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let item = |id: &'static str, label: &'static str| {
            ui::hit(id)
                .h(px(30.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .rounded(px(4.0))
                .cursor_pointer()
                .text_size(px(12.0))
                .text_color(c(TEXT))
                .hover(|s| s.bg(line(0.08)))
                .child(label)
        };
        div()
            .id("nav-add-menu")
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(4.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(line(0.12))
            .bg(c(SURFACE))
            .child(
                item("nav-add-folder", self.tr("添加文件夹 …", "Add folder …")).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.nav.add_menu = false;
                        this.add_folder(cx);
                    }),
                ),
            )
            .child(
                item("nav-add-file", self.tr("添加文件 …", "Add file …")).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.nav.add_menu = false;
                        this.add_file(cx);
                    },
                )),
            )
            .child(div().h(px(1.0)).mx(px(6.0)).my(px(2.0)).bg(line(0.08)))
            .child(
                item(
                    "nav-open",
                    self.tr("改为打开文件夹 …", "Open folder instead …"),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.nav.add_menu = false;
                    this.open_folder(cx);
                })),
            )
            .child(
                item("nav-rescan", self.tr("查找新文件", "Check for new files")).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.nav.add_menu = false;
                        this.rescan();
                        cx.notify();
                    }),
                ),
            )
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                if this.nav.add_menu {
                    this.nav.add_menu = false;
                    cx.notify();
                }
            }))
    }

    /// The rows of a subfolder walked into (02″ A): a tree folder's own
    /// rows and folders, or one BIDS subject's.
    #[allow(clippy::too_many_arguments)]
    fn inside_rows(
        &self,
        ws: &Workspace,
        slot: usize,
        active: bool,
        key: &str,
        visible: &BTreeSet<usize>,
        current: Option<usize>,
        elapsed: Option<f64>,
        cx: &mut Context<Self>,
    ) -> Div {
        if ws.is_tree()
            && let Some(rows) = self.subtree_rows(ws, slot, active, key, visible, current, cx)
        {
            return rows;
        }
        self.flat_rows(ws, slot, active, visible, true, current, elapsed, cx)
    }

    /// Above a subfolder walked into (02″ A): ‹ to come back, the path
    /// (the folder, then the subfolder, lit), how many.
    fn crumb(&self, ws: &Workspace, key: &str, count: usize, cx: &mut Context<Self>) -> Div {
        let root = ws.root.clone();
        let alone = self.folders().len() < 2;
        let leaf = if ws.is_bids() {
            format!("sub-{key}")
        } else {
            key.replace('/', " / ")
        };
        div()
            .flex_none()
            .min_h(px(32.0))
            .mt(px(4.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                ui::hit("nav-back")
                    .size(px(20.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(line(0.10)))
                    .child(ui::mono("‹", 13.0).text_color(c(TEXT)))
                    .tooltip(|_, cx| cx.new(|_| ui::Tip("back".into(), "ESC".into())).into())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.nav.inside = None;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        ui::hit("nav-crumb-folder")
                            .cursor_pointer()
                            .text_color(c(TEXT_4))
                            .hover(|s| s.text_color(c(TEXT_2)))
                            .child(ui::mono(ws.title(), 10.0))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.nav.inside = (!alone).then(|| (root.clone(), None));
                                cx.notify();
                            })),
                    )
                    .child(ui::mono("/", 10.0).text_color(c(TEXT_4)))
                    .child(ui::mono(leaf, 10.0).text_color(c(TEXT))),
            )
            .child(
                ui::mono(count.to_string(), 10.0)
                    .flex_none()
                    .text_color(c(TEXT_4)),
            )
    }

    /// Over rows that share a start (P1 C): it, once, in small grey.
    pub(crate) fn prefix_line(&self, prefix: &str, pad: f32) -> Div {
        div()
            .flex_none()
            .pl(px(pad + 4.0))
            .pt(px(4.0))
            .pb(px(2.0))
            .flex()
            .flex_wrap()
            .gap_x(px(6.0))
            .font_family(ui::MONO)
            .text_size(px(9.0))
            .text_color(c(TEXT_4))
            .items_center()
            .child(ui::mono(self.tr("都以", "all start with"), 9.0).flex_none())
            // The prefix as the files spell it.
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.0))
                    .text_color(c(TEXT_3))
                    .child(prefix.to_string()),
            )
            .child(ui::mono(self.tr("开头", ""), 9.0).flex_none())
    }

    /// A folder's rows as groups: BIDS subjects, FreeSurfer parts.
    #[allow(clippy::too_many_arguments)]
    fn flat_rows(
        &self,
        ws: &Workspace,
        slot: usize,
        active: bool,
        visible: &BTreeSet<usize>,
        filtered: bool,
        current: Option<usize>,
        elapsed: Option<f64>,
        cx: &mut Context<Self>,
    ) -> Div {
        let bids = ws.is_bids();
        let groups = ws.groups();
        let parked = (!active).then_some(slot);
        let tag = if active {
            String::new()
        } else {
            format!("f{slot}-")
        };
        let mut tree = div().flex_none().flex().flex_col().gap(px(2.0));
        let animation = elapsed.map(|t| {
            let fade = vb_app::ease::LEAVE;
            let beat = vb_app::rhythm::TEMPO.beat();
            let strength = 1.0 - fade.after(t, beat - fade.secs()) as f32;
            (
                t,
                vb_app::dots::seed_of(&ws.root.to_string_lossy()),
                strength,
            )
        });
        let mut group_row = 0;
        for (key, idx) in &groups {
            let shown: Vec<usize> = idx
                .iter()
                .copied()
                .filter(|i| visible.contains(i))
                .collect();
            if shown.is_empty() {
                continue;
            }
            // Files in the opened folder itself: at the top, no title
            // (board FolderRows 01 A).
            let fkey = super::folders::fold_key(&ws.root, key);
            let at_root = !bids && idx.iter().all(|&i| vb_app::files::at_root(&ws.images[i]));
            let expanded =
                at_root || filtered || self.nav.expanded.contains(&fkey) || groups.len() == 1;
            let k2 = fkey.clone();
            let k3 = fkey.clone();
            let into = (ws.root.clone(), key.clone());
            // A study: `STUDY · date` on the line, its description under it
            // in grey (board FolderRows 02 B). Both cut to fit, never
            // past the drawer's edge.
            let study = idx
                .iter()
                .all(|&i| ws.images[i].dicom.is_some())
                .then(|| ws.images[idx[0]].dicom.as_ref().map(|s| s.study.clone()))
                .flatten();
            let (title, subtitle) = if bids && key.is_empty() {
                ("unassigned".to_string(), None)
            } else if bids {
                (format!("sub-{key}"), None)
            } else if let Some(study) = &study {
                let date = vb_app::dicom::Study {
                    description: String::new(),
                    ..study.clone()
                }
                .label();
                (
                    date,
                    Some(study.description.clone()).filter(|d| !d.is_empty()),
                )
            } else {
                (format!("{key}/"), None)
            };
            let full = match &subtitle {
                Some(d) => format!("{title} · {d}"),
                None => title.clone(),
            };
            let sessions: BTreeSet<&str> =
                idx.iter().map(|&i| ws.images[i].session.as_str()).collect();
            // A subject: one dot per source, in a fixed order (RAW,
            // FREESURFER, pipelines, DICOM, VOXELBASE); lit = present.
            // Elsewhere: the status of the first images.
            let mut marks = if bids && !key.is_empty() {
                vb_app::dots::DotField::row(ws.sources(key).into_iter().map(|on| {
                    if on {
                        vb_app::dots::ON
                    } else {
                        vb_app::dots::OFF
                    }
                }))
            } else {
                vb_app::dots::DotField::row(
                    idx.iter()
                        .take(8)
                        .map(|&i| status_ink(status(&ws.images[i]))),
                )
            };
            if let Some((t, seed, strength)) = animation {
                let mut forms = vec![vb_app::dots::Form::default(); marks.ink.len()];
                for (i, (ink, form)) in marks.ink.iter_mut().zip(&mut forms).enumerate() {
                    let delay = 0.072 * group_row as f64
                        + 0.034 * i as f64
                        + 0.024 * vb_app::dots::rand(seed, group_row * 8 + i, 0);
                    let p = ((t - delay) / vb_app::ease::SETTLE.secs()).clamp(0.0, 1.0) as f32;
                    let pulse = (7.0 * p).min(1.0) * (1.0 - p).powi(2) * strength;
                    let brighten = |a| a + (1.0 - a) * 0.62 * pulse;
                    *ink = match *ink {
                        vb_app::dots::Ink::Faint(a) => vb_app::dots::Ink::Faint(brighten(a)),
                        vb_app::dots::Ink::Paper(a) => vb_app::dots::Ink::Paper(brighten(a)),
                        ink => ink,
                    };
                    form.spread = 3.0 * pulse;
                }
                marks.form = Some(forms);
            }
            group_row += 1;
            // Walked into this group: the path above says its name.
            let walked = self
                .nav
                .inside
                .as_ref()
                .is_some_and(|(r, k)| *r == ws.root && k.as_deref() == Some(key.as_str()));
            // With PROC open, the subject rows are its choice too (board
            // ComputeSubjects ① C): ⌘ click chooses, the chosen ones on the
            // multi-choice ground, and its progress at the row's end (L3).
            let subject_row = bids && !key.is_empty();
            let chosen = subject_row && self.compute_chosen(key);
            let progress = subject_row
                .then(|| self.compute_files_mark(key))
                .flatten()
                .map(|(m, a)| {
                    use super::compute_ui::FilesMark;
                    let d: Div = match m {
                        FilesMark::Queued => div()
                            .size(px(6.0))
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(c(TEXT_3)),
                        FilesMark::Running => {
                            ui::dot(c(TEXT), 6.0).opacity(if self.motion.reduced {
                                1.0
                            } else {
                                super::compute_ui::breath()
                            })
                        }
                        FilesMark::Done => ui::dot(c(TEXT_3), 6.0),
                        FilesMark::Failed => ui::dot(c(LIVE), 6.0),
                    };
                    div().flex_none().opacity(a).child(d)
                });
            let pick_key = key.clone();
            if at_root || walked {
                // Rows only.
            } else {
                tree = tree.child(
                    ui::hit(SharedId(format!("grp-{tag}{key}")))
                        .min_h(px(30.0))
                        .py(px(4.0))
                        .px(px(6.0))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(8.0))
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(line(0.05)))
                        .child(ui::hit(SharedId(format!("grp-fold-{tag}{key}"))).child(
                            ui::icon_rotated(
                                "chev",
                                10.0,
                                c(TEXT_3),
                                if expanded {
                                    std::f32::consts::FRAC_PI_2
                                } else {
                                    0.0
                                },
                            ),
                        ))
                        .child(
                            ui::hit(SharedId(format!("grp-title-{tag}{key}")))
                                // Room round the name: it is a button (it walks in).
                                .px(px(4.0))
                                .ml(px(-4.0))
                                .rounded(px(3.0))
                                .hover(|s| s.bg(line(0.06)))
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                // Cut at the panel's edge, fading (names.md
                                // F2); the whole name is in the tip.
                                .child(ui::cut(
                                    ui::mono(title.clone(), 11.0).text_color(c(TEXT)),
                                    ui::need_mono(title, 11.0),
                                    c(ui::FROSTED),
                                ))
                                .when_some(subtitle, |d, sub| {
                                    d.child(ui::cut(
                                        ui::mono(sub.clone(), 9.0).text_color(c(TEXT_3)),
                                        ui::need_mono(sub, 9.0),
                                        c(ui::FROSTED),
                                    ))
                                })
                                .tooltip(move |_, cx| {
                                    cx.new(|_| ui::Tip(full.clone().into(), "".into())).into()
                                })
                                // A click folds it like its row; a double
                                // click walks into it (02″ A), the first
                                // click's fold undone.
                                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                    if ev.click_count() < 2 {
                                        return;
                                    }
                                    cx.stop_propagation();
                                    if !this.nav.expanded.remove(&k3) {
                                        this.nav.expanded.insert(k3.clone());
                                    }
                                    this.nav.inside = Some((into.0.clone(), Some(into.1.clone())));
                                    cx.notify();
                                })),
                        )
                        .when(bids && sessions.len() > 1, |d| {
                            d.child(
                                ui::mono(format!("{} ses", sessions.len()), 10.0)
                                    .text_color(c(TEXT_4)),
                            )
                        })
                        // The title is the only thing that grows (a spacer
                        // here took half its room).
                        .child(ui::field(marks).gap(3.0))
                        .children(progress)
                        .when(chosen, |d| d.bg(line(0.07)))
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            if subject_row
                                && ui::cmd_held(&ev.modifiers())
                                && this.compute_pick_from_files(&pick_key, cx)
                            {
                                return;
                            }
                            if !this.nav.expanded.remove(&k2) {
                                this.nav.expanded.insert(k2.clone());
                            }
                            cx.notify();
                        })),
                );
            }
            if !expanded {
                continue;
            }
            // One block per source (RAW, then each pipeline), its
            // sessions inside, not RAW · GLM · RAW by session.
            let mut shown = shown;
            if bids {
                shown.sort_by_key(|&i| ws.images[i].source.clone());
            }
            let mut last_sub = None;
            let mut last_source = None;
            let several = idx
                .iter()
                .map(|&i| &ws.images[i].source)
                .collect::<BTreeSet<_>>()
                .len()
                > 1;
            let prefix = if bids {
                String::new()
            } else {
                rows_prefix(ws, &shown)
            };
            if !prefix.is_empty() {
                tree = tree.child(self.prefix_line(&prefix, 24.0));
            }
            for i in shown {
                let e = &ws.images[i];
                // Each source of a subject under its own small title, its
                // place in grey (RAW · BIDS, FREESURFER · DERIVATIVES …).
                // Three steps down (02′ B): the source in white with a
                // hairline across, its sessions in grey a step in, the
                // files a step further on a rail.
                if several && last_source.as_ref() != Some(&e.source) {
                    tree = tree.child(
                        div()
                            .ml(px(24.0))
                            .mt(px(10.0))
                            .pt(px(8.0))
                            .pb(px(2.0))
                            .flex()
                            .gap(px(8.0))
                            .border_t_1()
                            .border_color(line(0.08))
                            .child(ui::mono(e.source.label(), 10.0).text_color(c(TEXT)))
                            .child(ui::mono(e.source.place(), 10.0).text_color(c(TEXT_4))),
                    );
                    last_source = Some(e.source.clone());
                    last_sub = None;
                }
                let sub = (e.session.clone(), e.group.clone());
                let label_sub = matches!(
                    e.source,
                    vb_app::files::Source::Raw | vb_app::files::Source::Pipeline(_)
                ) || (e.source == vb_app::files::Source::FreeSurfer);
                if bids && label_sub && last_sub.as_ref() != Some(&sub) {
                    let label = match (e.session.is_empty(), e.group.is_empty()) {
                        (false, false) => format!("ses-{} · {}", e.session, e.group),
                        (false, true) => format!("ses-{}", e.session),
                        (true, _) => e.group.clone(),
                    };
                    tree = tree.child(
                        ui::mono(label, 9.0)
                            .text_color(c(TEXT_3))
                            .pl(px(RAIL_X))
                            .pt(px(8.0))
                            .pb(px(2.0)),
                    );
                    last_sub = Some(sub);
                }
                // The open row's sub-rows (SEG, COV, CORR) are in LAYERS
                // now, under "can go on" (board FilesOnly 05).
                tree = tree.child(rail().child(self.file_row(i, e, current == Some(i), parked, &prefix, cx)));
            }
        }

        tree
    }

    /// A BIDS row's entities, those shared by every sibling (same subject,
    /// session, group and suffix) left out: two runs read `run-1`, `run-2`
    /// rather than the same cut-off `task-rest acq-…`. Alone, its task.
    fn telling_detail(&self, e: &Entry) -> Vec<String> {
        let all = e.name.detail();
        let Some(ws) = &self.nav.ws else {
            return all;
        };
        let siblings: Vec<Vec<String>> = ws
            .images
            .iter()
            .filter(|o| {
                o.subject == e.subject
                    && o.session == e.session
                    && o.group == e.group
                    && o.name.suffix == e.name.suffix
            })
            .map(|o| o.name.detail())
            .collect();
        // Alone, or nothing tells it apart: only its task (user
        // 2026-12-02: the list need not say everything; the whole name is
        // in the tip and on the FILE page).
        let task_only = || -> Vec<String> {
            all.iter()
                .filter(|d| d.starts_with("task-"))
                .cloned()
                .collect()
        };
        if siblings.len() < 2 {
            return task_only();
        }
        let telling: Vec<String> = all
            .iter()
            .filter(|d| !siblings.iter().all(|s| s.contains(d)))
            .cloned()
            .collect();
        if telling.is_empty() { task_only() } else { telling }
    }

    /// A file's row; `parked`: the slot of the folder it is in, when that
    /// is not the open image's folder (it only opens; no menu).
    pub(crate) fn file_row(
        &self,
        i: usize,
        e: &Entry,
        current: bool,
        parked: Option<usize>,
        prefix: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tag = match parked {
            Some(slot) => format!("f{slot}-{i}"),
            None => i.to_string(),
        };
        let opening = self
            .nav
            .opening
            .as_ref()
            .filter(|o| o.path == e.path)
            .map(|o| o.progress.load(Ordering::Relaxed) as f32 / 1000.0);
        let (title, detail) = match (&e.name.suffix, e.subject.is_empty()) {
            (Some(s), false) => (s.clone(), self.telling_detail(e).join(" ")),
            // DICOM: the geometry is the context (176 SL · 1.0).
            _ => (
                // What its folder's rows all start with is said once above
                // them (P1 C).
                e.name
                    .stem
                    .strip_prefix(prefix)
                    .filter(|r| !r.is_empty())
                    .unwrap_or(&e.name.stem)
                    .to_string(),
                // A series that cannot open says why instead.
                e.dicom
                    .as_ref()
                    .filter(|_| e.issue().is_none())
                    .map_or_else(String::new, |s| s.geometry()),
            ),
        };
        let dicom_row = e.dicom.is_some();
        // A series that cannot be opened: reference grey, one word at the
        // end; the sentence is in the tooltip (and on the 08 FILE page).
        let issue = e.issue().cloned();
        let path = e.path.clone();
        // Picked with ⌘ / ⇧ (DeskAdd 02 A): a ring for its dot, a lighter
        // ground; it is not opened.
        let picked = parked.is_none() && self.nav.picked.contains(&e.path);
        let peek_path = e.path.clone();
        let mut row = ui::hit(SharedId(format!("file-{tag}")))
            .group(SharedString::from(format!("file-{tag}")))
            // Idle: the row under the pointer shows its card (Idle 01 A).
            .when(self.idle(), |r| {
                r.on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    this.peek_row(&peek_path, *over, cx)
                }))
            })
            .min_h(px(32.0))
            .px(px(10.0))
            .flex()
            .flex_none()
            .flex_col()
            .justify_center()
            .gap(px(6.0))
            .rounded(px(4.0))
            .cursor_pointer();
        // The whole file name in a tip, only over the name itself (user
        // 2026-12-02: a smaller place to hover than the whole row).
        let full_name = e
            .path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().to_string());
        let name_el = |title: &str| {
            let full = full_name.clone();
            div()
                .id(SharedString::from(format!("file-name-{tag}")))
                .flex_none()
                .max_w_full()
                .child(wrapped(title, 13.0))
                .tooltip(move |_, cx| {
                    cx.new(|_| ui::NameTip(full.clone().into(), "".into())).into()
                })
        };
        // Long names wrap after _ - . (P1 A): the dot and the words at the
        // end keep to the first line.
        let line1 = div()
            .relative()
            .flex()
            .items_start()
            .gap(px(8.0))
            .child(
                div()
                    .flex_none()
                    .w(px(7.0))
                    .h(px(NAME_LEAD))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(if picked {
                        div()
                            .size(px(7.0))
                            .rounded(px(3.5))
                            .border(px(1.5))
                            .border_color(if current { c(INK) } else { c(TEXT) })
                            .into_any_element()
                    } else {
                        ui::dot(
                            if current {
                                c(LIVE)
                            } else {
                                ui::ink(status_ink(status(e)))
                            },
                            6.0,
                        )
                        .into_any_element()
                    }),
            )
            // BIDS: a short suffix, then entities that shrink and clip.
            // DICOM: the series name takes the line (LongNames 05 A); its
            // geometry and the rest go under it, so a short row end never
            // squeezes the name to a word a line.
            .when(dicom_row, |d| {
                d.child(
                    ui::probe(div(), ui::Probe::Clip, "series-name")
                        .flex_1()
                        .min_w_0()
                        .child(name_el(&title).w_full()),
                )
            })
            .when(!dicom_row, |d| {
                // A BIDS row: its suffix, then the entities that tell it
                // apart, one line of text that wraps between words (and
                // inside a long one at - or a capital). Elsewhere: the name.
                let ink = if current { ca(INK, 0.6) } else { c(TEXT_3) };
                // Each entity whole; one too long for a line breaks inside
                // (at - or a capital). The gap sits only between words, so
                // a wrapped line starts flush.
                let alone = detail.split(' ').all(|w| w.is_empty());
                let words = detail.split(' ').filter(|w| !w.is_empty()).map(|w| {
                    if w.chars().count() > LONG_WORD {
                        breaks(w)
                    } else {
                        vec![w.to_string()]
                    }
                });
                let flow = ui::probe(div(), ui::Probe::Clip, "entities")
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap_x(px(7.0))
                    .line_height(px(NAME_LEAD))
                    // The name alone takes the line's width, so it is
                    // measured at the width it is drawn at (else it breaks
                    // at every _ - . and its second line is cut off).
                    .child(name_el(&title).when(alone, |d| d.w_full()))
                    .children(words.map(|parts| {
                        let word = div()
                            .font_family(ui::MONO)
                            .text_size(px(10.0))
                            .text_color(ink);
                        if parts.len() == 1 {
                            word.flex_none().children(parts)
                        } else {
                            word.min_w_0()
                                .flex()
                                .flex_wrap()
                                .children(parts.into_iter().map(|p| div().flex_none().child(p)))
                        }
                    }));
                d.child(flow)
            })
            .child(div().flex_none().h(px(NAME_LEAD)).flex().items_center().child(match opening {
                // Opening: six dots in the 40 px state column, where OPEN
                // will be; the row keeps its height (QuietProgress 01 A).
                Some(p) => div()
                    .w(px(40.0))
                    .flex()
                    .justify_end()
                    .child(ui::dot_bar(p, 6, 4.0).gap(2.0))
                    .into_any_element(),
                None if issue.is_some() => ui::mono(issue.as_ref().unwrap().word, 9.0)
                    .flex_none()
                    .text_color(c(TEXT_3))
                    .into_any_element(),
                // OPEN while only looking; EDITED once there are unsaved
                // changes (board Walk 03).
                None if current => ui::mono(if self.unsaved() { "edited" } else { "open" }, 9.0)
                    .text_color(ca(INK, 0.6))
                    .into_any_element(),
                // Size and OPEN > only on hover.
                // DICOM rows show their geometry there instead.
                // An image says nothing on hover (a click opens it; its size
                // is on the FILE page): the row stays calm (user
                // 2026-12-02, "会很拥挤"). A row whose click does something
                // else says what.
                None if dicom_row || e.class.opens() => div().into_any_element(),
                None => ui::mono(
                    if e.class == vb_app::files::Class::Table {
                        "time drawer >".to_string()
                    } else {
                        format!("{} · + layer", e.class.tag())
                    },
                    10.0,
                )
                // Over the row's end on hover, taking no room from the
                // name meanwhile.
                .absolute()
                .right(px(24.0))
                .top_0()
                .h(px(NAME_LEAD))
                .pl(px(16.0))
                .pr(px(4.0))
                .flex()
                .items_center()
                .whitespace_nowrap()
                .bg(gpui::linear_gradient(
                    90.0,
                    gpui::linear_color_stop(ca(HOVER_GROUND, 0.0), 0.0),
                    gpui::linear_color_stop(ca(HOVER_GROUND, 1.0), 0.25),
                ))
                .text_color(c(TEXT))
                .opacity(0.0)
                .group_hover(SharedString::from(format!("file-{tag}")), |s| {
                    s.opacity(1.0)
                })
                .into_any_element(),
            }))
            // FilesOnly 05: what can be laid on is in LAYERS; the open
            // row keeps only a red dot while its segmentation has unsaved
            // edits.
            // FilesOnly 05, SaveKeep 02 A: a red dot while the file has
            // unsaved edits, open or kept.
            .children(
                self.edit_dot(&e.path, 5.0)
                    .filter(|_| parked.is_none())
                    .map(|dot| {
                        div()
                            .flex_none()
                            .h(px(NAME_LEAD))
                            .px(px(4.0))
                            .flex()
                            .items_center()
                            .child(dot)
                    }),
            )
            // The secondary menu: ⋯ on hover (and on the open row).
            .when(parked.is_none(), |d| {
                d.child(
                    ui::hit(SharedId(format!("file-more-{i}")))
                        .flex_none()
                        .w(px(20.0))
                        .h(px(20.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.0))
                        .cursor_pointer()
                        .opacity(if current { 0.7 } else { 0.0 })
                        .group_hover(SharedString::from(format!("file-{tag}")), |s| {
                            s.opacity(1.0)
                        })
                        .hover(|s| s.bg(line(0.12)))
                        .child(ui::mono("⋯", 12.0))
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            let p = ev.position();
                            this.open_file_menu(
                                i,
                                (f32::from(p.x) + 6.0, f32::from(p.y) - 8.0),
                                cx,
                            );
                        })),
                )
            });
        row = row.child(line1);
        if dicom_row {
            // Under the name, from its line: the geometry, which folder a
            // copy lies in (FolderRows 03), one volume of several (MAG,
            // PHASE) or no place in space (04 A). The folder fades at the
            // row's edge rather than pushing it.
            let ink = if current { ca(INK, 0.6) } else { c(TEXT_3) };
            let ground = if current { c(TEXT) } else { c(ui::FROSTED) };
            let s = e.dicom.as_ref();
            let word = s.and_then(|s| s.part.or(s.unplaced.then_some("NO SPACE")));
            let folder = s.and_then(|s| s.folder.clone());
            if !detail.is_empty() || word.is_some() || folder.is_some() {
                row = row.child(
                    div()
                        .mt(px(-4.0))
                        .pl(px(15.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .when(!detail.is_empty(), |d| {
                            d.child(ui::mono(detail.clone(), 10.0).flex_none().text_color(ink))
                        })
                        .when_some(word, |d, w| {
                            d.child(ui::mono(w, 9.0).flex_none().text_color(ink))
                        })
                        .when_some(folder, |d, f| {
                            d.child(ui::faded(
                                format!("series-folder-{tag}"),
                                ui::mono(f.clone(), 9.0).text_color(if current {
                                    ca(INK, 0.45)
                                } else {
                                    c(TEXT_4)
                                }),
                                ui::need_mono(f.clone(), 9.0),
                                f,
                                ground,
                            ))
                        }),
                );
            }
        }
        if let Some(issue) = issue.filter(|_| !current) {
            let sentence = issue.sentence();
            return row
                .text_color(c(TEXT_3))
                .hover(|s| s.bg(line(0.04)))
                .tooltip(move |_, cx| {
                    cx.new(|_| ui::Tip(sentence.into(), issue.word.into()))
                        .into()
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    // The whole sentence on the 08 FILE page.
                    if parked.is_none()
                        && let Some(ws) = &this.nav.ws
                    {
                        let e = &ws.images[i];
                        this.file_info =
                            Some(vb_app::fileinfo::describe(Some(ws), Some(e), &e.path, None));
                        this.open_section = 8;
                    }
                    cx.notify();
                }));
        }
        if current {
            row = row.bg(c(TEXT)).text_color(c(INK));
        } else {
            row = row
                .text_color(c(TEXT))
                .when(picked, |d| d.bg(line(0.07)))
                .hover(|s| s.bg(line(0.06)))
                .when(opening.is_some(), |d| {
                    d.border_1().border_color(ca(TEXT, 0.55))
                });
        }
        let row = row
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if parked.is_some() {
                        return;
                    }
                    this.open_file_menu(
                        i,
                        (
                            f32::from(ev.position.x) + 2.0,
                            f32::from(ev.position.y) + 2.0,
                        ),
                        cx,
                    );
                }),
            );
        // Dragged (DeskAdd 02 B): onto ON SCREEN it goes on the desk, onto
        // the views it is a layer. A picked row carries every pick.
        // In another open folder only what joins as a layer is carried
        // (a surface, a map onto the views); its images open by a click.
        let row = if parked.is_none() || !e.class.opens() {
            let carry = if picked && parked.is_none() {
                self.nav.picked.clone()
            } else {
                vec![e.path.clone()]
            };
            let label = if carry.len() > 1 {
                format!("{} · {}", carry.len(), title)
            } else {
                title.clone()
            };
            row.on_drag(super::desk::DragFiles(carry), move |_, _, _, cx| {
                let label = label.clone();
                cx.new(|_| super::desk::DragGhost(label.into()))
            })
        } else {
            row
        };
        // A row a rescan found: arrives (row.arrive), a quarter beat after
        // the one before it.
        let row = match self.row_arrival(&e.path) {
            Some(p) if p < 1.0 => row.opacity(p).mt(px(6.0 * (1.0 - p))),
            _ => row,
        };
        let opens = e.class.opens();
        let class = e.class;
        let puts = super::desk::puttable(e);
        let table = e.class == vb_app::files::Class::Table;
        row.on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
            // In another open folder: it opens, and that folder becomes
            // the image's own (board Folders).
            if parked.is_some() {
                if opens {
                    this.request_open(path.clone(), SegChoice::Default, cx);
                } else if this.image_path.is_some() || this.viewer.mesh_only {
                    // A surface, map or annotation there joins the open
                    // document as a layer, as in its own folder.
                    this.add_layer_file(&path, class, cx);
                }
                return;
            }
            // ⌘ / ⇧ click picks rows to put on screen together (DeskAdd
            // 02 A); a plain click lets the picks go.
            let m = ev.modifiers();
            if (ui::cmd_held(&m) || m.shift) && puts {
                if m.shift {
                    this.pick_range(&path);
                } else {
                    this.pick_toggle(&path);
                }
                cx.notify();
                return;
            }
            if !this.nav.picked.is_empty() {
                this.nav.picked.clear();
                this.nav.pick_anchor = None;
            }
            if table {
                this.table_to_drawer(&path, cx);
                return;
            }
            if !opens {
                this.add_layer(i, cx);
                return;
            }
            // Into the browse slot; the blocks stay as they are (board
            // BrowseKeep 01 A).
            this.browse_file(path.clone(), cx);
            // Floating over the views (board Narrow A), the drawer goes
            // once a file is chosen: the views come back.
            if this.nav.open && this.layout().drawer_floats {
                this.toggle_navigator();
                cx.notify();
            }
        }))
    }

    /// A table row clicked (issue #38): the time drawer opens on the page
    /// that uses it, and a toast says whether the open run reads this very
    /// file.
    pub(crate) fn table_to_drawer(&mut self, path: &Path, cx: &mut Context<Self>) {
        let same = |a: &Path| {
            a == path
                || matches!(
                    (std::fs::canonicalize(a), std::fs::canonicalize(path)),
                    (Ok(x), Ok(y)) if x == y
                )
        };
        let Some(f) = &self.fourd else {
            let t = self.tr(
                "先打开这个表格所属的 BOLD 序列，时间抽屉才会用它。",
                "Open the BOLD run this table belongs to; the time drawer uses it there.",
            );
            self.show_toast(t.into(), false, cx);
            return;
        };
        let t = &f.tables;
        let events = t.events_from.as_deref().is_some_and(same);
        let fd = t.fd_file.as_deref().is_some_and(same)
            || t.fd_alt.as_ref().is_some_and(|a| same(&a.file));
        let (page, words) = if events {
            (
                drawer::Page::Trace,
                self.tr(
                    "这个事件表接在当前序列上：TRACE 用它拟合。",
                    "These events are attached to the open run: TRACE fits them.",
                ),
            )
        } else if fd {
            (
                drawer::Page::Carpet,
                self.tr(
                    "这个表格接在当前序列上：CARPET 用它的 FD。",
                    "This table is attached to the open run: CARPET shows its FD.",
                ),
            )
        } else {
            (
                drawer::Page::Trace,
                match &t.events_from {
                    Some(_) => self.tr(
                        "这个表格没有接在当前序列上，当前序列用的是另一个事件表。",
                        "This table is not attached to the open run, which uses another events table.",
                    ),
                    None => self.tr(
                        "这个表格没有接在当前序列上。",
                        "This table is not attached to the open run.",
                    ),
                },
            )
        };
        let ok = events || fd;
        self.set_drawer(Some(page), cx);
        self.show_toast(words.into(), ok, cx);
    }

    /// Under the open image: which segmentation is loaded, and the others.
    /// One quiet row on the sub-row grid (board SubRows A): SEG, its name
    /// without what the open row already says (03 A), the pipeline and
    /// how many there are to choose under it (a click opens the list),
    /// and on the right how it is drawn (a click takes the next, A′).
    pub(crate) fn seg_choices(&self, e: &Entry, cx: &mut Context<Self>) -> Div {
        // (name, source tag, path)
        let mut options: Vec<(String, String, PathBuf)> = e
            .segmentations
            .iter()
            .map(|s| {
                let name = if s.ours {
                    self.tr("voxelbase · 已编辑", "voxelbase · edited")
                        .to_string()
                } else {
                    s.label.clone()
                };
                (
                    name,
                    if s.ours { "ours".into() } else { "dseg".into() },
                    s.path.clone(),
                )
            })
            .collect();
        let file_name = |l: &PathBuf| {
            l.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default()
        };
        // Loaded from elsewhere (given with -l, or "load another…").
        let extra = self.nav.seg_extra.get(&e.path).cloned().unwrap_or_default();
        for l in extra.iter().chain(self.labels_path.iter()) {
            if !options.iter().any(|o| &o.2 == l) {
                options.push((file_name(l), "file".into(), l.clone()));
            }
        }
        options.retain(|o| {
            !self.nav.seg_hidden.contains(&o.2) || self.labels_path.as_ref() == Some(&o.2)
        });
        let current = self
            .labels_path
            .as_ref()
            .and_then(|l| options.iter().find(|o| &o.2 == l));
        let unsaved = self.unsaved();
        let choices: Vec<String> = options.iter().map(|o| o.0.clone()).collect();
        let (shown, full, source, lit) = match current {
            Some((name, meta, _)) => {
                let (pipe, short) = seg_short(name, &e.path, &choices);
                let source = if pipe.is_empty() { meta.clone() } else { pipe };
                (short, name.clone(), source, true)
            }
            None if unsaved => {
                let t = self.tr("新分割 · 未保存", "New · unsaved").to_string();
                (t.clone(), t, "new".into(), true)
            }
            None => {
                let t = self.tr("未载入", "Not loaded").to_string();
                (t.clone(), t, String::new(), false)
            }
        };
        let open = self.nav.seg_menu;
        let n = options.len();
        let mut under: Vec<String> = Vec::new();
        if !source.is_empty() {
            under.push(source);
        }
        if n > 1 {
            under.push(match self.preferences.language {
                super::workspace_menu::Language::Chinese => format!("{n} 个可选"), // i18n: pair
                super::workspace_menu::Language::English => format!("{n} to choose"),
            });
        }
        if under.is_empty() {
            // Nothing loaded and nothing found: the list still loads one
            // or starts a new one.
            under.push(self.tr("载入或新建", "load or new").into());
        }
        under.push(if open { "▴" } else { "▾" }.into());
        let full: SharedString = full.into();
        let name = div()
            .id("seg-current")
            .w_full()
            .min_w_0()
            .tooltip(move |_, cx| cx.new(|_| ui::Tip(full.clone(), "".into())).into())
            .child(sub_words(&shown, c(ui::FROSTED)).text_color(c(if lit {
                TEXT
            } else {
                TEXT_3
            })));
        let state = self.has_labels().then(|| {
            use vb_app::laid::SegShow;
            let word = match self.seg_show() {
                SegShow::Fill => self.tr("填色", "fill"),
                SegShow::Outline => self.tr("轮廓", "line"),
                SegShow::Off => self.tr("隐藏", "off"),
            };
            let tip: SharedString = self.tr("填色 → 轮廓 → 隐藏", "fill → line → off").into();
            ui::hit("seg-show")
                .px(px(4.0))
                .py(px(1.0))
                .rounded(px(3.0))
                .cursor_pointer()
                .text_color(c(TEXT_2))
                .group_hover("seg-row", |s| s.bg(line(0.10)).text_color(c(TEXT)))
                .tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.clone(), "L".into())).into())
                .child(ui::mono(word, 9.0))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.cycle_seg_show(cx);
                }))
                .into_any_element()
        });
        let head = sub_row(
            "seg-pick",
            "seg",
            name.into_any_element(),
            Some(
                ui::mono(under.join(" · "), 9.0)
                    .mt(px(2.0))
                    .text_color(c(TEXT_4))
                    .into_any_element(),
            ),
            state,
        )
        .group("seg-row")
        .when(open, |d| d.bg(line(0.05)))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.nav.seg_menu = !this.nav.seg_menu;
            cx.notify();
        }));
        let laid = self.laid_rows(cx);
        let mut rows = vec![head.into_any_element()];
        if open {
            rows.push(self.seg_list(e, options, cx).into_any_element());
        }
        rows.extend(laid.into_iter().map(|r| r.into_any_element()));
        hung_subs(rows)
    }

    /// The open SEG row's list: every candidate (✓ current, × takes one
    /// off), then "load another…" and "new blank"; names as short as the
    /// row's, starting on the name line.
    fn seg_list(
        &self,
        e: &Entry,
        options: Vec<(String, String, PathBuf)>,
        cx: &mut Context<Self>,
    ) -> Div {
        let path = e.path.clone();
        let row = |id: String| {
            ui::hit(SharedId(id))
                .min_h(px(28.0))
                .px(px(6.0))
                .py(px(4.0))
                .flex()
                .items_start()
                .gap(px(8.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(|s| s.bg(line(0.06)))
        };
        let lead = |d: Div| d.h(px(SUB_LEAD)).flex().items_center().flex_none();
        let mut list = div()
            .ml(px(SUB_K))
            .mt(px(2.0))
            .mb(px(4.0))
            .p(px(4.0))
            .flex()
            .flex_col()
            .rounded(px(6.0))
            .border_1()
            .border_color(line(0.16))
            .bg(c(SURFACE));
        let choices: Vec<String> = options.iter().map(|o| o.0.clone()).collect();
        for (k, (name, meta, seg)) in options.into_iter().enumerate() {
            let on = self.labels_path.as_ref() == Some(&seg);
            let (pick_path, pick_seg) = (path.clone(), seg.clone());
            let (drop_path, drop_seg) = (path.clone(), seg.clone());
            let (pipe, short) = seg_short(&name, &e.path, &choices);
            let full: SharedString = name.clone().into();
            list = list.child(
                row(format!("seg-{k}"))
                    .when(on, |d| d.bg(line(0.06)))
                    .child(lead(ui::mono(if on { "✓" } else { "" }, 10.0).w(px(10.0))).text_color(c(TEXT)))
                    .child(
                        div()
                            .id(SharedId(format!("seg-name-{k}")))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .tooltip(move |_, cx| cx.new(|_| ui::Tip(full.clone(), "".into())).into())
                            .child(sub_words(&short, c(SURFACE)).text_color(c(if on { TEXT } else { TEXT_2 })))
                            .child(
                                ui::mono(if pipe.is_empty() { meta } else { pipe }, 9.0)
                                    .text_color(c(TEXT_4)),
                            ),
                    )
                    .child(lead(div().child(
                        ui::hit(SharedId(format!("seg-x-{k}")))
                            .size(px(18.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.0))
                            .text_size(px(12.0))
                            .text_color(c(if on { TEXT_3 } else { TEXT_4 }))
                            .hover(|s| s.bg(line(0.10)).text_color(c(TEXT)))
                            .tooltip({
                                let t: SharedString = if on {
                                    self.tr("卸下（文件不动）", "Unload (the file stays)")
                                } else {
                                    self.tr(
                                        "从列表去掉（文件不动）",
                                        "Take off the list (the file stays)",
                                    )
                                }
                                .into();
                                move |_, cx| cx.new(|_| ui::Tip(t.clone(), "".into())).into()
                            })
                            .child("×")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                if on {
                                    this.pick_segmentation(drop_path.clone(), SegChoice::Empty, cx);
                                } else {
                                    this.nav.seg_hidden.insert(drop_seg.clone());
                                    if let Some(v) = this.nav.seg_extra.get_mut(&drop_path) {
                                        v.retain(|p| p != &drop_seg);
                                    }
                                }
                                cx.notify();
                            })),
                    )))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !on {
                            this.pick_segmentation(
                                pick_path.clone(),
                                SegChoice::File(pick_seg.clone()),
                                cx,
                            );
                        }
                        this.nav.seg_menu = false;
                        cx.notify();
                    })),
            );
        }
        let load_path = path.clone();
        let new_path = path.clone();
        list.child(div().h(px(1.0)).mx(px(6.0)).my(px(4.0)).bg(line(0.08)))
            .child(
                row("seg-load".into())
                    .child(lead(ui::mono("+", 10.0).w(px(10.0))).text_color(c(TEXT_3)))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.0))
                            .line_height(px(SUB_LEAD))
                            .text_color(c(TEXT_2))
                            .child(self.tr("载入其他分割…", "Load another segmentation…")),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.nav.seg_menu = false;
                        this.prompt_segmentation(load_path.clone(), cx);
                    })),
            )
            .child(
                row("seg-new".into())
                    .child(lead(ui::mono("+", 10.0).w(px(10.0))).text_color(c(TEXT_3)))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.0))
                            .line_height(px(SUB_LEAD))
                            .text_color(c(TEXT_2))
                            .child(self.tr("新建空白分割", "New blank segmentation")),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.nav.seg_menu = false;
                        this.pick_segmentation(new_path.clone(), SegChoice::Empty, cx);
                        this.viewer.edit.tool = vb_app::Tool::Paint(vb_app::BrushKind::Sphere);
                        cx.notify();
                    })),
            )
    }

    /// Under the SEG row: the runs' coverage and InstaCorr, layers laid on
    /// with a click (board SubRows A): what they are, and a dot that says
    /// whether they are on.
    fn laid_rows(&self, cx: &mut Context<Self>) -> Vec<gpui::Stateful<Div>> {
        let mut rows = Vec::new();
        if self.coverage_offered() || self.coverage_laid() {
            let on = self.coverage_laid();
            let n = self.run_count();
            let name = format!("{n} run{}", if n == 1 { "" } else { "s" }); // i18n: data
            let tip: SharedString = if on {
                self.tr("拿下运动覆盖", "Take the coverage off")
            } else {
                self.tr("叠上各 run 的运动覆盖", "Lay on the runs' coverage")
            }
            .into();
            rows.push(
                sub_row(
                    "laid-coverage",
                    "cov",
                    sub_words(&name, c(ui::FROSTED))
                        .text_color(c(if on { TEXT } else { TEXT_3 }))
                        .into_any_element(),
                    None,
                    Some(layer_dot(on).into_any_element()),
                )
                .tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.clone(), "".into())).into())
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_coverage(cx);
                })),
            );
        }
        rows.extend(self.corr_nav_row(cx));
        rows
    }

    /// Use `seg` with the image at `path`: in place when it is the open
    /// image with nothing unsaved, else through opening (which asks about
    /// unsaved edits).
    pub(crate) fn pick_segmentation(&mut self, path: PathBuf, seg: SegChoice, cx: &mut Context<Self>) {
        let here = self.image_path.as_deref() == Some(path.as_path());
        if here && !self.unsaved() && self.session.is_none() {
            self.use_labels(seg);
            cx.notify();
        } else {
            self.request_open(path, seg, cx);
        }
    }

    /// Ask for a segmentation file and use it with the image at `path`; it
    /// stays a candidate for that image.
    fn prompt_segmentation(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(self.tr("载入分割", "Load segmentation").into()),
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(seg) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                this.nav.seg_hidden.remove(&seg);
                let list = this.nav.seg_extra.entry(path.clone()).or_default();
                if !list.contains(&seg) {
                    list.push(seg.clone());
                }
                this.pick_segmentation(path, SegChoice::File(seg), cx);
            });
        })
        .detach();
    }

    fn nav_empty(&self, cx: &mut Context<Self>) -> Div {
        div()
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(ui::mono("files", 11.0).text_color(c(TEXT_3)))
            .child(div().text_size(px(15.0)).line_height(px(21.0)).child(ui::prose(self.tr("打开一个文件夹，逐个分割其中的图像。", "Open a folder to segment its images."))))
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(c(TEXT_2))
                    .child(ui::prose(self.tr("含 dataset_description.json 的文件夹按 BIDS 显示：受试者 → 会话 → 数据类型，分割存到 derivatives/voxelbase。", "Folders with dataset_description.json follow the BIDS hierarchy. Segmentations are saved in derivatives/voxelbase."))),
            )
            .child(
                ui::hit("nav-open-empty")
                    .h(px(40.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .bg(c(TEXT))
                    .text_color(c(INK))
                    .cursor_pointer()
                    .child(ui::mono("open folder >", 11.0))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_folder(cx))),
            )
    }

    /// Paper card: unsaved edits before opening another image.
    pub(crate) fn guard_card(&self, layout: &Layout, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Leaving asks with the sheet instead (SaveKeep 05 A).
        let guard = self.nav.guard.as_ref().filter(|g| !g.sheet())?;
        let returning = matches!(guard, Guard::Start);
        let s = self.scale as f32;
        let r = if !returning && layout.drawer.w > 0 {
            layout.drawer
        } else {
            layout.rail
        };
        let n = self.open_steps().max(1);
        let message = match guard {
            Guard::Start | Guard::Unload(_) | Guard::Quit => self
                .tr(
                    "当前影像还有未保存的修改。返回起始页前要保存吗？",
                    "This image has unsaved edits. Save before returning to Start?",
                )
                .into(),
            Guard::Open(path, _) => {
                let target = self
                    .nav
                    .ws
                    .as_ref()
                    .and_then(|ws| ws.find(path).map(|i| ws.images[i].title()))
                    .unwrap_or_else(|| {
                        path.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    });
                match self.preferences.language {
                    super::workspace_menu::Language::Chinese => {
                        format!("{} 还有未保存的修改。打开 {target} 之前：", self.title) // i18n: pair
                    }
                    super::workspace_menu::Language::English => format!(
                        "{} has unsaved edits. Save before opening {target}?",
                        self.title
                    ),
                }
            }
        };
        let btn = |id: &'static str, label: &'static str| {
            ui::probe_button(div(), id)
                .id(id)
                .flex_1()
                .h(px(32.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .border_1()
                .border_color(ca(INK, 0.3))
                .cursor_pointer()
                .hover(|s| s.bg(ca(INK, 0.06)))
                .child(ui::mono(label, 10.0))
        };
        Some(
            div()
                .absolute()
                .left(px((r.x + r.w) as f32 / s + 8.0))
                .when(returning, |d| {
                    d.bottom(px((self.frame_size.1 - layout.rail.y - layout.rail.h)
                        as f32
                        / s))
                })
                .when(!returning, |d| d.top(px(r.y as f32 / s + 8.0)))
                .w(px(300.0))
                .child(
                    ui::probe(div(), ui::Probe::Float, "guard")
                        .id("guard")
                        .occlude()
                        .p(px(14.0))
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .rounded(px(8.0))
                        .bg(c(TEXT))
                        .text_color(c(INK))
                        .shadow(vec![gpui::BoxShadow {
                            color: gpui::hsla(0.0, 0.0, 0.0, 0.5),
                            offset: gpui::point(px(0.0), px(16.0)),
                            blur_radius: px(40.0),
                            spread_radius: px(0.0),
                            inset: false,
                        }])
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(ui::dot(c(LIVE), 7.0))
                                .child(ui::mono(format!("{n} unsaved edits"), 11.0)),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .line_height(px(19.0))
                                .child(ui::prose(&message)),
                        )
                        .child(
                            ui::probe_button(div(), "guard-save")
                                .id("guard-save")
                                .h(px(36.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.0))
                                .bg(c(ui::SIGNAL))
                                .cursor_pointer()
                                .hover(|s| s.bg(c(0xFFD233)))
                                .child(ui::mono(
                                    if returning {
                                        "save & return"
                                    } else {
                                        "save & open >"
                                    },
                                    11.0,
                                ))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.proceed_guard(true, cx);
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(6.0))
                                .child(
                                    btn(
                                        "guard-discard",
                                        if returning {
                                            "discard & return"
                                        } else {
                                            "discard"
                                        },
                                    )
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            this.proceed_guard(false, cx);
                                        },
                                    )),
                                )
                                .child(
                                    btn("guard-stay", if returning { "cancel" } else { "stay" })
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.nav.guard = None;
                                            this.nav.open_target = None;
                                            this.nav.pending_layers = None;
                                            this.nav.unloading = None;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .when(self.session.is_some(), |d| {
                            d.child(
                                ui::mono(
                                    "shared room: edits are synced; save writes the file",
                                    9.0,
                                )
                                .text_color(ca(INK, 0.6)),
                            )
                        }),
                )
                .into_any_element(),
        )
    }
}

/// Header title and geometry for a viewer.
/// Only the phantom itself (`phantom`) is named as one; nothing open
/// (the empty stand-in) has no title and no geometry.
pub(crate) fn describe(viewer: &Viewer, image: Option<&Path>, phantom: bool) -> (String, String) {
    if image.is_none() && !phantom && !viewer.mesh_only {
        return (String::new(), String::new());
    }
    let title = image.and_then(|p| p.file_name()).map_or_else(
        || vb_app::i18n::tr("合成 MP2RAGE 体模", "Synthetic MP2RAGE phantom").to_string(),
        |n| n.to_string_lossy().to_string(),
    );
    if viewer.mesh_only {
        let n: usize = viewer.meshes.iter().map(|m| m.vertices()).sum();
        let what = if vb_app::i18n::english() {
            "vertices"
        } else {
            "个顶点"
        };
        let geometry = match viewer.meshes.len() {
            1 => format!("{} {what}", super::mesh_alone::grouped(n)),
            k => format!("{k} · {} {what}", super::mesh_alone::grouped(n)),
        };
        return (title, geometry);
    }
    let sp = viewer.image.spacing();
    let d = viewer.image.dims().0;
    let geometry = format!(
        "{:.2} mm · {}×{}×{}",
        sp.iter().cloned().fold(f64::INFINITY, f64::min),
        d[0],
        d[1],
        d[2]
    );
    (title, geometry)
}

#[cfg(test)]
mod drawer_tests {
    use super::DrawerRun;
    use vb_app::ease::{LEAVE, SETTLE};
    use vb_app::rhythm::TEMPO;

    #[test]
    fn drawer_opens_fast_and_closes_slow_then_accelerates() {
        let open = DrawerRun {
            from: 0.0,
            opening: true,
            since: None,
            finish: false,
        };
        let close = DrawerRun {
            from: 1.0,
            opening: false,
            ..open
        };
        assert_eq!(open.opacity_at(0.0), 0.0);
        assert!(open.opacity_at(SETTLE.secs() / 4.0) > 0.75);
        assert_eq!(open.opacity_at(SETTLE.secs()), 1.0);
        assert!(!open.done(SETTLE.secs())); // The status dots are still settling.
        assert!(open.done(TEMPO.beat()));
        assert!(close.opacity_at(LEAVE.secs() / 2.0) > 0.8);
        assert_eq!(close.opacity_at(LEAVE.secs()), 0.0);
        assert!(close.done(LEAVE.secs()));
    }

    #[test]
    fn drawer_reverses_from_current_opacity_and_can_be_settled_by_input() {
        let open = DrawerRun {
            from: 0.0,
            opening: true,
            since: None,
            finish: false,
        };
        let partway = open.opacity_at(0.05);
        let mut close = DrawerRun {
            from: partway,
            opening: false,
            ..open
        };
        assert_eq!(close.opacity_at(0.0), partway);
        assert!(!close.done(0.0));
        close.finish = true;
        assert!(close.done(0.0));
    }
}

#[cfg(test)]
mod motion_tests {
    use super::DrawerRun;
    use vb_app::motion::{FILES_CLOSE, FILES_OPEN, jumps, last_change};

    fn run(from: f32, opening: bool) -> DrawerRun {
        DrawerRun {
            from,
            opening,
            since: None,
            finish: false,
        }
    }

    #[test]
    fn the_files_panel_turns_round_without_a_jump() {
        // Opening, reversed at any moment: the closing run starts where
        // the opening one was (rule M6), and neither jumps (M5).
        for k in 1..10 {
            let at = FILES_OPEN.secs() * k as f64 / 20.0;
            let open = run(0.0, true);
            let close = run(open.opacity_at(at), false);
            let both = |t: f64| {
                vec![if t < at {
                    open.opacity_at(t)
                } else {
                    close.opacity_at(t - at)
                }]
            };
            assert!(
                jumps(both, 0.0, at + FILES_CLOSE.secs(), 0.02).is_empty(),
                "reversed at {at}"
            );
        }
    }

    #[test]
    fn the_files_panel_runs_as_long_as_its_cards() {
        let close = run(1.0, false);
        let end = last_change(|t| vec![close.opacity_at(t)], 0.0, 1.0, 1e-6);
        assert!((end - FILES_CLOSE.secs()).abs() <= 1.0 / 60.0, "{end}");
        assert!(run(1.0, false).done(FILES_CLOSE.secs()));
        assert!(!run(0.0, true).done(FILES_OPEN.secs() - 0.01));
        assert_eq!(run(0.0, true).opacity_at(FILES_OPEN.secs()), 1.0);
    }
}

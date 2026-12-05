//! The workspace (boards FilesFlow 07–11, FilesPicks P4 A, P4′ A, P5 A,
//! DeskAdd, Workspace 01 A): the items kept at hand (`viewer.subjects`),
//! and the few of them side by side on screen. At the top of the FILES
//! drawer, WORKSPACE is a small map of it: a block per item, each with a
//! dot mark of two letters that tell it from the others; the items on
//! screen are drawn bright (numbered by their cell when side by side), the
//! ones at hand a step down. A click on a block shows only that item,
//! ⌘-click puts it side by side or takes it away, ⇧-click puts the run
//! from the focus to it side by side; a double click on a block, a cell
//! or its name shows that item alone in four views (2×2), Esc or another
//! double click goes back.

use super::*;
use vb_app::files::Entry;
use vb_app::subjects::{Cell, Subjects};

/// The mark: a 15 × 11 field at a 5 px pitch (P4′ A).
const MARK_COLS: usize = 15;
const MARK_ROWS: usize = 11;
/// Blocks across the drawer before they wrap, and a block's width (the
/// mark, 73 px, in its frame).
const DESK_COLS: usize = 3;
const BLOCK_W: f32 = 83.0;
/// The mark's height in its frame (11 dots of 3 at a gap of 2, padding 4).
const MARK_H: f32 = 53.0;
/// The marks breathe at four frames a second: slow enough to cost
/// nothing, smooth for changes that take seconds.
const BREATH_FRAME: std::time::Duration = std::time::Duration::from_millis(250);
/// The picked bar's ground, a step above the drawer.
const PICK_GROUND: u32 = 0x1B1B1B;

impl VoxelBase {
    /// Read a block's remembered items as layers (FilesOnly R5): files
    /// that are gone or cannot be read are left out.
    pub(crate) fn read_items(&mut self, items: Vec<vb_app::laid::Item>) {
        for it in items {
            if !it.path.exists() || self.viewer.overlays.iter().any(|l| l.path.as_ref() == Some(&it.path)) {
                continue;
            }
            if let Ok(mut l) = vb_app::overlays::Layer::open(&it.path) {
                l.visible = !it.off;
                // The block's own look first (BrowseKeep 03 A), else the
                // folder's for the file.
                match &it.look {
                    Some(look) => l.set_look(look),
                    None => self.restore_folder_look(&mut l),
                }
                self.viewer.overlays.push(l);
            }
        }
    }

    /// An empty workspace around the open document: no blocks, the browse
    /// slot current.
    pub(crate) fn new_subjects(&self) -> Subjects {
        let mut s = Subjects::new(
            Vec::new(),
            self.image_path.clone().unwrap_or_default(),
            &*self.viewer.image,
        );
        s.side.clear();
        s.at = None;
        s
    }

    /// The browse slot's file (BrowseKeep 01 A): the open one while the
    /// slot has the focus, else the one it keeps. None: IDLE.
    pub(crate) fn browse_path(&self) -> Option<PathBuf> {
        match &self.viewer.subjects {
            Some(s) if s.at.is_some() => s.browse.path.clone(),
            _ if self.start => None,
            _ => self.image_path.clone(),
        }
    }

    /// Move the focus between slots with the open document staying: the
    /// slot it leaves keeps what is laid on now, the slot it goes to lays
    /// its own on (BrowseKeep 01 A, FilesOnly R2). `old` is the file the
    /// leaving slot was on.
    pub(crate) fn swap_slot(&mut self, s: &mut Subjects, to: Option<u64>, old: Option<PathBuf>) {
        let from = s.at;
        if from == to {
            return;
        }
        let layers = std::mem::take(&mut self.viewer.overlays);
        let meshes = std::mem::take(&mut self.viewer.meshes);
        let cur = self.viewer.current_overlay;
        match from {
            Some(id) => {
                if let Some(k) = s.by_id(id) {
                    s.cells[k].layers = layers;
                    s.cells[k].meshes = meshes;
                    s.cells[k].current_layer = cur;
                }
            }
            None => {
                s.browse = vb_app::subjects::Stash {
                    path: old,
                    layers,
                    meshes,
                    current_layer: cur,
                };
            }
        }
        let (layers, meshes, cur, pending) = match to.and_then(|id| s.by_id(id)) {
            Some(k) => {
                let c = &mut s.cells[k];
                (
                    std::mem::take(&mut c.layers),
                    std::mem::take(&mut c.meshes),
                    c.current_layer,
                    std::mem::take(&mut c.pending),
                )
            }
            None => {
                let b = std::mem::take(&mut s.browse);
                (b.layers, b.meshes, b.current_layer, Vec::new())
            }
        };
        self.viewer.overlays = layers;
        if !meshes.is_empty() || !self.viewer.mesh_only {
            self.viewer.meshes = meshes;
        }
        self.viewer.meshes_generation += 1;
        self.viewer.current_overlay = cur.min(self.viewer.overlays.len().saturating_sub(1));
        s.at = to;
        self.read_items(pending);
    }

    /// The focus to slot `to` on the file already open (no reading).
    fn switch_slot(&mut self, to: Option<u64>, cx: &mut Context<Self>) {
        let Some(mut s) = self.viewer.subjects.take() else {
            return;
        };
        let old = self.image_path.clone();
        self.swap_slot(&mut s, to, old);
        self.viewer.subjects = Some(s);
        self.subjects_changed(cx);
    }

    /// Block `id` takes the focus: its base opens (unless it is open) and
    /// its items are laid on.
    pub(crate) fn open_block(&mut self, id: u64, cx: &mut Context<Self>) {
        // A block of the colleague's: into its room (ShareJoin J1).
        if let Some(t) = self
            .viewer
            .subjects
            .as_ref()
            .and_then(|s| s.by_id(id).and_then(|k| s.cells[k].theirs.clone()))
        {
            self.open_their_block(id, t, cx);
            return;
        }
        let Some(path) = self
            .viewer
            .subjects
            .as_ref()
            .and_then(|s| s.by_id(id).map(|k| s.cells[k].path.clone()))
        else {
            return;
        };
        if !self.start && self.image_path.as_deref() == Some(path.as_path()) {
            self.switch_slot(Some(id), cx);
        } else {
            self.nav.open_target = Some(Target::Block(id));
            self.request_open(path, nav::SegChoice::Default, cx);
        }
    }

    /// A file from the list: into the browse slot, the blocks untouched
    /// (BrowseKeep 01 A). What was laid on the draft before goes.
    pub(crate) fn browse_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let on_block = self
            .viewer
            .subjects
            .as_ref()
            .is_some_and(|s| s.at.is_some());
        if !self.start && self.image_path.as_deref() == Some(path.as_path()) {
            if on_block {
                self.switch_slot(None, cx);
                self.viewer.overlays.clear();
                self.viewer.meshes.clear();
                self.viewer.meshes_generation += 1;
                self.viewer.current_overlay = 0;
            }
            if let Some(s) = &mut self.viewer.subjects {
                s.set_side(Vec::new());
            }
            self.subjects_changed(cx);
            return;
        }
        self.nav.open_target = Some(Target::Browse);
        self.request_open(path, nav::SegChoice::Default, cx);
    }

    /// A click on the browse slot: back to what it was looking at, or to
    /// Idle when it was looking at nothing.
    pub(crate) fn go_browse(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.viewer.subjects else {
            return;
        };
        if s.at.is_none() {
            return;
        }
        match s.browse.path.clone() {
            Some(p) => {
                // The slot's own layers come back with the focus, then its
                // file opens under them.
                self.switch_slot(None, cx);
                if self.start || self.image_path.as_deref() != Some(p.as_path()) {
                    self.nav.open_target = Some(Target::Same);
                    self.request_open(p, nav::SegChoice::Default, cx);
                }
            }
            None => {
                // The open file's edits stay with it (SaveKeep 02 A).
                self.switch_slot(None, cx);
                self.browse_unload(cx);
            }
        }
    }

    /// The browse slot's ×: let go of the file it looks at. With the
    /// focus on it, the views go back to Idle; else it only forgets.
    pub(crate) fn browse_off(&mut self, cx: &mut Context<Self>) {
        // Its file has unsaved edits: the × asks in place first (SaveKeep
        // 05 A, browse.ask).
        if self.browse_edited() {
            self.save_ui.browse_ask = true;
            cx.notify();
            return;
        }
        if let Some(s) = &mut self.viewer.subjects
            && s.at.is_some()
        {
            s.browse = vb_app::subjects::Stash::default();
            cx.notify();
            return;
        }
        if self.start {
            return;
        }
        self.browse_unload(cx);
    }

    /// The open file goes and the views are Idle again, the blocks stay
    /// (BrowseKeep 01 A).
    fn browse_unload(&mut self, cx: &mut Context<Self>) {
        let desk = self.viewer.subjects.take();
        // A joined share stays joined (ShareJoin J1): only the browse
        // slot's file goes.
        let joined = (self.joined.take(), self.joined_share.take());
        self.install_document(vb_app::open::empty(), None, true, cx);
        (self.joined, self.joined_share) = joined;
        self.viewer.subjects = desk.filter(|s| !s.cells.is_empty()).map(|mut s| {
            s.at = None;
            s.side.clear();
            s.browse = vb_app::subjects::Stash::default();
            s
        });
        self.labels_path = None;
        self.subjects_changed(cx);
    }

    /// The browse slot dropped into the row (BrowseKeep 02 C): what it
    /// looks at, with all that is laid on it, becomes a new block with the
    /// focus; the slot is IDLE again.
    pub(crate) fn keep_browse(&mut self, cx: &mut Context<Self>) {
        // Their file in the browse slot joins their group (ShareJoin 03 A).
        if self.keep_their_browse() {
            self.subjects_changed(cx);
            return;
        }
        let Some(path) = self.browse_path() else {
            return;
        };
        let name = self.block_name_of(&path);
        let mut s = self
            .viewer
            .subjects
            .take()
            .unwrap_or_else(|| self.new_subjects());
        match s.at {
            None => {
                let cell = open_cell_of(self, name, &path);
                s.at = Some(cell.id);
                s.cells.push(cell);
            }
            Some(_) => {
                let entry = self.entry_for(&path);
                let mut cell = Cell::load(name, &entry);
                let b = std::mem::take(&mut s.browse);
                cell.layers = b.layers;
                cell.meshes = b.meshes;
                cell.current_layer = b.current_layer;
                s.cells.push(cell);
            }
        }
        s.browse = vb_app::subjects::Stash::default();
        let kept = s.cells.last().map(|c| c.id);
        self.viewer.subjects = Some(s);
        self.nav.desk_kept = kept
            .filter(|_| self.motion.transitions())
            .map(|id| (id, super::clock::Instant::now()));
        self.subjects_changed(cx);
    }

    /// ⌘D (BrowseKeep 03 A): another block like the one with the focus,
    /// its base and what is laid on it; the copy takes the focus.
    pub(crate) fn duplicate_block(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(k) = self.viewer.subjects.as_ref().and_then(|s| s.current()) else {
            return false;
        };
        let Some(path) = self.image_path.clone() else {
            return false;
        };
        let items: Vec<vb_app::laid::Item> = self
            .viewer
            .overlays
            .iter()
            .filter_map(|l| {
                l.path.clone().map(|path| vb_app::laid::Item {
                    look: (!l.look_is_default()).then(|| l.look()),
                    ..vb_app::laid::Item::new(path, !l.visible)
                })
            })
            .collect();
        let name = self
            .viewer
            .subjects
            .as_ref()
            .map(|s| s.cells[k].name.clone())
            .unwrap_or_default();
        let mut cell = open_cell_of(self, name, &path);
        cell.pending = items;
        let id = cell.id;
        if let Some(s) = &mut self.viewer.subjects {
            s.cells.insert(k + 1, cell);
        }
        self.switch_slot(Some(id), cx);
        true
    }

    /// The entry for `path` in the open folder, or a loose one.
    pub(crate) fn entry_for(&self, path: &std::path::Path) -> Entry {
        self.nav
            .ws
            .as_ref()
            .and_then(|ws| ws.images.iter().find(|e| e.path == path))
            .cloned()
            .unwrap_or_else(|| Entry::loose(path))
    }

    /// A block's default name: its base's.
    pub(crate) fn block_name_of(&self, path: &std::path::Path) -> String {
        self.nav
            .ws
            .as_ref()
            .and_then(|ws| ws.images.iter().find(|e| e.path == path))
            .map_or_else(|| stem_of(path), |e| Self::cell_name(e, true))
    }

    /// The folder's blocks as it left them (BrowseKeep 03 A), each to be
    /// read when it first takes the focus; the browse slot keeps the focus.
    /// Returns the block that had the focus, for the caller to open.
    pub(crate) fn restore_blocks(&mut self, root: &std::path::Path) -> Option<u64> {
        let laid = self.laid_memory.get(root);
        let blocks: Vec<_> = laid
            .blocks()
            .into_iter()
            .filter(|b| b.base.exists())
            .collect();
        // Only the browse slot: WORKSPACE opens folded (user 2026-12-03).
        self.nav.desk_folded = laid.folded || blocks.is_empty();
        if blocks.is_empty() {
            return None;
        }
        let mut s = self
            .viewer
            .subjects
            .take()
            .unwrap_or_else(|| self.new_subjects());
        let mut focus = None;
        for (k, b) in blocks.into_iter().enumerate() {
            let entry = self.entry_for(&b.base);
            if !puttable(&entry) {
                continue;
            }
            let mut c = Cell::load(self.block_name_of(&b.base), &entry);
            c.pending = b.items;
            if laid.focus == Some(k) {
                focus = Some(c.id);
            }
            s.cells.push(c);
        }
        s.at = None;
        s.side.clear();
        self.nav.desk_folded |= s.cells.is_empty();
        self.viewer.subjects = (!s.cells.is_empty()).then_some(s);
        focus
    }

    /// Show cell `i` alone in four views (P5 A): it becomes the open
    /// image, the grid steps aside until Esc or another double click.
    pub(crate) fn desk_enter(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(id) = self
            .viewer
            .subjects
            .as_ref()
            .and_then(|s| s.cells.get(i))
            .map(|c| c.id)
        else {
            return;
        };
        self.open_block(id, cx);
        // A double click on a block: its first click showed the item alone
        // and remembered the group; Esc brings that group back.
        if let Some(s) = &mut self.viewer.subjects
            && s.side.is_empty()
            && s.last.len() >= 2
        {
            s.side = s.last.clone();
        }
        let shown = self
            .viewer
            .subjects
            .as_ref()
            .is_some_and(|s| s.shown && !s.on_screen().is_empty());
        // Another layout leaves the grid (set_arrangement); already 2×2,
        // leave it here.
        self.set_arrangement(vb_app::Arrangement::Quad, cx);
        self.subjects_leave();
        self.desk_in = shown;
        cx.notify();
    }

    /// Back to side by side from an item shown alone. Returns whether it
    /// did.
    pub(crate) fn desk_back(&mut self, cx: &mut Context<Self>) -> bool {
        if !std::mem::take(&mut self.desk_in) {
            return false;
        }
        if self.viewer.subjects.as_ref().is_some_and(|s| !s.shown) {
            self.subjects_show(cx);
            return true;
        }
        false
    }

    /// Make cell `i` the focus: the open image (the inspector edits it).
    pub(crate) fn desk_focus(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(id) = self
            .viewer
            .subjects
            .as_ref()
            .and_then(|s| s.cells.get(i))
            // Side by side, a surface's cell does not take the focus from
            // an image (Q1): it has no window or slices to edit.
            .filter(|c| !c.is_mesh() || self.viewer.subjects_shown().is_none())
            .map(|c| c.id)
        else {
            return;
        };
        if self
            .viewer
            .subjects
            .as_ref()
            .is_some_and(|s| s.at != Some(id))
        {
            self.open_block(id, cx);
        }
    }

    /// A block clicked (Workspace 01 A): only this item on screen; the
    /// group side by side before is remembered.
    pub(crate) fn desk_only(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.viewer.subjects {
            s.set_side(Vec::new());
            s.shown = true;
        }
        self.desk_in = false;
        self.desk_focus(i, cx);
        self.subjects_changed(cx);
    }

    /// ⌘-click on a block or a cell's name (Workspace 01 A): into the
    /// items side by side, or out of them. With one item alone, ⌘-click
    /// on one of the group last side by side brings the group back.
    pub(crate) fn desk_side_toggle(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(s) = &mut self.viewer.subjects else {
            return;
        };
        let Some(id) = s.cells.get(i).map(|c| c.id) else {
            return;
        };
        let open = s.at;
        let mut side = if s.shown && open.is_some() {
            s.on_screen()
        } else {
            Vec::new()
        }
        .into_iter()
        .map(|k| s.cells[k].id)
        .collect::<Vec<_>>();
        if side.is_empty() {
            side = if s.last.contains(&id) {
                s.last.clone()
            } else {
                open.into_iter().chain([id]).collect()
            };
        } else if let Some(k) = side.iter().position(|p| *p == id) {
            side.remove(k);
        } else {
            side.push(id);
        }
        s.set_side(side.clone());
        s.shown = true;
        self.desk_in = false;
        if side.len() == 1 {
            // One left: it alone.
            if open != side.first().copied() {
                self.open_block(side[0], cx);
            }
        } else {
            self.desk_keep_focus(cx);
        }
        self.subjects_changed(cx);
    }

    /// Side by side, the focus is one of the cells and, when there is one,
    /// an image (a surface cannot carry the window or the slices: Q1).
    pub(crate) fn desk_keep_focus(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.viewer.subjects else {
            return;
        };
        let on = s.on_screen();
        if on.is_empty() {
            return;
        }
        let open = s.current();
        let image = |k: &usize| !s.cells[*k].is_mesh();
        let fine = open.is_some_and(|o| on.contains(&o) && (image(&o) || !on.iter().any(image)));
        if fine {
            return;
        }
        let pick = on.iter().copied().find(image).unwrap_or(on[0]);
        let id = s.cells[pick].id;
        self.open_block(id, cx);
    }

    /// ⇧-click on a block: every item from the focus to it, side by side.
    pub(crate) fn desk_side_range(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(s) = &mut self.viewer.subjects else {
            return;
        };
        let a = s.current().unwrap_or(0);
        if a == i || i >= s.cells.len() {
            return;
        }
        let side: Vec<u64> = (a.min(i)..=a.max(i)).map(|k| s.cells[k].id).collect();
        s.set_side(side);
        s.shown = true;
        self.desk_in = false;
        self.desk_keep_focus(cx);
        self.subjects_changed(cx);
    }

    /// Take block `i` out of the workspace (the file stays). The others on
    /// screen close up; the block that had the focus gives it to the
    /// browse slot.
    pub(crate) fn desk_take_off(&mut self, i: usize, cx: &mut Context<Self>) {
        let was_open = self
            .viewer
            .subjects
            .as_ref()
            .is_some_and(|s| s.cells.get(i).is_some_and(|c| s.at == Some(c.id)));
        if was_open {
            self.go_browse(cx);
        }
        if let Some(s) = &mut self.viewer.subjects {
            s.remove(i);
            if s.cells.is_empty() && s.at.is_none() {
                self.viewer.subjects = None;
                self.desk_in = false;
            }
        }
        self.dirty = true;
        self.surface_dirty = true;
        cx.notify();
    }

    /// WORKSPACE (board BrowseKeep 01′, 06 A): always there in an open
    /// folder. First the browse slot (dashed; IDLE when it looks at
    /// nothing), then the blocks kept. A click on the title folds it to one
    /// line; anything dragged opens it again while it is carried. The
    /// browse slot dropped into the row is kept as a new block (02 C).
    pub(crate) fn desk_map(&self, cx: &mut Context<Self>) -> Option<Div> {
        let dragging = cx.has_active_drag();
        let subjects = self.viewer.subjects.as_ref();
        let cells: &[Cell] = subjects.map_or(&[], |s| s.cells.as_slice());
        // A colleague's blocks are a group after ours (ShareJoin J1),
        // there with or without a folder of our own.
        let their_n = cells.iter().filter(|c| c.theirs.is_some()).count();
        if self.nav.ws.is_none() && their_n == 0 {
            return None;
        }
        let their_colour = self.their_colour().unwrap_or(TEXT);
        let who = self.joined.clone().unwrap_or_default();
        let mut their_grid = div().flex().flex_wrap().gap(px(10.0));
        let at = subjects.and_then(|s| s.at);
        let browsing = at.is_none();
        let shown = subjects.is_none_or(|s| s.shown);
        // Which blocks are on screen, in their cells' order (Workspace 01
        // A): side by side, or the focus alone.
        let side: Vec<u64> = match subjects {
            Some(s) if s.shown && !browsing => {
                s.on_screen().into_iter().map(|k| s.cells[k].id).collect()
            }
            _ => Vec::new(),
        };
        // What each block holds besides its base (FilesOnly 01 A): the
        // focus block's layers are the viewer's.
        let laid_on = |c: &Cell| -> Vec<String> {
            if at == Some(c.id) {
                self.viewer
                    .overlays
                    .iter()
                    .filter_map(|l| l.path.as_deref().map(stem_of))
                    .collect()
            } else if !c.layers.is_empty() {
                c.layers
                    .iter()
                    .filter_map(|l| l.path.as_deref().map(stem_of))
                    .collect()
            } else {
                c.pending.iter().map(|i| stem_of(&i.path)).collect()
            }
        };
        let held: Vec<usize> = cells
            .iter()
            .map(|c| {
                if at == Some(c.id) {
                    self.viewer.overlays.len() + self.viewer.meshes.len()
                } else {
                    c.items()
                }
            })
            .collect();
        // Two blocks on one base are told apart by the top layer laid on
        // each, else by their order (BrowseKeep 03 A).
        let stems: Vec<String> = cells.iter().map(|c| stem_of(&c.path)).collect();
        let names: Vec<String> = cells
            .iter()
            .enumerate()
            .map(|(i, c)| {
                if stems.iter().filter(|s| **s == stems[i]).count() < 2 {
                    return stems[i].clone();
                }
                match laid_on(c).last() {
                    Some(top) => format!("{} · {top}", stems[i]),
                    None => {
                        let k = stems[..=i].iter().filter(|s| **s == stems[i]).count();
                        if k < 2 {
                            stems[i].clone()
                        } else {
                            format!("{} ·{k}", stems[i])
                        }
                    }
                }
            })
            .collect();
        let marks = tokens(&names);
        let browse = self.browse_path();
        // A colleague's file in the browse slot goes by its name (J2).
        let browse_name = browse.as_deref().map(stem_of).or_else(|| {
            (browsing && self.remote.is_some() && self.image_path.is_none())
                .then(|| self.title.clone())
        });
        let focus_name = match at.and_then(|id| cells.iter().position(|c| c.id == id)) {
            Some(k) => names[k].clone(),
            None => browse_name.clone().unwrap_or_else(|| "IDLE".into()),
        };
        // What the views show now, in grey (P5 A).
        // Side by side is what it shows anyway: only 2×2 says so (user
        // 2026-12-02).
        let now = if shown || browsing {
            String::new()
        } else {
            format!("2×2 · {focus_name}")
        };
        // Where the blocks are on their way (06 A): the title says the
        // count and the focus as soon as they head shut.
        let p = self.desk_fold.eased(self.motion.reduced);
        let moving = self.desk_fold.moving();
        let folded = !self.desk_fold.target();
        // Folded, the focus name is a name to know (names.md F2): one
        // line, its end fading into the panel, the whole of it on hover;
        // the label, the count and the dot never give way.
        let title = ui::hit("desk-fold")
            .flex()
            .items_center()
            .gap(px(8.0))
            .cursor_pointer()
            .when(folded, |d| d.flex_1().min_w_0())
            .child(
                ui::mono("workspace", 10.0)
                    .text_color(c_(TEXT_3))
                    .flex_none(),
            )
            .when(folded, |d| {
                d.child(
                    ui::mono(format!("· {} ▸", cells.len()), 10.0)
                        .text_color(c_(TEXT_3))
                        .flex_none(),
                )
                .child(ui::faded(
                    "desk-fold-name",
                    ui::mono(focus_name.clone(), 10.0)
                        .text_color(c_(TEXT))
                        .flex_none(),
                    ui::need_mono(focus_name.clone(), 10.0),
                    focus_name.clone(),
                    c_(ui::FROSTED),
                ))
                .child(
                    div()
                        .flex_none()
                        .size(px(5.0))
                        .rounded(px(2.5))
                        .bg(c_(ui::SIGNAL)),
                )
            })
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.nav.desk_folded = !this.nav.desk_folded;
                cx.notify();
            }));
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(title)
            .when(!folded, |d| d.child(div().flex_1()))
            .when(!folded && !now.is_empty(), |d| {
                d.child(ui::mono(now, 9.0).text_color(c_(TEXT_4)).flex_none())
            });
        let body = div()
            .id("desk-map")
            .flex_none()
            .px(px(14.0))
            .pt(px(10.0))
            .pb(px(10.0 + 2.0 * p))
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(line(0.08))
            .child(head)
            .drag_over::<DragFiles>(|st, _, _, _| st.bg(line(0.03)))
            .drag_over::<DragBrowse>(|st, _, _, _| st.bg(line(0.03)))
            // Something put in stays in view: a folded WORKSPACE opened
            // by carrying stays open.
            .on_drop(cx.listener(|this, d: &DragFiles, _, cx| {
                this.nav.desk_folded = false;
                this.desk_put(d.0.clone(), Put::Add, cx);
            }))
            .on_drop(cx.listener(|this, _: &DragBrowse, _, cx| {
                this.nav.desk_folded = false;
                this.keep_browse(cx);
            }))
            // Carried over the folded line: it opens after half a beat.
            .on_drag_move(
                cx.listener(|this, e: &gpui::DragMoveEvent<DragFiles>, _, cx| {
                    this.desk_drag_over(e.bounds.contains(&e.event.position), cx);
                }),
            )
            .on_drag_move(
                cx.listener(|this, e: &gpui::DragMoveEvent<DragBrowse>, _, cx| {
                    this.desk_drag_over(e.bounds.contains(&e.event.position), cx);
                }),
            );
        if p <= 0.001 && !moving {
            return Some(div().flex_none().child(body));
        }
        let beat = vb_app::rhythm::TEMPO.beat();
        let motion = self.motion.transitions();
        let breath = (motion && self.motion.ambient).then(breath_clock);
        // The browse slot just kept (05): half a beat turning solid where
        // the slot was, then ⅜ beat gliding to its place at the end of the
        // row; a new empty slot drops in at the front meanwhile.
        let kept = self.nav.desk_kept.filter(|_| motion).map(|(id, t)| {
            let s = t.elapsed().as_secs_f64() / beat;
            let solid = (s / 0.5).clamp(0.0, 1.0) as f32;
            let glide = vb_app::ease::GLIDE.at(((s - 0.5) / 0.375).clamp(0.0, 1.0)) as f32;
            let slot = vb_app::ease::SETTLE.at(((s - 0.5) / 0.75).clamp(0.0, 1.0)) as f32;
            (id, solid, glide, slot)
        });
        let lines = names
            .iter()
            .map(|n| n.chars().count().div_ceil(13))
            .max()
            .unwrap_or(1);
        let plus = if held.iter().any(|n| *n > 0) {
            13.0
        } else {
            0.0
        };
        let block_h = MARK_H + 10.0 + 5.0 + lines as f32 * 14.0 + plus;
        let mut grid = div().flex().flex_wrap().gap(px(10.0));
        let slot = kept.map_or(1.0, |k| k.3);
        grid = grid.child(
            div()
                .relative()
                .top(px(-4.0 * (1.0 - slot)))
                .opacity(slot)
                .child(self.browse_block(browse_name, browsing, cx)),
        );
        for (i, c) in cells.iter().enumerate() {
            let on = at == Some(c.id);
            let order = side.iter().position(|p| *p == c.id);
            // At hand only: drawn a step down.
            let at_hand = if side.is_empty() { !on } else { order.is_none() };
            let token = &marks[i];
            let seed = vb_app::dots::seed_of(&c.path.to_string_lossy()) ^ c.id;
            // Arriving: a quarter beat apart when several come at once.
            let arrive = self
                .nav
                .desk_arrivals
                .get(&c.id)
                .filter(|_| motion)
                .map(|t| {
                    let order = cells[..i]
                        .iter()
                        .filter(|q| self.nav.desk_arrivals.get(&q.id) == Some(t))
                        .count();
                    let x = (t.elapsed().as_secs_f64() - order as f64 * beat / 4.0) / (1.5 * beat);
                    vb_app::ease::SETTLE.at(x.clamp(0.0, 1.0)) as f32
                })
                .filter(|p| *p < 1.0);
            let theirs = c.theirs.is_some();
            let from = if theirs {
                if vb_app::i18n::english() {
                    format!("{who} shares this")
                } else {
                    format!("{who} 分享的")
                }
            } else {
                c.path
                    .parent()
                    .map(super::nav::short_path)
                    .unwrap_or_default()
            };
            let mut face = mark(token, seed, on, c.loading(), breath, arrive);
            if arrive.is_some() {
                face = face.animate();
            }
            // Its cell's number when several are side by side.
            let number = order.map(|k| {
                div()
                    .absolute()
                    .left(px(6.0))
                    .top(px(4.0))
                    .child(ui::mono(format!("{}", k + 1), 9.0).text_color(c_(if on { TEXT } else { TEXT_2 })))
            });
            // Kept just now: drawn from where the browse slot is (the
            // grid's first place) on its way to its own.
            let kept_here = kept.filter(|k| k.0 == c.id);
            let (dx, dy) = kept_here.map_or((0.0, 0.0), |k| {
                let place = i + 1;
                let x = (place % DESK_COLS) as f32 * (BLOCK_W + 10.0);
                let y = (place / DESK_COLS) as f32 * (block_h + 10.0);
                (-x * (1.0 - k.2), -y * (1.0 - k.2))
            });
            let frame = |color: gpui::Rgba| match kept_here {
                Some(k) => gpui::Rgba {
                    a: 0.30 + (color.a - 0.30) * k.1,
                    ..color
                },
                None => color,
            };
            let block = ui::hit(SharedString::from(format!("desk-{i}")))
                .group(SharedString::from(format!("desk-{i}")))
                .relative()
                .left(px(dx))
                .top(px(dy))
                .w(px(BLOCK_W))
                .flex()
                .flex_col()
                .gap(px(5.0))
                .cursor_pointer()
                .child(
                    div()
                        .relative()
                        .p(px(4.0))
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(frame(if on {
                            ca(TEXT, 0.85)
                        } else if order.is_some() {
                            line(0.30)
                        } else {
                            line(0.10)
                        }))
                        .when(at_hand, |d| d.opacity(0.45))
                        .child(face)
                        .children(number)
                        // Theirs: a pip in the sharer's colour.
                        .when(theirs, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .top(px(4.0))
                                    .left(px(4.0))
                                    .size(px(4.0))
                                    .rounded_full()
                                    .bg(c_(their_colour)),
                            )
                        })
                        // Its file has unsaved edits (SaveKeep 02 A).
                        .children(
                            self.edit_dot(&c.path, 5.0)
                                .map(|dot| div().absolute().top(px(4.0)).right(px(4.0)).child(dot)),
                        ),
                )
                // A definite width, so the wrapped name is measured at the
                // width it is drawn at (not one piece a line).
                .child(
                    div()
                        .w(px(BLOCK_W))
                        .text_color(c_(if on { TEXT } else { TEXT_3 }))
                        .opacity(arrive.unwrap_or(1.0))
                        .child(super::nav::wrapped(&names[i], 10.0).w(px(BLOCK_W)))
                        .when(held[i] > 0, |d| {
                            d.child(
                                ui::mono(format!("+ {}", held[i]), 9.0)
                                    .text_color(c_(TEXT_4))
                                    .pt(px(1.0)),
                            )
                        }),
                )
                .tooltip(move |_, cx| cx.new(|_| ui::Tip(from.clone().into(), "".into())).into())
                // × on hover takes it off the desk (not theirs: their
                // group is what they share).
                .when(!theirs, |d| {
                    d.child(
                        off_button(
                            SharedString::from(format!("desk-off-{i}")),
                            SharedString::from(format!("desk-{i}")),
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.desk_take_off(i, cx);
                            },
                        )),
                    )
                })
                // Workspace 01 A: a click shows only it, ⌘-click puts it
                // side by side or takes it away, ⇧-click puts the run
                // from the focus to it side by side; a double click
                // shows it in four views (P5 A).
                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    let m = ev.modifiers();
                    if ui::cmd_held(&m) {
                        this.desk_side_toggle(i, cx);
                    } else if m.shift {
                        this.desk_side_range(i, cx);
                    } else if ev.click_count() >= 2 {
                        if !this.desk_back(cx) {
                            this.desk_enter(i, cx);
                        }
                    } else {
                        this.desk_only(i, cx);
                    }
                }));
            if theirs {
                their_grid = their_grid.child(block);
            } else {
                grid = grid.child(block);
            }
        }
        // While dragging: where the files (or the browse slot) go.
        if dragging {
            grid = grid.child(
                div()
                    .id("desk-slot")
                    .w(px(BLOCK_W))
                    .h(px(MARK_H + 10.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .border_1()
                    .border_dashed()
                    .border_color(line(0.30))
                    .child(ui::mono("+", 14.0).text_color(c_(TEXT_3)))
                    .drag_over::<DragFiles>(|st, _, _, _| {
                        st.bg(line(0.08)).border_color(ca(TEXT, 0.8))
                    })
                    .drag_over::<DragBrowse>(|st, _, _, _| {
                        st.bg(line(0.08)).border_color(ca(TEXT, 0.8))
                    }),
            );
        }
        // Folding open under the title the way the threshold's details
        // do (06 A, ThreshMore 05 A): the height grows with the spring,
        // the blocks fade in dropping 4 px.
        let max_w = BLOCK_W * DESK_COLS as f32 + 10.0 * (DESK_COLS - 1) as f32;
        let grid = div()
            .pt(px(10.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .when(their_n > 0, |d| {
                d.child(ui::mono(self.tr("自己的", "Mine"), 9.0).text_color(c_(TEXT_3)))
            })
            .child(grid.max_w(px(max_w)))
            .when(their_n > 0, |d| {
                d.child(
                    ui::mono(format!("{} · SHARING · {their_n}", who.to_uppercase()), 9.0)
                        .pt(px(6.0))
                        .text_color(c_(their_colour)),
                )
                .child(their_grid.max_w(px(max_w)))
            });
        let still = p >= 0.999 && !moving;
        let a = ((p - 0.3) / 0.45).clamp(0.0, 1.0);
        let heights = self.desk_heights.clone();
        let full = heights.get().max(MARK_H + 40.0);
        let fold = div()
            .relative()
            .when(!still, |d| d.h(px(full * p.min(1.0))).overflow_hidden())
            .child(
                div()
                    .relative()
                    .top(px(-4.0 * (1.0 - a)))
                    .opacity(a)
                    .child(grid)
                    .on_children_prepainted(move |b, _, _| {
                        let sum: f32 = b.iter().map(|r| f32::from(r.size.height)).sum();
                        if sum > 0.0 {
                            heights.set(sum);
                        }
                    }),
            );
        Some(div().flex_none().child(body.child(fold)))
    }

    /// Something carried is over WORKSPACE (`inside`) or has left it.
    fn desk_drag_over(&mut self, inside: bool, cx: &mut Context<Self>) {
        match (inside, self.nav.desk_drag_over.is_some()) {
            (true, false) => self.nav.desk_drag_over = Some(super::clock::Instant::now()),
            (false, true) => self.nav.desk_drag_over = None,
            _ => return,
        }
        cx.notify();
    }

    /// The browse slot (BrowseKeep 01 A): a dashed frame saying 浏览, or
    /// IDLE with no name when it looks at nothing. A click gives it the
    /// focus, × lets go of its file, and it can be carried into the row.
    fn browse_block(
        &self,
        name: Option<String>,
        on: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let label = if name.is_some() {
            self.tr("浏览", "BROWSE")
        } else {
            "IDLE"
        };
        let has = name.is_some();
        let ghost = name.clone().unwrap_or_default();
        let block = ui::hit("desk-browse")
            .group("desk-browse")
            .relative()
            .w(px(BLOCK_W))
            .flex()
            .flex_col()
            .gap(px(5.0))
            .cursor_pointer()
            .child(
                div()
                    .h(px(MARK_H + 10.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .border_1()
                    .border_dashed()
                    .border_color(if on { ca(TEXT, 0.85) } else { line(0.30) })
                    .relative()
                    .child(ui::mono(label, 10.0).text_color(c_(if on { TEXT_2 } else { TEXT_4 })))
                    .children(
                        self.browse_path()
                            .and_then(|p| self.edit_dot(&p, 5.0))
                            .map(|dot| div().absolute().top(px(4.0)).right(px(4.0)).child(dot)),
                    ),
            )
            .child(
                div()
                    .w(px(BLOCK_W))
                    .text_color(c_(if on { TEXT } else { TEXT_3 }))
                    .children(name.map(|n| super::nav::wrapped(&n, 10.0).w(px(BLOCK_W)))),
            )
            .when(has && !self.save_ui.browse_ask, |d| {
                d.child(
                    off_button("desk-browse-off".into(), "desk-browse".into()).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.browse_off(cx);
                        }),
                    ),
                )
            })
            .children(self.browse_ask_row(cx))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.go_browse(cx)));
        if has {
            block
                .on_drag(DragBrowse, move |_, _, _, cx| {
                    let label = ghost.clone();
                    cx.new(|_| DragGhost(label.into()))
                })
                .into_any_element()
        } else {
            block.into_any_element()
        }
    }

    /// Follow the desk as drawn: when each block came on it, when the map
    /// came into view; keep the marks breathing (DeskAdd 01 A) with a
    /// slow redraw while the map shows, the window is in front and motion
    /// is allowed. Called from render.
    pub(crate) fn desk_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<u64> = match &self.viewer.subjects {
            Some(s) => s.cells.iter().map(|c| c.id).collect(),
            None => Vec::new(),
        };
        let now = super::clock::Instant::now();
        for p in &ids {
            if !self.nav.desk_seen.contains(p) {
                self.nav.desk_arrivals.insert(*p, now);
            }
        }
        self.nav.desk_arrivals.retain(|p, _| ids.contains(p));
        self.nav.desk_seen = ids;
        let beat = vb_app::rhythm::TEMPO.beat();
        // Open unless folded, or folded with something carried over it
        // for half a beat (06 A); out of view it waits shut, and grows
        // open when it comes into view.
        if !cx.has_active_drag() {
            self.nav.desk_drag_over = None;
        }
        let hovering = self.nav.desk_drag_over.map(|t| t.elapsed().as_secs_f64());
        let open = !self.nav.desk_folded || hovering.is_some_and(|t| t >= beat / 2.0);
        let shown = self.nav.open && self.nav.ws.is_some();
        if shown {
            self.desk_fold.set(open);
        } else {
            self.desk_fold.snap(false);
        }
        if self
            .nav
            .desk_kept
            .is_some_and(|(_, t)| t.elapsed().as_secs_f64() > 2.0 * beat)
        {
            self.nav.desk_kept = None;
        }
        if shown && (self.desk_fold.moving() || hovering.is_some_and(|t| t < beat / 2.0)) {
            window.request_animation_frame();
        }
        if !self.motion.transitions() {
            return;
        }
        let arriving = self.nav.desk_kept.is_some()
            || self
                .nav
                .desk_arrivals
                .values()
                .any(|t| t.elapsed().as_secs_f64() < 3.0 * beat);
        if shown && arriving {
            window.request_animation_frame();
        }
        if shown && self.motion.ambient && window.is_window_active() && !self.nav.desk_tick {
            self.nav.desk_tick = true;
            cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
                cx.background_executor().timer(BREATH_FRAME).await;
                let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                    this.nav.desk_tick = false;
                    cx.notify();
                });
            })
            .detach();
        }
    }

    // Picks (DeskAdd 02 A) ----------------------------------------------

    /// ⌘ click: pick the row or let it go.
    pub(crate) fn pick_toggle(&mut self, path: &std::path::Path) {
        match self.nav.picked.iter().position(|p| p == path) {
            Some(k) => {
                self.nav.picked.remove(k);
            }
            None => self.nav.picked.push(path.to_path_buf()),
        }
        self.nav.pick_anchor = Some(path.to_path_buf());
    }

    /// ⇧ click: pick every row from the last picked (or the open one) to
    /// this one, in the order drawn.
    pub(crate) fn pick_range(&mut self, path: &std::path::Path) {
        let Some(ws) = self.nav.ws.as_ref() else {
            return;
        };
        let order: Vec<PathBuf> = self
            .visible_in(ws)
            .into_iter()
            .map(|i| &ws.images[i])
            .filter(|e| puttable(e))
            .map(|e| e.path.clone())
            .collect();
        let anchor = self.nav.pick_anchor.clone().or_else(|| self.image_path.clone());
        let at = |p: &std::path::Path| order.iter().position(|q| q == p);
        match (anchor.as_deref().and_then(at), at(path)) {
            (Some(a), Some(b)) => {
                for p in &order[a.min(b)..=a.max(b)] {
                    if !self.nav.picked.contains(p) {
                        self.nav.picked.push(p.clone());
                    }
                }
            }
            _ => self.pick_toggle(path),
        }
    }

    /// ⌘A in the list: pick every image the filter shows.
    pub(crate) fn pick_all(&mut self) {
        let Some(ws) = self.nav.ws.as_ref() else {
            return;
        };
        self.nav.picked = self
            .visible_in(ws)
            .into_iter()
            .map(|i| &ws.images[i])
            .filter(|e| puttable(e))
            .map(|e| e.path.clone())
            .collect();
    }

    pub(crate) fn pick_clear(&mut self) {
        self.nav.picked.clear();
        self.nav.pick_anchor = None;
    }

    /// ↵ or the bar's buttons (Workspace R1): the picks go into the
    /// workspace; `side` also shows them side by side, in place of what
    /// is on screen.
    pub(crate) fn pick_place(&mut self, side: bool, cx: &mut Context<Self>) {
        let picks = std::mem::take(&mut self.nav.picked);
        self.nav.pick_anchor = None;
        self.desk_put(picks, if side { Put::Side } else { Put::Add }, cx);
    }

    /// Put files in the workspace, each a new block (BrowseKeep 03 A: a
    /// file already in a block makes another one): `Add` only keeps them
    /// at hand, the screen stays; `Side` shows exactly these side by side
    /// (one: alone).
    pub(crate) fn desk_put(&mut self, paths: Vec<PathBuf>, mode: Put, cx: &mut Context<Self>) {
        if self.nav.ws.is_none() {
            return;
        }
        // A file from outside the folder (dropped) is an item too.
        let entries: Vec<Entry> = paths
            .iter()
            .map(|p| self.entry_for(p))
            .filter(puttable)
            .collect();
        if entries.is_empty() {
            return;
        }
        self.desk_in = false;
        let mut s = self
            .viewer
            .subjects
            .take()
            .unwrap_or_else(|| self.new_subjects());
        let mut ids = Vec::new();
        for e in &entries {
            let c = Cell::load(Self::cell_name(e, true), e);
            ids.push(c.id);
            s.cells.push(c);
        }
        let side = mode == Put::Side;
        if side {
            s.set_side(ids.clone());
            s.shown = true;
        }
        self.viewer.subjects = Some(s);
        if side {
            if ids.len() == 1 {
                self.open_block(ids[0], cx);
            } else {
                self.desk_keep_focus(cx);
            }
        }
        self.subjects_changed(cx);
    }

    /// Files dropped on the views: each a layer of the open image (FilesDesk
    /// 09 A). Dropped anywhere else (the drawer, its map) they are not.
    pub(crate) fn drop_on_views(&mut self, d: &DragFiles, window: &Window, cx: &mut Context<Self>) {
        let l = self.layout();
        let p = window.mouse_position();
        let (x, y) = (f32::from(p.x) as f64 * l.scale, f32::from(p.y) as f64 * l.scale);
        let over_drawer = l.drawer.w > 0 && l.drawer.contains(x, y);
        let over_views = l.frames.iter().any(|r| r.w > 0 && r.contains(x, y))
            || (l.surface.w > 0 && l.surface.contains(x, y));
        if over_drawer || !over_views || self.image_path.is_none() {
            return;
        }
        // From the image's own folder by its row (a DICOM series too),
        // from another open folder by its path and class.
        let mut own = Vec::new();
        let mut other = Vec::new();
        for p in d.0.iter().filter(|p| self.image_path.as_ref() != Some(*p)) {
            if let Some(i) = self
                .nav
                .ws
                .as_ref()
                .and_then(|ws| ws.images.iter().position(|e| &e.path == p))
            {
                own.push(i);
            } else if let Some(e) = self
                .nav
                .more
                .iter()
                .find_map(|ws| ws.images.iter().find(|e| &e.path == p))
                .filter(|e| e.dicom.is_none())
            {
                other.push((e.path.clone(), e.class));
            }
        }
        for i in own {
            self.add_layer(i, cx);
        }
        for (p, class) in other {
            self.add_layer_file(&p, class, cx);
        }
    }

    /// A file dragged at `pos` (window, logical): the view under it is the
    /// drop zone (board SegLayer 04 A). Rows from the list become a layer
    /// there; files from the Finder go into WORKSPACE.
    pub(crate) fn drop_hover(&mut self, pos: gpui::Point<gpui::Pixels>, from_list: bool, cx: &mut Context<Self>) {
        let l = self.layout();
        let s = l.scale;
        let (x, y) = (f32::from(pos.x) as f64 * s, f32::from(pos.y) as f64 * s);
        let over_drawer = l.drawer.w > 0 && l.drawer.contains(x, y);
        let view = l
            .frames
            .iter()
            .chain(std::iter::once(&l.surface))
            .find(|r| r.w > 0 && r.contains(x, y))
            .copied();
        let zone = view
            .filter(|_| !over_drawer && self.image_path.is_some())
            .map(|r| {
                let k = s as f32;
                (
                    (r.x as f32 / k, r.y as f32 / k, r.w as f32 / k, r.h as f32 / k),
                    from_list,
                )
            });
        let mut changed = false;
        if let Some(z) = zone {
            changed |= self.drop_zone != Some(z);
            self.drop_zone = Some(z);
        }
        changed |= self.drop_fold.set(zone.is_some());
        if changed {
            cx.notify();
        }
    }

    /// The drop zone: a dashed frame 10 px inside the view and what
    /// dropping does at its foot, in on a spring (inset 16 → 10 px).
    pub(crate) fn drop_zone_overlay(&self) -> Option<AnyElement> {
        let ((x, y, w, h), layer) = self.drop_zone?;
        let p = self.drop_fold.eased(self.motion.reduced);
        if p <= 0.001 {
            return None;
        }
        let inset = 10.0 + 6.0 * (1.0 - p);
        let words = if layer {
            self.tr("放下 = 当图层", "Drop = add as a layer")
        } else {
            self.tr("放下 = 收进工作区", "Drop = into the workspace")
        };
        Some(
            div()
                .absolute()
                .left(px(x + inset))
                .top(px(y + inset))
                .w(px((w - 2.0 * inset).max(0.0)))
                .h(px((h - 2.0 * inset).max(0.0)))
                .rounded(px(6.0))
                .border_1()
                .border_dashed()
                .border_color(ca(TEXT, 0.45))
                .opacity(p.clamp(0.0, 1.0))
                .flex()
                .items_end()
                .justify_center()
                .pb(px(8.0))
                .child(
                    div()
                        .relative()
                        .top(px(4.0 * (1.0 - p)))
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .bg(ca(ui::FROSTED, 0.9))
                        .child(ui::mono(words, 10.0).text_color(c(TEXT))),
                )
                .into_any_element(),
        )
    }

    /// The bar that replaces the drawer's foot while rows are picked
    /// (DeskAdd 02 A): how many and the clear control on one line, the
    /// buttons that put them on screen under it, sharing the drawer's
    /// width so neither is cut in English (issue #36).
    pub(crate) fn pick_bar(&self, cx: &mut Context<Self>) -> Div {
        let n = self.nav.picked.len();
        let primary = self.tr("加入工作区", "Add to workspace");
        let button = |id: &'static str, label: &str, lit: bool| {
            ui::hit(id)
                .flex_1()
                .min_w_0()
                .h(px(26.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .when(lit, |d| d.bg(c_(TEXT)))
                .when(!lit, |d| d.border_1().border_color(line(0.16)).hover(|s| s.bg(line(0.08))))
                .child(
                    div()
                        .text_size(px(12.0))
                        .whitespace_nowrap()
                        .text_color(if lit { c_(INK) } else { c_(TEXT_2) })
                        .child(label.to_string()),
                )
        };
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(ui::dots(format!("{n:02}"), 13.0))
            .child(ui::mono(self.tr("已选", "picked"), 10.0).text_color(c_(TEXT_3)))
            .child(div().flex_1())
            .child(
                ui::hit("pick-clear")
                    .flex_none()
                    .h(px(18.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(line(0.08)))
                    .child(ui::mono("esc", 9.0).text_color(c_(TEXT_4)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.pick_clear();
                        cx.notify();
                    })),
            );
        let buttons = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .when(n >= 2, |d| {
                d.child(
                    button("pick-side", self.tr("并排看", "Side by side"), false).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.pick_place(true, cx)),
                    ),
                )
            })
            .child(
                button("pick-place", primary, true)
                    .child(ui::mono("↵", 10.0).text_color(ca(INK, 0.5)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.pick_place(false, cx))),
            );
        div()
            .flex_none()
            .px(px(14.0))
            .pt(px(10.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .border_t_1()
            .border_color(line(0.12))
            .bg(c_(PICK_GROUND))
            .child(head)
            .child(buttons)
    }
}

/// A volume laid in a block as an item (FilesOnly 02 A, 03): an old base
/// is drawn grey from zero, its eye `on` or closed.
pub(crate) fn image_item(path: &std::path::Path, on: bool) -> Option<vb_app::overlays::Layer> {
    let mut l = vb_app::overlays::Layer::open(path).ok()?;
    l.visible = on;
    l.style.map = vb_render::OverlayMap::Gray;
    l.style.sign = vb_render::Sign::Positive;
    l.style.threshold = 0.0;
    l.style.max = l.range.1.max(1e-6);
    l.style.opacity = 1.0;
    Some(l)
}

/// Which slot an image being opened goes into (board BrowseKeep 01 A).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Target {
    /// The browse slot, as a new draft: nothing laid on it yet.
    Browse,
    /// A block: its items come with it.
    Block(u64),
    /// The slot that has the focus, keeping what is laid on it (its base
    /// changed, or the browse slot coming back to its file).
    Same,
}

/// How `desk_put` places files.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Put {
    /// Into the workspace, at hand.
    Add,
    /// Into the workspace and side by side on screen.
    Side,
}

/// Files being dragged from the list.
#[derive(Clone)]
pub(crate) struct DragFiles(pub Vec<PathBuf>);

/// The browse slot being carried into the row (BrowseKeep 02 C).
#[derive(Clone)]
pub(crate) struct DragBrowse;

/// The × a block shows on hover (it and the browse slot).
fn off_button(id: SharedString, group: SharedString) -> Stateful<Div> {
    ui::hit(id)
        .absolute()
        .top(px(-6.0))
        .right(px(-6.0))
        .size(px(16.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.0))
        .bg(c_(SURFACE))
        .border_1()
        .border_color(line(0.16))
        .opacity(0.0)
        .group_hover(group, |st| st.opacity(1.0))
        .child(ui::mono("×", 10.0).text_color(c_(TEXT_2)))
}

/// What follows the pointer while dragging: a white label with the name
/// (and how many).
pub(crate) struct DragGhost(pub SharedString);

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(9.0))
            .py(px(5.0))
            .rounded(px(5.0))
            .bg(c_(TEXT))
            .text_color(c_(INK))
            .text_size(px(12.0))
            .shadow(vec![gpui::BoxShadow {
                color: ca(INK, 0.6).into(),
                offset: gpui::point(px(0.0), px(8.0)),
                blur_radius: px(20.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .child(self.0.clone())
    }
}

/// A file the workspace can hold: an image that opens (not a 4D DICOM
/// series), a surface or a mesh (Interactions Q1, Q6).
pub(crate) fn puttable(e: &Entry) -> bool {
    use vb_app::files::Class;
    matches!(e.class, Class::Surface | Class::Mesh)
        || e.class.opens() && !(e.class == Class::Series4d && e.dicom.is_some())
}

/// The cell for the open document: a surface or mesh loads as one (a
/// document of meshes alone), an image is the open image itself.
pub(crate) fn open_cell_of(this: &VoxelBase, name: String, path: &std::path::Path) -> Cell {
    if this.viewer.mesh_only {
        Cell::load_mesh(name, path)
    } else {
        Cell::open(name, path.to_path_buf(), this.viewer.image.clone())
    }
}

/// Seconds on the marks' own clock (DeskAdd 01 A).
fn breath_clock() -> f64 {
    static T0: std::sync::OnceLock<super::clock::Instant> = std::sync::OnceLock::new();
    T0.get_or_init(super::clock::Instant::now).elapsed().as_secs_f64()
}

/// A file's name without its folder and extensions (`.nii.gz` too).
pub(crate) fn stem_of(p: &std::path::Path) -> String {
    let n = p
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().to_string());
    for ext in [
        ".nii.gz", ".nii", ".mgz", ".mgh", ".surf.gii", ".func.gii", ".shape.gii", ".gii", ".dcm",
        ".obj", ".stl", ".ply", ".srf", ".vtk", ".img", ".hdr", ".nrrd", ".mnc", ".mha", ".mhd",
    ] {
        if let Some(s) = n.strip_suffix(ext) {
            return s.to_string();
        }
    }
    // FreeSurfer surfaces (`lh.pial`) are named by what follows the dot.
    n
}

/// Two characters for each name on the desk that tell it from the others
/// (P4′ A): drop the parts another item shares and read the first part
/// left (see [`part_token`]); when two items would still read the same,
/// the later one tries its next parts.
pub(crate) fn tokens(desk: &[String]) -> Vec<String> {
    let split = |n: &str| -> Vec<String> {
        n.split(['_', '.'])
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect()
    };
    let mut seen: std::collections::BTreeMap<String, usize> = Default::default();
    for n in desk {
        let mut parts = split(n);
        parts.sort();
        parts.dedup();
        for p in parts {
            *seen.entry(p).or_default() += 1;
        }
    }
    let mut out: Vec<String> = Vec::new();
    for name in desk {
        let all = split(name);
        // Its own parts first, then the shared ones.
        let (own, shared): (Vec<String>, Vec<String>) = all
            .iter()
            .cloned()
            .partition(|p| seen.get(p).copied().unwrap_or(0) < 2);
        let candidates: Vec<String> = own
            .iter()
            .chain(shared.iter())
            .map(|p| part_token(p))
            .collect();
        let pick = candidates
            .iter()
            .find(|t| !out.contains(t))
            .or(candidates.first())
            .cloned()
            .unwrap_or_else(|| "··".into());
        out.push(pick);
    }
    out
}

/// Two characters from one part of a name: `sub-07` → 07; another BIDS
/// entity with a number gives its key's letter and the last digit
/// (`ses-2` → S2, `run-02` → R2); a word its first two letters (`T1w` →
/// T1, `acq-mprage` → MP); a bare number its last two digits.
fn part_token(part: &str) -> String {
    let (key, value) = match part.split_once('-') {
        Some((k, v)) if !v.is_empty() => (Some(k), v),
        _ => (None, part),
    };
    let digits: String = value.chars().filter(char::is_ascii_digit).collect();
    let last2 = |d: &str| {
        let k = d.len().saturating_sub(2);
        format!("{:0>2}", &d[k..])
    };
    let two = |s: &str| s.chars().take(2).collect::<String>().to_uppercase();
    let numeric = !digits.is_empty() && value.chars().all(|c| c.is_ascii_digit());
    match key {
        Some("sub") if !digits.is_empty() => last2(&digits),
        Some(k) if numeric => {
            let letter = k.chars().next().map_or('·', |c| c.to_ascii_uppercase());
            format!("{letter}{}", digits.chars().last().unwrap_or('0'))
        }
        Some(_) => two(value),
        None if numeric => last2(&digits),
        None => two(value),
    }
}

/// The mark (P4′ A): two dot letters on a small field, worn at its edges
/// by dots seeded from the file, so the same file always looks the same.
/// The focus is lit with a little spread and a red dot top right.
///
/// `breath` (seconds) makes the worn dots breathe (DeskAdd 01 A): each
/// between OFF and DIM on its own slow cycle, and a few just outside the
/// wear surface now and then, so the edge itself moves; the letters never
/// do. `arrive` (0 → 1) spreads the dots from the centre, the letters
/// lighting last.
fn mark(
    token: &str,
    seed: u64,
    focus: bool,
    loading: bool,
    breath: Option<f64>,
    arrive: Option<f32>,
) -> ui::Dots {
    use vb_app::dots::{DotField, Ink, rand};
    let mut f = DotField::new(MARK_COLS, MARK_ROWS);
    let lit = if focus { Ink::Paper(1.0) } else { Ink::Paper(0.62) };
    let (cx0, cy0) = ((MARK_COLS - 11) / 2, (MARK_ROWS - 7) / 2);
    let mut letter = [false; MARK_COLS * MARK_ROWS];
    for (k, ch) in token.chars().take(2).enumerate() {
        for (r, bits) in vb_app::dots::glyph(ch).iter().enumerate() {
            for c in 0..5 {
                if bits & (1 << (4 - c)) != 0 {
                    letter[(cy0 + r) * MARK_COLS + cx0 + k * 6 + c] = true;
                }
            }
        }
    }
    let (mx, my) = ((MARK_COLS - 1) as f32 / 2.0, (MARK_ROWS - 1) as f32 / 2.0);
    // How far the arrival has spread (in the same distance as the wear),
    // and whether the letters are lit yet.
    let reach = arrive.map_or(f32::MAX, |p| p * 1.6);
    let letters_on = arrive.is_none_or(|p| p > 0.6);
    for r in 0..MARK_ROWS {
        for c in 0..MARK_COLS {
            let k = r * MARK_COLS + c;
            let d = (((c as f32 - mx) / mx).powi(2) + ((r as f32 - my) / my).powi(2)).sqrt();
            if d > reach {
                f.ink[k] = Ink::Clear;
                continue;
            }
            if letter[k] && !loading && letters_on {
                f.ink[k] = lit;
                continue;
            }
            if letter[k] && arrive.is_some() {
                f.ink[k] = Ink::Faint(0.22);
                continue;
            }
            // Sparser towards the edges: the field has a centre.
            let keep = 0.75 * (1.0 - d / 1.45).max(0.0);
            let roll = rand(seed, k, 0) as f32;
            let base = 0.12 + 0.10 * rand(seed, k, 1) as f32;
            let here = roll < keep;
            let near = !here && roll < keep + 0.15;
            f.ink[k] = match breath {
                None if here => Ink::Faint(base),
                None => Ink::Clear,
                Some(t) if here || near => {
                    let period = 9.0 + 7.0 * rand(seed, k, 2);
                    let phase = rand(seed, k, 3);
                    let w = 0.5 + 0.5 * (std::f64::consts::TAU * (t / period + phase)).cos();
                    let a = if here {
                        base * (0.25 + 0.75 * w as f32)
                    } else {
                        // Just outside the wear: only near the top of its
                        // cycle, and never as bright.
                        base * 0.8 * ((w as f32 - 0.75) / 0.25).max(0.0)
                    };
                    if a > 0.01 { Ink::Faint(a) } else { Ink::Clear }
                }
                Some(_) => Ink::Clear,
            };
        }
    }
    if focus && letters_on {
        f.ink[MARK_COLS - 1] = Ink::Live;
    }
    ui::field(f.shaped(move |_, _, i, form| vb_app::dots::Form {
        spread: if focus && matches!(i, Ink::Paper(_)) { 0.8 } else { 0.0 },
        ..form
    }))
    .dot(3.0)
    .gap(2.0)
}

fn c_(v: u32) -> gpui::Rgba {
    gpui::rgb(v)
}

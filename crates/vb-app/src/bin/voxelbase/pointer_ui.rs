//! The region pointer (board Pointer): what a place is called and where a
//! named region is.
//!
//! - The readout's REGION row (01 A, 05′, 06‴ B): under LABEL, a dashed
//!   square, the first source's name; a click opens one row per source
//!   (02 A), pushing the tabs and page down as one block.
//! - ⌥ held over a slice (01 B, 06′, 06″ A): a name tag by the pointer and
//!   the region's edge on the slices, the crosshair left where it is;
//!   ⌥ twice in 300 ms keeps it on (POINTER × in the view's strip). Where
//!   nothing can name the place the ring shakes once (06′ B) and the
//!   reason shows once per file.
//! - ⌘K (04 A): region names among the commands; ↵ glides the crosshair
//!   to the region's innermost point and washes the region white.
//! - The workspace menu's atlas page (05‴ A): where to look, the
//!   probability threshold, and a verdict per file.
//!
//! Atlases are read only and never the user's segmentation (05′).

use std::sync::Arc;

use super::clock::Instant;
use super::*;
use vb_app::atlas::{self, Answer, Atlas, Check, Hit, Space, Threshold, Verdict};
use vb_app::ease::{GLIDE, LEAVE, SETTLE, SPRING_OUT, STAGGER};

/// A text in both languages (Chinese, English).
type Words = (&'static str, &'static str);

/// The REGION row's height and a source row's.
pub(crate) const REGION_H: f32 = 26.0;
pub(crate) const SOURCE_H: f32 = 23.0;
/// ⌥ twice within this long keeps the pointer on (06″ A).
const DOUBLE_TAP: f64 = 0.3;
/// A tap, not a hold: let go within this long.
const TAP: f64 = 0.25;
/// The tag's widest (07′).
const TAG_W: f32 = 240.0;
/// The dot strip of the threshold (05‴): 21 dots, 0–50 % by 2.5 %.
const STRIP_DOTS: usize = 21;

/// The crosshair on its way to a region (point.go).
#[derive(Clone, Copy)]
pub(crate) struct Go {
    from: [f64; 3],
    to: [f64; 3],
    at: Instant,
    secs: f64,
}

#[derive(Default)]
pub(crate) struct Regions {
    pub settings: atlas::Settings,
    /// Every file found where the settings say to look.
    pub checks: Vec<Check>,
    /// The atlases in use, read into memory, in the settings' order.
    pub atlases: Vec<Arc<Atlas>>,
    pub scanning: bool,
    /// Atlases still being read.
    pub loading: usize,
    /// Bumped on each rescan: late results of an older one are dropped.
    serial: u64,
    /// The open image, its space and why.
    pub image: Option<(PathBuf, Space, String)>,
    // ⌥ ---------------------------------------------------------------
    alt_down: Option<Instant>,
    /// The last short tap's release (for the double tap).
    last_tap: Option<Instant>,
    pub held: bool,
    pub latched: bool,
    close_on_release: bool,
    /// When the pointer opened, and whether it was refused.
    opened: Option<(Instant, bool)>,
    /// The file whose reason was told (once per file).
    told: Option<PathBuf>,
    reason: Option<(Instant, String, String)>,
    hint_told: bool,
    /// The region under the pointer and since when ("atlas:key").
    tag_key: Option<(String, Instant)>,
    /// The name shown last (kept while a region is crossed quickly).
    tag_shown: Option<String>,
    // The readout --------------------------------------------------------
    pub row: rows::Reveal,
    pub list: rows::Reveal,
    // ⌘K -----------------------------------------------------------------
    go: Option<Go>,
    flash: Option<(Arc<Atlas>, u32, Instant)>,
    edge_since: Option<(String, Instant)>,
    // The atlas page --------------------------------------------------------
    pub page: bool,
    page_at: Option<Instant>,
    open_row: Option<PathBuf>,
    // The folder's ATLAS group (05 A, 05′) -------------------------------------
    /// The folder and image the group was looked for under.
    pub folder: Option<(PathBuf, PathBuf)>,
    /// Atlases of this folder: found beside the image, or dropped in.
    pub folder_checks: Vec<Check>,
    /// Atlases being read.
    pub pending: Vec<PathBuf>,
    /// The image's way to MNI (03 A "MNI ≈"), per image.
    pub to_mni: Option<(PathBuf, Option<Arc<atlas::ToMni>>)>,
    /// A row of the group being dragged, and where it would go.
    pub drag: Option<(PathBuf, usize)>,
    /// The group's atlases that are read, in its order (kept, not
    /// recomputed each frame).
    group: Vec<Arc<Atlas>>,
    /// The readout's ? open: spaces to pick from (03 C).
    pub space_pick: bool,
    /// GET pressed: where from, how big, the licence, then yes / no.
    pub get_ask: Option<&'static str>,
    /// Offers being fetched.
    pub getting: Vec<&'static str>,
}

/// What one source says at the crosshair or the pointer.
pub(crate) struct Source {
    pub atlas: Arc<Atlas>,
    pub th: Threshold,
    /// Its answer, or why it cannot answer here (Chinese, English).
    pub answer: Result<Answer, (&'static str, &'static str)>,
    /// Reached through a transform (≈, 03 A).
    pub near: bool,
}

/// A region found by name in ⌘K.
#[derive(Clone)]
pub(crate) struct RegionHit {
    pub atlas: Arc<Atlas>,
    pub key: u32,
    pub name: String,
    /// Innermost points on the left and right (or the one), in the
    /// image's space.
    pub left: Option<[f64; 3]>,
    pub right: Option<[f64; 3]>,
}

pub(crate) fn same_grid(a: &Check, dims: vb_core::Dims, affine: &vb_core::Affine) -> bool {
    a.dims == dims
        && (0..3).all(|r| (0..4).all(|c| (a.affine.0[r][c] - affine.0[r][c]).abs() < 1e-3))
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

impl VoxelBase {
    // --- Sources ------------------------------------------------------------

    /// Read atlases.json and look for atlases (at start).
    pub(crate) fn regions_init(&mut self, cx: &mut Context<Self>) {
        self.regions.settings = atlas::Settings::load();
        self.regions_rescan(cx);
    }

    /// Look at every file where the settings say, off the main thread, then
    /// read the atlases in use one by one.
    pub(crate) fn regions_rescan(&mut self, cx: &mut Context<Self>) {
        let r = &mut self.regions;
        r.serial += 1;
        r.scanning = true;
        let serial = r.serial;
        let settings = r.settings.clone();
        let task = cx.background_executor().spawn(async move {
            let mut files: Vec<PathBuf> = Vec::new();
            for p in &settings.paths {
                for f in atlas::files_under(p) {
                    if !files.contains(&f) {
                        files.push(f);
                    }
                }
            }
            files
                .into_iter()
                .map(|f| {
                    let s = settings.file(&f);
                    atlas::settled(atlas::check(&f), &s)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let checks = task.await;
            let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                if this.regions.serial != serial {
                    return;
                }
                this.regions.scanning = false;
                this.regions_loaded(checks, cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// A scan came back: keep its order, then read what the group needs.
    fn regions_loaded(&mut self, mut checks: Vec<Check>, cx: &mut Context<Self>) {
        let order = self.regions.settings.order.clone();
        let rank = |c: &Check| {
            order
                .iter()
                .position(|o| *o == c.path.to_string_lossy())
                .unwrap_or(usize::MAX)
        };
        checks.sort_by_key(|c| rank(c));
        self.regions.checks = checks;
        self.regions_fill(cx);
    }

    /// The checks the folder's group is made of, in its order (05 A): the
    /// folder's own atlases first (this subject's, R6), then those of the
    /// atlas page, less the ones taken out; dragged order wins.
    pub(crate) fn group_checks(&self) -> Vec<Check> {
        let r = &self.regions;
        let set = self.folder_set();
        let mut out: Vec<Check> = Vec::new();
        for c in r.folder_checks.iter().chain(r.checks.iter()) {
            let used = atlas::used(c, &r.settings.file(&c.path));
            if used && !set.removed.contains(&c.path) && !out.iter().any(|o| o.path == c.path) {
                out.push(c.clone());
            }
        }
        let rank = |c: &Check| {
            set.order
                .iter()
                .position(|p| *p == c.path)
                .unwrap_or(usize::MAX)
        };
        out.sort_by_key(|c| rank(c));
        out
    }

    /// The atlases of the group that are read, in its order.
    pub(crate) fn group(&self) -> Vec<Arc<Atlas>> {
        self.regions.group.clone()
    }

    /// Work the group out again (after a read, a drag, a change).
    pub(crate) fn regroup(&mut self) {
        let group = self
            .group_checks()
            .iter()
            .filter_map(|c| {
                self.regions
                    .atlases
                    .iter()
                    .find(|a| a.check.path == c.path)
                    .cloned()
            })
            .collect();
        self.regions.group = group;
        self.dirty = true;
    }

    /// The open folder's settings (its ATLAS group).
    pub(crate) fn folder_set(&self) -> atlas::FolderSet {
        self.regions
            .folder
            .as_ref()
            .and_then(|(root, _)| {
                self.regions
                    .settings
                    .folders
                    .get(&*root.to_string_lossy())
                    .cloned()
            })
            .unwrap_or_default()
    }

    pub(crate) fn folder_set_mut(&mut self) -> Option<&mut atlas::FolderSet> {
        let root = self
            .regions
            .folder
            .as_ref()?
            .0
            .to_string_lossy()
            .into_owned();
        Some(self.regions.settings.folders.entry(root).or_default())
    }

    /// Read the group's atlases not read yet; forget those no longer in it.
    pub(crate) fn regions_fill(&mut self, cx: &mut Context<Self>) {
        let wanted = self.group_checks();
        self.regions.atlases.retain(|a| {
            wanted.iter().any(|c| {
                c.path == a.check.path && c.names == a.check.names && c.space == a.check.space
            })
        });
        for c in wanted {
            if self.regions.atlases.iter().any(|a| a.check.path == c.path)
                || self.regions.pending.contains(&c.path)
            {
                continue;
            }
            self.regions.pending.push(c.path.clone());
            self.regions.loading = self.regions.pending.len();
            let path = c.path.clone();
            let task = cx
                .background_executor()
                .spawn(async move { Atlas::load(&c) });
            cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
                let loaded = task.await;
                let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                    let r = &mut this.regions;
                    r.pending.retain(|p| *p != path);
                    r.loading = r.pending.len();
                    if let Ok(a) = loaded
                        && !r.atlases.iter().any(|x| x.check.path == a.check.path)
                    {
                        r.atlases.push(Arc::new(a));
                    }
                    this.regroup();
                    cx.notify();
                });
            })
            .detach();
        }
        self.regions.loading = self.regions.pending.len();
        self.regroup();
        cx.notify();
    }

    /// Save the settings, then look again.
    pub(crate) fn regions_settings_changed(&mut self, rescan: bool, cx: &mut Context<Self>) {
        if let Err(e) = self.regions.settings.save() {
            let prefix = self.tr("无法保存图谱设置", "Could not save the atlas settings");
            self.show_toast(format!("{prefix}: {e}"), false, cx);
        }
        if rescan {
            self.regions_rescan(cx);
        } else {
            self.viewer.region_edge = None;
            self.dirty = true;
            cx.notify();
        }
    }

    /// The open image's space (03 A), read once per file.
    pub(crate) fn image_space(&mut self) -> (Space, String) {
        let Some(path) = self.image_path.clone() else {
            return (Space::Unknown, String::new());
        };
        if let Some((p, s, why)) = &self.regions.image
            && *p == path
        {
            return (*s, why.clone());
        }
        // The person's own choice of space (the picker, `space`) wins over
        // what the file says, as for atlases.
        let c = atlas::settled(atlas::check(&path), &self.regions.settings.file(&path));
        self.regions.image = Some((path, c.space, c.space_from.clone()));
        (c.space, c.space_from)
    }

    pub(crate) fn image_space_cached(&self) -> Space {
        match (&self.regions.image, &self.image_path) {
            (Some((p, s, _)), Some(q)) if p == q => *s,
            _ => Space::Unknown,
        }
    }

    /// Any atlas in use (or on its way): the REGION row has a place.
    pub(crate) fn regions_present(&self) -> bool {
        !self.viewer.mesh_only
            && self.image_path.is_some()
            && (!self.group().is_empty() || self.regions.loading > 0)
    }

    /// How atlas `a` is reached from the open image (03 A), or why not.
    pub(crate) fn reach_for(&self, a: &Check) -> Result<atlas::Reach, Words> {
        let space = self.image_space_cached();
        if same_grid(a, self.viewer.image.dims(), &self.viewer.image.affine()) {
            return Ok(atlas::Reach::same(a.space));
        }
        if !a.space.standard() {
            return Err(("和这张影像不在一个网格上", "Not on this image's grid")); // i18n: pair
        }
        match space {
            Space::Mni | Space::Talairach => Ok(atlas::Reach {
                from: space,
                to: a.space,
                via: None,
            }),
            Space::Native | Space::Unknown if self.to_mni_cached().is_some() => Ok(atlas::Reach {
                from: Space::Native,
                to: a.space,
                via: self.to_mni_cached(),
            }),
            Space::Native => match self.to_mni_cached() {
                Some(x) => Ok(atlas::Reach {
                    from: Space::Native,
                    to: a.space,
                    via: Some(x),
                }),
                None => Err(("没有到 MNI 的变换", "No transform to MNI")), // i18n: pair
            },
            Space::Unknown => Err(("空间未知", "Space unknown")), // i18n: pair
        }
    }

    /// What every source says at world point `w` of the image.
    pub(crate) fn sources_at(&self, w: [f64; 3]) -> Vec<Source> {
        let settings = &self.regions.settings;
        self.group()
            .into_iter()
            .map(|a| {
                let th = settings.threshold(&a.check.path);
                let reach = self.reach_for(&a.check);
                let near = reach.as_ref().is_ok_and(|r| r.near());
                let answer = reach.map(|r| match r.there(w) {
                    Some(q) => a.answer(q, th),
                    None => Answer::Outside,
                });
                Source {
                    atlas: a,
                    th,
                    answer,
                    near,
                }
            })
            .collect()
    }

    /// The name and the small words of a hit: (core, side, gloss).
    fn hit_words(&self, h: &Hit) -> (String, Option<char>, Option<&'static str>) {
        let r = vb_app::names::region(&h.name);
        let gloss = (!vb_app::i18n::english())
            .then(|| vb_app::names::gloss(&h.name))
            .flatten();
        (r.core, r.side.or(h.side), gloss)
    }

    /// Why the pointer cannot open here (06′ "全不能"), or None.
    fn refusal(&self, sources: &[Source]) -> Option<(Words, Words)> {
        if sources.iter().any(|s| s.answer.is_ok()) {
            return None;
        }
        if self.group().is_empty() {
            return Some((
                ("说不出这是哪 · 没有图谱", "Cannot say where this is · no atlas"),
                ("工作区菜单 · 图谱 里加一个", "Add one in the workspace menu · Atlases"),
            ));
        }
        Some(match self.image_space_cached() {
            Space::Native => (
                ("说不出这是哪 · 没有到 MNI 的变换", "Cannot say where this is · no transform to MNI"), // i18n: pair
                ("只有和这张影像同网格的图谱能说名字", "Only atlases on this image's grid can name it"), // i18n: pair
            ),
            _ => (
                ("说不出这是哪 · 空间未知", "Cannot say where this is · space unknown"), // i18n: pair
                ("文件名和头信息都没说是哪个空间", "Neither its name nor its header says its space"), // i18n: pair
            ),
        })
    }

    // --- Every frame -----------------------------------------------------------

    /// The pointer's state each frame: the image's space, the REGION row,
    /// a glide under way, the region edge on the slices. Returns whether
    /// it animates.
    pub(crate) fn regions_tick(&mut self, window: &mut Window) -> bool {
        let _ = self.image_space();
        let reduced = self.motion.reduced;
        let present = self.regions_present();
        self.regions.row.set(present);
        if !present {
            self.regions.list.set(false);
        }
        self.atlas_lines_tick();
        let mut moving = self.regions.row.moving() || self.regions.list.moving();
        // The crosshair gliding to a region (point.go).
        if let Some(g) = self.regions.go {
            let t = g.at.elapsed().as_secs_f64() / g.secs;
            let k = if reduced { 1.0 } else { GLIDE.at(t) };
            self.viewer.cursor = [0, 1, 2].map(|a| g.from[a] + (g.to[a] - g.from[a]) * k);
            if self.viewer.zoom > 1.01 {
                self.viewer.pan = self.viewer.cursor;
            }
            self.dirty = true;
            if t >= 1.0 || reduced {
                self.regions.go = None;
            } else {
                moving = true;
            }
        }
        // The edge: the region under the pointer while it is open, else
        // the one ⌘K went to, for a while.
        let edge = self.wanted_edge(window);
        let changed = match (&edge, &self.viewer.region_edge) {
            (Some(a), Some(b)) => !a.same(b),
            (None, None) => false,
            _ => true,
        };
        if changed {
            self.viewer.region_edge = edge;
            self.dirty = true;
        }
        if self.regions.flash.is_some() || self.pointer_shown() {
            moving |= self
                .regions
                .edge_since
                .as_ref()
                .is_some_and(|(_, t)| t.elapsed().as_secs_f64() < SETTLE.secs());
            moving |= self.regions.flash.is_some();
        }
        if let Some((t, refused)) = self.regions.opened
            && t.elapsed().as_secs_f64() < if refused { 0.5 } else { 0.3 }
        {
            moving = true;
        }
        if self.regions.reason.as_ref().is_some_and(|(t, _, _)| t.elapsed().as_secs_f64() < 2.0) {
            moving = true;
        }
        if self.regions.page_at.is_some_and(|t| t.elapsed().as_secs_f64() < 0.3) {
            moving = true;
        }
        if self.regions.loading > 0 && self.pointer_shown() {
            moving = true;
        }
        moving && !reduced
    }

    /// The world point under the mouse, when it is over a slice or over
    /// a surface in 3D (there the surface point, board I3DConflicts 7).
    fn pointer_world(&self, window: &Window) -> Option<[f64; 3]> {
        let s = window.scale_factor() as f64;
        let (x, y) = (self.pointer.0 * s, self.pointer.1 * s);
        let layout = self.layout();
        if let Some(w) = self.viewer.world_under_3d(&layout, x, y) {
            return Some(w);
        }
        layout.pane_at(x, y)?;
        self.viewer.world_under(&layout, x, y)
    }

    /// The edge of region `key` of `a`, reached from the open image.
    fn edge_of(&self, a: &Arc<Atlas>, key: u32, th: Threshold, dashed: bool) -> atlas::Edge {
        let reach = self
            .reach_for(&a.check)
            .unwrap_or_else(|_| atlas::Reach::same(a.check.space));
        atlas::Edge {
            atlas: a.clone(),
            key,
            reach,
            th,
            alpha: 0.9,
            dashed,
            fill: 0.0,
        }
    }

    fn wanted_edge(&mut self, window: &Window) -> Option<atlas::Edge> {
        let reduced = self.motion.reduced;
        if self.pointer_shown()
            && let Some(w) = self.pointer_world(window)
        {
            let sources = self.sources_at(w);
            let found = sources.iter().find_map(|s| match &s.answer {
                Ok(Answer::Here(h)) => Some((s, h[0].key, false)),
                _ => None,
            });
            let found = found.or_else(|| {
                sources.iter().find_map(|s| match &s.answer {
                    Ok(Answer::Near(h, _)) => Some((s, h.key, true)),
                    _ => None,
                })
            });
            let Some((s, key, dashed)) = found else {
                self.regions.edge_since = None;
                return None;
            };
            let id = format!("{}:{key}", s.atlas.check.path.display());
            if self.regions.edge_since.as_ref().is_none_or(|(k, _)| *k != id) {
                self.regions.edge_since = Some((id, Instant::now()));
            }
            let mut e = self.edge_of(&s.atlas, key, s.th, dashed);
            let t = self
                .regions
                .edge_since
                .as_ref()
                .map_or(1.0, |(_, t)| t.elapsed().as_secs_f64());
            e.alpha = if reduced || dashed {
                0.9
            } else {
                0.9 * SETTLE.at(t / SETTLE.secs()) as f32
            };
            // Quantised so the slices redraw a few times, not every frame.
            e.alpha = (e.alpha * 8.0).round() / 8.0;
            return Some(e);
        }
        let (a, key, at) = self.regions.flash.clone()?;
        let t = at.elapsed().as_secs_f64();
        let go = self.regions.go.map_or(0.0, |g| g.secs);
        let t = t - go;
        if t > 2.6 {
            self.regions.flash = None;
            return None;
        }
        let th = self.regions.settings.threshold(&a.check.path);
        let mut e = self.edge_of(&a, key, th, false);
        if t < 0.0 {
            e.alpha = 0.0;
            return Some(e);
        }
        // A 0.10 white wash for 0.6 s, the edge until 2 s, then gone.
        e.fill = if t < 0.6 { 0.10 * (1.0 - LEAVE.at(t / 0.6)) as f32 } else { 0.0 };
        e.fill = (e.fill * 40.0).round() / 40.0;
        e.alpha = if t < 2.0 { 0.9 } else { 0.9 * (1.0 - ((t - 2.0) / 0.6) as f32).max(0.0) };
        e.alpha = (e.alpha * 8.0).round() / 8.0;
        Some(e)
    }

    // --- ⌥ -----------------------------------------------------------------

    pub(crate) fn pointer_shown(&self) -> bool {
        (self.regions.held || self.regions.latched)
            && !self.regions.opened.is_some_and(|(_, refused)| refused)
    }

    /// ⌥ alone went down or up (06″ A).
    pub(crate) fn alt_changed(&mut self, m: &gpui::Modifiers, window: &Window, cx: &mut Context<Self>) {
        let alone = !m.shift && !m.control && !m.platform && !m.function;
        let r = &mut self.regions;
        if m.alt && alone {
            if r.alt_down.is_some() {
                return;
            }
            let now = Instant::now();
            r.alt_down = Some(now);
            if r.latched {
                // One press closes it, on release (a hold keeps it).
                r.close_on_release = true;
                return;
            }
            let double = r
                .last_tap
                .is_some_and(|t| now.duration_since(t).as_secs_f64() < DOUBLE_TAP);
            r.held = true;
            self.pointer_open(double, window, cx);
        } else if !m.alt {
            let Some(down) = r.alt_down.take() else { return };
            let short = down.elapsed().as_secs_f64() < TAP;
            if r.close_on_release {
                r.close_on_release = false;
                if short {
                    r.latched = false;
                }
            }
            r.held = false;
            r.last_tap = short.then(Instant::now);
            if !r.latched {
                r.opened = None;
            }
            self.dirty = true;
            cx.notify();
        }
    }

    /// ⌥ pressed: the ring opens and closes onto a name, or shakes (06′).
    fn pointer_open(&mut self, latch: bool, window: &Window, cx: &mut Context<Self>) {
        if self.start || self.viewer.mesh_only {
            self.regions.held = false;
            return;
        }
        let w = self.pointer_world(window).unwrap_or(self.viewer.cursor);
        let sources = self.sources_at(w);
        let refused = self.refusal(&sources).filter(|_| self.regions.loading == 0);
        self.regions.opened = Some((Instant::now(), refused.is_some()));
        if let Some(((zh, en), (how_zh, how_en))) = refused {
            // The reason only once per file.
            if self.regions.told != self.image_path {
                self.regions.told = self.image_path.clone();
                self.regions.reason = Some((
                    Instant::now(),
                    self.tr(zh, en).to_string(),
                    self.tr(how_zh, how_en).to_string(),
                ));
            }
        } else if latch {
            self.regions.latched = true;
        }
        self.dirty = true;
        cx.notify();
    }

    /// Esc closes a latched pointer first (06″ A).
    pub(crate) fn pointer_escape(&mut self) -> bool {
        if self.regions.latched {
            self.regions.latched = false;
            self.regions.opened = None;
            self.dirty = true;
            return true;
        }
        false
    }

    /// The palette's / quick ring's 脑区指针 开 / 关.
    pub(crate) fn pointer_toggle(&mut self, window: Option<&Window>, cx: &mut Context<Self>) {
        if self.regions.latched {
            self.regions.latched = false;
            self.regions.opened = None;
        } else if let Some(window) = window {
            self.pointer_open(true, window, cx);
        } else {
            self.regions.latched = true;
            self.regions.opened = Some((Instant::now(), false));
        }
        self.dirty = true;
        cx.notify();
    }

    /// POINTER × in the active view's strip while latched.
    pub(crate) fn pointer_chip(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.regions.latched {
            return None;
        }
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(ui::mono("POINTER", 9.0).text_color(c(TEXT_2)))
                .child(
                    ui::hit("pointer-close")
                        .px(px(3.0))
                        .rounded(px(2.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(line(0.1)))
                        .child(ui::mono("×", 10.0).text_color(c(TEXT_3)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.pointer_escape();
                            cx.notify();
                        })),
                ),
        )
    }

    /// The ring, the name tag and the reason card by the pointer.
    pub(crate) fn pointer_overlay(&mut self, window: &Window) -> Option<AnyElement> {
        let held = self.regions.held || self.regions.latched;
        let reason = self
            .regions
            .reason
            .as_ref()
            .filter(|(t, _, _)| t.elapsed().as_secs_f64() < 1.84)
            .cloned();
        if !held && reason.is_none() {
            self.regions.tag_key = None;
            return None;
        }
        let reduced = self.motion.reduced;
        let (mx, my) = (self.pointer.0 as f32, self.pointer.1 as f32);
        let mut out = div().absolute().inset_0();
        let (since, refused) = self.regions.opened.unwrap_or((Instant::now(), false));
        let t = since.elapsed().as_secs_f64();
        let over = self.pointer_world(window);
        // The ring (point.ring / point.shake).
        if held && !reduced {
            let (r, alpha, dx) = if refused {
                if t < 0.08 {
                    (16.0 * SPRING_OUT.at(t / 0.08) as f32, 1.0, 0.0)
                } else if t < 0.23 {
                    let k = ((t - 0.08) / 0.15 * 3.0) as f32;
                    let pts = [0.0, -3.0, 3.0, -2.0, 0.0];
                    let i = (k.floor() as usize).min(3);
                    let f = k - i as f32;
                    // −3 / +3 / −2 / 0, linear between.
                    let x = pts[i + 1] + (pts[(i + 2).min(4)] - pts[i + 1]) * f;
                    (16.0, 1.0, if i == 0 { -3.0 * k } else { x })
                } else if t < 0.33 {
                    let k = ((t - 0.23) / 0.1) as f32;
                    (16.0 - 8.0 * k, 1.0 - k, 0.0)
                } else {
                    (0.0, 0.0, 0.0)
                }
            } else if self.regions.loading > 0 && self.group().is_empty() {
                // Still reading: the ring stays open and turns (06′ "还在读").
                (16.0, 0.7, 0.0)
            } else if t < 0.08 {
                (16.0 * SPRING_OUT.at(t / 0.08) as f32, 1.0, 0.0)
            } else if t < 0.18 {
                let k = SETTLE.at((t - 0.08) / 0.1) as f32;
                (16.0 * (1.0 - k), 1.0 - k, 0.0)
            } else {
                (0.0, 0.0, 0.0)
            };
            if alpha > 0.01 {
                let spin = if self.regions.loading > 0 { ui::clock() as f32 * 2.0 } else { 0.0 };
                for i in 0..12 {
                    let a = i as f32 / 12.0 * std::f32::consts::TAU + spin;
                    out = out.child(
                        div()
                            .absolute()
                            .left(px(mx + dx + r * a.cos() - 1.5))
                            .top(px(my + r * a.sin() - 1.5))
                            .size(px(3.0))
                            .rounded_full()
                            .bg(ca(TEXT, alpha)),
                    );
                }
            }
            // Refused: a hollow grey ring stays with the pointer (point.idle).
            if refused && t >= 0.3 && over.is_some() {
                out = out.child(
                    div()
                        .absolute()
                        .left(px(mx - 8.0))
                        .top(px(my - 8.0))
                        .size(px(16.0))
                        .rounded_full()
                        .border_1()
                        .border_color(line(0.4)),
                );
            }
        } else if held && refused && over.is_some() {
            out = out.child(
                div()
                    .absolute()
                    .left(px(mx - 8.0))
                    .top(px(my - 8.0))
                    .size(px(16.0))
                    .rounded_full()
                    .border_1()
                    .border_color(line(0.4)),
            );
        }
        // The reason card, once per file.
        if let Some((at, what, how)) = reason {
            let t = at.elapsed().as_secs_f64();
            let o = if reduced {
                1.0
            } else if t < 0.08 {
                0.0
            } else if t < 0.2 {
                SETTLE.at((t - 0.08) / 0.12) as f32
            } else if t < 1.72 {
                1.0
            } else {
                1.0 - LEAVE.at((t - 1.72) / 0.12) as f32
            };
            out = out.child(
                div()
                    .absolute()
                    .left(px(mx + 18.0))
                    .top(px(my + 14.0))
                    .max_w(px(TAG_W))
                    .opacity(o)
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(5.0))
                    .bg(ca(ui::PANEL, 0.94))
                    .border_1()
                    .border_color(line(0.12))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(ui::prose(what).text_size(px(11.0)).text_color(c(TEXT_2)))
                    .child(ui::prose(how).text_size(px(10.0)).text_color(c(TEXT_4))),
            );
        }
        // The name tag (point.tag, point.swap).
        if held && !refused && let Some(w) = over {
            let sources = self.sources_at(w);
            let first = sources.iter().find_map(|s| match &s.answer {
                Ok(Answer::Here(h)) => Some((s, h[0].clone(), None)),
                _ => None,
            });
            let first = first.or_else(|| {
                sources.iter().find_map(|s| match &s.answer {
                    Ok(Answer::Near(h, d)) => Some((s, h.clone(), Some(*d))),
                    _ => None,
                })
            });
            let id = first
                .as_ref()
                .map(|(s, h, _)| format!("{}:{}", s.atlas.check.path.display(), h.key))
                .unwrap_or_default();
            if self.regions.tag_key.as_ref().is_none_or(|(k, _)| *k != id) {
                self.regions.tag_key = Some((id.clone(), Instant::now()));
            }
            let stable = self
                .regions
                .tag_key
                .as_ref()
                .map_or(0.0, |(_, t)| t.elapsed().as_secs_f64());
            let open_t = (t - if reduced { 0.0 } else { 0.08 }).max(0.0);
            // A region crossed in under 60 ms shows no new name.
            let fresh = stable >= 0.06 || self.regions.tag_shown.is_none() || reduced;
            let (name, small) = match &first {
                Some((s, h, near)) => {
                    let (core, side, gloss) = self.hit_words(h);
                    let mut small = Vec::new();
                    if let Some(sd) = side {
                        small.push(sd.to_string());
                    }
                    small.push(s.atlas.check.short.clone());
                    if let Some(p) = h.p {
                        small.push(format!("{:.0}%", p * 100.0));
                    }
                    if let Some(g) = gloss {
                        small.push(g.to_string());
                    }
                    let name = match near {
                        Some(d) => format!("→ {core} · {d:.0} mm"),
                        None => core,
                    };
                    (name, small.join(" · "))
                }
                None => ("—".to_string(), self.tr("不在任何区里", "In no region").to_string()),
            };
            let name = if fresh {
                self.regions.tag_shown = Some(name.clone());
                name
            } else {
                self.regions.tag_shown.clone().unwrap_or(name)
            };
            let o = if reduced { 1.0 } else { SETTLE.at(open_t / 0.12) as f32 };
            let swap = if reduced || stable < 0.06 {
                1.0
            } else {
                SETTLE.at((stable - 0.06) / 0.12) as f32
            };
            // Flip to the other side of the pointer near a view's right
            // or bottom edge (point.tag): never cut by the view.
            let s = window.scale_factor();
            let layout = self.layout();
            let pane = layout
                .pane_at((mx * s) as f64, (my * s) as f64)
                .map(|(_, r)| r);
            let (right, bottom) = pane.map_or((f32::MAX, f32::MAX), |r| {
                ((r.x + r.w) as f32 / s, (r.y + r.h) as f32 / s)
            });
            let flip_x = mx + 18.0 + TAG_W > right;
            let flip_y = my + 14.0 + 48.0 > bottom;
            let near = first.as_ref().is_some_and(|f| f.2.is_some());
            let mut tag = div()
                .absolute()
                .when(!flip_x, |d| d.left(px(mx + 14.0 + 4.0 * o)))
                .when(flip_x, |d| d.right(px(f32::from(window.viewport_size().width) - mx + 14.0 + 4.0 * o)))
                .when(!flip_y, |d| d.top(px(my + 12.0)))
                .when(flip_y, |d| d.bottom(px(f32::from(window.viewport_size().height) - my + 12.0)))
                .max_w(px(TAG_W))
                .opacity(o)
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(5.0))
                .bg(ca(ui::PANEL, 0.94))
                .border_1()
                .border_color(line(0.12))
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(
                    div()
                        .relative()
                        .top(px(4.0 * (1.0 - swap)))
                        .opacity(swap)
                        .max_h(px(32.0))
                        .overflow_hidden()
                        .text_size(px(12.0))
                        .text_color(c(if near { TEXT_3 } else { TEXT }))
                        .child(ui::breakable(&name)),
                )
                .child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(ui::mono(small, 9.0).text_color(c(TEXT_4))),
                );
            // The hint, once: hold ⌥ over a second.
            if !self.regions.latched && !self.regions.hint_told && t > 1.0 {
                tag = tag.child(
                    ui::prose(self.tr("连按两下 ⌥ 常开", "Press ⌥ twice to keep it on"))
                        .text_size(px(10.0))
                        .text_color(c(TEXT_4)),
                );
            }
            if self.regions.held && t > 2.5 {
                self.regions.hint_told = true;
            }
            out = out.child(tag);
        }
        Some(out.into_any_element())
    }

    // --- The readout ---------------------------------------------------------

    /// The REGION row and its sources list (01 A, 02 A, 06‴ B), for the
    /// cursor card.
    pub(crate) fn region_rows(&self, w: [f64; 3], cx: &mut Context<Self>) -> Option<Div> {
        let reduced = self.motion.reduced;
        let row_k = self.regions.row.value(reduced).max(0.0);
        if row_k <= 0.001 {
            return None;
        }
        let sources = self.sources_at(w);
        let open = self.regions.list.is_open();
        let list_k = self.regions.list.value(reduced).max(0.0);
        let words_o = if reduced {
            1.0
        } else if self.regions.row.is_open() {
            SETTLE.after(self.regions.row.elapsed(), 0.09) as f32
        } else {
            (row_k * 2.0 - 1.0).clamp(0.0, 1.0)
        };
        // The first source with a name, and how many others answer.
        let first = sources.iter().find_map(|s| match &s.answer {
            Ok(Answer::Here(h)) => Some((s, h[0].clone(), None)),
            _ => None,
        });
        let first = first.or_else(|| {
            sources.iter().find_map(|s| match &s.answer {
                Ok(Answer::Near(h, d)) => Some((s, h.clone(), Some(*d))),
                _ => None,
            })
        });
        let more = sources.len().saturating_sub(1);
        let ground = c(INK);
        let body: AnyElement = match &first {
            Some((s, h, near)) => {
                let (core, side, gloss) = self.hit_words(h);
                let shown = match near {
                    Some(d) => format!("→ {core} · {d:.0} mm"),
                    None => core,
                };
                let full = format!("{} ({})", h.name, s.atlas.check.short);
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .min_w_0()
                    .flex_1()
                    .child(
                        ui::long_name("region-name", shown, full, 12.0, ground)
                            .text_color(c(if near.is_some() { TEXT_3 } else { TEXT })),
                    )
                    .children(gloss.map(|g| {
                        div()
                            .flex_none()
                            .text_size(px(11.0))
                            .text_color(c(TEXT_4))
                            .child(g)
                    }))
                    .children(side.map(|sd| ui::mono(sd.to_string(), 9.0).flex_none().text_color(c(TEXT_3))))
                    .into_any_element()
            }
            None => {
                let why = sources
                    .iter()
                    .find_map(|s| s.answer.as_ref().err().copied());
                let text = match (self.regions.loading > 0 && self.group().is_empty(), why) {
                    (true, _) => self.tr("还在读图谱", "Reading atlases").to_string(),
                    (_, Some((zh, en))) => self.tr(zh, en).to_string(),
                    _ => "—".to_string(),
                };
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.0))
                    .text_color(c(TEXT_3))
                    .child(text)
                    .into_any_element()
            }
        };
        let key = if open { "REGION ▴" } else { "REGION" };
        let row = ui::hit("readout-region")
            .h(px(REGION_H * row_k.min(1.0)))
            .pr(px(4.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .opacity(words_o)
            .cursor_pointer()
            .rounded(px(3.0))
            .hover(|s| s.bg(line(0.04)))
            .child(
                div()
                    .w(px(44.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(div().size(px(7.0)).flex_none().border_1().border_dashed().border_color(line(0.5)))
                    .child(ui::mono(key, 8.0).text_color(c(TEXT_4))),
            )
            .child(body)
            .when(more > 0, |d| {
                d.child(ui::mono(format!("+{more}"), 9.0).flex_none().text_color(c(TEXT_4)))
            })
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                let open = !this.regions.list.is_open();
                this.regions.list.set(open);
                cx.notify();
            }));
        let mut out = div().flex().flex_col().child(row);
        if list_k > 0.001 {
            let lines = self.source_lines(&sources);
            let full = lines.len() as f32 * SOURCE_H;
            let opening = self.regions.list.is_open();
            let t = self.regions.list.elapsed();
            let mut list = div()
                .h(px(full * list_k))
                .overflow_hidden()
                .flex()
                .flex_col();
            for (i, line_el) in lines.into_iter().enumerate() {
                let a = if reduced {
                    if opening { 1.0 } else { 0.0 }
                } else if opening {
                    SETTLE.after(t, SPRING_OUT.secs() * 0.3 + STAGGER * i as f64) as f32
                } else {
                    (list_k * 2.0 - 1.0).clamp(0.0, 1.0)
                };
                list = list.child(
                    div()
                        .relative()
                        .top(px(6.0 * (1.0 - a)))
                        .opacity(a)
                        .child(line_el),
                );
            }
            out = out.child(list);
        }
        Some(out)
    }

    /// One line per source and per further candidate (02 A, 02′, R3).
    fn source_lines(&self, sources: &[Source]) -> Vec<Div> {
        let mut out = Vec::new();
        let ground = c(INK);
        let line_of = |src: Option<String>, name: AnyElement, right: Option<String>, dim: bool| {
            div()
                .h(px(SOURCE_H))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(64.0))
                        .flex_none()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(ui::mono(src.unwrap_or_default(), 8.0).text_color(c(TEXT_4))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .text_color(c(if dim { TEXT_3 } else { TEXT_2 }))
                        .child(name),
                )
                .child(
                    div()
                        .w(px(30.0))
                        .flex_none()
                        .flex()
                        .justify_end()
                        .child(ui::mono(right.unwrap_or_default(), 9.0).text_color(c(TEXT_3))),
                )
        };
        for (n, s) in sources.iter().enumerate() {
            // Through a transform the source says so (03 A, MNI ≈).
            let short = if s.near {
                format!("{} ≈", s.atlas.check.short)
            } else {
                s.atlas.check.short.clone()
            };
            let id = |k: usize| format!("region-src-{n}-{k}");
            match &s.answer {
                Ok(Answer::Here(hits)) => {
                    for (k, h) in hits.iter().enumerate() {
                        let (core, side, _) = self.hit_words(h);
                        let shown = match side {
                            Some(sd) => format!("{core} {sd}"),
                            None => core,
                        };
                        let name = ui::long_name(id(k), shown, h.name.clone(), 11.0, ground)
                            .into_any_element();
                        let p = h.p.map(|p| format!("{:.0}%", p * 100.0));
                        out.push(line_of((k == 0).then(|| short.clone()), name, p, k > 0));
                    }
                }
                Ok(Answer::Near(h, d)) => {
                    let (core, _, _) = self.hit_words(h);
                    let name = ui::long_name(id(0), format!("→ {core} · {d:.0} mm"), h.name.clone(), 11.0, ground)
                        .into_any_element();
                    out.push(line_of(Some(short), name, None, true));
                }
                Ok(Answer::Below) => {
                    let pct = format!("{:.0} %", s.th.min * 100.0);
                    let t = if vb_app::i18n::english() {
                        format!("— under {pct}")
                    } else {
                        format!("— 低于 {pct}")
                    };
                    out.push(line_of(Some(short), div().text_size(px(11.0)).child(t).into_any_element(), None, true));
                }
                Ok(Answer::Outside) => {
                    let t = self.tr("— 图谱外", "— outside the atlas");
                    out.push(line_of(Some(short), div().text_size(px(11.0)).child(t).into_any_element(), None, true));
                }
                Err((zh, en)) => {
                    let t = self.tr(zh, en);
                    out.push(line_of(Some(short), div().text_size(px(11.0)).child(t).into_any_element(), None, true));
                }
            }
        }
        out
    }

    // --- ⌘K ------------------------------------------------------------------

    /// Regions whose name, short name or gloss holds `query` (04 A, 07′).
    pub(crate) fn region_hits(&self, query: &str) -> Vec<RegionHit> {
        let q = query.trim().to_lowercase();
        if q.chars().count() < 2 {
            return Vec::new();
        }
        let mut found: Vec<(u32, RegionHit)> = Vec::new();
        for a in self.group() {
            if self.reach_for(&a.check).is_err() {
                continue;
            }
            for (key, name) in a.regions() {
                let low = name.to_lowercase();
                let core = vb_app::names::region(&name).core.to_lowercase();
                let gloss = vb_app::names::gloss(&name).unwrap_or("");
                let score = if core.starts_with(&q) {
                    0
                } else if low.contains(&q) || core.contains(&q) || (!gloss.is_empty() && gloss.contains(&q)) {
                    1
                } else {
                    continue;
                };
                found.push((
                    score,
                    RegionHit {
                        atlas: a.clone(),
                        key,
                        name,
                        left: None,
                        right: None,
                    },
                ));
            }
        }
        found.sort_by_key(|(s, h)| (*s, h.name.len()));
        found
            .into_iter()
            .take(5)
            .map(|(_, mut h)| {
                let Ok(reach) = self.reach_for(&h.atlas.check) else {
                    return h;
                };
                let to_image = |p: [f64; 3]| reach.back(p);
                if h.atlas.sides() {
                    h.left = h.atlas.innermost(h.key, -1).and_then(to_image);
                    h.right = h.atlas.innermost(h.key, 1).and_then(to_image);
                } else {
                    // The side by the atlas's own x (an image may be turned).
                    match h.atlas.innermost(h.key, 0) {
                        Some(p) if p[0] < 0.0 => h.left = to_image(p),
                        p => h.right = p.and_then(to_image),
                    }
                }
                h
            })
            .filter(|h| h.left.is_some() || h.right.is_some())
            .collect()
    }

    /// "L 14 mm · R 61 mm" from the crosshair.
    pub(crate) fn region_distances(&self, h: &RegionHit) -> String {
        let w = self.viewer.cursor;
        let mut parts = Vec::new();
        if let Some(p) = h.left {
            parts.push(format!("L {:.0} mm", dist(w, p)));
        }
        if let Some(p) = h.right {
            parts.push(format!("R {:.0} mm", dist(w, p)));
        }
        parts.join(" · ")
    }

    /// ↵ on a region: the nearer side (⇧ the other); the crosshair glides
    /// there and the region washes white (point.go).
    pub(crate) fn go_to_region(&mut self, h: &RegionHit, other: bool, cx: &mut Context<Self>) {
        let w = self.viewer.cursor;
        let mut sides: Vec<[f64; 3]> = [h.left, h.right].into_iter().flatten().collect();
        sides.sort_by(|a, b| dist(w, *a).total_cmp(&dist(w, *b)));
        let to = if other && sides.len() > 1 { sides[1] } else { sides[0] };
        let d = dist(w, to);
        let secs = (0.2 + d / 150.0 * 0.22).clamp(0.2, 0.42);
        self.regions.go = Some(Go {
            from: w,
            to: self.viewer.clamp_to_volume(to),
            at: Instant::now(),
            secs,
        });
        self.regions.flash = Some((h.atlas.clone(), h.key, Instant::now()));
        self.changed(cx);
    }

    // --- The atlas page (05‴ A) --------------------------------------------------

    /// "5 个 · 1 待定" for the menu row.
    pub(crate) fn atlas_count(&self) -> String {
        let used = self
            .regions
            .checks
            .iter()
            .filter(|c| atlas::used(c, &self.regions.settings.file(&c.path)))
            .count();
        let pending = self
            .regions
            .checks
            .iter()
            .filter(|c| matches!(c.verdict, Verdict::NoNames | Verdict::SpaceUnknown))
            .count();
        let en = vb_app::i18n::english();
        match (pending, en) {
            (0, false) => format!("{used} 个"),
            (0, true) => format!("{used}"),
            (p, false) => format!("{used} 个 · {p} 待定"),
            (p, true) => format!("{used} · {p} to check"),
        }
    }

    pub(crate) fn atlas_page_open(&mut self, open: bool) {
        self.regions.page = open;
        self.regions.page_at = Some(Instant::now());
    }

    /// How far the menu has turned to the atlas page (0 menu, 1 page).
    pub(crate) fn atlas_page_k(&self) -> f32 {
        let target = if self.regions.page { 1.0 } else { 0.0 };
        if self.motion.reduced {
            return target;
        }
        let t = self
            .regions
            .page_at
            .map_or(1.0, |t| t.elapsed().as_secs_f64() / vb_app::motion::ATLAS_PAGE.secs());
        let k = GLIDE.at(t) as f32;
        if self.regions.page { k } else { 1.0 - k }
    }

    fn pick_atlas_paths(&mut self, dirs: bool, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: !dirs,
            directories: dirs,
            multiple: true,
            prompt: Some(self.tr("加到图谱", "Add to atlases").into()),
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                for p in paths {
                    if !this.regions.settings.paths.contains(&p) {
                        this.regions.settings.paths.push(p);
                    }
                }
                this.regions_settings_changed(true, cx);
            });
        })
        .detach();
    }

    fn pick_name_table(&mut self, file: PathBuf, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(self.tr("导入名字表", "Import a name table").into()),
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                if let Some(p) = paths.into_iter().next() {
                    this.regions.settings.file_mut(&file).names = Some(p);
                    this.regions_settings_changed(true, cx);
                }
            });
        })
        .detach();
    }

    /// A dot strip for a threshold: 0–50 % by 2.5 %, the value's dot red
    /// (DotSliders); a click sets, a double click goes back to `reset`.
    fn threshold_strip(
        &self,
        id: &'static str,
        value: f32,
        file: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Div {
        let at = ((value / 0.025).round() as usize).min(STRIP_DOTS - 1);
        let mut strip = div().flex().items_center().gap(px(3.0));
        for i in 0..STRIP_DOTS {
            let file = file.clone();
            strip = strip.child(
                ui::hit(SharedString::from(format!("{id}-{i}")))
                    .size(px(7.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(ui::dot(
                        if i == at {
                            c(LIVE)
                        } else if i < at {
                            ca(TEXT, 0.7)
                        } else {
                            line(0.25)
                        },
                        4.0,
                    ))
                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                        let v = if e.click_count() >= 2 {
                            None
                        } else {
                            Some(i as f32 * 0.025)
                        };
                        match &file {
                            Some(f) => this.regions.settings.file_mut(f).min = v,
                            None => this.regions.settings.prob.min = v.unwrap_or(0.15),
                        }
                        this.regions_settings_changed(false, cx);
                    })),
            );
        }
        strip
    }

    /// The atlas page in the workspace menu's float.
    pub(crate) fn atlas_page(&self, cx: &mut Context<Self>) -> Div {
        let head = |t: &'static str| {
            div()
                .text_size(px(11.0))
                .text_color(c(TEXT_3))
                .child(t)
        };
        let small_button = |id: SharedString, label: String| {
            ui::hit(id)
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(3.0))
                .border_1()
                .border_color(line(0.16))
                .cursor_pointer()
                .hover(|s| s.bg(line(0.06)))
                .child(ui::mono(label, 9.0).text_color(c(TEXT_2)))
        };
        let settings = &self.regions.settings;
        let mut page = div().flex().flex_col().gap(px(8.0));
        // ‹ 图谱 … atlases.json
        page = page.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    ui::hit("atlas-back")
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(ui::mono("‹", 12.0).text_color(c(TEXT_2)))
                        .child(div().text_size(px(12.0)).child(self.tr("图谱", "Atlases")))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.atlas_page_open(false);
                            cx.notify();
                        })),
                )
                .child(div().flex_1())
                .child(ui::mono("atlases.json", 9.0).text_color(c(TEXT_4))),
        );
        // Where to look.
        page = page.child(head(self.tr("在哪里找", "Where to look")));
        for (i, p) in settings.paths.iter().enumerate() {
            let n = self.regions.checks.iter().filter(|c| c.path.starts_with(p)).count();
            let shown = p.to_string_lossy().replacen(
                &std::env::var("HOME").unwrap_or_default(),
                "~",
                1,
            );
            let p = p.clone();
            page = page.child(
                div()
                    .h(px(22.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(ui::long_name(format!("atlas-path-{i}"), shown, p.to_string_lossy().into_owned(), 11.0, c(ui::FROSTED)))
                    .child(ui::mono(
                        if self.regions.scanning { "…".to_string() } else { n.to_string() },
                        9.0,
                    ).flex_none().text_color(c(TEXT_4)))
                    .child(
                        ui::hit(SharedString::from(format!("atlas-path-x-{i}")))
                            .px(px(4.0))
                            .cursor_pointer()
                            .child(ui::mono("×", 10.0).text_color(c(TEXT_3)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.regions.settings.paths.retain(|q| *q != p);
                                this.regions_settings_changed(true, cx);
                            })),
                    ),
            );
        }
        page = page.child(
            div()
                .flex()
                .gap(px(6.0))
                .child(
                    small_button("atlas-add-dir".into(), self.tr("+ 添加文件夹…", "+ Add folder…").into())
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.pick_atlas_paths(true, cx))),
                )
                .child(
                    small_button("atlas-add-file".into(), self.tr("+ 添加文件…", "+ Add file…").into())
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.pick_atlas_paths(false, cx))),
                ),
        );
        // Found on this machine: offered, never added by itself.
        for (k, (what, p)) in atlas::found_on_machine().into_iter().enumerate() {
            if settings.paths.contains(&p) {
                continue;
            }
            let shown = p.to_string_lossy().replacen(&std::env::var("HOME").unwrap_or_default(), "~", 1);
            let text = if vb_app::i18n::english() {
                format!("Also here: {what} ({shown})")
            } else {
                format!("本机还找到：{what}（{shown}）")
            };
            page = page.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().flex_1().min_w_0().text_size(px(11.0)).text_color(c(TEXT_3)).child(ui::breakable(&text)))
                    .child(
                        small_button(SharedString::from(format!("atlas-found-{k}")), self.tr("加入", "Add").into())
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.regions.settings.paths.push(p.clone());
                                this.regions_settings_changed(true, cx);
                            })),
                    ),
            );
        }
        page = page.child(div().h(px(1.0)).bg(line(0.1)));
        // The probability threshold (R3).
        page = page.child(head(self.tr("概率图谱", "Probability atlases")));
        let min = settings.prob.min;
        page = page.child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(div().w(px(36.0)).text_size(px(11.0)).text_color(c(TEXT_3)).child(self.tr("至少", "At least")))
                .child(self.threshold_strip("atlas-min", min, None, cx))
                .child(ui::mono(format!("{:.1} %", min * 100.0).replace(".0 ", " "), 10.0).text_color(c(TEXT))),
        );
        let mut cands = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(div().w(px(36.0)).text_size(px(11.0)).text_color(c(TEXT_3)).child(self.tr("候选", "Up to")));
        for n in 1..=3u8 {
            let on = settings.prob.candidates == n;
            cands = cands.child(
                ui::hit(SharedString::from(format!("atlas-cands-{n}")))
                    .w(px(26.0))
                    .h(px(20.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(4.0))
                    .cursor_pointer()
                    .rounded(px(3.0))
                    .when(on, |d| d.bg(line(0.08)))
                    .child(ui::mono(n.to_string(), 10.0).text_color(c(if on { TEXT } else { TEXT_3 })))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.regions.settings.prob.candidates = n;
                        this.regions_settings_changed(false, cx);
                    })),
            );
        }
        page = page.child(cands).child(div().h(px(1.0)).bg(line(0.1)));
        // Every file found, with its verdict.
        page = page.child(head(self.tr("找到的", "Found")));
        let mut list = div()
            .id("atlas-list")
            .max_h(px(300.0))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        if self.regions.checks.is_empty() {
            list = list.child(
                div()
                    .py(px(6.0))
                    .text_size(px(11.0))
                    .text_color(c(TEXT_4))
                    .child(if self.regions.scanning {
                        self.tr("正在找…", "Looking…")
                    } else {
                        self.tr("还没有。加一个文件夹或文件。", "None yet. Add a folder or a file.")
                    }),
            );
        }
        for (i, ch) in self.regions.checks.iter().enumerate() {
            list = list.child(self.atlas_row(i, ch, cx));
        }
        let offers = self.offer_rows("page", cx);
        page.child(list)
            .when(!offers.is_empty(), |d| {
                d.child(head(self.tr("可下载", "To fetch")))
            })
            .children(offers)
    }

    /// One found file: use dot, name, space, verdict chip; a click opens
    /// its reasons and what can be changed (05‴).
    fn atlas_row(&self, i: usize, ch: &Check, cx: &mut Context<Self>) -> Div {
        let set = self.regions.settings.file(&ch.path);
        let used = atlas::used(ch, &set);
        // With an image open the dot says whether this folder's group has
        // it (AtlasBack 02 A); without one, whether it is used at all.
        let here = self.image_path.is_some();
        let in_group = here && self.in_folder_group(&ch.path);
        let filled = if here { in_group } else { used };
        let open = self.regions.open_row.as_ref() == Some(&ch.path);
        let (zh, en) = ch.verdict.chip(ch.kind);
        let chip = self.tr(zh, en);
        let file = ch
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let shown = vb_app::names::stem(&file).to_string();
        let path = ch.path.clone();
        let can_use = ch.verdict == Verdict::Atlas;
        let mut row = div().flex().flex_col().child(
            ui::hit(SharedString::from(format!("atlas-row-{i}")))
                .h(px(24.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(3.0))
                .cursor_pointer()
                .hover(|s| s.bg(line(0.04)))
                .child({
                    let path = path.clone();
                    ui::hit(SharedString::from(format!("atlas-use-{i}")))
                        .size(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(px(7.0))
                                .rounded_full()
                                .border_1()
                                .border_color(if can_use { ca(TEXT, 0.7) } else { line(0.2) })
                                .when(filled, |d| d.bg(c(TEXT))),
                        )
                        .when(can_use, |d| d.cursor_pointer())
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            if !can_use {
                                return;
                            }
                            if here {
                                if in_group {
                                    this.atlas_take_out(&path, cx);
                                } else {
                                    this.atlas_put_back(&path, cx);
                                }
                                return;
                            }
                            let s = this.regions.settings.file_mut(&path);
                            s.use_ = Some(!used);
                            // Used again: back in this folder's group too.
                            if !used && let Some(set) = this.folder_set_mut() {
                                set.removed.retain(|p| *p != path);
                            }
                            this.regions_settings_changed(true, cx);
                        }))
                })
                .child(ui::long_name(
                    format!("atlas-name-{i}"),
                    shown,
                    ch.path.to_string_lossy().into_owned(),
                    11.0,
                    c(ui::FROSTED),
                ).text_color(c(if ch.verdict == Verdict::Not { TEXT_4 } else { TEXT_2 })))
                .child(ui::mono(ch.space.mark(), 8.0).flex_none().text_color(c(TEXT_4)))
                .child(
                    div()
                        .flex_none()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(3.0))
                        .border_1()
                        .border_color(line(if ch.verdict == Verdict::Atlas { 0.3 } else { 0.14 }))
                        .child(ui::mono(chip, 8.0).text_color(c(if ch.verdict == Verdict::Atlas { TEXT } else { TEXT_3 }))),
                )
                .on_click(cx.listener({
                    let path = path.clone();
                    move |this, _: &ClickEvent, _, cx| {
                        this.regions.open_row = if this.regions.open_row.as_ref() == Some(&path) {
                            None
                        } else {
                            Some(path.clone())
                        };
                        cx.notify();
                    }
                })),
        );
        if !open {
            return row;
        }
        let fact = |k: &'static str, v: String| {
            div()
                .flex()
                .gap(px(8.0))
                .child(div().w(px(32.0)).flex_none().text_size(px(10.0)).text_color(c(TEXT_4)).child(k))
                .child(div().flex_1().min_w_0().text_size(px(10.0)).text_color(c(TEXT_3)).child(ui::breakable(&v)))
        };
        let names = if ch.names.is_some() {
            format!("{} · {}", ch.names_from, ch.regions())
        } else {
            self.tr("没有名字表", "No name table").to_string()
        };
        let space = format!("{} · {}", ch.space.mark(), ch.space_from);
        let shape = match ch.kind {
            atlas::Kind::Prob => format!("{} · {}", self.tr("概率图 4D", "probability 4D"), ch.frames),
            atlas::Kind::Hard => format!("{} · {}", self.tr("硬分区", "hard labels"), if ch.float { "float" } else { "int" }),
        };
        let mut detail = div()
            .pl(px(22.0))
            .pb(px(6.0))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(fact(self.tr("名字", "Names"), names))
            .child(fact(self.tr("空间", "Space"), space))
            .child(fact(self.tr("样子", "Shape"), shape));
        if ch.verdict == Verdict::Not {
            detail = detail.child(fact(self.tr("为什么", "Why"), if vb_app::i18n::english() { ch.reason.1.clone() } else { ch.reason.0.clone() }));
        }
        // This atlas's own threshold (R3).
        if ch.kind == atlas::Kind::Prob && ch.verdict == Verdict::Atlas {
            let own = set.min;
            let v = own.unwrap_or(self.regions.settings.prob.min);
            detail = detail.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().w(px(32.0)).text_size(px(10.0)).text_color(c(TEXT_4)).child(self.tr("至少", "At least")))
                    .child(self.threshold_strip("atlas-own-min", v, Some(ch.path.clone()), cx))
                    .child(ui::mono(format!("{:.1} %", v * 100.0), 9.0).text_color(c(TEXT_2)))
                    .when(own.is_some(), |d| {
                        d.child(div().text_size(px(10.0)).text_color(c(TEXT_4)).child(self.tr("这一份另设 · 双击回默认", "this one's own · double-click for the default")))
                    }),
            );
        }
        let mut actions = div().flex().flex_wrap().gap(px(6.0)).pt(px(2.0));
        let act = |id: String, label: &str| {
            ui::hit(SharedString::from(id))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(3.0))
                .border_1()
                .border_color(line(0.16))
                .cursor_pointer()
                .hover(|s| s.bg(line(0.06)))
                .child(div().text_size(px(10.0)).text_color(c(TEXT_2)).child(label.to_string()))
        };
        let p = ch.path.clone();
        match ch.verdict {
            Verdict::Atlas => {
                if here {
                    let q = p.clone();
                    let label = if in_group {
                        self.tr("拿出这个文件夹", "Take out of this folder")
                    } else {
                        self.tr("用在这个文件夹", "Use in this folder")
                    };
                    actions = actions.child(act(format!("atlas-here-{i}"), label).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if in_group {
                            this.atlas_take_out(&q, cx);
                        } else {
                            this.atlas_put_back(&q, cx);
                        }
                    })));
                }
                actions = actions.child(act(format!("atlas-not-{i}"), self.tr("不当图谱", "Not an atlas")).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.regions.settings.file_mut(&p).override_ = Some(Verdict::Not);
                    this.regions_settings_changed(true, cx);
                })));
            }
            Verdict::Not => {
                actions = actions.child(act(format!("atlas-yes-{i}"), self.tr("当图谱用", "Use as an atlas")).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.regions.settings.file_mut(&p).override_ = Some(Verdict::Atlas);
                    this.regions_settings_changed(true, cx);
                })));
            }
            Verdict::NoNames => {
                let q = p.clone();
                actions = actions
                    .child(act(format!("atlas-import-{i}"), self.tr("导入名字表…", "Import names…")).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.pick_name_table(p.clone(), cx);
                    })))
                    .child(act(format!("atlas-numbers-{i}"), self.tr("只用编号", "Numbers only")).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.regions.settings.file_mut(&q).numbers = true;
                        this.regions_settings_changed(true, cx);
                    })));
            }
            Verdict::SpaceUnknown => {
                for (k, sp) in [Space::Mni, Space::Talairach, Space::Native].into_iter().enumerate() {
                    let p = p.clone();
                    actions = actions.child(act(format!("atlas-space-{i}-{k}"), sp.mark()).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.regions.settings.file_mut(&p).space = Some(sp);
                        this.regions_settings_changed(true, cx);
                    })));
                }
            }
        }
        // Back to what the file says, when anything was changed by hand.
        if set != atlas::FileSet::default() {
            let p = ch.path.clone();
            actions = actions.child(act(format!("atlas-reset-{i}"), self.tr("回到自动判断", "Back to automatic")).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.regions.settings.files.remove(&p.to_string_lossy().into_owned());
                this.regions_settings_changed(true, cx);
            })));
        }
        row = row.child(detail.child(actions));
        row
    }
}

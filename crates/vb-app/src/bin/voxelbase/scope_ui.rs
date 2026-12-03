//! What a share gives (board ShareScope Z2–Z4): one file, the workspace's
//! blocks, a subject or a folder. Every file is a room of its own; one
//! knock lets a colleague into all of them. The sharer's SCOPE rows start
//! the share and change it while it runs (growing goes out at once,
//! shrinking asks once more); files of a subject or folder are read when
//! a colleague asks for them. A colleague sees the scope as a list and
//! moves between its rooms, or is moved by following.

use super::share_ui::{hollow, row, size};
use super::*;

use std::path::Path;
use vb_app::share::{Scope, ScopeFile};

/// A file a colleague asked for, being read on a thread.
pub(crate) type Opening = (
    PathBuf,
    std::sync::mpsc::Receiver<Result<vb_app::open::Opened, String>>,
);

const SCOPES: [(Scope, &str, &str); 4] = [
    (Scope::File, "文件", "File"),
    (Scope::Subject, "被试", "Subject"),
    (Scope::Workspace, "工作区", "Workspace"),
    (Scope::Folder, "文件夹", "Folder"),
];

impl VoxelBase {
    /// What `scope` would give now and what it is called (None: nothing
    /// to give, the row is dimmed). The file shared is always in it.
    pub(crate) fn scope_files(&self, scope: Scope) -> Option<(String, Vec<ScopeFile>)> {
        let here = self
            .share
            .as_ref()
            .and_then(|s| s.path.clone())
            .or_else(|| self.image_path.clone())?;
        let file_of = |name: String, path: &Path| ScopeFile {
            name,
            bytes: std::fs::metadata(path).map_or(0, |m| m.len()),
            path: path.to_path_buf(),
        };
        let subject = self.breadcrumb_parts().pop().unwrap_or_default();
        match scope {
            Scope::File => Some((subject.clone(), vec![file_of(subject, &here)])),
            Scope::Workspace => {
                let s = self.viewer.subjects.as_ref()?;
                let mut files: Vec<_> = s
                    .cells
                    .iter()
                    .filter(|c| c.kept)
                    .map(|c| file_of(c.name.clone(), &c.path))
                    .collect();
                if files.is_empty() {
                    return None;
                }
                if !files.iter().any(|f| f.path == here) {
                    files.insert(0, file_of(subject, &here));
                }
                Some((self.tr("工作区", "Workspace").to_string(), files))
            }
            Scope::Subject | Scope::Folder => {
                let ws = self.nav.ws.as_ref()?;
                let at = ws.find(&here)?;
                let who = ws.images[at].subject.clone();
                if scope == Scope::Subject && who.is_empty() {
                    return None;
                }
                let files: Vec<_> = ws
                    .images
                    .iter()
                    .filter(|e| scope == Scope::Folder || e.subject == who)
                    .map(|e| ScopeFile {
                        // DICOM folders may carry the patient's name: the
                        // series title stands in for the path.
                        name: e.dicom.as_ref().map_or_else(
                            || e.rel.to_string_lossy().to_string(),
                            |s| s.title.clone(),
                        ),
                        path: e.path.clone(),
                        bytes: e.bytes,
                    })
                    .collect();
                if files.len() < 2 && scope == Scope::Folder {
                    return None;
                }
                let title = if scope == Scope::Subject {
                    format!("sub-{who}")
                } else {
                    ws.root
                        .file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().to_string())
                };
                Some((title, files))
            }
        }
    }

    /// Share with `scope`, or (sharing) give that instead. Giving less
    /// than now asks once more first (Z4).
    pub(crate) fn choose_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        let Some((title, files)) = self.scope_files(scope) else {
            return;
        };
        if self.share.is_none() {
            self.share_open = false;
            self.start_share(cx);
            if let Some(sh) = &mut self.share {
                sh.set_scope(scope, title, files);
            }
            return;
        }
        let losing = self.share.as_ref().map_or(0, |sh| sh.losing(&files));
        if losing > 0 && self.scope_confirm != Some((scope, losing)) {
            self.scope_confirm = Some((scope, losing));
            cx.notify();
            return;
        }
        self.scope_confirm = None;
        if let Some(sh) = &mut self.share {
            sh.set_scope(scope, title, files);
        }
        self.share_here();
        cx.notify();
    }

    /// The file open here came into the scope while the share went on in
    /// the background: share it, the background one rests (its edits stay
    /// kept).
    fn share_here(&mut self) {
        let (Some(sh), Some(p), Some(src)) = (
            self.share.as_mut(),
            self.image_path.clone(),
            self.image_source.clone(),
        ) else {
            return;
        };
        if self.share_bg.is_none() || !sh.covers(&p) {
            return;
        }
        let room = sh.offer_file(&p, src.clone(), &self.viewer);
        let opts = sh.own_session(&self.my_name);
        if let Ok(s) = Session::start_in(&opts, Some(&room), &*src, &mut self.viewer) {
            sh.pin(&p);
            self.share_bg = None;
            self.session = Some(s);
        }
    }

    /// The pump's part: as the sharer, read the files colleagues asked
    /// for and offer them; as a colleague, go where the one followed
    /// goes, to the file asked for once it is open, and away from a file
    /// no longer given. Whether anything changed.
    pub(crate) fn poll_scope(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        if let Some(sh) = &mut self.share {
            for p in sh.take_requests() {
                if self.opening.iter().any(|o| o.0 == p) {
                    continue;
                }
                let seg = self.nav.ws.as_ref().and_then(|ws| {
                    let i = ws.find(&p)?;
                    ws.images[i].segmentations.first().map(|s| s.path.clone())
                });
                let (tx, rx) = std::sync::mpsc::channel();
                let path = p.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(vb_app::open::open(Some(&path), seg.as_deref(), None, |_| {}));
                });
                self.opening.push((p, rx));
            }
            let mut i = 0;
            while i < self.opening.len() {
                match self.opening[i].1.try_recv() {
                    Err(std::sync::mpsc::TryRecvError::Empty) => i += 1,
                    got => {
                        let (p, _) = self.opening.remove(i);
                        match got {
                            Ok(Ok(mut o)) => {
                                // Its edits kept here go with it.
                                if let Some(k) = self.parked.get_mut(&p) {
                                    std::mem::swap(&mut o.viewer.seg, &mut k.seg);
                                    sh.offer_file(&p, o.source.clone(), &o.viewer);
                                    std::mem::swap(&mut o.viewer.seg, &mut k.seg);
                                } else {
                                    sh.offer_file(&p, o.source.clone(), &o.viewer);
                                }
                            }
                            Ok(Err(e)) => self.share_error = Some(e),
                            Err(_) => {}
                        }
                        changed = true;
                    }
                }
            }
        }
        if self.joined.is_none() || self.fetching.is_some() {
            return changed;
        }
        let Some(s) = self.session.as_mut() else {
            return changed;
        };
        let here = s.room_name().to_string();
        let followed = s.followed_block.take();
        let Some(scope) = s.scope.clone() else {
            return changed;
        };
        let room_of = |name: &str| {
            scope
                .entries
                .iter()
                .find(|e| e.name == name && !e.room.is_empty())
                .map(|e| e.room.clone())
        };
        if !scope.entries.iter().any(|e| e.room == here) {
            // No longer given (Z4): leave, and say so.
            let who = self.joined.clone().unwrap_or_default();
            self.end_share(cx);
            let text = if vb_app::i18n::english() {
                format!("{who} no longer shares this file.")
            } else {
                format!("{who} 不再分享这个文件。")
            };
            self.show_toast(text, true, cx);
            return true;
        }
        if let Some(room) = followed.filter(|r| scope.entries.iter().any(|e| &e.room == r)) {
            self.go_room(room, cx);
            return true;
        }
        if let Some(room) = self.want_entry.as_deref().and_then(room_of) {
            self.want_entry = None;
            self.go_room(room, cx);
            return true;
        }
        changed
    }

    /// As a colleague: into another room of the share (the knock is not
    /// asked again); the image comes as when joining.
    pub(crate) fn go_room(&mut self, room: String, cx: &mut Context<Self>) {
        let Some(mut share) = self.joined_share.clone() else {
            return;
        };
        if self.session.as_ref().is_some_and(|s| s.room_name() == room) {
            return;
        }
        share.room = room;
        match vb_app::share::Fetch::start(&share, &self.my_name) {
            Ok(f) => self.fetching = Some((f, share.name.clone())),
            Err(e) => self.share_error = Some(e),
        }
        cx.notify();
    }

    /// The 04 page's SCOPE rows (ShareScope 02): a word starts the share
    /// with it, or, sharing, gives that instead.
    pub(crate) fn scope_rows(&self, cx: &mut Context<Self>) -> Div {
        let en = vb_app::i18n::english();
        let sharing = self.share.as_ref().map(|s| s.scope);
        let mut d = div().pl(px(8.0)).flex().flex_col();
        d = d.child(ui::mono("SCOPE", 9.0).mt(px(4.0)).mb(px(2.0)).text_color(c(TEXT_4)));
        for (scope, zh, word) in SCOPES {
            let files = self.scope_files(scope);
            let on = sharing == Some(scope);
            let detail = match (&files, self.scope_confirm) {
                (_, Some((s, n))) if s == scope => {
                    if en {
                        format!("Click again · stops giving {n}")
                    } else {
                        format!("再点一次 · 收回 {n} 个")
                    }
                }
                (None, _) => self.tr("这里没有", "None here").to_string(),
                (Some((title, _)), _) if scope == Scope::File => {
                    if en {
                        format!("{title} · pinned")
                    } else {
                        format!("{title} · 钉住这一个")
                    }
                }
                (Some((title, f)), _) => {
                    let bytes: u64 = f.iter().map(|f| f.bytes).sum();
                    if en {
                        format!("{title} · {} files · {}", f.len(), size(bytes))
                    } else {
                        format!("{title} · {} 个文件 · {}", f.len(), size(bytes))
                    }
                }
            };
            let can = files.is_some();
            let ink = if on || can { TEXT } else { 0x585A5A };
            let r = row(SharedString::from(format!("scope-{}", scope.wire())))
                .child(if on { ui::dot(c(TEXT), 7.0) } else { hollow() })
                .child(ui::mono(self.tr(zh, word), 11.0).w(px(56.0)).text_color(c(ink)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(ui::mono(detail, 10.0).text_color(c(if can { TEXT_3 } else { 0x585A5A }))),
                );
            d = d.child(if can && !on {
                r.cursor_pointer()
                    .hover(|s| s.bg(line(0.06)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.choose_scope(scope, cx)
                    }))
            } else {
                r
            });
        }
        if sharing.is_none() {
            for (k, zh, word) in [
                ("RIGHTS", "敲门时给角色", "Role given at the knock"),
                ("KEEP", "只放内存", "Memory only"),
                ("ADMIT", "敲门 · 对码", "Knock · compare codes"),
            ] {
                d = d.child(
                    row(SharedString::from(format!("scope-{k}")))
                        .child(hollow())
                        .child(ui::mono(k, 11.0).w(px(56.0)).text_color(c(TEXT_4)))
                        .child(ui::mono(self.tr(zh, word), 10.0).text_color(c(TEXT_4))),
                );
            }
        }
        d
    }

    /// In a share: as the sharer, what it gives (a row that opens the
    /// SCOPE rows); as a colleague, its files when more than one, the
    /// one here filled, any other a click away.
    pub(crate) fn scope_section(&self, cx: &mut Context<Self>) -> Option<Div> {
        let en = vb_app::i18n::english();
        if let Some(sh) = &self.share {
            let word = SCOPES
                .iter()
                .find(|s| s.0 == sh.scope)
                .map_or("", |s| if en { s.2 } else { s.1 });
            let n = sh.files.len();
            let mut d = div().flex().flex_col().child(
                row("scope-open")
                    .cursor_pointer()
                    .hover(|s| s.bg(line(0.06)))
                    .child(hollow())
                    .child(ui::mono(self.tr("范围", "Scope"), 11.0).text_color(c(TEXT_3)))
                    .child(div().flex_1())
                    .child(ui::mono(format!("{word} · {n} ›"), 10.0).text_color(c(TEXT_2)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.share_open = !this.share_open;
                        this.scope_confirm = None;
                        cx.notify();
                    })),
            );
            if self.share_open {
                d = d.child(self.scope_rows(cx));
            }
            return Some(d);
        }
        self.joined.as_ref()?;
        let s = self.session.as_ref()?;
        let scope = s.scope.as_ref().filter(|sc| sc.entries.len() > 1)?;
        let here = s.room_name().to_string();
        let mut d = div().flex().flex_col().child(
            ui::mono(
                format!("{} · {}", scope.title.to_uppercase(), scope.entries.len()),
                9.0,
            )
            .mt(px(6.0))
            .mb(px(2.0))
            .text_color(c(TEXT_4)),
        );
        let going = self.fetching.is_some();
        for (i, e) in scope.entries.iter().enumerate() {
            let on = e.room == here;
            let wanted = self.want_entry.as_deref() == Some(e.name.as_str());
            let right = if on {
                self.tr("在这里", "Here").to_string()
            } else if wanted || (going && e.room.is_empty()) {
                "…".to_string()
            } else {
                size(e.bytes)
            };
            let r = row(SharedString::from(format!("scope-entry-{i}")))
                .child(if on { ui::dot(c(TEXT), 7.0) } else { hollow() })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(ui::mono(e.name.clone(), 11.0).text_color(c(if on { TEXT } else { TEXT_3 }))),
                )
                .child(ui::mono(right, 10.0).text_color(c(TEXT_4)));
            d = d.child(if on {
                r
            } else {
                let (name, room) = (e.name.clone(), e.room.clone());
                r.cursor_pointer()
                    .hover(|s| s.bg(line(0.06)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if room.is_empty() {
                            if let Some(s) = &this.session {
                                s.ask_open(&name);
                            }
                            this.want_entry = Some(name.clone());
                            cx.notify();
                        } else {
                            this.go_room(room.clone(), cx);
                        }
                    }))
            });
        }
        Some(d)
    }
}

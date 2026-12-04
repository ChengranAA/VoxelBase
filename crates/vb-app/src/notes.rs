//! The notes board in the viewer: pin a note at the crosshair for
//! colleagues ("@ben the WM border leaks here"), resolve it, jump to it.
//! Notes are shared like strokes; new ones from others are queued for the
//! shell to announce.

use vb_render::{Image, Plane, View};
use vb_seg::{Note, NoteDef, OpId};

use crate::viewer::{Viewer, dot};

/// Open note markers: signal red ("look here"); resolved ones grey.
pub const NOTE_OPEN: [u8; 3] = [200, 16, 46];
pub const NOTE_DONE: [u8; 3] = [120, 126, 134];

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// "刚刚", "5 分钟前", "3 小时前", "2 天前".
pub fn ago(created: u64, now: u64) -> String {
    let s = now.saturating_sub(created);
    if crate::i18n::english() {
        return match s {
            0..=59 => "just now".into(),
            60..=3599 => format!("{} min ago", s / 60),
            3600..=86_399 => format!("{} h ago", s / 3600),
            _ => format!("{} d ago", s / 86_400),
        };
    }
    match s {
        0..=59 => "刚刚".into(),
        60..=3599 => format!("{} 分钟前", s / 60),
        3600..=86_399 => format!("{} 小时前", s / 3600),
        _ => format!("{} 天前", s / 86_400),
    }
}

impl Viewer {
    /// Notes, open first then newest.
    pub fn notes(&self) -> Vec<(OpId, &Note)> {
        self.seg.notes.list()
    }

    /// Pin `text` at the crosshair. A leading `@name` addresses someone.
    pub fn add_note(&mut self, text: &str) -> Option<OpId> {
        self.add_note_on(text, None)
    }

    /// The same on a 4D frame (0-based), which Go to brings back (issue
    /// #22); `None` for the whole series.
    pub fn add_note_on(&mut self, text: &str, frame: Option<u32>) -> Option<OpId> {
        if self.no_notes {
            return None;
        }
        let (to, body) = vb_seg::notes::parse_addressee(text);
        if body.is_empty() {
            return None;
        }
        let note = Note {
            at: self.cursor,
            text: body,
            author_name: self.user_name.clone(),
            created: now_secs(),
            to,
            resolved: false,
            resolved_by: None,
            frame,
        };
        let def = self.seg.add_note(note);
        self.note_outbox.push(def.clone());
        self.note_focus = Some(def.id);
        Some(def.id)
    }

    /// Mark note `id` resolved (or reopen it).
    pub fn resolve_note(&mut self, id: OpId, resolved: bool) -> bool {
        if self.no_notes {
            return false;
        }
        let Some(mut n) = self.seg.notes.get(id).cloned() else {
            return false;
        };
        if n.resolved == resolved {
            return false;
        }
        n.resolved = resolved;
        n.resolved_by = resolved.then(|| self.user_name.clone());
        let def = self.seg.update_note(id, Some(n));
        self.note_outbox.push(def);
        true
    }

    pub fn delete_note(&mut self, id: OpId) -> bool {
        if self.no_notes {
            return false;
        }
        if self.seg.notes.get(id).is_none() {
            return false;
        }
        let def = self.seg.update_note(id, None);
        self.note_outbox.push(def);
        if self.note_focus == Some(id) {
            self.note_focus = None;
        }
        true
    }

    /// The frame note `id` was made on, if it belongs to one.
    pub fn note_frame(&self, id: OpId) -> Option<u32> {
        self.seg.notes.get(id).and_then(|n| n.frame)
    }

    /// Put the crosshair on note `id`.
    pub fn go_to_note(&mut self, id: OpId) -> bool {
        let Some(n) = self.seg.notes.get(id) else {
            return false;
        };
        self.cursor = n.at;
        self.pan = n.at;
        self.note_focus = Some(id);
        true
    }

    /// Jump to the next open note (cycling). Returns false if none.
    pub fn next_open_note(&mut self) -> bool {
        let open: Vec<OpId> = self
            .notes()
            .iter()
            .filter(|(_, n)| !n.resolved)
            .map(|(id, _)| *id)
            .collect();
        if open.is_empty() {
            return false;
        }
        let i = self
            .note_focus
            .and_then(|f| open.iter().position(|&id| id == f))
            .map_or(0, |i| (i + 1) % open.len());
        self.go_to_note(open[i])
    }

    pub fn focused_note(&self) -> Option<OpId> {
        self.note_focus
    }

    /// Open notes addressed to this user.
    pub fn notes_for_me(&self) -> usize {
        self.notes()
            .iter()
            .filter(|(_, n)| !n.resolved && n.to.as_deref() == Some(self.user_name.as_str()))
            .count()
    }

    /// A collaborator's (or restored, `quiet`) note change. New notes from
    /// others are queued for [`Viewer::take_incoming_notes`].
    pub fn apply_note_def(&mut self, def: &NoteDef, quiet: bool) -> bool {
        let new = self.seg.notes.get(def.id).is_none();
        let changed = self.seg.receive_note(def);
        if changed && new && !quiet && def.id.author != self.seg.author() && def.note.is_some() {
            self.incoming_notes.push(def.id);
        }
        changed
    }

    pub fn take_note_outbox(&mut self) -> Vec<NoteDef> {
        std::mem::take(&mut self.note_outbox)
    }

    /// New notes from collaborators since the last call.
    pub fn take_incoming_notes(&mut self) -> Vec<(OpId, Note)> {
        std::mem::take(&mut self.incoming_notes)
            .into_iter()
            .filter_map(|id| self.seg.notes.get(id).map(|n| (id, n.clone())))
            .collect()
    }

    /// Note pins in the 3D view (dimmed where the surface hides them).
    pub(crate) fn draw_notes_3d(
        &self,
        cam: &vb_mesh::Camera,
        frame: &vb_mesh::Frame,
        img: &mut Image,
    ) {
        for (id, note) in self.notes() {
            let (x, y, z) = cam.project(note.at, frame.width, frame.height);
            let col = if note.resolved { NOTE_DONE } else { NOTE_OPEN };
            let r = if self.note_focus == Some(id) {
                6.0
            } else {
                4.5
            };
            for py in (y - r).floor() as i64..=(y + r).ceil() as i64 {
                for px in (x - r).floor() as i64..=(x + r).ceil() as i64 {
                    if px < 0 || py < 0 || px >= frame.width as i64 || py >= frame.height as i64 {
                        continue;
                    }
                    if (px as f64 + 0.5 - x).hypot(py as f64 + 0.5 - y) > r {
                        continue;
                    }
                    let i = (py as u32 * frame.width + px as u32) as usize;
                    let hidden = frame.depth[i] < z as f32 - 1.0;
                    let c = if hidden { col.map(|c| c / 3) } else { col };
                    img.rgba[4 * i..4 * i + 3].copy_from_slice(&c);
                }
            }
        }
    }

    /// Pins in a slice view: notes on (or near) the slice.
    pub(crate) fn draw_notes(&self, plane: Plane, view: &View, img: &mut Image) {
        let n = self.plane_normal(plane);
        for (id, note) in self.notes() {
            let depth = dot([0, 1, 2].map(|a| note.at[a] - view.center[a]), n).abs();
            if depth > 6.0 {
                continue;
            }
            let near = depth <= self.step * 1.5;
            let col = if note.resolved { NOTE_DONE } else { NOTE_OPEN };
            let col = if near { col } else { col.map(|c| c / 2) };
            let (x, y) = view.world_to_pixel(note.at);
            let focus = self.note_focus == Some(id);
            // A pin: a disc with a point at the spot, plus a ring when focused.
            let r = if near { 5.0 } else { 3.0 };
            let (cx, cy) = (x as f64 + 0.5, y as f64 - if near { 9.0 } else { 0.5 });
            let mut put = |px: i64, py: i64, c: [u8; 3]| {
                if px >= 0 && py >= 0 && (px as u32) < img.width && (py as u32) < img.height {
                    let i = 4 * (py as u32 * img.width + px as u32) as usize;
                    img.rgba[i..i + 3].copy_from_slice(&c);
                }
            };
            for py in (cy - r).floor() as i64..=(cy + r).ceil() as i64 {
                for px in (cx - r).floor() as i64..=(cx + r).ceil() as i64 {
                    let d = (px as f64 + 0.5 - cx).hypot(py as f64 + 0.5 - cy);
                    if d <= r {
                        put(px, py, if d <= r * 0.45 { [20, 22, 25] } else { col });
                    }
                }
            }
            if near {
                for k in 0..5 {
                    put(x, y - k, col);
                }
            }
            if focus {
                let rr = r + 4.0;
                for s in 0..64 {
                    let a = s as f64 / 64.0 * std::f64::consts::TAU;
                    put(
                        (cx + rr * a.cos()).floor() as i64,
                        (cy + rr * a.sin()).floor() as i64,
                        col,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Layout;

    fn viewer() -> Viewer {
        let mut v = crate::viewer::tests::viewer();
        v.user_name = "ana".into();
        v
    }

    #[test]
    fn notes_are_pinned_at_the_crosshair_and_shared() {
        let mut v = viewer();
        assert!(v.add_note("   ").is_none(), "empty notes are refused");
        let id = v.add_note("@ben 这里白质边界漏了").unwrap();
        let n = v.seg.notes.get(id).unwrap().clone();
        assert_eq!(
            (n.to.as_deref(), n.text.as_str(), n.author_name.as_str()),
            (Some("ben"), "这里白质边界漏了", "ana")
        );
        assert_eq!(n.at, v.cursor);
        assert_eq!(v.take_note_outbox().len(), 1);
        assert!(v.resolve_note(id, true));
        assert!(!v.resolve_note(id, true), "already resolved");
        assert_eq!(
            v.seg.notes.get(id).unwrap().resolved_by.as_deref(),
            Some("ana")
        );
        assert!(v.resolve_note(id, false));
        assert!(v.delete_note(id));
        assert!(v.notes().is_empty());
        assert_eq!(v.take_note_outbox().len(), 3);
    }

    #[test]
    fn jumping_cycles_through_open_notes() {
        let mut v = viewer();
        let start = v.cursor;
        let a = v.add_note("first").unwrap();
        v.cursor = [start[0] + 5.0, start[1], start[2] + 3.0];
        let b = v.add_note("second").unwrap();
        v.resolve_note(b, true);
        v.cursor = [start[0] - 5.0, start[1] + 2.0, start[2]];
        let c = v.add_note("third").unwrap();
        v.note_focus = None;
        assert!(v.next_open_note());
        assert_eq!(v.focused_note(), Some(c), "newest open first");
        assert!(v.next_open_note());
        assert_eq!(v.focused_note(), Some(a));
        assert_eq!(v.cursor, start);
        assert!(v.next_open_note());
        assert_eq!(
            v.focused_note(),
            Some(c),
            "resolved ones are skipped; wraps"
        );
    }

    #[test]
    fn incoming_notes_are_announced_once_and_addressed_ones_counted() {
        let mut v = viewer();
        let def = |lamport: u64, to: Option<&str>| NoteDef {
            id: OpId { lamport, author: 9 },
            stamp: OpId { lamport, author: 9 },
            note: Some(Note {
                at: [0.0; 3],
                text: "look".into(),
                author_name: "ben".into(),
                created: now_secs(),
                to: to.map(String::from),
                resolved: false,
                resolved_by: None,
                frame: None,
            }),
        };
        assert!(v.apply_note_def(&def(5, Some("ana")), false));
        assert!(!v.apply_note_def(&def(5, Some("ana")), false), "duplicate");
        v.apply_note_def(&def(6, None), true);
        let got = v.take_incoming_notes();
        assert_eq!(got.len(), 1, "quiet (restored) notes are not announced");
        assert!(v.take_incoming_notes().is_empty());
        assert_eq!(v.notes_for_me(), 1);
        // Own notes echoed back are not announced.
        let id = v.add_note("mine").unwrap();
        let own = v.take_note_outbox().pop().unwrap();
        v.apply_note_def(&own, false);
        assert!(v.take_incoming_notes().is_empty());
        let _ = id;
    }

    #[test]
    fn pins_show_on_the_slice_and_fade_nearby() {
        let mut v = viewer();
        let l = Layout::new(1200, 900);
        let before = v.compose_cpu(1200, 900);
        v.add_note("here").unwrap();
        let on = v.compose_cpu(1200, 900);
        let count = |img: &Image, c: [u8; 3]| img.rgba.chunks(4).filter(|p| p[..3] == c).count();
        assert!(
            count(&on, NOTE_OPEN) > count(&before, NOTE_OPEN) + 30,
            "pins in the three panes"
        );
        // Three slices away along z: the axial pin is dimmed; far away it is gone.
        let (_, ax) = l.panes[0];
        v.scroll(&l, (ax.x + 5) as f64, (ax.y + 5) as f64, 3);
        let near = v.compose_cpu(1200, 900);
        assert!(count(&near, NOTE_OPEN.map(|c| c / 2)) > 0);
        v.scroll(&l, (ax.x + 5) as f64, (ax.y + 5) as f64, 20);
        let far = v.compose_cpu(1200, 900);
        assert!(count(&far, NOTE_OPEN) < count(&on, NOTE_OPEN));
    }

    #[test]
    fn time_ago() {
        assert_eq!(ago(100, 130), "刚刚");
        assert_eq!(ago(0, 600), "10 分钟前");
        assert_eq!(ago(0, 7200), "2 小时前");
        assert_eq!(ago(0, 3 * 86_400), "3 天前");
    }
}

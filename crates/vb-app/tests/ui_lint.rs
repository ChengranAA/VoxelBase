//! UI lint: drive the real window through `voxelbase ctl` and check, frame by frame,
//! the small things that are tedious to find by hand.
//!
//! The shell records every text label, button, image area and floating
//! element it paints when `VOXELBASE_PROBE` names a file (`ui::probe` in
//! the shell). This test opens the app in many window sizes and states and
//! checks the recorded frames:
//!
//! - **text visible**: no label is cut by its container or the window,
//!   except inside a region marked as clipping on purpose (long paths);
//! - **text inside its panel**: a label never spills out of the card or
//!   frame it sits in (cards do not clip, so this is checked separately);
//! - **clean gutters** (pixels): nothing bright is painted in the gaps
//!   between panels, which catches overflow of any text, probed or not;
//! - **room in buttons**: text sits inside its button with space around it;
//! - **no overlaps**: two labels never draw over each other;
//! - **buttons whole**: no button is cut off;
//! - **nothing over images**: floating elements never cover the views;
//! - **controls stay put**: zoom buttons do not move as the zoom changes;
//! - **buttons answer**: a click at a button's centre reaches it;
//! - **toggles come back**: pressing a toggle twice restores the screen;
//! - **Escape undoes opening**: whatever a key or click opened, Escape
//!   closes it and the screen is as before.
//!
//! Brief states (computing layers, meshing) are pinned on screen with
//! `VOXELBASE_PROBE_PROGRESS` so their layout is checked too.
//!
//! Every input goes through the app's own `voxelbase ctl` (`input …`,
//! `window size`, `shot`): the same on macOS and on Linux, no X server, no
//! system permission; the windows open behind, unfocused. Enable with
//! `VB_GUI_TEST=1 cargo test -p vb-app --test ui_lint`
//! (`tools/ui-lint/run.sh` picks the tests a change touches).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

// --- Probe dumps --------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
struct R {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl R {
    fn right(&self) -> f32 {
        self.x + self.w
    }
    fn bottom(&self) -> f32 {
        self.y + self.h
    }
    fn contains(&self, o: &R, tol: f32) -> bool {
        o.x >= self.x - tol
            && o.y >= self.y - tol
            && o.right() <= self.right() + tol
            && o.bottom() <= self.bottom() + tol
    }
    fn overlap(&self, o: &R) -> f32 {
        let w = self.right().min(o.right()) - self.x.max(o.x);
        let h = self.bottom().min(o.bottom()) - self.y.max(o.y);
        if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
    }
    fn intersect(&self, o: &R) -> R {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        R {
            x,
            y,
            w: (self.right().min(o.right()) - x).max(0.0),
            h: (self.bottom().min(o.bottom()) - y).max(0.0),
        }
    }
    fn centre(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

#[derive(Debug, Clone)]
struct Probe {
    kind: String,
    id: String,
    b: R,
    m: R,
}

#[derive(Debug, Clone, Default)]
struct Dump {
    window: (f32, f32),
    probes: Vec<Probe>,
    clicks: BTreeMap<String, u32>,
}

fn parse(text: &str) -> Dump {
    let mut d = Dump::default();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f.as_slice() {
            ["window", w, h] => d.window = (w.parse().unwrap(), h.parse().unwrap()),
            ["click", id, n] => {
                d.clicks.insert(id.to_string(), n.parse().unwrap());
            }
            [kind, id, rest @ ..] if rest.len() == 8 => {
                let v: Vec<f32> = rest.iter().map(|x| x.parse().unwrap()).collect();
                d.probes.push(Probe {
                    kind: kind.to_string(),
                    id: id.to_string(),
                    b: R {
                        x: v[0],
                        y: v[1],
                        w: v[2],
                        h: v[3],
                    },
                    m: R {
                        x: v[4],
                        y: v[5],
                        w: v[6],
                        h: v[7],
                    },
                });
            }
            _ => {}
        }
    }
    d
}

impl Dump {
    fn of(&self, kind: &str) -> impl Iterator<Item = &Probe> {
        self.probes.iter().filter(move |p| p.kind == kind)
    }

    /// Panels, floating ones included.
    fn panels(&self) -> impl Iterator<Item = &Probe> {
        self.probes
            .iter()
            .filter(|p| p.kind == "Panel" || p.kind == "Float")
    }

    fn button(&self, id: &str) -> Option<&Probe> {
        self.of("Button").find(|p| p.id == id)
    }

    /// What the screen says: every visible label, sorted (for comparing
    /// states).
    fn texts(&self) -> Vec<String> {
        let mut t: Vec<String> = self
            .of("Text")
            .map(|p| format!("{} @{:.0},{:.0}", p.id, p.b.x, p.b.y))
            .collect();
        t.sort();
        t
    }
}

const TOL: f32 = 0.75;

/// Every problem in one frame, described for a human.
fn lint(d: &Dump, ctx: &str) -> Vec<String> {
    let mut out = Vec::new();
    let win = R {
        x: 0.0,
        y: 0.0,
        w: d.window.0,
        h: d.window.1,
    };
    let clips: Vec<&Probe> = d.of("Clip").collect();
    let scrolls: Vec<&Probe> = d.of("Scroll").collect();
    let tips: Vec<&Probe> = d.of("Tip").collect();
    // Tooltips float by design; their own text is not checked.
    // Floating panels (menus, the palette) are painted after what they
    // cover: a label painted before a panel that overlaps it is under it.
    let under = |p: &Probe| {
        let at = d.probes.iter().position(|q| std::ptr::eq(q, p)).unwrap();
        d.probes[at + 1..].iter().any(|q| {
            matches!(q.kind.as_str(), "Panel" | "Float" | "Overlay") && q.b.overlap(&p.b) > 0.0
        })
    };
    let texts: Vec<&Probe> = d
        .of("Text")
        .filter(|p| p.b.w > 0.5)
        // Entirely masked (scrolled out of sight): not drawn at all.
        .filter(|p| {
            let v = p.b.intersect(&p.m);
            v.w > 0.5 && v.h > 0.5
        })
        .filter(|p| !under(p))
        .filter(|p| {
            let (x, y) = p.b.centre();
            !tips
                .iter()
                .any(|t| x > t.b.x && x < t.b.right() && y > t.b.y && y < t.b.bottom())
        })
        .collect();
    // Clipped (or scrolled out of sight) on purpose: inside a Clip region.
    // (The visible area comes from that region: it is the clipping box, as
    // far as it is itself visible, e.g. a row half scrolled out.)
    let on_purpose = |p: &Probe| {
        clips.iter().any(|c| {
            c.b.contains(&p.m, 1.0) && p.m.contains(&c.b.intersect(&c.m).intersect(&win), 1.0)
        }) || scrolls.iter().any(|c| {
            // Scrolled out at the top or bottom of the scroll area
            // (sideways is never on purpose).
            let view = c.b.intersect(&win);
            // Wholly past the area's top or bottom edge (a long page
            // scrolled, or not yet): out of view on purpose too.
            let seen = view.intersect(&c.m);
            let gone = p.b.x >= c.b.x - TOL
                && p.b.right() <= c.b.right() + TOL
                && (p.b.bottom() > seen.bottom() - 1.0 || p.b.y < seen.y + 1.0);
            gone || c.b.contains(&p.m, 1.0)
                && ((p.m.y - view.y).abs() < 1.0 || (p.m.bottom() - view.bottom()).abs() < 1.0)
                && p.b.x >= p.m.x - TOL
                && p.b.right() <= p.m.right() + TOL
        })
    };
    for t in &texts {
        if on_purpose(t) {
            continue;
        }
        // The topmost panel under the label's centre (probes are in paint
        // order: the last one drawn) must hold it.
        let (cx, cy) = t.b.centre();
        let panel = d
            .panels()
            .filter(|p| cx > p.b.x && cx < p.b.right() && cy > p.b.y && cy < p.b.bottom())
            .last();
        if let Some(p) = panel
            && !p.b.contains(&t.b, TOL)
        {
            out.push(format!(
                "{ctx}: text {:?} spills out of its panel: {:?} in {:?}",
                t.id, t.b, p.b
            ));
        }
        if !win.contains(&t.b, TOL) {
            out.push(format!(
                "{ctx}: text {:?} outside the window at {:?}",
                t.id, t.b
            ));
        } else if !t.m.contains(&t.b, TOL) {
            out.push(format!(
                "{ctx}: text {:?} cut off: drawn {:?}, visible {:?}",
                t.id, t.b, t.m
            ));
        }
    }
    for b in d.of("Button") {
        if b.b.w < 1.0 || b.b.h < 1.0 {
            continue;
        }
        if on_purpose(b) {
            continue;
        }
        if !b.m.contains(&b.b, TOL) {
            out.push(format!(
                "{ctx}: button {:?} cut off: {:?} visible {:?}",
                b.id, b.b, b.m
            ));
        }
        // A button under a floating panel (the palette, a menu) is hidden
        // where they overlap: the panel's text is not in it.
        if under(b) {
            continue;
        }
        for t in &texts {
            // What is seen of the text: a name cut short by its own clip
            // (a fading legend name) does not reach a button beside it.
            let tv = t.b.intersect(&t.m);
            let (cx, cy) = tv.centre();
            // Only text drawn in the visible part of the button.
            let vb = b.b.intersect(&b.m);
            if !(cx > vb.x && cx < vb.right() && cy > vb.y && cy < vb.bottom()) {
                continue;
            }
            let (l, r) = (tv.x - b.b.x, b.b.right() - tv.right());
            if l < 3.0 - TOL || r < 3.0 - TOL {
                out.push(format!(
                    "{ctx}: button {:?} too tight around {:?}: {l:.1} px left, {r:.1} px right",
                    b.id, t.id
                ));
            }
        }
    }
    // Timeline controls have a known owner, even when they have escaped it
    // entirely. The generic text check cannot infer their owner in that case.
    if let Some(panel) = d.of("Panel").find(|p| p.id == "drawer") {
        for id in [
            "drawer-play",
            "drawer-grid",
            "drawer-trace",
            "drawer-carpet",
            "drawer-insta",
            "drawer-close",
        ] {
            if !d.button(id).is_some_and(|p| panel.b.contains(&p.b, TOL)) {
                out.push(format!(
                    "{ctx}: drawer button {id:?} is missing or outside its panel"
                ));
            }
        }
    }
    if let Some(panel) = d.of("Panel").find(|p| p.id == "timeline") {
        let track = d.of("Region").find(|p| p.id == "timeline-dots");
        let buttons: &[&str] = if track.is_some() {
            &["play", "show-menu", "to-segment"]
        } else {
            &["to-sample"]
        };
        for id in buttons {
            if !d.button(id).is_some_and(|p| panel.b.contains(&p.b, TOL)) {
                out.push(format!(
                    "{ctx}: timeline button {id:?} is missing or outside its panel"
                ));
            }
        }
        for part in track
            .into_iter()
            .chain(d.of("Region").filter(|p| p.id == "timeline-legend"))
        {
            if !panel.b.contains(&part.b, TOL) {
                out.push(format!(
                    "{ctx}: {:?} is outside the timeline panel",
                    part.id
                ));
            }
        }
    }
    // Overlap of what is actually visible of each label.
    for (i, a) in texts.iter().enumerate() {
        for b in &texts[i + 1..] {
            if a.b.intersect(&a.m).overlap(&b.b.intersect(&b.m)) > 4.0 {
                out.push(format!(
                    "{ctx}: texts {:?} and {:?} overlap ({:?} / {:?})",
                    a.id, b.id, a.b, b.b
                ));
            }
        }
    }
    // A floating card or menu stays on top: nothing painted after it may
    // overlap it, except what it holds.
    for (i, f) in d.probes.iter().enumerate() {
        if f.kind != "Float" {
            continue;
        }
        for q in &d.probes[i + 1..] {
            if matches!(
                q.kind.as_str(),
                "Panel" | "Float" | "Overlay" | "Image" | "Text" | "Button"
            ) && f.b.overlap(&q.b) > 4.0
                && !f.b.contains(&q.b, 0.5)
            {
                out.push(format!(
                    "{ctx}: {} {:?} painted over the floating {:?}",
                    q.kind.to_lowercase(),
                    q.id,
                    f.id
                ));
            }
        }
    }
    // Each view's image fills its frame (an image left over from another
    // window size shows small, or in the wrong frame).
    for im in d.of("Image") {
        let (cx, cy) = im.b.centre();
        let frame = d.probes.iter().find(|f| {
            f.kind == "Panel"
                && f.id.starts_with("frame-")
                && cx > f.b.x
                && cx < f.b.right()
                && cy > f.b.y
                && cy < f.b.bottom()
        });
        match frame {
            None => out.push(format!("{ctx}: image {:?} is in no view frame", im.id)),
            Some(f) if !f.b.contains(&im.b, 2.0) || im.b.w < f.b.w - 4.0 => out.push(format!(
                "{ctx}: image {:?} {:?} does not fill its frame {:?}",
                im.id, im.b, f.b
            )),
            Some(_) => {}
        }
    }
    for o in d.of("Overlay") {
        for im in d.of("Image") {
            if o.b.overlap(&im.b) > 0.0 {
                out.push(format!("{ctx}: {:?} covers {:?}", o.id, im.id));
            }
        }
    }
    out
}

/// Bright pixels in the gutters: outside every panel, image, region and
/// floating element, only the ground and its faint grid may show.
fn lint_pixels(d: &Dump, shot: &vb_render::Image, ctx: &str) -> Vec<String> {
    let allowed: Vec<R> = d
        .probes
        .iter()
        .filter(|p| {
            matches!(
                p.kind.as_str(),
                "Panel" | "Float" | "Image" | "Region" | "Overlay" | "Tip" | "Scroll" | "Clip"
            )
        })
        .map(|p| R {
            x: p.b.x - 1.0,
            y: p.b.y - 1.0,
            w: p.b.w + 2.0,
            h: p.b.h + 2.0,
        })
        // macOS draws its own window buttons over the title bar's corner
        // (traffic lights at 14, 9: three 12 px circles 20 px apart).
        .chain(cfg!(target_os = "macos").then_some(R { x: 6.0, y: 2.0, w: 72.0, h: 26.0 }))
        .collect();
    let (w, h) = (shot.width as usize, shot.height as usize);
    let mut n = 0usize;
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let m = shot.rgba[i].max(shot.rgba[i + 1]).max(shot.rgba[i + 2]);
            if m <= 70 {
                continue;
            }
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            if allowed
                .iter()
                .any(|r| fx >= r.x && fx < r.right() && fy >= r.y && fy < r.bottom())
            {
                continue;
            }
            n += 1;
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    if n > 4 {
        vec![format!(
            "{ctx}: {n} bright pixels in the gutters, within x {x0}..{x1}, y {y0}..{y1}"
        )]
    } else {
        Vec::new()
    }
}

/// Breathing room inside buttons, read from the pixels: the box of
/// everything drawn inside a button (text, icon, dots — probed or not)
/// against the button's visible frame.
///
/// The button's own colour is the median of a ring just inside its
/// border; "ink" is any pixel inside the border that differs from it. A
/// button with no frame of its own (no border, no fill: a clickable area
/// in a card) is measured against the panel it sits in instead.
///
/// Text needs more room at its sides than an icon: a label closer than
/// 10 px to its button's edge reads as crammed.
const ROOM_TEXT: f32 = 10.0;
const ROOM_ICON: f32 = 6.0;
const ROOM_Y: f32 = 5.0;

#[derive(Debug, Clone, Copy)]
struct Room {
    l: f32,
    r: f32,
    t: f32,
    b: f32,
    /// Measured against the enclosing panel (the button has no frame).
    panel: bool,
    /// The ink is wider than tall, like a line of text.
    text: bool,
}

/// Median colour of the pixels at `ring` px from the box's edge (negative:
/// outside), corners left out.
fn ring_colour(shot: &vb_render::Image, b: &R, ring: i32) -> Option<[i32; 3]> {
    let (x0, y0) = (
        b.x.ceil() as i32 - ring.min(0).abs(),
        b.y.ceil() as i32 - ring.min(0).abs(),
    );
    let (x1, y1) = (
        b.right().floor() as i32 + ring.min(0).abs(),
        b.bottom().floor() as i32 + ring.min(0).abs(),
    );
    let d = ring.max(0);
    let (w, h) = (shot.width as i32, shot.height as i32);
    let mut v = [Vec::new(), Vec::new(), Vec::new()];
    let mut push = |x: i32, y: i32| {
        if x < 0 || y < 0 || x >= w || y >= h {
            return;
        }
        let k = ((y * w + x) * 4) as usize;
        for (c, ch) in v.iter_mut().enumerate() {
            ch.push(shot.rgba[k + c] as i32);
        }
    };
    let corner = 6;
    for x in x0 + corner..x1 - corner {
        push(x, y0 + d);
        push(x, y1 - 1 - d);
    }
    for y in y0 + corner..y1 - corner {
        push(x0 + d, y);
        push(x1 - 1 - d, y);
    }
    if v[0].is_empty() {
        return None;
    }
    Some(v.map(|mut c| {
        c.sort_unstable();
        c[c.len() / 2]
    }))
}

fn colour_diff(a: [i32; 3], b: [i32; 3]) -> i32 {
    (0..3).map(|k| (a[k] - b[k]).abs()).max().unwrap()
}

/// Room around the ink of one button, or None when nothing is drawn in
/// it (or it is hidden under something painted later).
fn room(d: &Dump, shot: &vb_render::Image, i: usize) -> Option<Room> {
    let p = &d.probes[i];
    let win = R {
        x: 0.0,
        y: 0.0,
        w: shot.width as f32,
        h: shot.height as f32,
    };
    let v = p.b.intersect(&p.m).intersect(&win);
    // Only whole, visible buttons big enough to hold something.
    if v.w + 0.5 < p.b.w || v.h + 0.5 < p.b.h || p.b.w < 10.0 || p.b.h < 10.0 {
        return None;
    }
    // Something floating painted later over it (menus, cards, tooltips).
    let covered = d.probes[i + 1..].iter().any(|q| {
        matches!(q.kind.as_str(), "Panel" | "Float" | "Overlay" | "Tip")
            && q.b.overlap(&p.b) > 0.0
            && !q.b.contains(&p.b, 0.5)
    });
    if covered {
        return None;
    }
    let inset = 2;
    let bg = ring_colour(shot, &p.b, inset)?;
    // Probes sit inside the border: the border is the ring just outside.
    let edge = ring_colour(shot, &p.b, -1)?;
    let framed = match ring_colour(shot, &p.b, -3) {
        Some(out) => colour_diff(edge, out) > 10 || colour_diff(bg, out) > 10,
        None => true,
    };
    let (x0, y0) = (p.b.x.ceil() as i32, p.b.y.ceil() as i32);
    let (x1, y1) = (p.b.right().floor() as i32, p.b.bottom().floor() as i32);
    let w = shot.width as i32;
    let px = |x: i32, y: i32| {
        let k = ((y * w + x) * 4) as usize;
        [
            shot.rgba[k] as i32,
            shot.rgba[k + 1] as i32,
            shot.rgba[k + 2] as i32,
        ]
    };
    // Inside the 1 px border and its antialiasing; corners (radius ≤ 6)
    // are left out.
    let corner = 6;
    let inside = |x: i32, y: i32| {
        let (dx, dy) = ((x - x0).min(x1 - 1 - x), (y - y0).min(y1 - 1 - y));
        dx >= inset && dy >= inset && !(dx < corner && dy < corner)
    };
    let (mut ix0, mut iy0, mut ix1, mut iy1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for y in y0..y1 {
        for x in x0..x1 {
            if !inside(x, y) {
                continue;
            }
            if colour_diff(px(x, y), bg) > 48 {
                ix0 = ix0.min(x);
                iy0 = iy0.min(y);
                ix1 = ix1.max(x);
                iy1 = iy1.max(y);
            }
        }
    }
    if ix0 > ix1 {
        return None;
    }
    let frame = if framed {
        p.b
    } else {
        // The smallest panel holding the button.
        d.panels()
            .filter(|q| q.b.contains(&p.b, 0.5))
            .min_by(|a, b| (a.b.w * a.b.h).total_cmp(&(b.b.w * b.b.h)))?
            .b
    };
    Some(Room {
        l: ix0 as f32 - frame.x,
        r: frame.right() - (ix1 + 1) as f32,
        t: iy0 as f32 - frame.y,
        b: frame.bottom() - (iy1 + 1) as f32,
        panel: !framed,
        // One line of text: wide and low (a tile with a number over its
        // name is held to the icon rule).
        text: (ix1 - ix0) as f32 > 1.6 * (iy1 - iy0) as f32 && iy1 - iy0 < 16,
    })
}

fn lint_room(d: &Dump, shot: &vb_render::Image, ctx: &str) -> Vec<String> {
    let mut out = Vec::new();
    let report = std::env::var_os("VB_LINT_ROOM").is_some();
    for (i, p) in d.probes.iter().enumerate() {
        if p.kind != "Button" {
            continue;
        }
        let Some(r) = room(d, shot, i) else {
            continue;
        };
        let within = if r.panel { "its panel" } else { "its frame" };
        if report {
            eprintln!(
                "room\t{ctx}\t{}\t{:.0}x{:.0}\t{within}\tl {:.0} r {:.0} t {:.0} b {:.0}",
                p.id, p.b.w, p.b.h, r.l, r.r, r.t, r.b
            );
        }
        let side = if r.text { ROOM_TEXT } else { ROOM_ICON };
        if r.l.min(r.r) < side || r.t.min(r.b) < ROOM_Y {
            out.push(format!(
                "{ctx}: button {:?} ({:.0}×{:.0}) too tight in {within}: {:.0} px left, {:.0} right, {:.0} top, {:.0} bottom",
                p.id, p.b.w, p.b.h, r.l, r.r, r.t, r.b
            ));
        }
    }
    out
}

// --- The app, driven through voxelbase ctl -----------------------------

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct App {
    /// The app's `voxelbase ctl` socket: every input goes through it.
    sock: PathBuf,
    shot: PathBuf,
    probe: PathBuf,
    /// The window's size now (`resize_to` keeps it; `resize` does not).
    size: std::cell::Cell<(u32, u32)>,
    /// Where the pointer is, and whether the left button is held.
    pointer: std::cell::Cell<(f32, f32)>,
    held: std::cell::Cell<bool>,
    /// Modifiers held down (`hold`), sent with every pointer event.
    mods: std::cell::RefCell<String>,
    /// What the last settle saw, and since when it had held still; any
    /// input forgets it. A settle with nothing done since then goes on
    /// counting the stillness instead of waiting it out again.
    still: std::cell::RefCell<Option<(String, Instant)>>,
    _app: Kill,
}

fn scratch(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("vb-lint-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// Interface languages: Chinese is the default; English labels run
/// longer, so every screen is checked in both.
const LANGS: [&str; 2] = ["zh", "en"];

/// Window sizes to check. `VB_LINT_QUICK=1` (`run.sh --quick`) keeps only
/// the smallest, where most cut-offs happen; both languages still run.
fn sizes<const N: usize>(all: [(u32, u32); N]) -> Vec<(u32, u32)> {
    let quick = std::env::var("VB_LINT_QUICK").is_ok_and(|v| !v.is_empty() && v != "0");
    if !quick {
        return all.to_vec();
    }
    all.into_iter()
        .min_by_key(|(w, h)| w * h)
        .into_iter()
        .collect()
}

/// A scratch directory whose settings pick `lang`.
fn scratch_lang(name: &str, lang: &str) -> PathBuf {
    let p = scratch(&format!("{name}-{lang}"));
    let cfg = p.join("config");
    std::fs::create_dir_all(&cfg).unwrap();
    let code = if lang == "en" { "en" } else { "zh-CN" };
    std::fs::write(
        cfg.join("interface.json"),
        format!("{{\"language\": \"{code}\", \"collab\": true}}\n"),
    )
    .unwrap();
    p
}

impl App {
    fn launch(size: (u32, u32), args: &[&str], dir: &Path) -> Self {
        Self::launch_env(size, args, dir, &[])
    }

    fn launch_env(size: (u32, u32), args: &[&str], dir: &Path, env: &[(&str, &str)]) -> Self {
        let _t = timed("launch");
        let probe = dir.join("probe.tsv");
        let _ = std::fs::remove_file(&probe);
        // Unix socket paths are short: in the temp folder, by process and test.
        let sock = std::env::temp_dir().join(format!(
            "vbl-{}-{}.sock",
            std::process::id(),
            dir.file_name().map(|n| n.to_string_lossy().chars().rev().take(24).collect::<String>()).unwrap_or_default()
        ));
        let _ = std::fs::remove_file(&sock);
        collab_on(&dir.join("config"));
        let app = Kill(
            Command::new(env!("CARGO_BIN_EXE_voxelbase"))
                .args(["--ctl", "--size", &format!("{}x{}", size.0, size.1)])
                .args(args)
                .env("VOXELBASE_CTL", &sock)
                // Behind, unfocused: the person at the machine keeps it.
                .env("VOXELBASE_BACKGROUND", "1")
                .env("XDG_RUNTIME_DIR", dir)
                .env("VOXELBASE_CONFIG", dir.join("config"))
                // The CPU renderer is the reference for pixels (board GPU3D).
                .env("VOXELBASE_3D", "cpu")
                .env("VOXELBASE_CACHE", dir.join("cache"))
                .env("VOXELBASE_PROBE", &probe)
                .env("VOXELBASE_REDUCED_MOTION", "1")
                // A panic in the app shows where it came from.
                .env("RUST_BACKTRACE", "1")
                .envs(env.iter().copied())
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .spawn()
                .expect("voxelbase"),
        );
        let a = App {
            sock,
            shot: dir.join("shot.png"),
            probe,
            size: std::cell::Cell::new(size),
            pointer: std::cell::Cell::new((0.0, 0.0)),
            held: std::cell::Cell::new(false),
            mods: std::cell::RefCell::new(String::new()),
            still: std::cell::RefCell::new(None),
            _app: app,
        };
        // The socket answers once the window is up.
        let t = Instant::now();
        while vb_app::ctl_wire::send(&a.sock, vec!["version".into()], |_| {}).is_err() {
            assert!(t.elapsed() < Duration::from_secs(30), "the app did not answer on its ctl socket");
            sleep(Duration::from_millis(100));
        }
        a.rest();
        a
    }

    /// One `voxelbase ctl` command; it must answer.
    fn ctl(&self, words: &[&str]) -> vb_app::ctl_wire::Response {
        let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
        let r = vb_app::ctl_wire::send(&self.sock, words.clone(), |_| {})
            .unwrap_or_else(|e| panic!("ctl {words:?}: {e:?}"));
        assert!(r.code != 1, "ctl {words:?}: {}", r.text);
        r
    }

    /// An `input` command at the pointer's place, with the held modifiers.
    fn input(&self, what: &str, rest: &[&str]) {
        self.still.take();
        let (x, y) = self.pointer.get();
        let (x, y) = (format!("{}", x.round()), format!("{}", y.round()));
        let mods = self.mods.borrow().clone();
        let mut words = vec!["input", what, x.as_str(), y.as_str()];
        words.extend_from_slice(rest);
        if !mods.is_empty() {
            words.extend_from_slice(&["--mods", mods.as_str()]);
        }
        self.ctl(&words);
    }

    fn move_to(&self, x: f32, y: f32) {
        self.pointer.set((x, y));
        if self.held.get() {
            self.input("move", &["--held"]);
        } else {
            self.input("move", &[]);
        }
    }

    /// Press the left button where the pointer is.
    fn press(&self) {
        self.held.set(true);
        self.input("down", &[]);
    }

    /// Let the left button go where the pointer is.
    fn release(&self) {
        self.held.set(false);
        self.input("up", &[]);
    }

    /// Hold a modifier (`cmd`, `shift`, `ctrl`, `alt`) for what follows.
    fn hold(&self, m: &str) {
        let mut mods = self.mods.borrow_mut();
        if !mods.split('+').any(|x| x == m) {
            if !mods.is_empty() {
                mods.push('+');
            }
            mods.push_str(m);
        }
    }

    fn let_go(&self) {
        self.mods.borrow_mut().clear();
    }

    fn resize(&self, width: u32, height: u32) {
        self.still.take();
        self.ctl(&["window", "size", &width.to_string(), &height.to_string()]);
    }

    /// Another window size for the same app, as if it had been opened at
    /// it: the pointer rests in the new place and the screen settles.
    /// Lets a test check every size without starting the app again.
    fn resize_to(&self, size: (u32, u32)) -> Dump {
        self.size.set(size);
        let mut d = self.after(|a| {
            a.resize(size.0, size.1);
            a.rest();
        });
        // Under the whole suite the new size can take a few frames.
        for _ in 0..10 {
            if (d.window.0 - size.0 as f32).abs() < 1.0 && (d.window.1 - size.1 as f32).abs() < 1.0 {
                break;
            }
            d = self.after(|a| a.rest());
        }
        d
    }

    /// The pointer where it reveals nothing (bottom of the inspector).
    fn rest(&self) {
        let (w, h) = self.size.get();
        self.move_to(w as f32 - 140.0, h as f32 - 60.0);
    }

    /// A key as the tests name it (X keysyms: `Escape`, `ctrl+z`, `grave`),
    /// sent as the platform's: the primary modifier is ⌘ on macOS.
    fn key(&self, k: &str) {
        self.still.take();
        self.ctl(&["input", "key", &key_name(k)]);
    }

    fn click(&self, x: f32, y: f32) {
        self.pointer.set((x, y));
        self.input("click", &[]);
    }

    fn right_click(&self, x: f32, y: f32) {
        self.pointer.set((x, y));
        self.input("click", &["--right"]);
    }

    fn double_click(&self, x: f32, y: f32) {
        self.pointer.set((x, y));
        self.input("click", &["--double"]);
    }

    /// `n` wheel steps up over (x, y).
    fn wheel_up(&self, x: f32, y: f32, n: u32) {
        self.pointer.set((x, y));
        self.input("wheel", &[&n.to_string()]);
    }

    /// `n` wheel steps down over (x, y).
    fn wheel_down(&self, x: f32, y: f32, n: u32) {
        self.pointer.set((x, y));
        self.input("wheel", &[&format!("-{n}")]);
    }

    fn read(&self) -> String {
        std::fs::read_to_string(&self.probe).unwrap_or_default()
    }

    /// The frame once it has stopped changing.
    /// Press at `from`, move to `to` in steps, release.
    fn drag(&self, from: (f32, f32), to: (f32, f32)) {
        self.move_to(from.0, from.1);
        self.press();
        for k in 1..=8 {
            let t = k as f32 / 8.0;
            self.move_to(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        }
        self.release();
    }

    /// Pick a layout from the header's layout bar (layouts have no keys):
    /// point at the bar, let it open, click the layout's glyph.
    fn pick_layout(&self, name: &str) -> bool {
        let Some(bar) = self.settle().button("layout-bar").map(|p| p.b) else {
            return false;
        };
        let (x, y) = (bar.x + bar.w - 12.0, bar.y + bar.h * 0.5);
        // (Not `rest()`: that moves the pointer away and the bar shuts.)
        let d = self.after(|a| a.move_to(x, y));
        let Some(g) = d.button(&format!("layout-{name}")).map(|p| p.b) else {
            return false;
        };
        let (gx, gy) = g.centre();
        self.click(gx, gy);
        true
    }

    fn settle(&self) -> Dump {
        let t = Instant::now();
        let mut last = self.read();
        let mut since = match self.still.take() {
            Some((seen, at)) if seen == last => at,
            _ => Instant::now(),
        };
        let mut moving = String::new();
        while t.elapsed() < Duration::from_secs(20) {
            if !last.is_empty() && since.elapsed() > Duration::from_millis(400) {
                break;
            }
            sleep(Duration::from_millis(60));
            let now = self.read();
            if now != last {
                if timing_on() {
                    moving = now
                        .lines()
                        .zip(last.lines())
                        .find(|(a, b)| a != b)
                        .map(|(a, b)| format!("{b}  →  {a}"))
                        .unwrap_or_default();
                }
                last = now;
                since = Instant::now();
            }
        }
        // VB_LINT_TIMING=1: where the waiting goes (a screen that never
        // holds still costs the whole 20 s).
        if timing_on() {
            eprintln!("timing settle {:.2}; last change: {moving}", t.elapsed().as_secs_f64());
        }
        let d = parse(&last);
        assert!(!d.probes.is_empty(), "no probes recorded");
        self.still.replace(Some((last, since)));
        d
    }

    /// The window's pixels now (logical pixels, as the probes).
    fn capture(&self) -> vb_render::Image {
        let _t = timed("capture");
        let path = self.shot.display().to_string();
        self.ctl(&["shot", &path]);
        vb_render::Image::load_png(&self.shot).expect("capture")
    }

    /// The settled frame, checked: probes and pixels.
    fn check(&self, ctx: &str) -> Vec<String> {
        let d = self.settle();
        let mut out = lint(&d, ctx);
        let shot = self.capture();
        // A tooltip can come between the dump and the picture (the pointer
        // left resting on a row that just arrived under it): the pixels are
        // checked against what was there when they were taken.
        let d = self.settle();
        out.extend(lint_pixels(&d, &shot, ctx));
        out.extend(lint_room(&d, &shot, ctx));
        out
    }

    /// Do something, then the settled frame.
    fn after(&self, act: impl FnOnce(&App)) -> Dump {
        self.still.take();
        act(self);
        self.still.take();
        sleep(Duration::from_millis(120));
        self.settle()
    }
}

/// An X keysym chord (`ctrl+shift+z`, `Escape`, `grave`) as a ctl key
/// (`cmd-shift-z`, `escape`, `` ` ``). `ctrl` and `super` are the platform's
/// primary modifier: ⌘ on macOS, Ctrl elsewhere.
fn key_name(k: &str) -> String {
    let primary = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    k.split('+')
        .map(|p| match p {
            "ctrl" | "super" => primary.to_string(),
            "Escape" => "escape".into(),
            "Return" => "enter".into(),
            "BackSpace" => "backspace".into(),
            "Tab" => "tab".into(),
            "grave" => "`".into(),
            "semicolon" => ";".into(),
            "equal" => "=".into(),
            "plus" => "+".into(),
            "minus" => "-".into(),
            "backslash" => "\\".into(),
            "bracketleft" => "[".into(),
            "bracketright" => "]".into(),
            "Up" | "Down" | "Left" | "Right" | "Home" | "End" => p.to_ascii_lowercase(),
            other => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// VB_LINT_TIMING=1: how long a step took, written when it ends.
struct Timed(&'static str, Instant);

fn timing_on() -> bool {
    std::env::var_os("VB_LINT_TIMING").is_some_and(|v| !v.is_empty())
}

fn timed(what: &'static str) -> Timed {
    Timed(what, Instant::now())
}

impl Drop for Timed {
    fn drop(&mut self) {
        if timing_on() {
            eprintln!("timing {} {:.2}", self.0, self.1.elapsed().as_secs_f64());
        }
    }
}

/// Something that opens a panel, menu or input.
type Opener = Box<dyn Fn(&App)>;

fn enabled() -> bool {
    if std::env::var_os("VB_GUI_TEST").is_none() {
        eprintln!("skipping UI lint (set VB_GUI_TEST=1: opens real windows, behind)");
        return false;
    }
    true
}

fn report(problems: Vec<String>) {
    let mut p = problems;
    p.sort();
    p.dedup();
    assert!(p.is_empty(), "{} UI problems:\n{}", p.len(), p.join("\n"));
}

/// Inspector pages present in a frame.
fn pages(d: &Dump) -> Vec<String> {
    d.of("Button")
        .filter(|p| p.id.starts_with("page-"))
        .map(|p| p.id.clone())
        .collect()
}

/// Lint the current state, every tool, and every inspector page open.
fn sweep(app: &App, ctx: &str, problems: &mut Vec<String>) {
    let d = app.settle();
    problems.extend(app.check(&format!("{ctx} · rest")));
    for (key, tool) in [
        ("b", "brush"),
        ("a", "adaptive"),
        ("g", "geodesic"),
        ("o", "grow"),
        ("i", "shrink"),
        ("f", "fill"),
        ("p", "lasso"),
        ("v", "navigate"),
    ] {
        app.after(|a| a.key(key));
        problems.extend(app.check(&format!("{ctx} · tool {tool}")));
    }
    // 3D off: its room goes to the images (Empty 01 B).
    app.after(|a| {
        a.key("s");
        a.rest();
    });
    problems.extend(app.check(&format!("{ctx} · 3D off")));
    app.after(|a| a.key("s"));
    for page in pages(&d) {
        let Some(b) = d.button(&page).map(|p| p.b) else {
            continue;
        };
        let (x, y) = b.centre();
        app.after(|a| {
            a.click(x, y);
            a.rest();
        });
        problems.extend(app.check(&format!("{ctx} · {page} open")));
        // A page's folded options, unfolded.
        if let Some(b) = app.settle().button("tool-more").map(|p| p.b) {
            let (x, y) = b.centre();
            app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            problems.extend(app.check(&format!("{ctx} · {page} all options")));
            app.after(|a| {
                a.click(x, y);
                a.rest();
            });
        }
        app.after(|a| a.key("Escape"));
    }
    // The workspace menu and the command palette.
    if let Some(b) = app.settle().button("workspace-menu").map(|p| p.b) {
        let (x, y) = b.centre();
        app.after(|a| {
            a.click(x, y);
            a.rest();
        });
        problems.extend(app.check(&format!("{ctx} · workspace menu")));
        app.after(|a| a.key("Escape"));
    }
    app.after(|a| a.key("ctrl+k"));
    problems.extend(app.check(&format!("{ctx} · palette")));
    app.after(|a| a.key("Escape"));
}

fn phantom_lang(size: (u32, u32), test: &str, lang: &str) -> (App, PathBuf) {
    // One directory per test, size and language: tests run in parallel.
    let dir = scratch_lang(&format!("{test}-{}x{}", size.0, size.1), lang);
    let app = App::launch(size, &["--phantom"], &dir);
    (app, dir)
}

// --- Tests --------------------------------------------------------------

#[test]
fn lint_rules_catch_what_they_should() {
    // Pure check of the rules on hand-written frames (no window needed).
    let frame = "window\t200\t100\n\
        Panel\tframe-0\t39\t60\t52\t40\t0\t0\t200\t100\n\
        Text\tcut\t150\t10\t80\t12\t0\t0\t200\t100\n\
        Text\tok\t10\t10\t20\t12\t0\t0\t200\t100\n\
        Clip\tpath\t10\t40\t50\t12\t10\t40\t50\t12\n\
        Text\tlong path\t10\t40\t90\t12\t10\t40\t50\t12\n\
        Button\ttight\t100\t60\t30\t16\t0\t0\t200\t100\n\
        Text\tSAVE\t101\t62\t28\t12\t0\t0\t200\t100\n\
        Scroll\tlist\t0\t50\t100\t20\t0\t50\t100\t20\n\
        Text\tbelow\t5\t75\t40\t10\t0\t50\t100\t20\n\
        Text\twide\t5\t55\t140\t10\t0\t50\t100\t20\n\
        Scroll\trows\t110\t20\t80\t20\t110\t20\t80\t20\n\
        Clip\tentities\t115\t35\t40\t12\t115\t35\t40\t5\n\
        Text\thalf path\t115\t35\t70\t12\t115\t35\t40\t5\n\
        Overlay\ttoast\t0\t80\t50\t20\t0\t0\t200\t100\n\
        Image\timage-axial\t40\t70\t50\t30\t0\t0\t200\t100\n\
        click\ttight\t2\n";
    let d = parse(frame);
    assert_eq!(d.clicks["tight"], 2);
    let p = lint(&d, "t");
    let has = |s: &str| p.iter().any(|x| x.contains(s));
    assert!(has("\"cut\" outside the window"), "{p:?}");
    assert!(!has("\"ok\""), "{p:?}");
    assert!(!has("long path"), "clipping on purpose is fine: {p:?}");
    assert!(has("too tight around \"SAVE\""), "{p:?}");
    assert!(has("\"toast\" covers \"image-axial\""), "{p:?}");
    assert!(!has("\"below\""), "scrolled out of view is fine: {p:?}");
    assert!(
        !has("half path"),
        "a clipped row half scrolled out is fine: {p:?}"
    );
    assert!(
        has("\"wide\" cut off"),
        "cut at the side of a scroll area: {p:?}"
    );
    assert_eq!(p.len(), 4, "{p:?}");
}

#[test]
fn images_fill_their_frames() {
    // An image left over from a smaller window (it once showed after the
    // compact screen) is caught.
    let stale = "window\t400\t300\n\
        Panel\tframe-0\t10\t10\t200\t150\t0\t0\t400\t300\n\
        Image\timage-Axial\t11\t36\t90\t60\t0\t0\t400\t300\n";
    let q = lint(&parse(stale), "t");
    assert!(
        q.iter().any(|x| x.contains("does not fill its frame")),
        "{q:?}"
    );
    let fine = "window\t400\t300\n\
        Panel\tframe-0\t10\t10\t200\t150\t0\t0\t400\t300\n\
        Image\timage-Axial\t11\t36\t198\t123\t0\t0\t400\t300\n";
    assert!(lint(&parse(fine), "t").is_empty());
}

#[test]
fn room_and_floats_are_read_right() {
    // A 100×40 frame: a framed button (border at x 9 and 90) with a
    // label 4 px from its left inner edge, and a framed icon button.
    let (w, h) = (100u32, 40u32);
    let mut rgba = vec![8u8; (w * h * 4) as usize];
    let mut put = |x: u32, y: u32, v: u8| {
        let k = ((y * w + x) * 4) as usize;
        rgba[k..k + 3].fill(v);
        rgba[k + 3] = 255;
    };
    for y in 9..31 {
        for x in 9..91 {
            let border = x == 9 || x == 90 || y == 9 || y == 30;
            put(x, y, if border { 60 } else { 20 });
        }
    }
    // "Text": 60 px wide, 8 px high, starting 4 px inside.
    for y in 16..24 {
        for x in 14..74 {
            put(x, y, 230);
        }
    }
    let shot = vb_render::Image {
        width: w,
        height: h,
        rgba,
    };
    let frame = "window\t100\t40\n\
        Button\tsave\t10\t10\t80\t20\t0\t0\t100\t40\n";
    let d = parse(frame);
    let r = room(&d, &shot, 0).expect("ink found");
    assert!(!r.panel && r.text, "{r:?}");
    assert_eq!((r.l, r.r), (4.0, 16.0), "{r:?}");
    let p = lint_room(&d, &shot, "t");
    assert!(
        p.iter()
            .any(|x| x.contains("\"save\"") && x.contains("too tight")),
        "{p:?}"
    );

    // A timeline painted after the workspace menu covers it.
    let frame = "window\t200\t100\n\
        Float\tworkspace-menu\t10\t10\t80\t60\t0\t0\t200\t100\n\
        Text\tReturn\t20\t50\t40\t12\t0\t0\t200\t100\n\
        Panel\ttimeline\t0\t60\t200\t30\t0\t0\t200\t100\n";
    let p = lint(&parse(frame), "t");
    assert!(
        p.iter()
            .any(|x| x.contains("\"timeline\" painted over the floating \"workspace-menu\"")),
        "{p:?}"
    );
    assert!(!p.iter().any(|x| x.contains("\"Return\" painted")), "{p:?}");
}

#[test]
fn timeline_controls_cannot_escape_their_panel() {
    let frame = "window\t700\t100\n\
        Panel\ttimeline\t0\t0\t500\t80\t0\t0\t700\t100\n\
        Region\ttimeline-dots\t14\t48\t470\t24\t0\t0\t700\t100\n\
        Button\tplay\t14\t12\t24\t24\t0\t0\t700\t100\n\
        Button\tshow-menu\t282\t12\t70\t24\t0\t0\t700\t100\n\
        Region\ttimeline-legend\t370\t12\t160\t24\t0\t0\t700\t100\n\
        Button\tto-segment\t615\t12\t70\t24\t0\t0\t700\t100\n\
        Text\tSEGMENT\t625\t18\t50\t12\t0\t0\t700\t100\n";
    let problems = lint(&parse(frame), "4d");
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("to-segment")));
    assert!(problems.iter().any(|p| p.contains("timeline-legend")));
}

/// The phantom in one window per language, every state at every size
/// (the window resized, not opened again), then in Chinese the checks
/// that need the same window: the macOS half tile, zoom buttons that stay
/// put, every button answering and toggles coming back.
fn the_phantom_window(lang: &str) {
    if !enabled() {
        return;
    }
    let mut problems = Vec::new();
    let all = sizes([
        (1440, 900),
        (1200, 820),
        (1024, 700),
        (880, 620),
        (1920, 1080),
    ]);
    let (app, _dir) = phantom_lang(all[0], "states", lang);
    for size in all {
        app.resize_to(size);
        sweep(
            &app,
            &format!("phantom {}x{} {lang}", size.0, size.1),
            &mut problems,
        );
    }
    if lang == "zh" {
        app.resize_to((1200, 882));
        problems.extend(macos_half_tile_size_keeps_the_workspace(&app));
        app.resize_to((1200, 820));
        problems.extend(zoom_controls_stay_put(&app));
        app.after(|a| a.key("0"));
        app.resize_to((1440, 900));
        problems.extend(buttons_answer_and_toggles_come_back(&app));
    }
    report(problems);
}

#[test]
fn the_phantom_window_zh() {
    the_phantom_window("zh");
}

#[test]
fn the_phantom_window_en() {
    the_phantom_window("en");
}

#[test]
fn busy_states() {
    if !enabled() {
        return;
    }
    // Computing layers, meshing, thickness: pinned at 62 % so their dot
    // bars and labels stay on screen long enough to check, with layers on.
    let mut problems = Vec::new();
    // One window per language, resized through the sizes.
    let all = sizes([(1440, 900), (1024, 700), (880, 620)]);
    for lang in LANGS {
        let dir = scratch_lang("busy", lang);
        let app = App::launch_env(
            all[0],
            &["--phantom"],
            &dir,
            &[("VOXELBASE_PROBE_PROGRESS", "0.62")],
        );
        app.after(|a| a.key("y"));
        for &size in &all {
            app.resize_to(size);
            sweep(
                &app,
                &format!("busy {}x{} {lang}", size.0, size.1),
                &mut problems,
            );
        }
    }
    report(problems);
}

#[test]
fn the_start_screen() {
    if !enabled() {
        return;
    }
    let mut problems = Vec::new();
    // One window per language, resized through the sizes; the small
    // window's checks follow in the Chinese one.
    let all = sizes([(1440, 900), (880, 620)]);
    for lang in LANGS {
        let dir = scratch_lang("start", lang);
        let app = App::launch(all[0], &[], &dir);
        for &size in &all {
            let ctx = format!("start {}x{} {lang}", size.0, size.1);
            let d = app.resize_to(size);
            for id in ["st-folder", "st-file"] {
                if d.button(id).is_none() {
                    problems.push(format!("{ctx}: missing {id}"));
                }
            }
            if d.button("st-phantom").is_some() {
                problems.push(format!("{ctx}: exposed internal phantom fixture"));
            }
            problems.extend(lint(&d, &ctx));
            // The background moves, so the gutters are not checked here;
            // the room in its buttons is.
            problems.extend(lint_room(&d, &app.capture(), &ctx));
            // The settings menu from the footer (the start page has no
            // rail); no "Return to Start" there.
            if let Some(b) = d.button("workspace-menu").map(|p| p.b) {
                let (x, y) = b.centre();
                let m = app.after(|a| {
                    a.click(x, y);
                    a.rest();
                });
                if m.of("Float").all(|p| p.id != "workspace-menu") {
                    problems.push(format!("{ctx}: the footer's ⋯ opened no settings menu"));
                }
                if m.button("wm-start").is_some() {
                    problems.push(format!("{ctx}: Return to Start on the start page"));
                }
                problems.extend(lint(&m, &format!("{ctx} · settings")));
                app.after(|a| a.key("Escape"));
            } else {
                problems.push(format!("{ctx}: no settings menu in the footer"));
            }
        }
        if lang == "zh" {
            app.resize_to((1200, 800));
            problems.extend(a_small_start_window_keeps_its_open_buttons(&app));
        }
    }
    report(problems);
}

/// From 1200 × 800 down to small start windows: the open buttons stay,
/// the details go, and they come back when it grows (part of the start
/// screen's window).
fn a_small_start_window_keeps_its_open_buttons(app: &App) -> Vec<String> {
    let mut problems = Vec::new();
    for (width, height) in [(400, 420), (660, 620), (880, 500)] {
        let small = |d: &Dump| {
            d.of("Region").any(|p| p.id == "start-left")
                && !d
                    .of("Region")
                    .any(|p| p.id == "compact-screen" || p.id == "start-footer")
                && !d.panels().any(|p| p.id == "start-recent")
        };
        let mut d = app.after(|a| a.resize(width, height));
        // Under the whole suite the new size can take a few frames.
        for _ in 0..10 {
            if small(&d) {
                break;
            }
            d = app.after(|a| a.rest());
        }
        let ctx = format!("small start {width}x{height}");
        problems.extend(lint(&d, &ctx));
        if !small(&d) {
            problems.push(format!(
                "{ctx}: expected the start layout with details hidden"
            ));
        }
        let mut buttons: Vec<_> = d.of("Button").map(|p| p.id.as_str()).collect();
        buttons.sort_unstable();
        if buttons != ["st-file", "st-folder"] {
            problems.push(format!("{ctx}: unexpected buttons {buttons:?}"));
        }
    }
    let mid = app.after(|a| a.resize(830, 620));
    if !mid
        .panels()
        .any(|p| p.id == "start-recent" && p.m.contains(&p.b, 1.0))
        || !mid.of("Region").any(|p| p.id == "start-left")
        || mid.button("st-folder").is_none_or(|p| p.b.x > 40.0)
    {
        problems.push("startup columns lost their anchors during the resize".into());
    }
    let d = app.after(|a| a.resize(1200, 800));
    if !d.panels().any(|p| p.id == "start-recent") {
        problems.push("full start screen did not return after growing".into());
    }
    problems
}

#[test]
fn transitions_hold_their_shape() {
    if !enabled() {
        return;
    }
    // Scene changes held at a few moments (VOXELBASE_FREEZE_TRANSITION):
    // whatever is half-way in or out still obeys the rules.
    let mut problems = Vec::new();
    let fixture_dir = scratch("transition-image");
    let image = fixture_dir.join("fixture.nii.gz");
    let (volume, _) = vb_core::synthetic::mp2rage_phantom();
    vb_core::nifti::write_volume(&image, &volume).unwrap();
    for t in ["0.1", "0.2", "0.3", "0.45"] {
        let dir = scratch(&format!("enter-{t}"));
        vb_app::recent::touch(&dir.join("config/recent.json"), &image, vb_app::now_secs()).unwrap();
        let env = [
            ("VOXELBASE_REDUCED_MOTION", "0"),
            ("VOXELBASE_FREEZE_TRANSITION", t),
        ];
        let app = App::launch_env((1440, 900), &[], &dir, &env);
        let d = app.settle();
        let Some(b) = d.button("recent-0").map(|p| p.b) else {
            problems.push("no recent image on the start screen".into());
            continue;
        };
        let (x, y) = b.centre();
        let d = app.after(|a| {
            a.click(x, y);
            a.rest();
        });
        problems.extend(lint(&d, &format!("enter at {t} s")));
        drop(app);

        let dir = scratch(&format!("leave-{t}"));
        let app = App::launch_env((1440, 900), &["--phantom"], &dir, &env);
        let d = app.settle();
        let Some(m) = d.button("workspace-menu").map(|p| p.b) else {
            problems.push("no workspace menu".into());
            continue;
        };
        let (x, y) = m.centre();
        let d = app.after(|a| {
            a.click(x, y);
            a.rest();
        });
        let Some(r) = d.button("wm-start").map(|p| p.b) else {
            problems.push("no return-to-start item".into());
            continue;
        };
        let (x, y) = r.centre();
        let d = app.after(|a| {
            a.click(x, y);
            a.rest();
        });
        problems.extend(lint(&d, &format!("leave at {t} s")));
    }
    report(problems);
}

/// A FreeSurfer surface: a UV sphere of radius `r` about `c` (the same
/// vertices whatever `r`, so its shapes blend).
fn write_fs_sphere(path: &Path, c: [f32; 3], r: f32) {
    let (rings, segs) = (12u32, 24u32);
    let mut v = vec![[c[0], c[1], c[2] + r]];
    for i in 1..rings {
        let t = std::f32::consts::PI * i as f32 / rings as f32;
        for j in 0..segs {
            let p = 2.0 * std::f32::consts::PI * j as f32 / segs as f32;
            v.push([c[0] + r * t.sin() * p.cos(), c[1] + r * t.sin() * p.sin(), c[2] + r * t.cos()]);
        }
    }
    v.push([c[0], c[1], c[2] - r]);
    let last = v.len() as u32 - 1;
    let at = |i: u32, j: u32| 1 + (i - 1) * segs + j % segs;
    let mut f = Vec::new();
    for j in 0..segs {
        f.push([0, at(1, j), at(1, j + 1)]);
        f.push([last, at(rings - 1, j + 1), at(rings - 1, j)]);
    }
    for i in 1..rings - 1 {
        for j in 0..segs {
            f.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
            f.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
        }
    }
    let mut b = vec![0xFF, 0xFF, 0xFE];
    b.extend_from_slice(b"created by test\n\n");
    b.extend_from_slice(&(v.len() as i32).to_be_bytes());
    b.extend_from_slice(&(f.len() as i32).to_be_bytes());
    for p in &v {
        for x in p {
            b.extend_from_slice(&x.to_be_bytes());
        }
    }
    for t in &f {
        for x in t {
            b.extend_from_slice(&x.to_be_bytes());
        }
    }
    std::fs::write(path, b).unwrap();
}

/// Issue #44 (boards FsShapes, SurfLayers 02 A, 04 A): only lh.pial
/// opened, all five words are on the SURFACE strip and the hover names
/// the files beside; a click on hollow SPHERE lays it on, then one on
/// FLAT (no patch beside) projects the sphere and the title says so.
#[test]
fn the_shapes_beside_one_pial_make_the_strip() {
    if !enabled() {
        return;
    }
    let dir = scratch("fs-shapes");
    let surf = dir.join("surf");
    std::fs::create_dir_all(&surf).unwrap();
    for (n, r) in [("lh.pial", 40.0), ("lh.white", 34.0), ("lh.inflated", 46.0), ("lh.sphere", 100.0)] {
        write_fs_sphere(&surf.join(n), [-30.0, 0.0, 0.0], r);
    }
    let pial = surf.join("lh.pial");
    let gallery = std::env::var_os("VB_GALLERY").map(PathBuf::from);
    let mut problems = Vec::new();
    for lang in LANGS {
        let ctx = format!("fs shapes {lang}");
        let run = scratch_lang("fs-shapes", lang);
        let app = App::launch((1360, 935), &[pial.to_str().unwrap()], &run);
        let mut d = app.settle();
        for _ in 0..20 {
            if d.button("page-5").is_some() {
                break;
            }
            d = app.after(|a| a.rest());
        }
        let Some((x, y)) = d.button("page-5").map(|p| p.b.centre()) else {
            problems.push(format!("{ctx}: no 3D page"));
            continue;
        };
        let d = app.after(|a| {
            a.click(x, y);
            a.rest();
        });
        problems.extend(lint(&d, &format!("{ctx} · 3D page")));
        for stop in ["pial", "white", "infl", "sphere", "flat"] {
            if d.button(&format!("d3-fs-{stop}")).is_none() {
                problems.push(format!("{ctx}: no {stop} on the SURFACE strip"));
            }
        }
        // The SURFACE name says on hover where each stop comes from.
        if let Some((x, y)) = d.of("Text").find(|p| p.id == "SURFACE").map(|p| p.b.centre()) {
            let h = app.after(|a| {
                a.move_to(x, y);
                std::thread::sleep(Duration::from_millis(300));
                a.move_to(x + 2.0, y);
                std::thread::sleep(Duration::from_millis(900));
            });
            // A line per stop, keyed by the stop (the files beside them
            // wrap in pieces).
            let tip = h.of("Tip").next().map(|t| t.b);
            for stop in ["PIAL", "WHITE", "INFL", "SPHERE"] {
                if !h.of("Text").any(|p| p.id == stop && tip.is_some_and(|t| t.contains(&p.b, TOL))) {
                    problems.push(format!("{ctx}: the SURFACE hover has no {stop} line"));
                }
            }
            problems.extend(lint(&h, &format!("{ctx} · SURFACE hover")));
            if let Some(out) = &gallery {
                std::fs::create_dir_all(out).unwrap();
                app.capture().save_png(out.join(format!("fs-shapes-tip-{lang}.png"))).unwrap();
            }
        } else {
            problems.push(format!("{ctx}: no SURFACE name"));
        }
        let Some((x, y)) = d.button("d3-fs-sphere").map(|p| p.b.centre()) else {
            continue;
        };
        let d = app.after(|a| {
            a.click(x, y);
            a.rest();
        });
        let Some((x, y)) = d.button("d3-fs-flat").map(|p| p.b.centre()) else {
            continue;
        };
        let d = app.after(|a| {
            a.click(x, y);
            a.rest();
            a.rest();
        });
        if let Some(out) = &gallery {
            app.capture().save_png(out.join(format!("fs-shapes-flat-{lang}.png"))).unwrap();
        }
        problems.extend(lint(&d, &format!("{ctx} · FLAT")));
        let word = if lang == "en" { "FLAT · LH · PROJECTED" } else { "展平 · LH · 投影" };
        if !d.texts().iter().any(|t| t.starts_with(&format!("{word} @"))) {
            problems.push(format!("{ctx}: the title does not say {word}: {:?}", d.texts()));
        }
    }
    report(problems);
}

/// Issue #47: a click on INFL draws the inflated surface without another
/// input in the 3D view, with motion and without.
#[test]
fn a_click_on_a_shape_draws_it() {
    if !enabled() {
        return;
    }
    let dir = scratch("fs-infl");
    let image = dir.join("sub-01_T1w.nii.gz");
    let (img, _) = vb_core::synthetic::mp2rage_phantom();
    vb_core::nifti::write_volume(&image, &img).unwrap();
    let c = img.affine.apply(img.dims.0.map(|n| (n as f64 - 1.0) / 2.0)).map(|x| x as f32);
    let surf = dir.join("surf");
    std::fs::create_dir_all(&surf).unwrap();
    for (n, r) in [("lh.pial", 20.0), ("lh.white", 17.0), ("lh.inflated", 40.0), ("lh.sphere", 60.0)] {
        write_fs_sphere(&surf.join(n), c, r);
    }
    let mut args = vec![image.to_str().unwrap().to_string()];
    for n in ["lh.pial", "lh.white", "lh.inflated", "lh.sphere"] {
        args.push("--mesh".into());
        args.push(surf.join(n).to_str().unwrap().to_string());
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut problems = Vec::new();
    for reduced in ["1", "0"] {
        let ctx = format!("INFL, reduced motion {reduced}");
        let run = scratch_lang(&format!("fs-infl-{reduced}"), "en");
        let app = App::launch_env((1360, 935), &args, &run, &[("VOXELBASE_REDUCED_MOTION", reduced)]);
        let click = |d: &Dump, id: &str| -> Option<Dump> {
            let (x, y) = d.button(id)?.b.centre();
            Some(app.after(|a| {
                a.click(x, y);
                a.rest();
            }))
        };
        let d = app.settle();
        let Some(d) = click(&d, "page-5") else {
            problems.push(format!("{ctx}: no 3D page"));
            continue;
        };
        let d = if d.of("Image").any(|p| p.id == "image-3d") { Some(d) } else { click(&d, "d3-show") };
        let Some(d) = d.and_then(|d| if d.button("d3-source-fs").is_some() { click(&d, "d3-source-fs") } else { Some(d) })
        else {
            problems.push(format!("{ctx}: no 3D switch"));
            continue;
        };
        let Some(view) = d.of("Image").find(|p| p.id == "image-3d").map(|p| p.b) else {
            problems.push(format!("{ctx}: no 3D view"));
            continue;
        };
        let crop = |img: &vb_render::Image| -> Vec<[u8; 4]> {
            let (x0, y0) = (view.x as u32 + 10, view.y as u32 + 30);
            let (w, h) = ((view.w as u32).saturating_sub(20), (view.h as u32).saturating_sub(40));
            (y0..y0 + h).flat_map(|y| (x0..x0 + w).map(move |x| (x, y))).map(|(x, y)| img.pixel(x, y)).collect()
        };
        let before = crop(&app.capture());
        let Some((x, y)) = d.button("d3-fs-infl").map(|p| p.b.centre()) else {
            problems.push(format!("{ctx}: no INFL on the strip"));
            continue;
        };
        // Click INFL, then leave the pointer where it is: no input in 3D.
        app.click(x, y);
        std::thread::sleep(Duration::from_millis(1500));
        let after = crop(&app.capture());
        let changed = before.iter().zip(&after).filter(|(a, b)| a != b).count();
        if changed < before.len() / 50 {
            problems.push(format!("{ctx}: the 3D view did not change after INFL ({changed} of {} pixels)", before.len()));
        }
        if let Some(out) = std::env::var_os("VB_GALLERY").map(PathBuf::from) {
            std::fs::create_dir_all(&out).unwrap();
            app.capture().save_png(out.join(format!("fs-infl-{reduced}.png"))).unwrap();
        }
    }
    report(problems);
}

/// The 3D title's ⋯ is there in the four views, though the 3D pane is
/// never the active slice (issue #43), and opens its menu.
#[test]
fn the_3d_title_offers_its_menu_in_four_views() {
    if !enabled() {
        return;
    }
    for lang in LANGS {
        let (app, _dir) = phantom_lang((1360, 935), "d3-more", lang);
        let (x, y) = app.settle().button("page-5").expect("3D page").b.centre();
        let d = app.after(|a| a.click(x, y));
        let (x, y) = d.button("d3-show").expect("3D switch").b.centre();
        let d = app.after(|a| {
            a.click(x, y);
            a.rest();
        });
        let (x, y) = d.button("d3-more").expect("the 3D title's ⋯").b.centre();
        let d = app.after(|a| {
            a.move_to(x, y);
            a.click(x, y);
        });
        assert!(
            d.panels().any(|p| p.id == "export-3d-menu"),
            "{lang}: the 3D ⋯ opened no menu"
        );
        let d = app.after(|a| a.key("Escape"));
        assert!(
            !d.panels().any(|p| p.id == "export-3d-menu"),
            "{lang}: Escape left the 3D menu open"
        );
    }
}

#[test]
fn topology_statistics_stay_inside_the_qc_panel() {
    let (volume, mut mask) = vb_core::synthetic::mp2rage_phantom();
    mask.data.fill(0);
    for z in (4..70).step_by(6) {
        for y in (4..70).step_by(6) {
            for x in (4..70).step_by(6) {
                mask.set([x, y, z], 1);
            }
        }
    }
    // One large component away from the grid, so the 1331 small ones are
    // islands (QC lists them as issues).
    for z in 4..20 {
        for y in 76..92 {
            for x in 76..92 {
                mask.set([x, y, z], 1);
            }
        }
    }
    if !enabled() {
        let mut viewer = vb_app::Viewer::new(volume, Some(mask));
        let topology = viewer.check_topology();
        assert_eq!(topology.components.len(), 1332);
        assert!(!topology.issues.is_empty());
        assert_eq!(topology.bad_edges, 0);
        assert_eq!(
            topology
                .components
                .iter()
                .filter_map(|c| c.genus)
                .sum::<u32>(),
            0
        );
        return;
    }
    let fixture = scratch("topology-fixture");
    let image = fixture.join("image.nii.gz");
    let labels = fixture.join("labels.nii.gz");
    vb_core::nifti::write_volume(&image, &volume).unwrap();
    vb_core::nifti::write_volume(&labels, &mask).unwrap();
    for lang in LANGS {
        let dir = scratch_lang("topology", lang);
        let app = App::launch(
            (880, 882),
            &[
                image.to_str().unwrap(),
                "--labels",
                labels.to_str().unwrap(),
            ],
            &dir,
        );
        let (x, y) = app.settle().button("page-5").expect("QC tab").b.centre();
        let d = app.after(|a| a.click(x, y));
        // 3D is off by default; the switch in the card's head turns it on
        // without folding the page away (it sits over the fold strip).
        let (x, y) = d.button("d3-show").expect("3D switch").b.centre();
        let d = app.after(|a| {
            a.click(x, y);
            a.rest();
        });
        assert!(
            d.button("d3-show").is_some(),
            "{lang}: the 3D switch folded the page away"
        );
        let (x, y) = d.button("topo-run").expect("topology check").b.centre();
        let d = app.after(|a| {
            a.click(x, y);
            a.rest();
        });
        assert!(
            d.button("issue-0").is_some(),
            "expected a populated QC result"
        );
        // The result row can open below the fold of a short window: scroll
        // the inspector to it, as a reader would, before measuring.
        let (x, y) = d.button("topo-run").expect("topology check").b.centre();
        let d = app.after(|a| {
            a.wheel_down(x, y, 6);
            a.rest();
        });
        let stats = if lang == "en" {
            ["COMPONENTS 1332", "GENUS 0", "BAD EDGES 0"]
        } else {
            ["组件 1332", "亏格 0", "坏边 0"]
        };
        let region = d.of("Region").find(|p| p.id == "qc-topology").unwrap();
        for id in stats {
            let p = d.of("Text").find(|p| p.id == id).expect(id);
            assert!(
                region.b.contains(&p.b, TOL) && p.m.contains(&p.b, TOL),
                "{lang}: {id} exceeds the QC section"
            );
        }
        report(lint(&d, &format!("populated QC {lang}")));
        let (x, y) = d.button("topo-clear").expect("clear check").b.centre();
        let cleared = app.after(|a| a.click(x, y));
        assert!(cleared.button("topo-clear").is_none());
        assert!(cleared.button("issue-0").is_none());
        let checked_again = app.after(|a| a.key("q"));
        assert!(checked_again.button("topo-clear").is_some());
        assert!(checked_again.button("issue-0").is_some());
    }
}

/// From 1200 × 882: half a screen at 660 is the compact screen, the
/// macOS half tile at 756 keeps the workspace (part of the phantom window).
fn macos_half_tile_size_keeps_the_workspace(app: &App) -> Vec<String> {
    let mut problems = Vec::new();
    app.settle();
    let narrow = app.after(|a| a.resize(660, 882));
    if !narrow.of("Region").any(|p| p.id == "compact-screen") {
        problems.push("half tile: 660 × 882 should be the compact screen".into());
    }
    let tiled = app.after(|a| a.resize(756, 882));
    if tiled.of("Region").any(|p| p.id == "compact-screen") {
        problems.push("half tile: 756 × 882 should keep the workspace".into());
    }
    // 1+2: 3D is off until asked for.
    let images = tiled.of("Image").count();
    if images != 3 {
        problems.push(format!("half tile: {images} views, expected 3"));
    }
    problems.extend(lint(&tiled, "macOS half-tile dimensions"));
    problems
}

#[test]
fn a_fold_turns_round_cleanly() {
    if !enabled() {
        return;
    }
    // Motion on: shrink past the limit and straight back (the fold turns
    // round half-way), then shrink and wait, then grow. Each time the
    // screen ends whole: the right screen, images filling their frames.
    let dir = scratch("fold");
    let env = [("VOXELBASE_REDUCED_MOTION", "0")];
    let app = App::launch_env((1200, 800), &["--phantom"], &dir, &env);
    app.settle();
    let mut problems = Vec::new();
    let back = app.after(|a| {
        a.resize(660, 560);
        sleep(Duration::from_millis(90));
        a.resize(1200, 800);
    });
    problems.extend(lint(&back, "turned round"));
    // Three views: 3D is off until asked for.
    if back.of("Region").any(|p| p.id == "compact-screen") || back.of("Image").count() != 3 {
        problems.push("a fold turned round must end on the workspace".into());
    }
    let small = app.after(|a| a.resize(660, 560));
    problems.extend(lint(&small, "folded"));
    if !small.of("Region").any(|p| p.id == "compact-screen") {
        problems.push("a small window must end on the compact screen".into());
    }
    let big = app.after(|a| a.resize(1200, 800));
    problems.extend(lint(&big, "unfolded"));
    if big.of("Image").count() != 3 {
        problems.push("the workspace must come back with its three views".into());
    }
    report(problems);
}

/// Zooming in twelve steps moves none of the zoom buttons (part of the
/// phantom window).
fn zoom_controls_stay_put(app: &App) -> Vec<String> {
    let mut problems = Vec::new();
    let ids = ["zo-0", "zi-0", "zf-0", "zo-1", "zi-1", "zf-1"];
    let first = app.settle();
    let at = |d: &Dump, id: &str| d.button(id).map(|p| (p.b.x, p.b.y));
    let base: Vec<_> = ids.iter().map(|id| at(&first, id)).collect();
    for step in 1..=12 {
        let d = app.after(|a| a.key("equal"));
        problems.extend(lint(&d, &format!("zoom step {step}")));
        for (k, id) in ids.iter().enumerate() {
            let now = at(&d, id);
            if let (Some(a), Some(b)) = (base[k], now)
                && ((a.0 - b.0).abs() > 0.5 || (a.1 - b.1).abs() > 0.5)
            {
                problems.push(format!("zoom step {step}: {id} moved from {a:?} to {b:?}"));
            }
        }
    }
    problems
}

/// Every safe button gets its click, what opens closes with Escape, and
/// a toggle pressed twice leaves the screen as it was (part of the
/// phantom window).
fn buttons_answer_and_toggles_come_back(app: &App) -> Vec<String> {
    let mut problems = Vec::new();
    let d0 = app.settle();
    // Buttons safe to press in any order (no dialogs, no files written).
    let safe = |id: &str| {
        id.starts_with("page-")
            || id.starts_with("zo-")
            || id.starts_with("zi-")
            || id.starts_with("zf-")
            || (id.starts_with("t-") && id != "t-ring")
            || id == "pen"
            || id == "image-card"
            || id == "glyph"
    };
    let ids: Vec<String> = d0
        .of("Button")
        .filter(|p| safe(&p.id))
        .map(|p| p.id.clone())
        .collect();
    if ids.len() < 15 {
        problems.push(format!("buttons: expected the rail, pages and zoom buttons: {ids:?}"));
    }
    for id in &ids {
        let before = app.settle();
        let Some(b) = before.button(id) else { continue };
        let (x, y) = b.b.centre();
        let n0 = before.clicks.get(id).copied().unwrap_or(0);
        // The app may be busy (meshing at start): wait for the count, and
        // try a second time before calling the button dead (a click that
        // races a slow frame can land on the previous layout).
        let mut n1 = n0;
        for _ in 0..2 {
            app.click(x, y);
            let t = Instant::now();
            while n1 <= n0 && t.elapsed() < Duration::from_secs(5) {
                sleep(Duration::from_millis(80));
                n1 = parse(&app.read()).clicks.get(id).copied().unwrap_or(0);
            }
            if n1 > n0 {
                break;
            }
            app.rest();
            sleep(Duration::from_millis(300));
        }
        if n1 <= n0 {
            problems.push(format!(
                "button {id:?} at ({x:.0}, {y:.0}) did not get the click"
            ));
        }
        app.after(|a| {
            a.key("Escape");
            a.key("0");
            a.rest();
        });
    }
    // Escape closes what was opened, back to the same screen.
    let rest = app.after(|a| {
        a.key("Escape");
        a.rest();
    });
    let openers: Vec<(String, Opener)> = {
        let mut v: Vec<(String, Opener)> = vec![
            ("⌘K palette".into(), Box::new(|a: &App| a.key("ctrl+k"))),
            ("note (;)".into(), Box::new(|a: &App| a.key("semicolon"))),
        ];
        for id in pages(&rest) {
            if let Some(b) = rest.button(&id).map(|p| p.b) {
                let (x, y) = b.centre();
                v.push((id, Box::new(move |a: &App| a.click(x, y))));
            }
        }
        v
    };
    for (name, open) in openers {
        let opened = app.after(|a| {
            open(a);
            a.rest();
        });
        problems.extend(lint(&opened, &format!("{name} open")));
        if opened.texts() == rest.texts() {
            problems.push(format!("{name}: opening changed nothing"));
        }
        let back = app.after(|a| a.key("Escape"));
        if back.texts() != rest.texts() {
            problems.push(format!("{name}: Escape did not bring the screen back"));
            app.after(|a| {
                a.key("Escape");
                a.key("Escape");
            });
        }
    }

    // Toggles: twice is the same screen.
    let toggles: Vec<String> = ids
        .iter()
        .filter(|id| {
            id.starts_with("page-")
                || *id == "t-files"
                || *id == "pen"
                || *id == "image-card"
                || *id == "glyph"
        })
        .cloned()
        .collect();
    for id in toggles {
        let before = app.settle();
        let Some(b) = before.button(&id) else {
            continue;
        };
        let (x, y) = b.b.centre();
        app.after(|a| {
            a.click(x, y);
            a.rest();
        });
        let back = app.after(|a| {
            a.click(x, y);
            a.rest();
        });
        if back.texts() != before.texts() {
            let (a, b) = (before.texts(), back.texts());
            let gone: Vec<_> = a.iter().filter(|t| !b.contains(t)).collect();
            let new: Vec<_> = b.iter().filter(|t| !a.contains(t)).collect();
            problems.push(format!(
                "toggle {id:?} twice changed the screen: gone {gone:?}, new {new:?}"
            ));
        }
    }
    problems
}

/// Layers while browsing: a statistical map over the image, the layer card
/// in the pen card's place, 01 LAYERS and 02 CLUSTER, and the file page.
#[test]
fn layers_and_clusters() {
    if !enabled() {
        return;
    }
    use vb_core::{Affine, Dims, Volume};
    let dir = scratch("layers");
    let image = dir.join("sub-01_T1w.nii.gz");
    let (img, _) = vb_core::synthetic::mp2rage_phantom();
    vb_core::nifti::write_volume(&image, &img).unwrap();
    // A coarse z map with two blobs of either sign.
    let dims = Dims([40, 40, 40]);
    let mut z = Volume {
        dims,
        affine: Affine([
            [2.4, 0.0, 0.0, -48.0],
            [0.0, 2.4, 0.0, -48.0],
            [0.0, 0.0, 2.4, -48.0],
            [0.0, 0.0, 0.0, 1.0],
        ]),
        data: vec![0.0f32; dims.len()],
    };
    for zz in 0..40u32 {
        for y in 0..40u32 {
            for x in 0..40u32 {
                let d = |c: [f32; 3]| {
                    let p = [x as f32, y as f32, zz as f32];
                    (0..3).map(|a| (p[a] - c[a]).powi(2)).sum::<f32>()
                };
                let v = 7.0 * (-d([14.0, 20.0, 20.0]) / 18.0).exp()
                    - 5.0 * (-d([27.0, 22.0, 18.0]) / 12.0).exp();
                z.set([x, y, zz], v);
            }
        }
    }
    let stat = dir.join("task-motor_zstat1_with_a_long_contrast_name.nii.gz");
    vb_core::nifti::write_volume(&stat, &z).unwrap();
    let mut problems = Vec::new();
    for (size, lang) in sizes([(1440, 900), (1024, 700)])
        .into_iter()
        .flat_map(|s| LANGS.map(|l| (s, l)))
    {
        let run = scratch_lang(&format!("layers-{}x{}", size.0, size.1), lang);
        let app = App::launch(
            size,
            &[image.to_str().unwrap(), "--overlay", stat.to_str().unwrap()],
            &run,
        );
        let ctx = format!("layers {}x{} {lang}", size.0, size.1);
        // The first launch converts the image into the brick cache: wait
        // for the workspace.
        let mut d = app.settle();
        for _ in 0..20 {
            if d.button("page-11").is_some() {
                break;
            }
            d = app.after(|a| a.rest());
        }
        problems.extend(lint(&d, &format!("{ctx} · rest")));
        if !d.of("Region").any(|p| p.id == "layer-readout") {
            problems.push(format!("{ctx}: no layer card while browsing"));
        }
        for page in ["page-11", "page-12", "page-8"] {
            if let Some(b) = app.settle().button(page).map(|p| p.b) {
                let (x, y) = b.centre();
                let d = app.after(|a| {
                    a.click(x, y);
                    a.rest();
                });
                problems.extend(lint(&d, &format!("{ctx} · {page}")));
                if page == "page-12"
                    && let Some(row) = d.button("cluster-0").map(|p| p.b)
                {
                    let (x, y) = row.centre();
                    let d = app.after(|a| a.click(x, y));
                    problems.extend(lint(&d, &format!("{ctx} · cluster jump")));
                }
            } else {
                problems.push(format!("{ctx}: no {page} tab"));
            }
        }
        // Layer keys: threshold up, sign, edge, map.
        let d = app.after(|a| {
            a.key("t");
            a.key("s");
            a.key("a");
            a.key("c");
            a.rest();
        });
        problems.extend(lint(&d, &format!("{ctx} · after layer keys")));
        // A layer comes off from its row (the × in 01 LAYERS).
        if let Some(b) = app.settle().button("page-11").map(|p| p.b) {
            let (x, y) = b.centre();
            let d = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            match d.button("layer-remove-0").map(|p| p.b) {
                Some(r) => {
                    let (x, y) = r.centre();
                    let d = app.after(|a| {
                        a.click(x, y);
                        a.rest();
                    });
                    if d.button("layer-0").is_some() {
                        problems.push(format!("{ctx}: the layer stayed after ×"));
                    }
                    problems.extend(lint(&d, &format!("{ctx} · layer removed")));
                }
                None => problems.push(format!("{ctx}: no layer-remove-0")),
            }
        }
        // The five arrangements from the layout bar, back to 2×2.
        for name in ["1+3", "SINGLE", "MONTAGE", "PAIR", "2×2"] {
            if !app.pick_layout(name) {
                problems.push(format!("{ctx}: no {name} in the layout bar"));
                continue;
            }
            let d = app.after(|a| a.rest());
            problems.extend(lint(&d, &format!("{ctx} · layout {name}")));
            if d.of("Region").any(|p| p.id == "compact-screen") || d.of("Image").next().is_none() {
                problems.push(format!("{ctx}: layout {name} left the workspace"));
            }
            // 1+3: a small view's strip dropped on the large view swaps
            // them (board MainView B).
            if name == "1+3" {
                let largest = |d: &Dump| {
                    d.of("Image")
                        .max_by(|a, b| (a.b.w * a.b.h).total_cmp(&(b.b.w * b.b.h)))
                        .map(|p| (p.id.clone(), p.b))
                };
                let frame = |d: &Dump, id: &str| d.of("Panel").find(|p| p.id == id).map(|p| p.b);
                match (largest(&d), frame(&d, "frame-1")) {
                    (Some((before, big)), Some(small)) if before != "image-Coronal" => {
                        let after = app.after(|a| {
                            a.drag((small.x + 40.0, small.y + 12.0), big.centre());
                            a.rest();
                        });
                        problems.extend(lint(&after, &format!("{ctx} · views swapped")));
                        // Dragging a strip never moves the crosshair: the
                        // numbers in the cursor readout stay what they were.
                        let numbers = |d: &Dump| {
                            let Some(card) = d
                                .of("Region")
                                .find(|p| p.id == "cursor-readout")
                                .map(|p| p.b)
                            else {
                                return Vec::new();
                            };
                            let mut v: Vec<(f32, f32, String)> = d
                                .of("Text")
                                .filter(|p| p.id.trim().parse::<f32>().is_ok())
                                .filter(|p| {
                                    let (x, y) = p.b.centre();
                                    x >= card.x
                                        && x <= card.x + card.w
                                        && y >= card.y
                                        && y <= card.y + card.h
                                })
                                .map(|p| (p.b.y, p.b.x, p.id.clone()))
                                .collect();
                            v.sort_by(|a, b| (a.0, a.1).partial_cmp(&(b.0, b.1)).unwrap());
                            v.into_iter().map(|(_, _, t)| t).collect::<Vec<_>>()
                        };
                        let (was, now) = (numbers(&d), numbers(&after));
                        if was.len() < 3 {
                            problems
                                .push(format!("{ctx}: no crosshair numbers to compare: {was:?}"));
                        } else if was != now {
                            problems.push(format!(
                                "{ctx}: dragging a strip moved the crosshair: {was:?} → {now:?}"
                            ));
                        }
                        match largest(&after) {
                            Some((id, _)) if id == "image-Coronal" => {}
                            other => problems.push(format!(
                                "{ctx}: dragging CORONAL's strip onto {before} left {other:?} large"
                            )),
                        }
                        // The large frame's strip dropped anywhere on the
                        // column (SwapColumn 01): back in its place there,
                        // the view it replaced large again.
                        // From where the frames rest after the swap; once
                        // more if the drop did not take (the whole suite
                        // can be slow to start a drag).
                        let mut back = app.settle();
                        for _ in 0..2 {
                            let (Some(big), Some(col)) =
                                (frame(&back, "frame-1"), frame(&back, "frame-2"))
                            else {
                                break;
                            };
                            back = app.after(|a| {
                                a.drag(
                                    (big.x + 40.0, big.y + 12.0),
                                    (col.x + col.w * 0.5, col.y + col.h - 6.0),
                                );
                                a.rest();
                            });
                            if largest(&back).is_some_and(|(id, _)| id == before) {
                                break;
                            }
                        }
                        {
                            problems.extend(lint(&back, &format!("{ctx} · back to the column")));
                            match largest(&back) {
                                Some((id, _)) if id == before => {}
                                other => problems.push(format!(
                                    "{ctx}: CORONAL dropped on the column left {other:?} large, not {before}"
                                )),
                            }
                        }
                    }
                    other => problems.push(format!("{ctx}: no views to swap in 1+3: {other:?}")),
                }
            }
            // SINGLE: a dot per view on the strip (SwapColumn 02 B).
            if name == "SINGLE" {
                match d.button("view-dot-sagittal").map(|p| p.b) {
                    Some(b) => {
                        let (x, y) = b.centre();
                        // Pointing at a dot writes its name beside the
                        // dots; nothing on the strip moves.
                        let dots = |d: &Dump| {
                            d.of("Button")
                                .filter(|p| {
                                    p.id.starts_with("view-dot-") || p.id.starts_with("zf-")
                                })
                                .map(|p| (p.id.clone(), p.b.x.round() as i32))
                                .collect::<Vec<_>>()
                        };
                        let still = dots(&d);
                        let over = app.after(|a| a.move_to(x, y));
                        if dots(&over) != still {
                            problems.push(format!(
                                "{ctx}: the strip moved under the pointer: {still:?} → {:?}",
                                dots(&over)
                            ));
                        }
                        let after = app.after(|a| {
                            a.click(x, y);
                            a.rest();
                        });
                        problems.extend(lint(&after, &format!("{ctx} · single sagittal")));
                        if !after
                            .of("Image")
                            .any(|p| p.id == "image-Sagittal" && p.b.w > 0.0)
                        {
                            problems.push(format!("{ctx}: the sagittal dot did not show sagittal"));
                        }
                        if let Some(b) = after.button("view-dot-axial").map(|p| p.b) {
                            let (x, y) = b.centre();
                            app.after(|a| {
                                a.click(x, y);
                                a.rest();
                            });
                        }
                    }
                    None => problems.push(format!("{ctx}: no view dots on the single view")),
                }
            }
            // The neighbour strip on and off again in this arrangement.
            let d = app.after(|a| {
                a.key("k");
                a.rest();
            });
            problems.extend(lint(&d, &format!("{ctx} · layout {name} with strip")));
            app.after(|a| a.key("k"));
        }
    }
    report(problems);
}

/// A DICOM folder: series grouped by study, geometry on each row, rows
/// that cannot be opened in reference grey with one word, a SKIPPED count
/// and a save location beside the folder.
/// Board ThreshOn: a layer dragged onto another hangs under it and cuts
/// it; its 切 takes it out again; two 4D maps show the frame pair list.
#[test]
fn a_layer_hangs_under_another() {
    if !enabled() {
        return;
    }
    use vb_core::{Affine, Dims, Volume};
    let dir = scratch("thresh-on");
    let image = dir.join("sub-01_T1w.nii.gz");
    let (img, _) = vb_core::synthetic::mp2rage_phantom();
    vb_core::nifti::write_volume(&image, &img).unwrap();
    let dims = Dims([40, 40, 40]);
    let affine = Affine([
        [2.4, 0.0, 0.0, -48.0],
        [0.0, 2.4, 0.0, -48.0],
        [0.0, 0.0, 2.4, -48.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);
    let map = |f: &dyn Fn(f32, f32, f32) -> f32| {
        let mut v = Volume {
            dims,
            affine,
            data: vec![0.0f32; dims.len()],
        };
        for z in 0..40u32 {
            for y in 0..40u32 {
                for x in 0..40u32 {
                    v.set([x, y, z], f(x as f32, y as f32, z as f32));
                }
            }
        }
        v
    };
    let blob = |x: f32, y: f32, z: f32, c: [f32; 3], s: f32| {
        (-((x - c[0]).powi(2) + (y - c[1]).powi(2) + (z - c[2]).powi(2)) / s).exp()
    };
    let cope = map(&|x, y, z| 2.0 + 0.1 * x + 20.0 * blob(x, y, z, [14.0, 20.0, 20.0], 30.0));
    let zst = map(&|x, y, z| 7.0 * blob(x, y, z, [14.0, 20.0, 20.0], 18.0));
    let cope_p = dir.join("cope1.nii.gz");
    let z_p = dir.join("zstat1.nii.gz");
    vb_core::nifti::write_volume(&cope_p, &cope).unwrap();
    vb_core::nifti::write_volume(&z_p, &zst).unwrap();
    let frames = |shift: f32| -> Vec<Volume<f32>> {
        (0..8)
            .map(|k| map(&|x, y, z| 6.0 * blob(x, y, z, [10.0 + 2.0 * k as f32 + shift, 20.0, 20.0], 20.0)))
            .collect()
    };
    let a_p = dir.join("statA.nii.gz");
    let b_p = dir.join("statB.nii.gz");
    vb_core::nifti::write_series(&a_p, &frames(0.0), 1.0).unwrap();
    vb_core::nifti::write_series(&b_p, &frames(4.0), 1.0).unwrap();
    let gallery = std::env::var_os("VB_GALLERY").map(PathBuf::from);
    let mut problems = Vec::new();
    for (size, lang) in sizes([(1440, 900)])
        .into_iter()
        .flat_map(|s| LANGS.map(|l| (s, l)))
    {
        let run = scratch_lang(&format!("thresh-{}x{}", size.0, size.1), lang);
        let paths = [&image, &cope_p, &z_p, &a_p, &b_p].map(|p| p.to_str().unwrap().to_string());
        let app = App::launch(
            size,
            &[
                &paths[0], "--overlay", &paths[1], "--overlay", &paths[2], "--overlay",
                &paths[3], "--overlay", &paths[4],
            ],
            &run,
        );
        let ctx = format!("thresh {}x{} {lang}", size.0, size.1);
        let save = |app: &App, name: &str| {
            if let Some(g) = &gallery {
                std::fs::create_dir_all(g).unwrap();
                app.capture()
                    .save_png(g.join(format!("{name}-{lang}.png")))
                    .unwrap();
            }
        };
        let mut d = app.settle();
        for _ in 0..30 {
            if d.button("page-11").is_some() {
                break;
            }
            d = app.after(|a| a.rest());
        }
        if let Some(b) = d.button("page-11").map(|p| p.b) {
            let (x, y) = b.centre();
            d = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
        }
        // Under a full run the layers come in slowly: wait for all four.
        for _ in 0..60 {
            if d.button("layer-3").is_some() {
                break;
            }
            d = app.after(|a| a.rest());
        }
        d = app.settle();
        // zstat1 (layer 1) onto cope1 (layer 0). Under a full run a drag can
        // land while the rows still move: try again, from fresh positions.
        let hang = |app: &App, d: &Dump, from: &str, onto: &str| -> Option<Dump> {
            let mut d = d.clone();
            let lit = format!("layer-on-{}", &onto["layer-".len()..]);
            for _ in 0..3 {
                let f = d.button(from)?.b;
                let o = d.button(onto)?.b;
                app.drag(f.centre(), (o.x + o.w * 0.4, o.y + o.h / 2.0));
                app.rest();
                d = app.settle();
                if d.button(&lit).is_some() {
                    break;
                }
            }
            Some(d)
        };
        match hang(&app, &d, "layer-1", "layer-0") {
            Some(after) => {
                d = after;
                if d.button("layer-on-0").is_none() {
                    problems.push(format!("{ctx}: zstat1 dropped on cope1 does not hang under it"));
                }
                problems.extend(lint(&d, &format!("{ctx} · hung")));
                save(&app, "thresh-hung");
                // Its 切 switches to 限 and back (MaskFD 01): it stays hung.
                if let Some(b) = d.button("layer-on-word-0").map(|p| p.b) {
                    let (x, y) = b.centre();
                    for _ in 0..2 {
                        app.after(|a| {
                            a.click(x, y);
                            a.rest();
                        });
                    }
                    d = app.settle();
                    if d.button("layer-on-0").is_none() {
                        problems.push(format!("{ctx}: 切 / 限 took zstat1 out"));
                    }
                    problems.extend(lint(&d, &format!("{ctx} · switched")));
                }
                // Dragged away, it comes out, in place.
                if let Some(b) = d.button("layer-on-0").map(|p| p.b) {
                    let (x, y) = b.centre();
                    // Left, into the views (down would leave the window).
                    app.drag((x, y), (x - 600.0, y));
                    app.rest();
                    d = app.settle();
                    // The row slides back in place: wait for it to land.
                    for _ in 0..30 {
                        if d.button("layer-on-0").is_none() && d.button("layer-3").is_some() {
                            break;
                        }
                        d = app.after(|a| a.rest());
                    }
                    d = app.settle();
                    if d.button("layer-on-0").is_some() || d.button("layer-3").is_none() {
                        problems.push(format!("{ctx}: dragged away, zstat1 did not come out"));
                    }
                }
            }
            None => problems.push(format!("{ctx}: no layer rows to drag")),
        }
        // statB (layer 3) onto statA (layer 2): the frame pair list.
        if let Some(after) = hang(&app, &d, "layer-3", "layer-2")
            .or_else(|| hang(&app, &app.settle(), "layer-3", "layer-2"))
        {
            d = after;
            if let Some(b) = d.button("layer-2").map(|p| p.b) {
                let (x, y) = b.centre();
                d = app.after(|a| {
                    a.click(x, y);
                    a.rest();
                });
            }
            if d.button("frame-0-0").is_none() || d.button("frame-1-0").is_none() {
                problems.push(format!("{ctx}: no frame pair list for two 4D layers"));
            }
            problems.extend(lint(&d, &format!("{ctx} · frame pairs")));
            save(&app, "thresh-frames");
            if let Some(b) = d.button("frame-1-4").map(|p| p.b) {
                let (x, y) = b.centre();
                d = app.after(|a| {
                    a.click(x, y);
                    a.rest();
                });
                problems.extend(lint(&d, &format!("{ctx} · frame picked")));
                save(&app, "thresh-frame-picked");
            }
        } else {
            problems.push(format!("{ctx}: statB could not be dragged onto statA"));
        }
        drop(app);
    }
    report(problems);
}

#[test]
fn threshold_details_open_and_take_typing() {
    if !enabled() {
        return;
    }
    use vb_core::{Affine, Dims, Volume};
    let dir = scratch("thresh-more");
    let image = dir.join("sub-01_T1w.nii.gz");
    let (img, _) = vb_core::synthetic::mp2rage_phantom();
    vb_core::nifti::write_volume(&image, &img).unwrap();
    let dims = Dims([40, 40, 40]);
    let mut z = Volume {
        dims,
        affine: Affine([
            [2.4, 0.0, 0.0, -48.0],
            [0.0, 2.4, 0.0, -48.0],
            [0.0, 0.0, 2.4, -48.0],
            [0.0, 0.0, 0.0, 1.0],
        ]),
        data: vec![0.0f32; dims.len()],
    };
    for k in 0..40u32 {
        for j in 0..40u32 {
            for i in 0..40u32 {
                let d2 = |c: [f32; 3]| {
                    (i as f32 - c[0]).powi(2) + (j as f32 - c[1]).powi(2) + (k as f32 - c[2]).powi(2)
                };
                let v = 7.0 * (-d2([14.0, 20.0, 20.0]) / 18.0).exp()
                    + 4.0 * (-d2([28.0, 22.0, 20.0]) / 3.0).exp()
                    + 0.6 * (((i * 7 + j * 13 + k * 31) % 17) as f32 / 17.0 - 0.5);
                z.set([i, j, k], v);
            }
        }
    }
    let z_p = dir.join("zstat1.nii.gz");
    vb_core::nifti::write_volume(&z_p, &z).unwrap();
    let gallery = std::env::var_os("VB_GALLERY").map(PathBuf::from);
    let mut problems = Vec::new();
    for (size, lang) in sizes([(1440, 900)])
        .into_iter()
        .flat_map(|s| LANGS.map(|l| (s, l)))
    {
        let run = scratch_lang(&format!("more-{}x{}", size.0, size.1), lang);
        let paths = [&image, &z_p].map(|p| p.to_str().unwrap().to_string());
        let app = App::launch(size, &[&paths[0], "--overlay", &paths[1]], &run);
        let ctx = format!("more {}x{} {lang}", size.0, size.1);
        let save = |app: &App, name: &str| {
            if let Some(g) = &gallery {
                std::fs::create_dir_all(g).unwrap();
                app.capture()
                    .save_png(g.join(format!("{name}-{lang}.png")))
                    .unwrap();
            }
        };
        let mut d = app.settle();
        for _ in 0..30 {
            if d.button("page-11").is_some() {
                break;
            }
            d = app.after(|a| a.rest());
        }
        if let Some(b) = d.button("page-11").map(|p| p.b) {
            let (x, y) = b.centre();
            d = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
        }
        for _ in 0..30 {
            if d.button("thr-more").is_some() {
                break;
            }
            d = app.after(|a| a.rest());
        }
        let Some(word) = d.button("thr-more").map(|p| p.b) else {
            problems.push(format!("{ctx}: no THRESHOLD word to open"));
            continue;
        };
        if d.button("by-1").is_some() || d.button("edge-0").is_some() {
            problems.push(format!("{ctx}: the details show before THRESHOLD is pressed"));
        }
        let (x, y) = word.centre();
        app.click(x, y);
        app.rest();
        d = app.settle();
        // A click lost under the whole suite: once more.
        if d.button("by-1").is_none() {
            for _ in 0..10 {
                d = app.after(|a| a.rest());
                if d.button("by-1").is_some() {
                    break;
                }
            }
            if d.button("by-1").is_none()
                && let Some(w) = d.button("thr-more").map(|p| p.b)
            {
                let (x, y) = w.centre();
                app.click(x, y);
                app.rest();
                d = app.settle();
            }
        }
        for id in ["by-1", "range-1", "edge-1", "outline-1", "min", "grid-1"] {
            if d.button(id).is_none() {
                problems.push(format!("{ctx}: no {id} after THRESHOLD"));
            }
        }
        problems.extend(lint(&d, &format!("{ctx} · open")));
        save(&app, "thresh-more");
        // The number turns into a field; p .001 sets BY to P.
        if let Some(b) = d.button("num-4").map(|p| p.b) {
            let (x, y) = b.centre();
            app.click(x, y);
            // The figure becomes the field (num-4 leaves the probe); keys
            // sent before that would go to the layer (⌫ removes it).
            let mut open = false;
            for _ in 0..30 {
                d = app.after(|_| {});
                if d.button("num-4").is_none() {
                    open = true;
                    break;
                }
            }
            if !open {
                problems.push(format!("{ctx}: the threshold number did not become a field"));
                drop(app);
                continue;
            }
            for _ in 0..8 {
                app.key("BackSpace");
            }
            for k in ["p", "space", "period", "0", "0", "1"] {
                app.key(k);
            }
            d = app.settle();
            problems.extend(lint(&d, &format!("{ctx} · typing")));
            save(&app, "thresh-typing");
            app.key("Return");
            app.rest();
            d = app.settle();
            problems.extend(lint(&d, &format!("{ctx} · typed")));
            save(&app, "thresh-typed");
        } else {
            problems.push(format!("{ctx}: the threshold number cannot be typed"));
        }
        // FIXED brings its ends (the atlas list above can push it down).
        if let Some(b) = into_view(&app, "range-1").button("range-1").map(|p| p.b) {
            let (x, y) = b.centre();
            d = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            if d.button("range-strip").is_none() {
                problems.push(format!("{ctx}: FIXED shows no ends"));
            }
            problems.extend(lint(&d, &format!("{ctx} · fixed")));
            save(&app, "thresh-fixed");
        }
        // MAP (board ColorMaps 01 B): ⋯ opens the list, + NEW the editor.
        let click = |app: &App, id: &str| -> Option<Dump> {
            let b = into_view(app, id).button(id).map(|p| p.b)?;
            let (x, y) = b.centre();
            Some(app.after(|a| {
                a.click(x, y);
                a.rest();
            }))
        };
        // The details fold first so MAP comes up; the list is longer than
        // the card, so the card is wheeled down through it.
        click(&app, "thr-more");
        if click(&app, "map-more").is_none() {
            problems.push(format!("{ctx}: no ⋯ on MAP"));
        } else {
            let want = ["map-list-viridis", "map-edges", "map-rev-1", "map-bands", "map-opacity", "map-new"];
            let mut d = app.settle();
            for _ in 0..20 {
                if d.button("map-list-viridis").is_some() {
                    break;
                }
                d = app.after(|a| a.rest());
            }
            save(&app, "map-list");
            for id in want {
                if d.button(id).is_none() {
                    problems.push(format!("{ctx}: no {id} in the MAP list"));
                }
            }
            problems.extend(lint(&d, &format!("{ctx} · map list")));
            // The probe lists rows the card cuts off too: wheel down to
            // the foot, where + NEW is, before clicking it.
            if let Some((x, y)) = d.button("map-more").map(|p| p.b.centre()) {
                app.after(|a| {
                    a.wheel_down(x - 120.0, y, 15);
                    a.rest();
                });
            }
            let d = app.settle();
            // Scrolled, the cards above are cut by design: only what
            // spills out is a problem.
            let spills = |v: Vec<String>| v.into_iter().filter(|p| !p.contains("cut off"));
            problems.extend(spills(lint(&d, &format!("{ctx} · map list foot"))));
            save(&app, "map-list-foot");
            if let Some(d) = click(&app, "map-new") {
                for id in ["map-stop-0", "map-col-0", "map-edit-save"] {
                    if d.button(id).is_none() {
                        problems.push(format!("{ctx}: no {id} in the map editor"));
                    }
                }
                problems.extend(spills(lint(&d, &format!("{ctx} · map editor"))));
                save(&app, "map-edit");
                if let Some((x, y)) = d.button("map-edit-esc").map(|p| p.b.centre()) {
                    app.after(|a| {
                        a.wheel_down(x, y, 15);
                        a.rest();
                    });
                    save(&app, "map-edit-foot");
                }
                click(&app, "map-edit-esc");
            }
        }
        drop(app);
    }
    report(problems);
}

#[test]
fn a_dicom_folder() {
    if !enabled() {
        return;
    }
    use vb_app::dicom::testdata::{Slice, stack, write};
    let dir = scratch("dicom");
    let root = dir.join("P0142");
    stack(
        &root.join("t1"),
        "1.2.3.2",
        2,
        "t1_mprage_sag_with_a_rather_long_protocol_name",
    );
    stack(&root.join("t2"), "1.2.3.3", 3, "t2_space");
    for (i, o) in ["1\\0\\0\\0\\1\\0", "1\\0\\0\\0\\0\\1"]
        .into_iter()
        .enumerate()
    {
        write(
            &root.join(format!("loc_{i}.dcm")),
            &Slice {
                series: "1.2.3.1",
                number: 1,
                description: "localizer",
                orientation: o,
                instance: i as i32 + 1,
                ..Slice::default()
            },
        );
    }
    write(
        &root.join("report.dcm"),
        &Slice {
            series: "1.2.3.99",
            image: false,
            ..Slice::default()
        },
    );
    let mut problems = Vec::new();
    for (size, lang) in sizes([(1440, 900), (1024, 700)])
        .into_iter()
        .flat_map(|s| LANGS.map(|l| (s, l)))
    {
        let run = scratch_lang(&format!("dicom-{}x{}", size.0, size.1), lang);
        let app = App::launch(size, &[root.to_str().unwrap()], &run);
        let ctx = format!("dicom {}x{} {lang}", size.0, size.1);
        problems.extend(lint(&app.settle(), &format!("{ctx} · rest")));
        let d = open_navigator(&app);
        problems.extend(lint(&d, &format!("{ctx} · navigator")));
        if let Some(row) = d.of("Button").find(|p| p.id == "file-0") {
            let hover = app.after(|a| a.move_to(row.b.x + 20.0, row.b.y + 8.0));
            problems.extend(lint(&hover, &format!("{ctx} · issue row hover")));
        } else {
            problems.push(format!("{ctx}: no first series row"));
        }
    }
    report(problems);
}

#[test]
fn a_bids_folder_and_a_4d_run() {
    if !enabled() {
        return;
    }
    use vb_core::{Affine, Dims, Volume};
    let dir = scratch("bids");
    let root = dir.join("ds-lint");
    let anat = root.join("sub-01/ses-1/anat");
    let func = root.join("sub-01/ses-1/func");
    std::fs::create_dir_all(&anat).unwrap();
    std::fs::create_dir_all(&func).unwrap();
    std::fs::write(
        root.join("dataset_description.json"),
        r#"{"Name": "A long dataset name to see how the header copes with it", "BIDSVersion": "1.8.0"}"#,
    )
    .unwrap();
    let (img, lab) = vb_core::synthetic::mp2rage_phantom();
    vb_core::nifti::write_volume(anat.join("sub-01_ses-1_T1w.nii.gz"), &img).unwrap();
    // A segmentation and a statistic map, to lay on.
    vb_core::nifti::write_volume(anat.join("sub-01_ses-1_desc-aseg_dseg.nii.gz"), &lab).unwrap();
    vb_core::nifti::write_volume(anat.join("sub-01_ses-1_desc-motor_zstat1.nii.gz"), &img).unwrap();
    let dims = Dims([40, 30, 20]);
    let frames: Vec<Volume<f32>> = (0..150)
        .map(|t| {
            let data = (0..dims.len())
                .map(|i| 1000.0 + ((i * 7 + t * 13) % 50) as f32)
                .collect();
            Volume {
                dims,
                affine: Affine::IDENTITY,
                data,
            }
        })
        .collect();
    let bold = func.join("sub-01_ses-1_task-rest_acq-prefrontalverylongname_bold.nii.gz");
    vb_core::nifti::write_series(&bold, &frames, 2.0).unwrap();
    // The run's events and fMRIPrep confounds: two more dot rows.
    std::fs::write(
        func.join("sub-01_ses-1_task-rest_acq-prefrontalverylongname_events.tsv"),
        "onset\tduration\ttrial_type\n10\t20\tfinger_tapping_left\n60\t20\tfinger_tapping_right\n",
    )
    .unwrap();
    let prep = root.join("derivatives/fmriprep/sub-01/ses-1/func");
    std::fs::create_dir_all(&prep).unwrap();
    let fd: String = (0..150)
        .map(|t| {
            format!(
                "{}\n",
                if t == 0 {
                    "n/a".into()
                } else {
                    format!("{:.2}", (t % 37) as f32 / 40.0)
                }
            )
        })
        .collect();
    std::fs::write(
        prep.join(
            "sub-01_ses-1_task-rest_acq-prefrontalverylongname_desc-confounds_timeseries.tsv",
        ),
        format!("framewise_displacement\n{fd}"),
    )
    .unwrap();

    let mut problems = Vec::new();
    for (size, lang) in sizes([(1440, 900), (1024, 700)])
        .into_iter()
        .flat_map(|s| LANGS.map(|l| (s, l)))
    {
        // The data stays in `dir`; each language has its own settings.
        let run = scratch_lang(&format!("bids-{}x{}", size.0, size.1), lang);
        let app = App::launch(size, &[root.to_str().unwrap()], &run);
        let ctx = format!("bids {}x{} {lang}", size.0, size.1);
        problems.extend(lint(&app.settle(), &format!("{ctx} · rest")));
        let mut d = open_navigator(&app);
        // The ⋯ comes with the rows' layout once the folder is read.
        for _ in 0..20 {
            if d.of("Button").any(|p| p.id.starts_with("file-more-")) {
                break;
            }
            d = app.after(|a| a.rest());
        }
        problems.extend(lint(&d, &format!("{ctx} · navigator")));
        // The FILE menu holds still when its submenu opens.
        if let Some(b) = d
            .of("Button")
            .find(|p| p.id.starts_with("file-more-"))
            .map(|p| p.b)
        {
            let (x, y) = b.centre();
            let m = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            let at = |d: &Dump| {
                d.of("Float")
                    .find(|p| p.id == "file-menu")
                    .map(|p| (p.b.x, p.b.y))
            };
            let before = at(&m);
            if let Some(e) = m.button("fm-export").map(|p| p.b) {
                let (x, y) = e.centre();
                let sub = app.after(|a| {
                    a.click(x, y);
                    a.rest();
                });
                problems.extend(lint(&sub, &format!("{ctx} · file menu export")));
                if at(&sub) != before {
                    problems.push(format!(
                        "{ctx}: the file menu moved when its submenu opened: {before:?} → {:?}",
                        at(&sub)
                    ));
                }
            }
            app.after(|a| a.key("Escape"));
            app.settle();
        } else {
            problems.push(format!("{ctx}: no ⋯ on any navigator row"));
        }
        // The segmentation dropdown under the open image (Picks 01):
        // candidates, LOAD and NEW; no "none" row.
        open_subs(&app);
        if let Some(b) = into_view(&app, "seg-pick").button("seg-pick").map(|p| p.b) {
            let (x, y) = b.centre();
            let m = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            problems.extend(lint(&m, &format!("{ctx} · segmentation dropdown")));
            for id in ["seg-0", "seg-x-0", "seg-load", "seg-new"] {
                if m.button(id).is_none() {
                    problems.push(format!("{ctx}: no {id} in the segmentation dropdown"));
                }
            }
            // The first candidate loads it: the row's FILL / LINE / OFF
            // word shows only once one is loaded (SubRows 01 A).
            let (x, y) = into_view(&app, "seg-0").button("seg-0").map_or((x, y), |p| p.b.centre());
            app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            for _ in 0..20 {
                if app.after(|a| a.rest()).button("seg-show").is_some() {
                    break;
                }
            }
        } else {
            problems.push(format!("{ctx}: no segmentation row under the open image"));
        }
        // What is laid on (board "Implicit"): the segmentation outlined,
        // hidden, filled; the runs' coverage on, then off.
        for id in LAID {
            let Some(b) = into_view(&app, id).button(id).map(|p| p.b) else {
                problems.push(format!("{ctx}: no {id}"));
                continue;
            };
            let (x, y) = b.centre();
            let d = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            problems.extend(lint(&d, &format!("{ctx} · {id}")));
        }
        // InstaCorr on the anatomy (board InstaCorr): the CORR row lays the
        // run on; the layer card has a SEED row, the LAYERS page RUN, SEED
        // R, CLEAN and ALIGN; × takes it off and unloads it.
        // CORR sits at the foot of LAYERS (FilesOnly 05).
        if let Some(b) = into_view(&app, "laid-corr")
            .button("laid-corr")
            .map(|p| p.b)
        {
            let (x, y) = b.centre();
            app.after(|a| a.click(x, y));
            let mut laid = false;
            for _ in 0..40 {
                std::thread::sleep(Duration::from_millis(250));
                if app.after(|a| a.rest()).button("layer-card").is_some() {
                    laid = true;
                    break;
                }
            }
            if !laid {
                problems.push(format!("{ctx}: InstaCorr never laid a layer on"));
            }
            let d = app.settle();
            problems.extend(lint(&d, &format!("{ctx} · instacorr")));
            // The card opens LAYERS; already open, it stays as it is.
            if let Some(b) = d.button("layer-card").map(|p| p.b) {
                let (x, y) = b.centre();
                let page = if d.button("corr-radius-0").is_some() {
                    d
                } else {
                    app.after(|a| {
                        a.click(x, y);
                        a.rest();
                    })
                };
                if page.button("corr-radius-0").is_none() {
                    problems.push(format!("{ctx}: no SEED R on the LAYERS page"));
                }
                problems.extend(lint(&page, &format!("{ctx} · instacorr settings")));
            }
            if let Some(b) = into_view(&app, "laid-corr")
                .button("laid-corr")
                .map(|p| p.b)
            {
                let (x, y) = b.centre();
                let off = app.after(|a| {
                    a.click(x, y);
                    a.rest();
                });
                if off.button("corr-radius-0").is_some() {
                    problems.push(format!("{ctx}: InstaCorr still laid on after ×"));
                }
            }
        } else {
            problems.push(format!(
                "{ctx}: no CORR row for an anatomical image with runs"
            ));
        }
        drop(app);

        let app = App::launch(size, &[bold.to_str().unwrap()], &run);
        let ctx = format!("4d {}x{} {lang}", size.0, size.1);
        sweep(&app, &ctx, &mut problems);
        app.after(|a| a.key("grave"));
        let d = app.settle();
        problems.extend(lint(&d, &format!("{ctx} · timeline with file drawer")));
        if let Some(track) = d.of("Region").find(|p| p.id == "timeline-dots") {
            let hover = app.after(|a| a.move_to(track.b.x + 4.0, track.b.y + 4.0));
            problems.extend(lint(&hover, &format!("{ctx} · timeline hover")));
        } else {
            problems.push(format!("{ctx}: timeline track missing"));
        }
        if let Some(b) = d.button("show-menu").map(|p| p.b) {
            let (x, y) = b.centre();
            let m = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            problems.extend(lint(&m, &format!("{ctx} · display menu")));
            if let Some(choice) = m.button("show-frame") {
                let (x, y) = choice.b.centre();
                let frame = app.after(|a| a.click(x, y));
                problems.extend(lint(&frame, &format!("{ctx} · frame display")));
            } else {
                problems.push(format!("{ctx}: no FRAME choice in the display menu"));
                app.after(|a| a.key("Escape"));
            }
        } else {
            problems.push(format!("{ctx}: no display menu button on the timeline"));
        }
        // The time drawer: GRID, TRACE, CARPET, InstaCorr.
        if let Some(b) = app.settle().button("drawer-open").map(|p| p.b) {
            let (x, y) = b.centre();
            let g = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            problems.extend(lint(&g, &format!("{ctx} · drawer grid")));
            for (id, name) in [
                ("drawer-trace", "trace"),
                ("drawer-carpet", "carpet"),
                ("drawer-insta", "insta"),
            ] {
                let Some(b) = app.settle().button(id).map(|p| p.b) else {
                    problems.push(format!("{ctx}: no {id} in the drawer"));
                    continue;
                };
                let (x, y) = b.centre();
                app.after(|a| a.click(x, y));
                // The carpet and InstaCorr compute in the background.
                std::thread::sleep(Duration::from_millis(800));
                let d = app.after(|a| a.rest());
                problems.extend(lint(&d, &format!("{ctx} · drawer {name}")));
            }
            if let Some(b) = app.settle().button("drawer-insta").map(|p| p.b) {
                let (x, y) = b.centre();
                app.after(|a| a.click(x, y));
            }
            if let Some(b) = app.settle().button("drawer-close").map(|p| p.b) {
                let (x, y) = b.centre();
                app.after(|a| a.click(x, y));
            }
        } else {
            problems.push(format!("{ctx}: no drawer chip on the timeline"));
        }
        let d = app.settle();
        if let Some(b) = d.button("to-segment").map(|p| p.b) {
            let (x, y) = b.centre();
            let folded = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            problems.extend(lint(&folded, &format!("{ctx} · timeline folded")));
            if let Some(sample) = folded.button("to-sample") {
                let (x, y) = sample.b.centre();
                app.after(|a| a.click(x, y));
            }
        }
        let before = app.settle();
        let compact = app.after(|a| a.resize(660, 660));
        problems.extend(lint(&compact, &format!("{ctx} · compact")));
        if !compact.of("Region").any(|p| p.id == "compact-screen")
            || compact.of("Image").next().is_some()
            || compact.of("Panel").any(|p| p.id == "timeline")
            || compact.button("to-segment").is_some()
        {
            problems.push(format!(
                "{ctx}: small window must show only the compact screen"
            ));
        }
        let recovered = app.after(|a| a.resize(size.0, size.1));
        problems.extend(lint(&recovered, &format!("{ctx} · restored")));
        if recovered.of("Region").any(|p| p.id == "compact-screen")
            || recovered.of("Image").next().is_none()
            || recovered.button("to-segment").is_none()
            || recovered
                .of("Panel")
                .find(|p| p.id == "timeline")
                .map(|p| p.b)
                != before.of("Panel").find(|p| p.id == "timeline").map(|p| p.b)
        {
            problems.push(format!(
                "{ctx}: enlarging should restore the original workspace and timeline"
            ));
        }
    }
    report(problems);
}

// --- Motion traces (docs/design/motion.md §2.3, step 3) -------------------

/// A window on a manual clock, stepped one sixteenth of a beat at a time.
struct Traced {
    app: App,
    steps: PathBuf,
    n: std::cell::Cell<u64>,
}

/// Values of one frame: element → property → value.
type Frame = std::collections::BTreeMap<String, std::collections::BTreeMap<String, f32>>;

fn frame_of(text: &str) -> (u64, Frame) {
    let mut f = Frame::new();
    let mut step = 0;
    for line in text.lines() {
        let mut parts = line.split('\t');
        match parts.next() {
            Some("anim") => {
                let id = parts.next().unwrap_or("").to_string();
                let e = f.entry(id).or_default();
                for kv in parts {
                    if let Some((k, v)) = kv.split_once('=') {
                        e.insert(k.to_string(), v.parse().unwrap_or(f32::NAN));
                    }
                }
            }
            Some("clock") => step = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0),
            _ => {}
        }
    }
    (step, f)
}

impl Traced {
    fn launch(size: (u32, u32), args: &[&str], dir: &Path) -> Traced {
        let steps = dir.join("steps.txt");
        std::fs::write(&steps, "").unwrap();
        let s = steps.to_string_lossy().to_string();
        let app = App::launch_env(
            size,
            args,
            dir,
            &[
                ("VOXELBASE_CLOCK", "manual"),
                ("VOXELBASE_CLOCK_STEP", &s),
                ("VOXELBASE_REDUCED_MOTION", "0"),
            ],
        );
        Traced {
            app,
            steps,
            n: std::cell::Cell::new(0),
        }
    }

    /// Advance the clock by `secs` and wait for the frame that shows it.
    fn step(&self, secs: f64) -> Frame {
        let n = self.n.get() + 1;
        self.n.set(n);
        let mut text = std::fs::read_to_string(&self.steps).unwrap_or_default();
        text.push_str(&format!("{n} {secs}\n"));
        std::fs::write(&self.steps, text).unwrap();
        let t = Instant::now();
        loop {
            let (step, f) = frame_of(&self.app.read());
            if step >= n && !f.is_empty() {
                return f;
            }
            assert!(
                t.elapsed() < Duration::from_secs(20),
                "frame for step {n} never came"
            );
            sleep(Duration::from_millis(10));
        }
    }

    /// `count` steps of a sixteenth of a beat.
    fn run(&self, count: usize) -> Vec<Frame> {
        // Four steps per sixteenth (1/64 beat): fine enough to tell a fast
        // curve from a jump.
        let quarter = 60.0 / 96.0 / 64.0;
        (0..count * 4).map(|_| self.step(quarter)).collect()
    }
}

/// One line per sixteenth: the values that are not at rest, rounded.
fn trace_text(frames: &[Frame]) -> String {
    let mut out = String::new();
    for (k, f) in frames.iter().step_by(4).enumerate() {
        out.push_str(&format!("{k:02}"));
        for (id, props) in f {
            for (p, v) in props {
                out.push_str(&format!(" {id}.{p}={v:.2}"));
            }
        }
        out.push('\n');
    }
    out
}

/// The largest step a curve takes in `h` of its length (its steepest part).
fn steepest(c: vb_app::ease::Curve, h: f64) -> f64 {
    (0..=1000)
        .map(|i| {
            let x = i as f64 / 1000.0;
            (c.at((x + h).min(1.0)) - c.at(x)).abs()
        })
        .fold(0.0, f64::max)
}

/// How much of a curve's end is within 0.001 of its end value (the tail
/// that looks still), as a fraction of its length.
fn still_tail(c: vb_app::ease::Curve) -> f64 {
    (0..=1000)
        .map(|i| i as f64 / 1000.0)
        .find(|&x| (1.0 - c.at(x)).abs() < 1e-3)
        .map_or(0.0, |x| 1.0 - x)
}

/// Rule M2 (the measured length matches the card) and M5 (no jumps) on a
/// trace stepped every 1/64 beat. The jump limit is the steepest 1/64 beat
/// of the standard curves over the card's shortest part (a quarter-beat
/// LEAVE), with a quarter more for margin; the length may come short by
/// the still tail of its last SETTLE.
fn trace_rules(name: &str, frames: &[Frame], beats: f64, watch: &[(&str, &str)]) -> Vec<String> {
    use vb_app::ease::{GLIDE, LEAVE, SETTLE};
    let step =
        |c: vb_app::ease::Curve| steepest(c, (1.0 / 64.0) / c.beats.min(beats).max(1.0 / 16.0));
    let limit_o = 1.25
        * [SETTLE, LEAVE, GLIDE]
            .map(step)
            .into_iter()
            .fold(0.0, f64::max) as f32;
    let tail = still_tail(SETTLE) * SETTLE.beats.min(beats);
    let mut out = Vec::new();
    let value = |f: &Frame, id: &str, p: &str| f.get(id).and_then(|e| e.get(p)).copied();
    let mut last_change = 0usize;
    for k in 1..frames.len() {
        for &(id, p) in watch {
            let (Some(a), Some(b)) = (value(&frames[k - 1], id, p), value(&frames[k], id, p))
            else {
                continue;
            };
            if (a - b).abs() > 1e-3 {
                last_change = k;
            }
            // A 1/64 beat is 9.8 ms: a third of the way in that time is a
            // jump, not a curve.
            let limit = if matches!(p, "o" | "p" | "fold" | "mark" | "run") {
                limit_o
            } else {
                6.0 * limit_o / 0.34
            };
            if (a - b).abs() > limit {
                out.push(format!(
                    "{name}: {id}.{p} jumps {a:.2} → {b:.2} at 1/64 beat {k} (M5)"
                ));
            }
        }
    }
    let measured = last_change as f64 / 64.0;
    if measured > beats + 1.0 / 16.0 + 1e-9 || measured < beats - tail - 1.0 / 16.0 - 1e-9 {
        out.push(format!(
            "{name}: moves for {measured:.3} beats, its card says {beats:.3} (M2)"
        ));
    }
    out
}

/// Trace problems known and reported (motion.md §5), by their start.
const KNOWN_TRACE: &[&str] = &[];

/// M2 for a loop: the time between two wraps of `id`'s phase matches its
/// card (within `tol` beats beyond the 1/64-beat step).
fn loop_period(name: &str, frames: &[Frame], id: &str, beats: f64, tol: f64) -> Vec<String> {
    let phase: Vec<Option<f32>> = frames
        .iter()
        .map(|f| f.get(id).and_then(|e| e.get("phase")).copied())
        .collect();
    let wraps: Vec<usize> = (1..phase.len())
        .filter(|&k| matches!((phase[k - 1], phase[k]), (Some(a), Some(b)) if b < a - 0.5))
        .collect();
    if wraps.len() < 2 {
        return vec![format!(
            "{name}: {} wraps in {:.2} beats, two needed to measure (its card: one per {beats:.3})",
            wraps.len(),
            frames.len() as f64 / 64.0
        )];
    }
    wraps
        .windows(2)
        .map(|w| (w[1] - w[0]) as f64 / 64.0)
        .find(|p| (p - beats).abs() > tol + 1.0 / 64.0 + 1e-9)
        .map(|p| format!("{name}: one cycle takes {p:.3} beats, its card says {beats:.3} (M2)"))
        .into_iter()
        .collect()
}

fn golden_trace(name: &str, text: &str) -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/motion")
        .join(format!("{name}.trace"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() || !path.exists() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        return Vec::new();
    }
    let want = std::fs::read_to_string(&path).unwrap();
    if want == text {
        return Vec::new();
    }
    let first = want
        .lines()
        .zip(text.lines())
        .position(|(a, b)| a != b)
        .unwrap_or(0);
    vec![format!(
        "{name}: trace differs from tests/motion/{name}.trace from line {first} (UPDATE_GOLDEN=1 to accept)"
    )]
}

/// The scenes of motion.md §2.3 that the shell traces: entering the
/// workspace, the files drawer opening and closing, a page tab, the fold to
/// the compact screen and back (with a turn half-way), and the return to
/// the start screen. Each is stepped on the manual clock; its trace is
/// checked against rules M2 and M5 and kept as a snapshot.
#[test]
fn motion_traces() {
    if !enabled() {
        return;
    }
    use vb_app::motion as m;
    let mut problems = Vec::new();
    let fixture = scratch("trace-image");
    let image = fixture.join("fixture.nii.gz");
    let (volume, _) = vb_core::synthetic::mp2rage_phantom();
    vb_core::nifti::write_volume(&image, &volume).unwrap();
    let dir = scratch("trace");
    vb_app::recent::touch(&dir.join("config/recent.json"), &image, vb_app::now_secs()).unwrap();
    let t = Traced::launch((1440, 900), &[], &dir);
    t.step(0.0);
    let d = t.app.settle();
    let Some(b) = d.button("recent-0").map(|p| p.b) else {
        panic!("no recent image on the start screen");
    };
    let found = std::cell::RefCell::new(Vec::new());
    let scene =
        |name: &str, act: &dyn Fn(&App), card: &m::Spec, watch: &[(&str, &str)], extra: usize| {
            act(&t.app);
            // Let the shell take the input (the clock stands still).
            t.app.settle();
            let frames = t.run((card.beats * 16.0).round() as usize + extra);
            let mut p = found.borrow_mut();
            p.extend(trace_rules(name, &frames, card.beats, watch));
            p.extend(golden_trace(name, &trace_text(&frames)));
            frames
        };
    // Out of the way of everything that answers the pointer (the rest
    // corner is in the inspector's reserve area).
    let park = |a: &App| a.move_to(700.0, 22.0);
    // Start screen loops: the ripples (start.waves) and the wordmark under
    // the pointer (wordmark.hover). A period is the time between wraps.
    let waves = t.run((2.5 * m::START_WAVES.beats * 16.0) as usize);
    problems.extend(loop_period(
        "start.waves",
        &waves,
        "waves",
        m::START_WAVES.beats,
        0.07,
    ));
    problems.extend(golden_trace("start.waves", &trace_text(&waves)));
    if let Some(r) = d.of("Region").find(|p| p.id == "wordmark-big").map(|p| p.b) {
        let (x, y) = r.centre();
        t.app.move_to(x, y);
        t.app.settle();
        let hover = t.run((2.2 * m::WORDMARK_HOVER.beats * 16.0) as usize);
        problems.extend(loop_period(
            "wordmark.hover",
            &hover,
            "wordmark",
            m::WORDMARK_HOVER.beats,
            0.0,
        ));
        park(&t.app);
        t.app.settle();
        if t.step(0.0).contains_key("wordmark") {
            problems.push("wordmark.hover: still cycling after the pointer left".into());
        }
        // Let the letters come back before the scene changes.
        t.run(4);
    } else {
        problems.push("no wordmark on the start screen".into());
    }
    let (x, y) = b.centre();
    let enter = scene(
        "enter",
        &|a: &App| a.click(x, y),
        &m::SCENE_ENTER,
        &[
            ("start-left", "o"),
            ("start-recent", "o"),
            ("header", "o"),
            ("rail", "o"),
            ("inspector", "o"),
            ("footer", "o"),
            ("header", "dy"),
            ("stage", "mark"),
        ],
        4,
    );
    // The new image's ARRIVE plays once, from its first frame on screen.
    let tail = t.run((m::ARRIVE.beats * 16.0) as usize + 4);
    let seen: Vec<usize> = enter
        .iter()
        .chain(&tail)
        .enumerate()
        .filter(|(_, f)| f.contains_key("arrive"))
        .map(|(k, _)| k)
        .collect();
    match (seen.first(), seen.last()) {
        (Some(a), Some(b)) => {
            let len = (b - a + 1) as f64 / 64.0;
            if (len - m::ARRIVE.beats).abs() > 1.0 / 16.0 {
                problems.push(format!(
                    "arrive: plays for {len:.3} beats, its card says {:.3} (M2)",
                    m::ARRIVE.beats
                ));
            }
        }
        _ => problems.push("arrive: the new image's ARRIVE never played".into()),
    }
    scene(
        "files.open",
        &|a: &App| a.key("grave"),
        &m::FILES_OPEN,
        &[("files", "o"), ("files", "run")],
        4,
    );
    scene(
        "files.close",
        &|a: &App| a.key("grave"),
        &m::FILES_CLOSE,
        &[("files", "o"), ("files", "run")],
        4,
    );
    // The image card's rows come closer under the pointer (Views 01 A):
    // only looking, before a brush is picked up.
    {
        let d = t.app.settle();
        if let Some(b) = d.button("image-card").map(|p| p.b) {
            let (x, y) = (b.x + 20.0, b.y + b.h * 0.85);
            scene(
                "card.rows",
                &|a: &App| a.move_to(x, y),
                &m::CARD_ROWS,
                &[("card-rows", "p")],
                4,
            );
            park(&t.app);
            t.app.settle();
        } else {
            problems.push("card.rows: no image card to hover".into());
        }
    }
    // The header's layout bar opens under the pointer (LayoutGlyphs).
    {
        let d = t.app.settle();
        if let Some(b) = d.button("layout-bar").map(|p| p.b) {
            let (x, y) = (b.x + b.w - 12.0, b.y + b.h * 0.5);
            scene(
                "layout.bar",
                &|a: &App| a.move_to(x, y),
                &m::LAYOUT_BAR,
                &[("layout-bar", "p")],
                4,
            );
            park(&t.app);
            t.app.settle();
        } else {
            problems.push("layout.bar: no layout bar in the header".into());
        }
    }
    // 3D turned on and off (D3Reveal 01 A): the 3D card's options open on
    // their spring, shut on a stiffer one; the frames make room (03 A).
    scene(
        "d3.fold",
        &|a: &App| a.key("s"),
        &m::D3_FOLD,
        &[("d3-fold", "p")],
        4,
    );
    t.run(16);
    // Shutting runs on a spring settling in 0.6 of the card's length.
    let shut = m::Spec {
        beats: m::D3_FOLD.beats * 0.6,
        ..m::D3_FOLD
    };
    scene(
        "d3.unfold",
        &|a: &App| a.key("s"),
        &shut,
        &[("d3-fold", "p")],
        4,
    );
    t.run(16);
    // A reading of the cursor card glows under the pointer (readout.glow).
    {
        let d = t.app.settle();
        if let Some(b) = d.of("Region").find(|p| p.id == "readout-x").map(|p| p.b) {
            let (x, y) = b.centre();
            scene(
                "readout.glow",
                &|a: &App| a.move_to(x, y),
                &m::READOUT_GLOW,
                &[("readout-glow", "p")],
                4,
            );
            park(&t.app);
            t.app.settle();
            t.run(48);
        } else {
            problems.push("readout.glow: no x reading on the cursor card".into());
        }
    }
    // A view's strip carried onto the large frame (SwapMotion A): picked
    // up, over a target, put back on nothing, dropped (the frames glide).
    // The clock stands still here: the layout bar opens only as frames
    // are stepped.
    let pick = |name: &str| {
        let Some(bar) = t.app.settle().button("layout-bar").map(|p| p.b) else {
            return false;
        };
        t.app.move_to(bar.x + bar.w - 12.0, bar.y + bar.h * 0.5);
        t.app.settle();
        t.run(48);
        let Some(g) = t
            .app
            .settle()
            .button(&format!("layout-{name}"))
            .map(|p| p.b)
        else {
            return false;
        };
        let (gx, gy) = g.centre();
        t.app.click(gx, gy);
        t.app.settle();
        t.run(48);
        true
    };
    if pick("1+3") {
        park(&t.app);
        let d = t.app.settle();
        let frame = |id: &str| d.of("Panel").find(|p| p.id == id).map(|p| p.b);
        match (frame("frame-0"), frame("frame-1")) {
            (Some(big), Some(small)) if big.w > small.w => {
                let strip = (small.x + 40.0, small.y + 12.0);
                let header = (700.0, 22.0);
                // Put back: carried out over the header and let go.
                t.app.move_to(strip.0, strip.1);
                t.app.press();
                t.app.move_to(strip.0 + 12.0, strip.1 + 6.0);
                t.app.settle();
                t.run(16);
                t.app.move_to(header.0, header.1);
                t.app.settle();
                t.run(4);
                scene(
                    "swap.return",
                    &|a: &App| a.release(),
                    &m::SWAP_RETURN,
                    &[("swap-return", "p")],
                    4,
                );
                t.app.move_to(strip.0, strip.1);
                t.app.press();
                t.app.settle();
                scene(
                    "swap.lift",
                    &|a: &App| a.move_to(strip.0 + 12.0, strip.1 + 6.0),
                    &m::SWAP_LIFT,
                    &[("swap-lift", "p")],
                    4,
                );
                let (cx, cy) = big.centre();
                scene(
                    "swap.target",
                    &|a: &App| a.move_to(cx, cy),
                    &m::SWAP_TARGET,
                    &[("swap-target", "p")],
                    4,
                );
                scene(
                    "swap.glide",
                    &|a: &App| a.release(),
                    &m::SWAP_GLIDE,
                    &[("swap-glide", "p")],
                    8,
                );
                // Back as it was: axial in the large frame.
                let d = t.app.settle();
                let back = d.of("Panel").find(|p| p.id == "frame-0").map(|p| p.b);
                if let Some(b0) = back {
                    t.app.drag((b0.x + 40.0, b0.y + 12.0), (cx, cy));
                    t.run(48);
                }
            }
            _ => problems.push("swap: 1+3 has no large frame".into()),
        }
        park(&t.app);
        t.app.settle();
        if !pick("2×2") {
            problems.push("swap: no 2×2 in the layout bar".into());
        }
        park(&t.app);
        t.app.settle();
        t.run(48);
    } else {
        problems.push("swap: no 1+3 in the layout bar".into());
    }
    // Responses to the pointer: the brush scale's dots, the workspace
    // menu's dots, the reserve area's dots. The brush scale lives on the
    // pen card, which shows once a brush is picked up (Walk 01).
    t.app.after(|a| {
        a.key("b");
        a.rest();
    });
    park(&t.app);
    let d = t.app.settle();
    for (name, id, card, probe) in [
        ("dots.hover", "brush-scale", &m::DOT_HOVER, "dots-hover"),
        ("menu.dots", "workspace-menu", &m::MENU_DOTS, "menu-dots"),
    ] {
        let Some(b) = d.button(id).map(|p| p.b) else {
            problems.push(format!("{name}: no {id} to hover"));
            continue;
        };
        let (x, y) = (b.x + b.w * 0.3, b.y + b.h * 0.5);
        scene(name, &|a: &App| a.move_to(x, y), card, &[(probe, "p")], 4);
        park(&t.app);
        t.app.settle();
        t.run(4);
    }
    if let Some(b) = d.of("Region").find(|p| p.id == "reserve").map(|p| p.b) {
        let (x, y) = (b.x + b.w * 0.5, b.y + b.h * 0.6);
        scene(
            "fill.touch",
            &|a: &App| a.move_to(x, y),
            &m::FILL_TOUCH,
            &[("fill-touch", "p")],
            4,
        );
        park(&t.app);
        t.app.settle();
    } else {
        problems.push("fill.touch: no reserve area".into());
    }
    // A file appears in the open folder: its row settles in (row.arrive).
    // The folder watch runs on real time; the shell clock stands still
    // while it notices.
    std::fs::copy(&image, fixture.join("fixture-2.nii.gz")).unwrap();
    let t0 = Instant::now();
    let mut arrived = false;
    while t0.elapsed() < Duration::from_secs(8) {
        if t.step(0.0).contains_key("rows") {
            arrived = true;
            break;
        }
        sleep(Duration::from_millis(100));
    }
    if arrived {
        let rows = t.run((m::ROW_ARRIVE.beats * 16.0) as usize + 4);
        problems.extend(trace_rules(
            "row.arrive",
            &rows,
            m::ROW_ARRIVE.beats,
            &[("rows", "p")],
        ));
        problems.extend(golden_trace("row.arrive", &trace_text(&rows)));
    } else {
        problems.push("row.arrive: a new file in the folder never arrived as a row".into());
    }
    let d = t.app.settle();
    // The highlight glides between two open pages (opening the first
    // has none).
    if let (Some(a), Some(b)) = (
        d.button("page-5").map(|p| p.b),
        d.button("page-6").map(|p| p.b),
    ) {
        let (x, y) = a.centre();
        scene(
            "page",
            &|app: &App| app.click(x, y),
            &m::PAGE_RISE,
            &[("page", "rise")],
            4,
        );
        let (x, y) = b.centre();
        scene(
            "tab",
            &|a: &App| a.click(x, y),
            &m::TAB_GLIDE,
            &[("tab", "p")],
            4,
        );
    } else {
        found.borrow_mut().push("no QC tab to switch to".into());
    }
    scene(
        "fold",
        &|a: &App| a.resize(660, 660),
        &m::FOLD,
        &[("stage", "fold")],
        4,
    );
    // Waiting on the compact screen (compact.wait): after 1.2 s without
    // input the light fades in over 0.6 s and runs every two beats; any
    // input makes it give way in 0.15 s.
    let wait = t.run((((1.2 + 0.6) / 0.625 + 2.2 * m::COMPACT_WAIT.beats) * 16.0) as usize);
    let o = |f: &Frame| {
        f.get("compact-wait")
            .and_then(|e| e.get("o"))
            .copied()
            .unwrap_or(-1.0)
    };
    let first = wait.iter().position(|f| o(f) > 0.0);
    let full = wait.iter().position(|f| o(f) >= 0.999);
    match (first, full) {
        (Some(a), Some(b)) if (((b - a) as f64 / 64.0) - 0.6 / 0.625).abs() <= 1.0 / 16.0 => {}
        _ => problems.push(format!(
            "compact.wait: fades in over {:?} beats, its card says 0.96",
            first.zip(full).map(|(a, b)| (b - a) as f64 / 64.0)
        )),
    }
    for w in wait.windows(2) {
        if (o(&w[1]) - o(&w[0])).abs() > 0.05 {
            problems.push("compact.wait: its strength jumps (M5)".into());
            break;
        }
    }
    let looping: Vec<Frame> = wait.iter().skip(full.unwrap_or(0)).cloned().collect();
    problems.extend(loop_period(
        "compact.wait",
        &looping,
        "compact-wait",
        m::COMPACT_WAIT.beats,
        0.0,
    ));
    // Any input gives way: the pointer moving over the window.
    t.app.move_to(300.0, 300.0);
    t.app.move_to(330.0, 330.0);
    t.app.settle();
    // The input lands on the first frame; 0.15 s is 15.4 frames after it.
    let away = t.run(5);
    if away.last().is_none_or(|f| o(f) > 0.0) {
        problems.push(format!(
            "compact.wait: does not give way to input within 0.15 s: {:?}",
            away.iter().map(o).collect::<Vec<_>>()
        ));
    }
    scene(
        "unfold",
        &|a: &App| a.resize(1440, 900),
        &m::FOLD,
        &[("stage", "fold")],
        4,
    );
    // Half-way back: the fold turns round from where it is, without a jump.
    t.app.resize(660, 660);
    t.app.settle();
    let half = t.run(((m::FOLD.beats * 16.0) / 2.0).round() as usize);
    t.app.resize(1440, 900);
    t.app.settle();
    let back = t.run((m::FOLD.beats * 16.0).round() as usize + 4);
    let turn: Vec<Frame> = half.into_iter().chain(back).collect();
    for k in 1..turn.len() {
        let f = |i: usize| {
            turn[i]
                .get("stage")
                .and_then(|e| e.get("fold"))
                .copied()
                .unwrap_or(0.0)
        };
        if (f(k) - f(k - 1)).abs() > 0.34 {
            problems.push(format!("fold turn: jumps at sixteenth {k} (M5)"));
        }
    }
    problems.extend(golden_trace("fold.turn", &trace_text(&turn)));
    t.app.settle();
    // Undo: the title strip of the pane that changed flashes a row of
    // dots (revert.flash). Paint one dab on the first pane, undo it.
    let d = t.app.settle();
    if let Some(b) = d.of("Panel").find(|p| p.id == "frame-0").map(|p| p.b) {
        t.app.key("b");
        t.app.click(b.x + b.w * 0.5, b.y + b.h * 0.55);
        t.app.settle();
        park(&t.app);
        scene(
            "revert.flash",
            &|a: &App| a.key("ctrl+z"),
            &m::REVERT,
            &[("revert", "p")],
            4,
        );
        t.app.key("v");
    } else {
        problems.push("revert.flash: no first pane to paint on".into());
    }
    // Save: the cadence plays once (3 beats).
    t.app.key("ctrl+s");
    t.app.settle();
    let cadence = t.run((m::CADENCE.beats * 16.0) as usize + 4);
    problems.extend(trace_rules(
        "cadence",
        &cadence,
        m::CADENCE.beats,
        &[("cadence", "p")],
    ));
    problems.extend(golden_trace("cadence", &trace_text(&cadence)));
    // SAVE goes quiet a quarter beat after the ripple leaves it (SaveKeep
    // 07′ A, save.state); the file's dot blooms white meanwhile.
    problems.extend(trace_rules(
        "save.state",
        &cadence,
        m::SAVE_STATE.beats + 0.25,
        &[("save-state", "p")],
    ));
    // The next file: the old name leaves the header, then the new one
    // arrives on the beat after (crumb.leave, then ARRIVE). Opening runs
    // on real time; the shell clock stands still while it reads.
    t.app.key("ctrl+Down");
    let t0 = Instant::now();
    let mut left = false;
    while t0.elapsed() < Duration::from_secs(8) {
        if t.step(0.0).contains_key("crumb-leave") {
            left = true;
            break;
        }
        sleep(Duration::from_millis(100));
    }
    if left {
        let frames = t.run((m::CRUMB_LEAVE.beats * 16.0) as usize + 4);
        problems.extend(trace_rules(
            "crumb.leave",
            &frames,
            m::CRUMB_LEAVE.beats,
            &[("crumb-leave", "p")],
        ));
        // No silent beat: ARRIVE takes over within a sixteenth.
        let end = frames.iter().rposition(|f| f.contains_key("crumb-leave"));
        let next = frames.iter().position(|f| f.contains_key("arrive"));
        match (end, next) {
            (Some(e), Some(a)) if a > e && a - e <= 4 => {}
            _ => problems.push(format!(
                "crumb.leave: ARRIVE does not follow it on the beat (leave ends {end:?}, arrive starts {next:?})"
            )),
        }
        problems.extend(golden_trace("crumb.leave", &trace_text(&frames)));
        t.run((m::ARRIVE.beats * 16.0) as usize);
    } else {
        problems.push("crumb.leave: ⌘↓ to the next file never played LEAVE".into());
    }
    // The waiting wave passes once every two beats.
    let breath = t.run(64);
    let phase = |f: &Frame| {
        f.get("breath")
            .and_then(|e| e.get("phase"))
            .copied()
            .unwrap_or(0.0)
    };
    let wraps = breath
        .windows(2)
        .filter(|w| phase(&w[1]) < phase(&w[0]) - 0.5)
        .count();
    if wraps != 2 {
        problems.push(format!(
            "breath: {wraps} periods in 4 beats, its card says one per 2 beats"
        ));
    }
    // Idle: after 30 s without input the background starts to drift. A
    // pointer move restarts the idle time first, so the wordmark's idle
    // turn (4 beats into the drift) is still ahead after 31 s.
    t.app.move_to(700.0, 30.0);
    park(&t.app);
    t.app.settle();
    t.step(31.0);
    let drift = t.run(16);
    let secs = |f: &Frame| {
        f.get("drift")
            .and_then(|e| e.get("secs"))
            .copied()
            .unwrap_or(0.0)
    };
    if !(secs(&drift[0]) > 0.0 && secs(drift.last().unwrap()) > secs(&drift[0])) {
        problems.push("drift: the idle drift did not start after 30 s".into());
    }
    // Four beats into the drift the header's wordmark rearranges itself
    // once (wordmark.idle).
    let idle = t.run(((3.0 + m::WORDMARK_IDLE.beats) * 16.0) as usize + 8);
    match idle.iter().position(|f| f.contains_key("wordmark-idle")) {
        Some(0) => problems.push("wordmark.idle: began before the trace (test timing)".into()),
        Some(a) => {
            problems.extend(trace_rules(
                "wordmark.idle",
                &idle[a..],
                m::WORDMARK_IDLE.beats,
                &[("wordmark-idle", "p")],
            ));
            problems.extend(golden_trace("wordmark.idle", &trace_text(&idle[a..])));
        }
        None => problems.push("wordmark.idle: the wordmark never rearranged itself".into()),
    }
    // The +N list (SaveKeep 04 A): an edit here, then back to the file
    // before; the edit stays with its file and SAVE shows +1. The list
    // grows open (save.more), “save all” writes it and the list folds
    // on its stiffer spring.
    let d = t.app.settle();
    if let Some(b) = d.of("Panel").find(|p| p.id == "frame-0").map(|p| p.b) {
        t.app.key("b");
        t.app.click(b.x + b.w * 0.5, b.y + b.h * 0.55);
        t.app.key("v");
        t.app.settle();
        t.app.key("ctrl+Up");
        let t0 = Instant::now();
        let mut more = None;
        while t0.elapsed() < Duration::from_secs(8) {
            t.step(0.0);
            if let Some(b) = t.app.settle().button("save-more").map(|p| p.b) {
                more = Some(b);
                break;
            }
            sleep(Duration::from_millis(100));
        }
        match more {
            Some(b) => {
                t.run((m::ARRIVE.beats * 16.0) as usize);
                let (x, y) = b.centre();
                scene("save.more", &|a: &App| a.click(x, y), &m::SAVE_MORE, &[("save-more", "p")], 4);
                match t.app.settle().button("save-all").map(|p| p.b) {
                    Some(s) => {
                        let (x, y) = s.centre();
                        t.app.click(x, y);
                        t.app.settle();
                        let close = t.run((m::SAVE_MORE.beats * 16.0) as usize + 4);
                        problems.extend(trace_rules(
                            "save.more.close",
                            &close,
                            m::SAVE_MORE.beats * 0.6,
                            &[("save-more", "p")],
                        ));
                        problems.extend(golden_trace("save.more.close", &trace_text(&close)));
                    }
                    None => problems.push("save.more: no “save all” in the list".into()),
                }
            }
            None => problems.push("save.more: no +1 beside SAVE after leaving an edited file".into()),
        }
        park(&t.app);
        t.app.settle();
    } else {
        problems.push("save.more: no first pane to paint on".into());
    }
    // Back to the start screen from the workspace menu.
    let d = t.app.settle();
    if let Some(b) = d.button("workspace-menu").map(|p| p.b) {
        let (x, y) = b.centre();
        t.app.click(x, y);
        t.app.settle();
        let d = t.app.settle();
        if let Some(b) = d.button("wm-start").map(|p| p.b) {
            let (x, y) = b.centre();
            t.app.click(x, y);
            t.app.settle();
            let leave = t.run((m::SCENE_LEAVE.beats * 16.0).round() as usize + 4);
            problems.extend(trace_rules(
                "leave",
                &leave,
                m::SCENE_LEAVE.beats,
                &[
                    ("header", "o"),
                    ("rail", "o"),
                    ("inspector", "o"),
                    ("start-left", "o"),
                    ("start-recent", "o"),
                    ("start-footer", "o"),
                    ("start-footer", "dy"),
                    ("start-recent", "dx"),
                    ("stage", "mark"),
                ],
            ));
            problems.extend(golden_trace("leave", &trace_text(&leave)));
        } else {
            problems.push("no Return to Start in the workspace menu".into());
        }
    } else {
        problems.push("no workspace menu".into());
    }
    // The start screen fades with the window size, reversibly and
    // monotonically (no time involved).
    let mut sizes = String::new();
    let mut last = (f32::INFINITY, f32::INFINITY);
    for w in (680..=900).rev().step_by(20) {
        t.app.resize(w, 900);
        let f = t.step(0.0);
        let r = f.get("start-size").cloned().unwrap_or_default();
        let (a, b) = (
            r.get("reveal").copied().unwrap_or(-1.0),
            r.get("recent").copied().unwrap_or(-1.0),
        );
        sizes.push_str(&format!("{w} reveal={a:.2} recent={b:.2}\n"));
        if a > last.0 + 1e-3 || b > last.1 + 1e-3 {
            problems.push(format!(
                "start size: reveal grows while the window shrinks at {w} px"
            ));
        }
        last = (a, b);
    }
    problems.extend(golden_trace("start.size", &sizes));
    problems.extend(found.into_inner());
    // Breaks known and waiting for the user's decision (motion.md §5).
    problems.retain(|p| {
        let known = KNOWN_TRACE.iter().any(|k| p.starts_with(k));
        if known {
            eprintln!("known (motion.md §5): {p}");
        }
        !known
    });
    report(problems);
}

/// Screenshots of the new states for a person to look at
/// (`VB_GALLERY=<dir>`; not a check).
/// motif.notice: a collaborator's note addressed to me plays the red dot
/// once (2 beats). A server runs in-process; a second client writes the
/// note. The network runs on real time while the shell clock stands still.
#[test]
fn a_note_for_me_plays_notice() {
    if !enabled() {
        return;
    }
    use vb_app::motion as m;
    let fixture = scratch("notice-image");
    let image = fixture.join("fixture.nii.gz");
    let (volume, _) = vb_core::synthetic::mp2rage_phantom();
    vb_core::nifti::write_volume(&image, &volume).unwrap();
    let logs = fixture.join("server");
    let server = vb_sync::ServerHandle::spawn("127.0.0.1:0", Some(logs.clone())).unwrap();
    let url = server.url();
    let dir = scratch("notice");
    let t = Traced::launch(
        (1440, 900),
        &[
            image.to_str().unwrap(),
            "--join",
            &url,
            "--name",
            "me",
            "--journal",
            dir.join("journal").to_str().unwrap(),
        ],
        &dir,
    );
    t.step(0.0);
    // The app's room, from the server's log of it.
    let t0 = Instant::now();
    let room = loop {
        let found = std::fs::read_dir(&logs).ok().and_then(|d| {
            d.flatten().find_map(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                n.split(".v")
                    .next()
                    .filter(|_| n.ends_with(".log"))
                    .map(str::to_string)
            })
        });
        if let Some(r) = found {
            break r;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(20),
            "the app never joined the server"
        );
        sleep(Duration::from_millis(100));
    };
    let ben_key = std::sync::Arc::new(vb_sync::DeviceKey::test_device(77));
    let ben_id = ben_key.author();
    let ben = vb_sync::SyncClient::start(
        vb_sync::ClientOptions::new(&url, &room, "ben", ben_key),
        std::iter::empty(),
        Vec::new(),
    );
    let id = vb_seg::OpId {
        lamport: 1,
        author: ben_id,
    };
    ben.send_note(&vb_seg::NoteDef {
        id,
        stamp: id,
        note: Some(vb_seg::Note {
            at: [0.0; 3],
            text: "look here".into(),
            author_name: "ben".into(),
            created: 0,
            to: Some("me".into()),
            resolved: false,
            resolved_by: None,
            frame: None,
        }),
    });
    let t0 = Instant::now();
    let mut seen = false;
    while t0.elapsed() < Duration::from_secs(20) {
        if t.step(0.0).contains_key("notice") {
            seen = true;
            break;
        }
        sleep(Duration::from_millis(100));
    }
    let mut problems = Vec::new();
    if seen {
        let frames = t.run((m::NOTICE.beats * 16.0) as usize + 4);
        problems.extend(trace_rules(
            "notice",
            &frames,
            m::NOTICE.beats,
            &[("notice", "p")],
        ));
        problems.extend(golden_trace("notice", &trace_text(&frames)));
    } else {
        problems.push("notice: a note addressed to me never played NOTICE".into());
    }
    drop(ben);
    drop(t);
    drop(server);
    report(problems);
}

#[test]
fn gallery() {
    let Some(out) = std::env::var_os("VB_GALLERY").map(PathBuf::from) else {
        return;
    };
    if !enabled() {
        return;
    }
    std::fs::create_dir_all(&out).unwrap();
    let save = |app: &App, name: &str| {
        app.settle();
        app.capture()
            .save_png(out.join(format!("{name}.png")))
            .unwrap();
    };
    // DICOM folder with an issue row, navigator open, 08 page of the issue.
    use vb_app::dicom::testdata::{Slice, stack, write};
    let dir = scratch("gallery-dicom");
    let root = dir.join("P0142");
    stack(&root.join("t1"), "1.2.3.2", 2, "t1_mprage_sag");
    stack(&root.join("t2"), "1.2.3.3", 3, "t2_space");
    for (i, o) in ["1\\0\\0\\0\\1\\0", "1\\0\\0\\0\\0\\1"]
        .into_iter()
        .enumerate()
    {
        write(
            &root.join(format!("loc_{i}.dcm")),
            &Slice {
                series: "1.2.3.1",
                number: 1,
                description: "localizer",
                orientation: o,
                instance: i as i32 + 1,
                ..Slice::default()
            },
        );
    }
    let run = scratch_lang("gallery-dicom-run", "zh");
    let app = App::launch((1440, 900), &[root.to_str().unwrap()], &run);
    app.settle();
    app.after(|a| a.key("grave"));
    save(&app, "dicom-navigator");
    let d = app.settle();
    if let Some(b) = d.button("file-0").map(|p| p.b) {
        let (x, y) = b.centre();
        app.after(|a| a.click(x, y));
        save(&app, "dicom-issue-file-page");
    }
    let d = app.settle();
    if let Some(b) = d.button("file-1").map(|p| p.b) {
        let (x, y) = (b.x + b.w - 15.0, b.y + b.h / 2.0);
        app.after(|a| a.click(x, y));
        let d = app.settle();
        if let Some(e) = d.button("fm-export").map(|p| p.b) {
            let (x, y) = e.centre();
            app.after(|a| a.click(x, y));
        }
        save(&app, "file-menu-export");
    }
    drop(app);
    // Layers: a z map over the phantom, pages and arrangements.
    let dir = scratch("gallery-layers");
    let image = dir.join("sub-01_T1w.nii.gz");
    let (img, _) = vb_core::synthetic::mp2rage_phantom();
    vb_core::nifti::write_volume(&image, &img).unwrap();
    let mut z = img.clone();
    let c = [48.0f32, 48.0, 40.0];
    for (i, v) in z.data.iter_mut().enumerate() {
        let (x, y, k) = (
            (i % 96) as f32,
            ((i / 96) % 96) as f32,
            (i / (96 * 96)) as f32,
        );
        let d = (x - c[0] - 12.0).powi(2) + (y - c[1]).powi(2) + (k - c[2]).powi(2);
        let e = (x - c[0] + 14.0).powi(2) + (y - c[1] - 6.0).powi(2) + (k - c[2]).powi(2);
        *v = 8.0 * (-d / 60.0).exp() - 5.0 * (-e / 40.0).exp();
    }
    let stat = dir.join("task-motor_zstat1.nii.gz");
    vb_core::nifti::write_volume(&stat, &z).unwrap();
    let run = scratch_lang("gallery-layers-run", "zh");
    let app = App::launch(
        (1440, 900),
        &[image.to_str().unwrap(), "--overlay", stat.to_str().unwrap()],
        &run,
    );
    let mut d = app.settle();
    for _ in 0..20 {
        if d.button("page-11").is_some() {
            break;
        }
        d = app.after(|a| a.rest());
    }
    save(&app, "layers-rest");
    for page in ["page-11", "page-12", "page-8"] {
        if let Some(b) = app.settle().button(page).map(|p| p.b) {
            let (x, y) = b.centre();
            app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            save(&app, &format!("layers-{page}"));
        }
    }
    for (pick, name) in [
        ("1+3", "main"),
        ("MONTAGE", "montage"),
        ("PAIR", "pair"),
        ("2×2", "quad"),
    ] {
        app.pick_layout(pick);
        app.after(|a| a.rest());
        save(&app, &format!("layout-{name}"));
    }
    app.after(|a| {
        a.key("k");
        a.rest();
    });
    save(&app, "layout-strip");
    drop(app);
    // The time drawer on a run whose blob follows the task.
    use vb_core::{Affine, Dims, Volume};
    let dir = scratch("gallery-4d");
    let func = dir.join("sub-01/func");
    std::fs::create_dir_all(&func).unwrap();
    std::fs::write(dir.join("dataset_description.json"), r#"{"Name": "g"}"#).unwrap();
    let dims = Dims([40, 40, 20]);
    let frames: Vec<Volume<f32>> = (0..120)
        .map(|t| {
            let on = (t / 10) % 2 == 1;
            let data = (0..dims.len())
                .map(|i| {
                    let (x, y) = ((i % 40) as f32, ((i / 40) % 40) as f32);
                    let r2 = (x - 20.0).powi(2) + (y - 20.0).powi(2);
                    let blob = if r2 < 30.0 && on { 30.0 } else { 0.0 };
                    let brain = if r2 < 300.0 { 800.0 } else { 50.0 };
                    brain + blob + ((i * 7 + t * 13) % 11) as f32
                })
                .collect();
            Volume {
                dims,
                affine: Affine::from_spacing([3.0; 3]),
                data,
            }
        })
        .collect();
    let bold = func.join("sub-01_task-motor_bold.nii.gz");
    vb_core::nifti::write_series(&bold, &frames, 2.0).unwrap();
    let ev: String = (0..6)
        .map(|k| format!("{}\t20\ttap\n", 20 + k * 40))
        .collect();
    std::fs::write(
        func.join("sub-01_task-motor_events.tsv"),
        format!("onset\tduration\ttrial_type\n{ev}"),
    )
    .unwrap();
    let run = scratch_lang("gallery-4d-run", "zh");
    let app = App::launch((1440, 900), &[bold.to_str().unwrap()], &run);
    let mut d = app.settle();
    for _ in 0..30 {
        if d.button("drawer-open").is_some() {
            break;
        }
        d = app.after(|a| a.rest());
    }
    if let Some(b) = d.button("drawer-open").map(|p| p.b) {
        let (x, y) = b.centre();
        app.after(|a| a.click(x, y));
        save(&app, "drawer-grid");
        for (id, name) in [
            ("drawer-trace", "trace"),
            ("drawer-carpet", "carpet"),
            ("drawer-insta", "insta"),
        ] {
            if let Some(b) = app.settle().button(id).map(|p| p.b) {
                let (x, y) = b.centre();
                app.after(|a| a.click(x, y));
                std::thread::sleep(Duration::from_millis(1500));
                app.after(|a| a.rest());
                save(&app, &format!("drawer-{name}"));
            }
        }
    }
}

/// Open the navigator (` toggles it) and wait for its rows. Under a full
/// parallel run a just-launched window can drop the first key, so it is
/// pressed again while the navigator has not come.
fn open_navigator(app: &App) -> Dump {
    let open = |d: &Dump| d.of("Scroll").any(|p| p.id == "nav-tree");
    let mut d = app.settle();
    for _ in 0..3 {
        if open(&d) {
            for _ in 0..40 {
                if d.of("Button").any(|p| p.id.starts_with("file-")) {
                    break;
                }
                d = app.after(|a| a.rest());
            }
            return d;
        }
        d = app.after(|a| {
            a.key("grave");
            a.rest();
        });
        for _ in 0..10 {
            if open(&d) {
                break;
            }
            d = app.after(|a| a.rest());
        }
    }
    d
}

/// Wheel the inspector until button `id` is inside the window (a long
/// LAYERS page scrolls), down or up; the dump after.
fn into_view(app: &App, id: &str) -> Dump {
    let mut d = app.settle();
    for _ in 0..6 {
        let Some(b) = d.button(id).map(|p| p.b) else {
            return d;
        };
        let h = app.size.get().1 as f32;
        let (x, _) = b.centre();
        if b.bottom() > h - 40.0 {
            d = app.after(|a| {
                a.wheel_down(x, h - 200.0, 5);
                a.rest();
            });
        } else if b.y < 60.0 {
            d = app.after(|a| {
                a.wheel_up(x, 300.0, 5);
                a.rest();
            });
        } else {
            return d;
        }
    }
    d
}

/// Show what can be laid on the open image (SEG, coverage): the foot of
/// the LAYERS page (board FilesOnly 05), unless it already shows.
fn open_subs(app: &App) {
    let d = app.settle();
    if d.button("seg-pick").is_some() {
        return;
    }
    // The page button folds an open page: only when LAYERS is not open.
    if d.button("layer-under").is_none()
        && let Some(b) = d.button("page-11").map(|p| p.b)
    {
        let (x, y) = b.centre();
        app.after(|a| a.click(x, y));
    }
    let d = app.settle();
    if d.button("seg-pick").is_none()
        && let Some(b) = d.button("stack-head").map(|p| p.b)
    {
        let (x, y) = b.centre();
        app.after(|a| a.click(x, y));
    }
}

/// The navigator's switches for what is laid on (board "Implicit"), in
/// the order a test clicks them.
const LAID: [&str; 5] = [
    "seg-show",
    "seg-show",
    "seg-show",
    "laid-coverage",
    "laid-coverage",
];

/// Real data stored many ways (`target/real-variants`, made by the vb-core
/// example `real_variants` and mounted by run.sh): the BIDS folder and the
/// what it lets lay on, then each oddly stored file on its own, the anatomy
/// with a long-named z map as a layer.
#[test]
fn real_variants() {
    if !enabled() {
        return;
    }
    let Some(root) = std::env::var_os("VB_REAL_VARIANTS")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
    else {
        eprintln!("real_variants: no VB_REAL_VARIANTS folder, skipped");
        return;
    };
    let mut problems = Vec::new();
    for (size, lang) in sizes([(1440, 900), (1024, 700)])
        .into_iter()
        .flat_map(|s| LANGS.map(|l| (s, l)))
    {
        let run = scratch_lang(&format!("variants-{}x{}", size.0, size.1), lang);
        let ctx = format!("variants {}x{} {lang}", size.0, size.1);
        let app = App::launch(size, &[root.to_str().unwrap()], &run);
        problems.extend(lint(&app.settle(), &format!("{ctx} · rest")));
        let d = app.after(|a| {
            a.key("grave");
            a.rest();
        });
        problems.extend(lint(&d, &format!("{ctx} · navigator")));
        // For a person: the BIDS tree of many sources (VB_GALLERY).
        if let Some(out) = std::env::var_os("VB_GALLERY").map(PathBuf::from) {
            let _ = std::fs::create_dir_all(&out);
            app.capture()
                .save_png(out.join(format!("variants-{}x{}-{lang}.png", size.0, size.1)))
                .unwrap();
            // A row under the pointer: calm, its whole name in the tip.
            let row = app
                .settle()
                .of("Button")
                .filter(|p| {
                    p.id.strip_prefix("file-")
                        .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
                })
                .nth(1)
                .map(|p| p.b);
            if let Some(b) = row {
                // Over the name (the tip answers only there).
                let (x, y) = (b.x + 34.0, b.y + 16.0);
                app.after(|a| a.move_to(x, y));
                std::thread::sleep(Duration::from_millis(1200));
                app.settle();
                app.capture()
                    .save_png(out.join(format!("variants-hover-{lang}.png")))
                    .unwrap();
            }
        }
        open_subs(&app);
        for id in LAID {
            // What can be laid on depends on the image the folder opened.
            let Some(b) = app.settle().button(id).map(|p| p.b) else {
                continue;
            };
            let (x, y) = b.centre();
            let d = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            problems.extend(lint(&d, &format!("{ctx} · {id}")));
        }
    }
    let zstat = root.join(
        "derivatives/glm/sub-01/ses-1/func/sub-01_ses-1_task-rest_acq-prefrontal_space-bold_desc-anteriorVersusPosteriorPrefrontalSignalAfterHighPassFiltering_zstat1.nii.gz",
    );
    let size = sizes([(1024, 700)])[0];
    for rel in [
        "sub-01/ses-2/anat/sub-01_ses-2_acq-lps_T1w.nii.gz",
        "sub-02/ses-1/anat/sub-02_ses-1_acq-oblique_T1w.nii.gz",
        "sub-02/ses-1/anat/sub-02_ses-1_acq-thick_T1w.nii.gz",
        "sub-03/ses-1/anat/sub-03_ses-1_acq-pir_T1w.nii.gz",
        "sub-03/ses-1/anat/sub-03_ses-1_acq-slab_T1w.nii.gz",
    ] {
        for lang in LANGS {
            let short = rel.rsplit('/').next().unwrap();
            let run = scratch_lang(&format!("variant-{short}"), lang);
            let ctx = format!("{short} {lang}");
            let image = root.join(rel);
            let app = App::launch(
                size,
                &[
                    image.to_str().unwrap(),
                    "--overlay",
                    zstat.to_str().unwrap(),
                ],
                &run,
            );
            let d = app.settle();
            problems.extend(lint(&d, &format!("{ctx} · rest")));
            if let Some(b) = d.button("page-11").map(|p| p.b) {
                let (x, y) = b.centre();
                let d = app.after(|a| {
                    a.click(x, y);
                    a.rest();
                });
                problems.extend(lint(&d, &format!("{ctx} · layers")));
            }
        }
    }
    // A prefrontal slab run opens as 1+3, zoomed to the data (Walk 04).
    let bold =
        root.join("sub-01/ses-2/func/sub-01_ses-2_task-rest_acq-prefrontal_run-1_bold.nii.gz");
    for lang in LANGS {
        let run = scratch_lang("variant-slab-run", lang);
        let app = App::launch(size, &[bold.to_str().unwrap()], &run);
        let d = app.settle();
        // 1+3 (1+2 when 3D has nothing to draw, Views 03 A): the side
        // panes' zoom readouts share one column.
        let mut xs: Vec<i64> = d
            .texts()
            .iter()
            .filter_map(|t| {
                let (word, at) = t.rsplit_once(" @")?;
                word.strip_suffix('×')?.parse::<f64>().ok()?;
                at.split(',').next()?.parse().ok()
            })
            .collect();
        xs.sort();
        let column = xs.windows(2).any(|w| w[0] == w[1]) && xs.len() >= 3;
        if !column {
            problems.push(format!("slab run {lang}: did not open as 1+3: {xs:?}"));
        }
        problems.extend(lint(&d, &format!("slab run {lang} · rest")));
    }
    report(problems);
}

/// A researcher's first minutes with real data, one screenshot per step
/// (`VB_GALLERY` and `VB_REAL_VARIANTS`; not a check): the folder, the
/// navigator, a z map added as a layer from the file menu, the layer
/// table, the layer taken off, a run opened, its coverage laid on.
#[test]
fn walkthrough() {
    let (Some(out), Some(root)) = (
        std::env::var_os("VB_GALLERY").map(PathBuf::from),
        std::env::var_os("VB_REAL_VARIANTS").map(PathBuf::from),
    ) else {
        return;
    };
    if !enabled() {
        return;
    }
    std::fs::create_dir_all(&out).unwrap();
    let step = std::cell::Cell::new(0);
    let save = |app: &App, name: &str| {
        app.settle();
        step.set(step.get() + 1);
        app.capture()
            .save_png(out.join(format!("walk-{:02}-{name}.png", step.get())))
            .unwrap();
    };
    // A navigator row by a piece of its file name (`file-{i}` follows the
    // workspace's order); `more` picks its ⋯ instead.
    let ws = vb_app::files::Workspace::scan(&root);
    let row_with = |d: &Dump, needle: &str, more: bool| -> Option<R> {
        let i = ws
            .images
            .iter()
            .position(|e| e.path.to_string_lossy().contains(needle))?;
        let id = if more {
            format!("file-more-{i}")
        } else {
            format!("file-{i}")
        };
        d.button(&id).map(|p| p.b)
    };
    let click = |app: &App, b: R| {
        let (x, y) = b.centre();
        app.after(|a| {
            a.click(x, y);
            a.rest();
        })
    };
    // Chinese, the default.
    {
        let run = scratch_lang("walk", "zh");
        let app = App::launch((1440, 900), &[root.to_str().unwrap()], &run);
        save(&app, "folder");
        let d = app.after(|a| {
            a.key("grave");
            a.rest();
        });
        save(&app, "navigator");
        // The z map: its row's ⋯, then "add as layer".
        if let Some(r) = row_with(&d, "zstat", true) {
            let m = click(&app, r);
            save(&app, "file-menu");
            if let Some(b) = m.button("fm-layer").map(|p| p.b) {
                click(&app, b);
                save(&app, "layer-added");
            }
        }
        if let Some(b) = app.settle().button("page-11").map(|p| p.b) {
            let d = click(&app, b);
            save(&app, "layers-page");
            if let Some(b) = d.button("layer-remove-0").map(|p| p.b) {
                click(&app, b);
                save(&app, "layer-removed");
            }
        }
        // A run, then the anatomy of the same session with its coverage.
        let d = app.settle();
        if let Some(r) = row_with(&d, "ses-1_task-rest_acq-prefrontal_bold", false) {
            click(&app, r);
            // A run converts into the brick cache first.
            for _ in 0..12 {
                app.after(|a| a.rest());
            }
            save(&app, "run-opened");
        }
        let d = app.settle();
        if let Some(r) = row_with(&d, "acq-lps", false) {
            click(&app, r);
            app.after(|a| a.rest());
            save(&app, "anatomy-opened");
            open_subs(&app);
            if let Some(b) = app.settle().button("laid-coverage").map(|p| p.b) {
                click(&app, b);
                save(&app, "coverage");
            }
        }
        drop(app);
    }
}

/// DEPTH (board "Depth"): layers on the phantom's rim, a z map over it,
/// the CORTEX page shows the depth profile and its radius choices.
#[test]
fn depth_profile_on_the_cortex_page() {
    if !enabled() {
        return;
    }
    let dir = scratch("depth");
    let image = dir.join("sub-01_T1w.nii.gz");
    let rim = dir.join("sub-01_desc-rim_dseg.nii.gz");
    let (img, lab) = vb_core::synthetic::mp2rage_phantom();
    vb_core::nifti::write_volume(&image, &img).unwrap();
    vb_core::nifti::write_volume(&rim, &lab).unwrap();
    // A map rising across the volume, so the profile has a shape.
    let mut z = img.clone();
    let nx = img.dims.0[0];
    for (i, v) in z.data.iter_mut().enumerate() {
        *v = (i as u32 % nx) as f32 / nx as f32 * 4.0;
    }
    let stat = dir.join("sub-01_task-motor_zstat1.nii.gz");
    vb_core::nifti::write_volume(&stat, &z).unwrap();
    let gallery = std::env::var_os("VB_GALLERY").map(PathBuf::from);
    let mut problems = Vec::new();
    for (size, lang) in sizes([(1440, 900), (1024, 700)])
        .into_iter()
        .flat_map(|s| LANGS.map(|l| (s, l)))
    {
        let run = scratch_lang(&format!("depth-{}x{}", size.0, size.1), lang);
        let ctx = format!("depth {}x{} {lang}", size.0, size.1);
        let app = App::launch(
            size,
            &[
                image.to_str().unwrap(),
                "--labels",
                rim.to_str().unwrap(),
                "--overlay",
                stat.to_str().unwrap(),
            ],
            &run,
        );
        app.settle();
        // Layers on (Y), then wait for them.
        app.after(|a| a.key("y"));
        for _ in 0..30 {
            app.after(|a| a.rest());
        }
        // The crosshair onto the phantom's cortex (the ring left of the
        // centre in the axial pane).
        // The frames may still be gliding into place (layers on, a busy
        // machine): click once frame-0 holds still.
        let frame0 = |d: &Dump| d.of("Panel").find(|p| p.id == "frame-0").map(|p| p.b);
        let mut last = frame0(&app.settle());
        for _ in 0..20 {
            let now = frame0(&app.after(|a| a.rest()));
            let still = matches!((last, now), (Some(a), Some(b)) if (a.x, a.y, a.w, a.h) == (b.x, b.y, b.w, b.h));
            last = now;
            if still {
                break;
            }
        }
        if let Some(f) = last {
            let (cx_, cy_) = f.centre();
            app.after(|a| {
                a.click(cx_ - 0.215 * f.w, cy_);
                a.rest();
            });
        }
        let Some(b) = app.settle().button("page-3").map(|p| p.b) else {
            problems.push(format!("{ctx}: no CORTEX tab"));
            continue;
        };
        let (x, y) = b.centre();
        let d = app.after(|a| {
            a.click(x, y);
            a.rest();
        });
        // Under load the layers may still be computing: wait for the
        // block to come.
        let mut d = d;
        // Under a full parallel run the Y pressed at the start can be lost:
        // the switch on the page then still says off.
        if let Some(b) = d.button("layers-off").map(|p| p.b) {
            let (x, y) = b.centre();
            d = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
        }
        // Under a full parallel run the layers can take a while, and the
        // first click can land while the frames still glide (the
        // crosshair then misses the cortex): aim again now and then.
        let waited = Instant::now();
        for i in 0.. {
            if d.of("Region").any(|p| p.id == "depth-plot")
                || d.button("depth-r5").is_some()
                || waited.elapsed() > Duration::from_secs(180)
            {
                break;
            }
            if i % 30 == 29
                && let Some(f) = frame0(&d)
            {
                let (cx_, cy_) = f.centre();
                app.after(|a| {
                    a.click(cx_ - 0.215 * f.w, cy_);
                    a.rest();
                });
            }
            d = app.after(|a| a.rest());
        }
        problems.extend(lint(&d, &format!("{ctx} · cortex page")));
        let plotted = d.of("Region").any(|p| p.id == "depth-plot");
        let empty_note = d.button("depth-r5").is_some();
        if !plotted && !empty_note {
            problems.push(format!("{ctx}: no DEPTH block on the CORTEX page"));
        }
        // Down to the DEPTH block.
        let (wx, wy) = b.centre();
        let d = app.after(|a| {
            a.wheel_down(wx, wy + 160.0, 12);
            a.rest();
        });
        // (Scrolled, the cards above are cut by design: only the plot is
        // checked here.)
        if !d.of("Region").any(|p| p.id == "depth-plot") {
            problems.push(format!(
                "{ctx}: no depth plot with the crosshair on the cortex"
            ));
        }
        if let Some(out) = &gallery {
            std::fs::create_dir_all(out).unwrap();
            app.capture()
                .save_png(out.join(format!("depth-{}x{}-{lang}.png", size.0, size.1)))
                .unwrap();
        }
        let d = app.settle();
        if let Some(b) = d.button("depth-r10").map(|p| p.b) {
            let (x, y) = b.centre();
            let d = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            if !d.of("Region").any(|p| p.id == "depth-plot") {
                problems.push(format!("{ctx}: the plot went at r 10 mm"));
            }
        }
    }
    report(problems);
}

/// A lat-long sphere as OBJ (scanner mm).
fn write_sphere(path: &std::path::Path, centre: [f64; 3], r: f64) {
    let (rows, cols) = (24usize, 48usize);
    let mut s = String::new();
    for i in 0..=rows {
        let th = std::f64::consts::PI * i as f64 / rows as f64;
        for j in 0..cols {
            let ph = 2.0 * std::f64::consts::PI * j as f64 / cols as f64;
            s.push_str(&format!(
                "v {} {} {}\n",
                centre[0] + r * th.sin() * ph.cos(),
                centre[1] + r * th.sin() * ph.sin(),
                centre[2] + r * th.cos()
            ));
        }
    }
    for i in 0..rows {
        for j in 0..cols {
            let a = i * cols + j + 1;
            let b = i * cols + (j + 1) % cols + 1;
            let (c, d) = (a + cols, b + cols);
            s.push_str(&format!("f {a} {b} {d}\nf {a} {d} {c}\n"));
        }
    }
    std::fs::write(path, s).unwrap();
}

/// ON SURFACE (board "Depth"): a z map over the phantom with a white and
/// a pial sphere; the layer card's SURFACE row colours them, a layer
/// deeper or shallower.
#[test]
fn a_map_on_the_surface() {
    if !enabled() {
        return;
    }
    let dir = scratch("on-surface");
    let image = dir.join("sub-01_T1w.nii.gz");
    let (img, _) = vb_core::synthetic::mp2rage_phantom();
    vb_core::nifti::write_volume(&image, &img).unwrap();
    let d = img.dims.0.map(|n| (n as f64 - 1.0) / 2.0);
    let centre = img.affine.apply(d);
    let mut z = img.clone();
    let nx = img.dims.0[0];
    for (i, v) in z.data.iter_mut().enumerate() {
        *v = (i as u32 % nx) as f32 / nx as f32 * 8.0 - 2.0;
    }
    let stat = dir.join("sub-01_task-motor_zstat1.nii.gz");
    vb_core::nifti::write_volume(&stat, &z).unwrap();
    let white = dir.join("lh.white.obj");
    let pial = dir.join("lh.pial.obj");
    write_sphere(&white, centre, 16.0);
    write_sphere(&pial, centre, 24.0);
    let gallery = std::env::var_os("VB_GALLERY").map(PathBuf::from);
    let mut problems = Vec::new();
    for (size, lang) in sizes([(1440, 900), (1024, 700)])
        .into_iter()
        .flat_map(|s| LANGS.map(|l| (s, l)))
    {
        let run = scratch_lang(&format!("surface-{}x{}", size.0, size.1), lang);
        let ctx = format!("surface {}x{} {lang}", size.0, size.1);
        let app = App::launch(
            size,
            &[
                image.to_str().unwrap(),
                "--overlay",
                stat.to_str().unwrap(),
                "--mesh",
                white.to_str().unwrap(),
                "--mesh",
                pial.to_str().unwrap(),
            ],
            &run,
        );
        // The image, the layer and both surfaces come in first.
        let mut d = app.settle();
        for _ in 0..20 {
            if d.button("surface-on").is_some() {
                break;
            }
            d = app.after(|a| a.rest());
        }
        problems.extend(lint(&d, &format!("{ctx} · rest")));
        let Some(b) = d.button("surface-on").map(|p| p.b) else {
            problems.push(format!("{ctx}: no SURFACE row in the layer card"));
            continue;
        };
        let (x, y) = b.centre();
        let d = app.after(|a| {
            a.click(x, y);
            a.rest();
        });
        problems.extend(lint(&d, &format!("{ctx} · on surface")));
        // The depth dots (board SurfStats 03′ A): pairing white and pial
        // gives them; a click a quarter along reads that one depth alone.
        match d.button("surface-depth").map(|p| p.b) {
            None => problems.push(format!(
                "{ctx}: white and pial did not pair (no depth strip)"
            )),
            Some(b) => {
                let (x, y) = (b.x + b.w * 0.25, b.y + b.h / 2.0);
                let d = app.after(|a| {
                    a.click(x, y);
                    a.rest();
                });
                problems.extend(lint(&d, &format!("{ctx} · a layer shallower")));
            }
        }
        if let Some(out) = &gallery {
            std::fs::create_dir_all(out).unwrap();
            app.capture()
                .save_png(out.join(format!("surface-{}x{}-{lang}.png", size.0, size.1)))
                .unwrap();
        }
        // 3D into the large frame (board MainView B): 1+3, drag its strip
        // onto the large view; then SINGLE is a page of 3D alone.
        let area = |p: &Probe| p.b.w * p.b.h;
        // 3D is off until asked for: its switch on the 3D page (S here
        // belongs to the stat layer's card, which flips its sign).
        let d = app.after(|a| a.rest());
        if !d.of("Image").any(|p| p.id == "image-3d") {
            match d.button("page-5").map(|p| p.b.centre()) {
                Some((x, y)) => {
                    let d = app.after(|a| a.click(x, y));
                    match d.button("d3-show").map(|p| p.b.centre()) {
                        Some((x, y)) => {
                            app.after(|a| {
                                a.click(x, y);
                                a.rest();
                            });
                        }
                        None => problems.push(format!("{ctx}: no 3D switch on the QC page")),
                    }
                }
                None => problems.push(format!("{ctx}: no QC page")),
            }
        }
        if !app.pick_layout("1+3") {
            problems.push(format!("{ctx}: no 1+3 in the layout bar"));
            continue;
        }
        let d = app.after(|a| a.rest());
        let largest = |d: &Dump| {
            d.of("Image")
                .max_by(|a, b| area(a).total_cmp(&area(b)))
                .map(|p| (p.id.clone(), p.b))
        };
        let strip = d.of("Panel").find(|p| p.id == "frame-3").map(|p| p.b);
        match (largest(&d), strip) {
            (Some((_, big)), Some(s3)) if s3.w > 0.0 => {
                let d = app.after(|a| {
                    a.drag((s3.x + 40.0, s3.y + 12.0), big.centre());
                    a.rest();
                });
                problems.extend(lint(&d, &format!("{ctx} · 3D large")));
                match largest(&d) {
                    Some((id, _)) if id == "image-3d" => {}
                    other => problems.push(format!(
                        "{ctx}: 3D dragged onto the large view, {other:?} large"
                    )),
                }
                if !app.pick_layout("SINGLE") {
                    problems.push(format!("{ctx}: no SINGLE in the layout bar"));
                    continue;
                }
                let d = app.after(|a| a.rest());
                problems.extend(lint(&d, &format!("{ctx} · 3D alone")));
                let slices = d
                    .of("Image")
                    .filter(|p| p.id != "image-3d" && area(p) > 0.0)
                    .count();
                if slices > 0 || !d.of("Image").any(|p| p.id == "image-3d" && area(p) > 0.0) {
                    problems.push(format!(
                        "{ctx}: SINGLE after 3D took the large frame is not 3D alone"
                    ));
                }
                if let Some(out) = &gallery {
                    app.capture()
                        .save_png(
                            out.join(format!("surface-alone-{}x{}-{lang}.png", size.0, size.1)),
                        )
                        .unwrap();
                }
            }
            other => problems.push(format!("{ctx}: no 3D view in 1+3: {other:?}")),
        }
    }
    report(problems);
}

/// The same file from every subject, side by side (board Volume3D 03):
/// the file ⋯ menu lays out every subject's T1w; a name makes its cell
/// large; another layout leaves the grid and its glyph brings it back;
/// × closes it.
#[test]
fn the_same_file_in_every_subject() {
    if !enabled() {
        return;
    }
    let dir = scratch("subjects");
    let root = dir.join("ds-subjects");
    std::fs::write(
        {
            std::fs::create_dir_all(&root).unwrap();
            root.join("dataset_description.json")
        },
        r#"{"Name": "Subjects", "BIDSVersion": "1.8.0"}"#,
    )
    .unwrap();
    let (img, _) = vb_core::synthetic::mp2rage_phantom();
    for k in 1..=4 {
        let anat = root.join(format!("sub-0{k}/anat"));
        std::fs::create_dir_all(&anat).unwrap();
        let mut v = img.clone();
        for x in &mut v.data {
            *x *= 0.8 + 0.1 * k as f32;
        }
        vb_core::nifti::write_volume(anat.join(format!("sub-0{k}_T1w.nii.gz")), &v).unwrap();
    }
    let gallery = std::env::var_os("VB_GALLERY").map(PathBuf::from);
    let mut problems = Vec::new();
    for (size, lang) in sizes([(1440, 900), (1024, 700)])
        .into_iter()
        .flat_map(|s| LANGS.map(|l| (s, l)))
    {
        let run = scratch_lang(&format!("subjects-{}x{}", size.0, size.1), lang);
        let ctx = format!("subjects {}x{} {lang}", size.0, size.1);
        let app = App::launch(size, &[root.to_str().unwrap()], &run);
        app.settle();
        let d = app.after(|a| {
            a.key("grave");
            a.rest();
        });
        let Some(b) = d
            .of("Button")
            .find(|p| p.id.starts_with("file-more-"))
            .map(|p| p.b)
        else {
            problems.push(format!("{ctx}: no ⋯ on any navigator row"));
            continue;
        };
        let (x, y) = b.centre();
        let m = app.after(|a| {
            a.click(x, y);
            a.rest();
        });
        let Some(b) = m.button("fm-subjects").map(|p| p.b) else {
            problems.push(format!(
                "{ctx}: no SIDE BY SIDE IN EVERY SUBJECT in the file menu"
            ));
            continue;
        };
        let (x, y) = b.centre();
        app.after(|a| a.click(x, y));
        // Close the navigator so the grid has the room.
        app.after(|a| a.key("grave"));
        let mut d = app.settle();
        for _ in 0..30 {
            if d.button("subject-3").is_some() {
                break;
            }
            d = app.after(|a| a.rest());
        }
        problems.extend(lint(&d, &format!("{ctx} · subjects")));
        let names = (0..6)
            .filter(|i| d.button(&format!("subject-{i}")).is_some())
            .count();
        if names != 4 {
            problems.push(format!("{ctx}: {names} subjects side by side, not 4"));
        }
        if let Some(out) = &gallery {
            std::fs::create_dir_all(out).unwrap();
            app.capture()
                .save_png(out.join(format!("subjects-{}x{}-{lang}.png", size.0, size.1)))
                .unwrap();
        }
        // A name makes its cell the focus (FilesPicks P5 A): the image
        // edited; the grid stays as it is.
        if let Some(b) = d.button("subject-2").map(|p| p.b) {
            let (x, y) = b.centre();
            let f = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            problems.extend(lint(&f, &format!("{ctx} · one cell the focus")));
            let shown = (0..6)
                .filter(|i| f.button(&format!("subject-{i}")).is_some())
                .count();
            if shown != 4 {
                problems.push(format!("{ctx}: a click on a name left {shown} cells, not 4"));
            }
            if let Some(out) = &gallery {
                app.capture()
                    .save_png(out.join(format!("subjects-focus-{}x{}-{lang}.png", size.0, size.1)))
                    .unwrap();
            }
        }
        // Side by side, the layout bar offers no other layout; the view
        // dots change every cell together (Workspace 03 A).
        if app.pick_layout("2×2") {
            problems.push(format!("{ctx}: the layout bar offered 2×2 side by side"));
        }
        let mut back = app.after(|a| a.rest());
        if let Some(b) = back.button("view-dot-coronal").map(|p| p.b) {
            let (x, y) = b.centre();
            back = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            if back.button("subject-0").is_none() {
                problems.push(format!("{ctx}: a view dot left side by side"));
            }
            if let Some(out) = &gallery {
                app.capture()
                    .save_png(out.join(format!("subjects-coronal-{}x{}-{lang}.png", size.0, size.1)))
                    .unwrap();
            }
        } else {
            problems.push(format!("{ctx}: no view dots side by side"));
        }
        // × leaves side by side (the workspace stays) and the glyph goes.
        if let Some(b) = back.button("subjects-close").map(|p| p.b) {
            let (x, y) = b.centre();
            let c = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            if c.button("subject-0").is_some() {
                problems.push(format!("{ctx}: × left the grid"));
            }
            if app.pick_layout("subjects") {
                problems.push(format!("{ctx}: the SUBJECTS glyph stayed after ×"));
            }
        } else {
            problems.push(format!("{ctx}: no × over the grid"));
        }
    }
    report(problems);
}

/// Meshes on their own (board MeshAlone): a mesh opens without an image on
/// the 3D page with the mesh card and only the LAYERS and 3D pages; 1+3
/// shows the slices; the LAYERS page's underlay row offers an image. With
/// an image under two meshes, its × takes the image away and both meshes
/// stay.
#[test]
fn meshes_alone() {
    if !enabled() {
        return;
    }
    let dir = scratch("mesh-alone");
    let image = dir.join("sub-01_T1w.nii.gz");
    let (img, _) = vb_core::synthetic::mp2rage_phantom();
    vb_core::nifti::write_volume(&image, &img).unwrap();
    let d = img.dims.0.map(|n| (n as f64 - 1.0) / 2.0);
    let centre = img.affine.apply(d);
    let lh = dir.join("lh.pial.obj");
    let rh = dir.join("rh.pial.obj");
    write_sphere(&lh, [centre[0] - 14.0, centre[1], centre[2]], 12.0);
    write_sphere(&rh, [centre[0] + 14.0, centre[1], centre[2]], 12.0);
    let gallery = std::env::var_os("VB_GALLERY").map(PathBuf::from);
    let has = |d: &Dump, id: &str| d.probes.iter().any(|p| p.id == id);
    let click = |app: &App, d: &Dump, id: &str| -> Option<Dump> {
        let (x, y) = d.button(id)?.b.centre();
        Some(app.after(|a| {
            a.click(x, y);
            a.rest();
        }))
    };
    let mut problems = Vec::new();
    for (size, lang) in sizes([(1440, 900), (1024, 700)])
        .into_iter()
        .flat_map(|s| LANGS.map(|l| (s, l)))
    {
        let ctx = format!("mesh alone {}x{} {lang}", size.0, size.1);
        let run = scratch_lang(&format!("mesh-alone-{}x{}", size.0, size.1), lang);
        let app = App::launch(size, &[lh.to_str().unwrap()], &run);
        let mut d = app.settle();
        for _ in 0..20 {
            if has(&d, "mesh-card") {
                break;
            }
            d = app.after(|a| a.rest());
        }
        if !has(&d, "mesh-card") {
            problems.push(format!("{ctx}: the mesh did not open on its own"));
            continue;
        }
        problems.extend(lint(&d, &format!("{ctx} · alone")));
        if d.button("page-2").is_some() {
            problems.push(format!("{ctx}: a brush page with no image"));
        }
        if d.button("page-5").is_none() {
            problems.push(format!("{ctx}: no 3D page"));
        }
        if let Some(out) = &gallery {
            std::fs::create_dir_all(out).unwrap();
            app.capture()
                .save_png(out.join(format!("mesh-alone-{}x{}-{lang}.png", size.0, size.1)))
                .unwrap();
        }
        match click(&app, &d, "page-11") {
            Some(d) => {
                problems.extend(lint(&d, &format!("{ctx} · layers")));
                if d.button("layer-under-swap").is_none() {
                    problems.push(format!("{ctx}: no way to put an image under"));
                }
            }
            None => problems.push(format!("{ctx}: no LAYERS page")),
        }
        if app.pick_layout("1+3") {
            let d = app.after(|a| a.rest());
            problems.extend(lint(&d, &format!("{ctx} · 1+3")));
            if let Some(out) = &gallery {
                app.capture()
                    .save_png(out.join(format!("mesh-alone-13-{}x{}-{lang}.png", size.0, size.1)))
                    .unwrap();
            }
        } else {
            problems.push(format!("{ctx}: no 1+3 in the layout bar"));
        }
        drop(app);

        // An image under two meshes, then taken away.
        let ctx = format!("{ctx} · image under");
        let run = scratch_lang(&format!("mesh-under-{}x{}", size.0, size.1), lang);
        let app = App::launch(
            size,
            &[
                image.to_str().unwrap(),
                "--mesh",
                lh.to_str().unwrap(),
                "--mesh",
                rh.to_str().unwrap(),
            ],
            &run,
        );
        // Two meshes and an image load at once; under the whole suite
        // the pages can come a few frames late (and on a loaded machine,
        // seconds late).
        let mut d = app.settle();
        for _ in 0..60 {
            if d.button("page-11").is_some() {
                break;
            }
            d = app.after(|a| a.rest());
        }
        let Some(d) = click(&app, &d, "page-11") else {
            problems.push(format!("{ctx}: no LAYERS page"));
            continue;
        };
        problems.extend(lint(&d, &format!("{ctx} · layers")));
        let Some(mut d) = click(&app, &d, "layer-under-remove") else {
            problems.push(format!("{ctx}: no × on the image under the meshes"));
            continue;
        };
        for _ in 0..20 {
            if has(&d, "mesh-card") {
                break;
            }
            d = app.after(|a| a.rest());
        }
        problems.extend(lint(&d, &format!("{ctx} · taken away")));
        if !has(&d, "mesh-card") {
            problems.push(format!("{ctx}: the meshes did not stay alone"));
        }
        if !(has(&d, "mesh-0") && has(&d, "mesh-1")) && has(&d, "layer-under") {
            problems.push(format!("{ctx}: a mesh went with the image"));
        }
        if let Some(out) = &gallery {
            app.capture()
                .save_png(out.join(format!("mesh-taken-away-{}x{}-{lang}.png", size.0, size.1)))
                .unwrap();
        }
    }
    report(problems);
}

/// Screenshots of several folders in the sidebar (board Folders), for a
/// person (`VB_GALLERY=<dir>`; not a check): two folders, a tree of
/// subfolders with DICOM studies, a folded section, one unloaded.
#[test]
fn folders_gallery() {
    let Some(out) = std::env::var_os("VB_GALLERY").map(PathBuf::from) else {
        return;
    };
    if !enabled() {
        return;
    }
    std::fs::create_dir_all(&out).unwrap();
    use vb_app::dicom::testdata::stack;
    let dir = scratch("gallery-folders");
    let (img, _) = vb_core::synthetic::mp2rage_phantom();
    // A plain folder: a file at its root, nested subfolders, DICOM in two.
    let qa = dir.join("format-qa");
    for f in [
        "T1w.nii.gz",
        // A long name: it wraps after _ - . (FilesPicks P1 A).
        "sub-03_ses-01_acq-mprage_run-02_desc-preproc_T1w.nii.gz",
        "compression/raw/raw_t1.nii.gz",
        "compression/rle/rle_t1.nii.gz",
        "reference/ax/axasc35/ax_t1.nii.gz",
    ] {
        let p = qa.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        vb_core::nifti::write_volume(&p, &img).unwrap();
    }
    stack(&qa.join("dicom/ax/axasc35"), "1.2.3.2", 2, "ax_asc_35");
    stack(&qa.join("dicom/cor/corasc35"), "1.2.3.3", 3, "cor_asc_35");
    // A second folder with two images.
    let other = dir.join("study-b");
    for f in ["sub-02_T1w.nii.gz", "sub-02_T2w.nii.gz"] {
        let p = other.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        vb_core::nifti::write_volume(&p, &img).unwrap();
    }
    // A surface beside them: it can go into the workspace (Interactions
    // Q1), drawn in 3D whatever the views show.
    let d = img.dims.0.map(|n| (n as f64 - 1.0) / 2.0);
    write_sphere(&other.join("lh.pial.obj"), img.affine.apply(d), 14.0);
    // One of them saved by us: the folder shows its progress (FilesTree
    // 02 A; a folder with none of ours shows none).
    let ws = vb_app::files::Workspace::scan(&other);
    if let Some(i) = ws.images.iter().position(|e| e.path.ends_with("sub-02_T1w.nii.gz")) {
        let seg = ws.save_target(i);
        std::fs::create_dir_all(seg.parent().unwrap()).unwrap();
        vb_core::nifti::write_volume(&seg, &img).unwrap();
    }
    // Long BIDS names (board SubRows 03 A): an image and two fmriprep
    // segmentations of it, named as fmriprep names them.
    let long = dir.join("ds-long");
    let anat = "sub-CC110033/ses-01/anat";
    let stem = "sub-CC110033_ses-01_acq-mprage_rec-norm";
    let long_t1 = long.join(format!("{anat}/{stem}_T1w.nii.gz"));
    std::fs::create_dir_all(long_t1.parent().unwrap()).unwrap();
    std::fs::write(long.join("dataset_description.json"), r#"{"Name": "Long names", "BIDSVersion": "1.8.0"}"#).unwrap();
    vb_core::nifti::write_volume(&long_t1, &img).unwrap();
    for desc in ["aparcaseg", "aseg"] {
        let p = long.join(format!(
            "derivatives/fmriprep/{anat}/{stem}_space-MNI152NLin2009cAsym_res-2_desc-{desc}_dseg.nii.gz"
        ));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        vb_core::nifti::write_volume(&p, &img).unwrap();
    }
    // A BIDS dataset: its head is a card under the study's name (P6 A).
    let bids = dir.join("ds-gallery");
    std::fs::create_dir_all(&bids).unwrap();
    std::fs::write(
        bids.join("dataset_description.json"),
        r#"{"Name": "A high resolution 7-Tesla resting-state fMRI test-retest dataset with cognitive and physiological measures", "BIDSVersion": "1.8.0"}"#,
    )
    .unwrap();
    for sub in ["01", "02", "03"] {
        for ses in ["1", "2"] {
            let p = bids.join(format!("sub-{sub}/ses-{ses}/anat/sub-{sub}_ses-{ses}_T1w.nii.gz"));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            vb_core::nifti::write_volume(&p, &img).unwrap();
        }
    }
    for lang in ["zh", "en"] {
        let run = scratch_lang(&format!("gallery-folders-run-{lang}"), lang);
        let app = App::launch(
            (1440, 900),
            &[qa.to_str().unwrap(), other.to_str().unwrap()],
            &run,
        );
        let save = |app: &App, name: &str| {
            app.settle();
            app.capture()
                .save_png(out.join(format!("{name}-{lang}.png")))
                .unwrap();
        };
        // The second folder joins once the first is open.
        for _ in 0..20 {
            if app.settle().button("folder-1").is_some() {
                break;
            }
            if app.settle().button("nav-add").is_none() {
                app.after(|a| a.key("grave"));
            }
        }
        save(&app, "folders-two");
        let open = |app: &App, id: &str| {
            let d = app.settle();
            if let Some(b) = d.button(id).map(|p| p.b) {
                let (x, y) = b.centre();
                app.after(|a| a.click(x, y));
            }
        };
        open(&app, "grp-fold-dicom");
        open(&app, "grp-fold-compression");
        save(&app, "folders-tree");
        // What can go on the open image, at the foot of LAYERS (board
        // FilesOnly 05), and its segmentation list (board SubRows A).
        open_subs(&app);
        save(&app, "folders-subs");
        open(&app, "seg-pick");
        save(&app, "folders-subs-list");
        open(&app, "seg-pick");
        open(&app, "folder-fold-1");
        save(&app, "folders-folded");
        // Into a subfolder by a double click on its name, and back (02″
        // A).
        if let Some(b) = app.settle().button("grp-title-dicom").map(|p| p.b) {
            let (x, y) = b.centre();
            app.after(|a| a.double_click(x, y));
        }
        save(&app, "folders-inside");
        open(&app, "nav-back");
        open(&app, "folder-unload-1");
        save(&app, "folders-unloaded");
        drop(app);
        // A surface in the workspace (Interactions Q1): study-b's two
        // images and lh.pial side by side; the surface's cell stays 3D
        // while the slices change, and turns with the 3D cells.
        let run = scratch_lang(&format!("gallery-folders-mesh-{lang}"), lang);
        let app = App::launch((1440, 900), &[other.to_str().unwrap()], &run);
        for _ in 0..20 {
            if app.settle().button("folder-0").is_some() {
                break;
            }
            app.after(|a| a.key("grave"));
        }
        app.after(|a| a.key("ctrl+a"));
        save(&app, "mesh-picks");
        open(&app, "pick-side");
        for _ in 0..30 {
            app.settle();
        }
        save(&app, "mesh-side");
        open(&app, "view-dot-coronal");
        save(&app, "mesh-side-coronal");
        // 3D on (S), then its dot: every cell in 3D, one camera.
        app.after(|a| a.key("s"));
        open(&app, "view-dot-3d");
        for _ in 0..30 {
            app.settle();
        }
        save(&app, "mesh-side-3d");
        drop(app);
        // The open row's sub-rows with long names (SubRows A, 03 A).
        let run = scratch_lang(&format!("gallery-folders-long-{lang}"), lang);
        let app = App::launch((1440, 900), &[long_t1.to_str().unwrap()], &run);
        for _ in 0..20 {
            if app.settle().button("folder-0").is_some() {
                break;
            }
            app.after(|a| a.key("grave"));
        }
        for _ in 0..20 {
            app.settle();
        }
        open_subs(&app);
        save(&app, "subs-long");
        open(&app, "seg-pick");
        save(&app, "subs-long-list");
        // One of them loaded: how it is drawn on the right, then the next.
        open(&app, "seg-0");
        for _ in 0..20 {
            app.settle();
        }
        save(&app, "subs-long-loaded");
        open(&app, "seg-show");
        save(&app, "subs-long-line");
        // A label renamed: the field starts with its name, the caret
        // moves with the arrows, and nothing is drawn past the field.
        app.after(|a| a.key("b"));
        open(&app, "page-2");
        open(&app, "label-1");
        open(&app, "label-1");
        for k in ["Left"; 8] {
            app.after(|a| a.key(k));
        }
        save(&app, "label-rename");
        app.after(|a| a.key("Escape"));
        // The 3D card's strips: one length, the number in its own
        // column, the value's dot red; hovered like the brush scale.
        open(&app, "page-5");
        open(&app, "d3-show");
        for _ in 0..30 {
            app.settle();
        }
        save(&app, "d3-strips");
        if let Some(b) = app.settle().button("d3-soft").map(|p| p.b) {
            let (x, y) = b.centre();
            app.after(|a| a.move_to(x + 30.0, y));
            for _ in 0..10 {
                app.settle();
            }
            save(&app, "d3-strips-hover");
        }
        drop(app);
        let run = scratch_lang(&format!("gallery-folders-bids-{lang}"), lang);
        let app = App::launch((1440, 900), &[bids.to_str().unwrap()], &run);
        for _ in 0..20 {
            if app.settle().button("folder-0").is_some() {
                break;
            }
            app.after(|a| a.key("grave"));
        }
        save(&app, "folders-bids");
        open(&app, "folder-fold-0");
        save(&app, "folders-bids-folded");
        open(&app, "folder-fold-0");
        // The desk (FilesPicks P4 A, P4′ A, P5 A): the same file from
        // every subject on it, its map at the top of FILES; a double
        // click on a block shows that item alone in four views, Esc
        // goes back.
        let more = app
            .settle()
            .of("Button")
            .find(|p| p.id.starts_with("file-more-"))
            .map(|p| p.b);
        if let Some(b) = more {
            let (x, y) = b.centre();
            app.after(|a| a.click(x, y));
            open(&app, "fm-subjects");
            for _ in 0..20 {
                if app.settle().button("desk-1").is_some() {
                    break;
                }
            }
            save(&app, "desk-side");
            if let Some(b) = app.settle().button("desk-1").map(|p| p.b) {
                let (x, y) = b.centre();
                app.after(|a| a.double_click(x, y));
                save(&app, "desk-quad");
                app.after(|a| a.key("Escape"));
                save(&app, "desk-back");
            }
            // DeskAdd 02 A: ⌘A picks every image the list shows; the bar
            // replaces the foot. Esc lets them go.
            app.after(|a| a.key("ctrl+a"));
            save(&app, "desk-picks");
            app.after(|a| a.key("Escape"));
            // 02 B: a row dragged onto ON SCREEN joins the desk; on the way
            // the map holds a slot for it.
            let d = app.settle();
            let row = d
                .of("Button")
                .filter(|p| {
                    p.id.strip_prefix("file-")
                        .is_some_and(|t| t.chars().all(|c| c.is_ascii_digit()))
                })
                .last()
                .map(|p| p.b);
            let target = d.button("desk-0").map(|p| p.b);
            if let (Some(row), Some(to)) = (row, target) {
                let from = (row.x + 40.0, row.centre().1);
                let to = to.centre();
                app.move_to(from.0, from.1);
                app.press();
                for k in 1..=10 {
                    let t = k as f32 / 10.0;
                    app.move_to(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
                }
                std::thread::sleep(Duration::from_millis(900));
                save(&app, "desk-drag");
                app.release();
                save(&app, "desk-dropped");
            }
            // Workspace 01 A: a click on a block shows only it, ⌘-click
            // puts another beside it.
            if let Some(b) = app.settle().button("desk-0").map(|p| p.b) {
                let (x, y) = b.centre();
                app.after(|a| a.click(x, y));
                save(&app, "desk-only");
            }
            if let Some(b) = app.settle().button("desk-2").map(|p| p.b) {
                let (x, y) = b.centre();
                // ⌘ (the platform key) held.
                app.after(|a| {
                    a.hold("cmd");
                    a.click(x, y);
                    a.let_go();
                });
                save(&app, "desk-pair");
            }
            // Everything the list shows side by side, the surface too
            // (out of the BIDS folder first: every folder's rows).
            if let Some(b) = app.settle().button("nav-back").map(|p| p.b) {
                let (x, y) = b.centre();
                app.after(|a| a.click(x, y));
            }
            app.after(|a| a.key("ctrl+a"));
            save(&app, "desk-all-picks");
            if let Some(b) = app.settle().button("pick-side").map(|p| p.b) {
                let (x, y) = b.centre();
                app.after(|a| a.click(x, y));
                for _ in 0..20 {
                    app.settle();
                }
                save(&app, "desk-all-side");
            }
        }
        drop(app);
    }
}

#[test]
fn a_folder_opened_the_first_time_waits() {
    if !enabled() {
        return;
    }
    // Board Idle: a folder of several images, never opened, opens with no
    // image (01); the file under the pointer shows its card (01 A); the
    // start page's card takes the right button (02 B).
    let fixture = scratch("idle-fixture");
    let root = fixture.join("ds-idle");
    let (img, _) = vb_core::synthetic::mp2rage_phantom();
    for sub in ["01", "02"] {
        let anat = root.join(format!("sub-{sub}/anat"));
        std::fs::create_dir_all(&anat).unwrap();
        vb_core::nifti::write_volume(anat.join(format!("sub-{sub}_T1w.nii.gz")), &img).unwrap();
        std::fs::write(
            anat.join(format!("sub-{sub}_T1w.json")),
            r#"{"MagneticFieldStrength": 7, "PulseSequenceType": "MP2RAGE", "RepetitionTime": 5.0}"#,
        )
        .unwrap();
    }
    std::fs::write(root.join("dataset_description.json"), r#"{"Name": "A high resolution 7-Tesla resting-state fMRI test-retest dataset with cognitive and physiological measures", "BIDSVersion": "1.8.0"}"#).unwrap();
    let gallery = std::env::var_os("VB_GALLERY").map(PathBuf::from);
    let mut problems = Vec::new();
    for (size, lang) in sizes([(1440, 900), (1024, 700)])
        .into_iter()
        .flat_map(|s| LANGS.map(|l| (s, l)))
    {
        let ctx = format!("idle {}x{} {lang}", size.0, size.1);
        let dir = scratch_lang(&format!("idle-{}x{}", size.0, size.1), lang);
        vb_app::recent::touch(&dir.join("config/recent.json"), &root, vb_app::now_secs()).unwrap();
        let app = App::launch(size, &[], &dir);
        let mut d = app.settle();
        // The recent cards come once the list is read; a cold first
        // launch can take a few rests.
        for _ in 0..20 {
            if d.button("recent-0").is_some() {
                break;
            }
            d = app.after(|a| a.rest());
        }
        // The right button on the recent card: two choices.
        let Some(card) = d.button("recent-0").map(|p| p.b) else {
            problems.push(format!("{ctx}: no recent folder on the start page"));
            continue;
        };
        let (x, y) = card.centre();
        let m = app.after(|a| {
            a.right_click(x, y);
        });
        if m.of("Float").all(|p| p.id != "recent-menu") {
            problems.push(format!("{ctx}: the right button opened no menu on the recent card"));
        }
        for id in ["recent-remove", "recent-forget"] {
            if m.button(id).is_none() {
                problems.push(format!("{ctx}: no {id} in the recent card's menu"));
            }
        }
        problems.extend(lint(&m, &format!("{ctx} · recent menu")));
        app.after(|a| {
            a.click(4.0, size.1 as f32 / 2.0);
            a.rest();
        });
        // Opened: no image, FILES open, the overview.
        let mut d = app.after(|a| {
            a.click(x, y);
            a.rest();
        });
        for _ in 0..40 {
            if d.panels().any(|p| p.id == "idle") && d.of("Button").any(|p| p.id.starts_with("grp-")) {
                break;
            }
            d = app.after(|a| a.rest());
        }
        if !d.panels().any(|p| p.id == "idle") {
            problems.push(format!("{ctx}: the folder did not open idle"));
            continue;
        }
        // The idle panel comes in moving: measure it at rest.
        let mut d = app.settle();
        problems.extend(lint(&d, &format!("{ctx} · idle")));
        // Nothing is written over the reserve: the folder's title and
        // counts are in FILES and the column.
        if d.of("Text").any(|t| {
            let (cx, cy) = t.b.centre();
            d.panels().any(|p| p.id == "idle" && cx > p.b.x && cx < p.b.right() && cy > p.b.y && cy < p.b.bottom())
        }) {
            problems.push(format!("{ctx}: text over the idle views"));
        }
        if let Some(out) = &gallery {
            std::fs::create_dir_all(out).unwrap();
            app.capture()
                .save_png(out.join(format!("idle-{}x{}-{lang}.png", size.0, size.1)))
                .unwrap();
        }
        // Subjects start folded: unfold the first.
        let fold = d.of("Button").find(|p| p.id.starts_with("grp-fold-")).map(|p| p.b);
        if let Some(g) = fold {
            let (gx, gy) = g.centre();
            d = app.after(|a| {
                a.click(gx, gy);
                a.rest();
            });
        }
        let Some(row) = d.of("Button").find(|p| p.id.starts_with("file-")).map(|p| p.b) else {
            problems.push(format!("{ctx}: no file row in FILES while idle"));
            continue;
        };
        let mut h = app.after(|a| a.move_to(row.x + 20.0, row.y + 8.0));
        for _ in 0..20 {
            if h.of("Clip").any(|p| p.id == "idle-peek-name") {
                break;
            }
            h = app.after(|a| a.move_to(row.x + 21.0, row.y + 8.0));
        }
        if !h.of("Clip").any(|p| p.id == "idle-peek-name") {
            problems.push(format!("{ctx}: no card for the file under the pointer"));
        }
        problems.extend(lint(&h, &format!("{ctx} · card")));
    }
    report(problems);
}

/// A fake installed ffs for the compute window: an environment that only
/// has to exist, an empty PROC table and a few real-shaped commands for
/// TOOLS (board ComputeTools). Nothing runs.
fn fake_ffs(run: &Path) -> PathBuf {
    let commit = "84518c8f25575718cbb864d513272af984e201db";
    let data = run.join("data");
    let compute = data.join("compute");
    let bin = compute.join("envs").join(commit).join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("ffs_autoproc"), "").unwrap();
    std::fs::create_dir_all(compute.join("schemas")).unwrap();
    std::fs::write(
        compute.join("schemas").join(format!("{commit}.json")),
        format!(r#"{{"commit": "{commit}", "groups": [], "recipes": {{}}}}"#),
    )
    .unwrap();
    let opt = |flag: &str, kind: &str, choices: &[&str], help: &str| {
        serde_json::json!({
            "dest": flag.trim_start_matches('-').replace('-', "_"),
            "flags": [flag], "kind": kind, "choices": choices,
            "default": serde_json::Value::Null, "help": help,
        })
    };
    let many = |n: usize| -> Vec<serde_json::Value> {
        (0..n).map(|i| opt(&format!("-knob_with_a_long_name_{i}"), "float", &[], "A knob.")).collect()
    };
    let tool = |name: &str, about: &str, groups: Vec<(&str, Vec<serde_json::Value>)>| {
        serde_json::json!({
            "name": name, "about": about,
            "groups": groups.into_iter().map(|(t, o)| serde_json::json!({"title": t, "options": o})).collect::<Vec<_>>(),
        })
    };
    let io = |extra: Vec<serde_json::Value>| {
        let mut v = vec![
            opt("-input", "list", &[], "4D timeseries"),
            opt("-prefix", "text", &[], "Output prefix"),
            opt("-mask", "text", &[], "Mask"),
            opt("-device", "text", &[], "Device"),
        ];
        v.extend(extra);
        v
    };
    let tools = serde_json::json!({
        "commit": commit,
        "tools": [
            tool("moco", "GPU-accelerated motion correction for fMRI timeseries (inspired by 3dvolreg)", vec![
                ("Input/output", io(vec![opt("-TR", "float", &[], "TR")])),
                ("Method", vec![
                    opt("-cost", "choice", &["wls", "lpa", "quad"], "Cost function"),
                    opt("-final", "choice", &["linear", "cubic", "quintic", "heptic", "wsinc5", "fourier"], "Final interpolation"),
                    opt("-fast", "flag", &[], "Faster"),
                ]),
                ("Method details", many(14)),
            ]),
            tool("locomoco", "Residual non-linear (PE-axis) motion correction via GPU optical flow, with a very long first sentence that runs on.", vec![("Options", io(many(20)))]),
            tool("util_outcount", "Per-TR fraction of outlier voxels (AFNI 3dToutcount -automask -fraction), GPU.", vec![
                ("Options", io(vec![opt("-qthr", "float", &[], "q threshold"), opt("-count", "flag", &[], "Counts")])),
            ]),
            tool("nordic", "NORDIC-style denoising for magnitude-only or complex fMRI data.", vec![
                ("Input/output", vec![opt("-input-magn", "list", &[], "Magnitude"), opt("-prefix", "text", &[], "Prefix")]),
                ("Algorithm", vec![
                    opt("-magnitude-only", "flag", &[], "Magnitude only"),
                    opt("-retain-dof", "float", &[], "Retain DOF"),
                    opt("-temporal-phase", "choice", &["0", "1", "2", "3"], "Temporal phase"),
                ]),
            ]),
            tool("sauna", "SAUNA: Signal-Adaptive Unbiased Noise Attenuation.", vec![("Options", io(vec![]))]),
            tool("reml", "ffs_reml - Fast GPU-accelerated ARMA(1,1) GLM fitting", vec![
                ("Required arguments", vec![opt("-input", "list", &[], "Input")]),
                ("Statistics", vec![opt("-tout", "flag", &[], "t"), opt("-fout", "flag", &[], "F"), opt("-Rbuck", "text", &[], "Bucket")]),
                ("Onsets", vec![
                    opt("-events", "list", &[], "events.tsv"),
                    opt("-contrasts", "list", &[], "Contrasts"),
                    opt("-hrf_model", "text", &[], "HRF model"),
                    opt("-tr", "float", &[], "TR"),
                ]),
            ]),
            tool("group", "ffs_group — group-level tests on one map per subject (3dttest++).", vec![
                ("Inputs", vec![opt("-setA", "list", &[], "Set A"), opt("-paired", "flag", &[], "Paired")]),
                ("Model", vec![opt("-model", "choice", &["ols", "mema"], "Model")]),
            ]),
            tool("util_3dmath", "Voxelwise math over one or more datasets.", vec![("Options", io(vec![]))]),
        ],
    });
    std::fs::write(
        compute.join("schemas").join(format!("{commit}-tools.json")),
        serde_json::to_string(&tools).unwrap(),
    )
    .unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    std::fs::write(
        run.join("config").join("compute.json"),
        format!(r#"{{"enabled": true, "current": "{commit}", "last_check": {now}}}"#),
    )
    .unwrap();
    data
}

#[test]
fn compute_tools_pages() {
    if !enabled() {
        return;
    }
    use vb_core::{Affine, Dims, Volume};
    let dir = scratch("tools");
    let root = dir.join("ds-tools");
    let func = root.join("sub-01/func");
    std::fs::create_dir_all(&func).unwrap();
    std::fs::write(root.join("dataset_description.json"), r#"{"Name": "tools", "BIDSVersion": "1.8.0"}"#).unwrap();
    let dims = Dims([24, 24, 12]);
    let frames: Vec<Volume<f32>> = (0..20)
        .map(|t| Volume {
            dims,
            affine: Affine::IDENTITY,
            data: (0..dims.len()).map(|i| 900.0 + ((i * 7 + t * 13) % 40) as f32).collect(),
        })
        .collect();
    let bold = func.join("sub-01_task-loc_run-1_bold.nii.gz");
    vb_core::nifti::write_series(&bold, &frames, 2.0).unwrap();
    std::fs::write(func.join("sub-01_task-loc_run-1_events.tsv"), "onset\tduration\ttrial_type\n4\t8\tface\n").unwrap();
    let gallery = std::env::var_os("VB_GALLERY").map(PathBuf::from);
    let mut problems = Vec::new();
    for (size, lang) in sizes([(1440, 900), (1024, 700)])
        .into_iter()
        .flat_map(|s| LANGS.map(|l| (s, l)))
    {
        let run = scratch_lang(&format!("tools-{}x{}", size.0, size.1), lang);
        let data = fake_ffs(&run);
        let app = App::launch_env(size, &[bold.to_str().unwrap()], &run, &[("VOXELBASE_DATA", data.to_str().unwrap())]);
        let ctx = format!("tools {}x{} {lang}", size.0, size.1);
        let save = |app: &App, name: &str| {
            if let Some(g) = &gallery {
                std::fs::create_dir_all(g).unwrap();
                app.capture()
                    .save_png(g.join(format!("{name}-{}x{}-{lang}.png", size.0, size.1)))
                    .unwrap();
            }
        };
        // Where it is now, at rest: the window may still be coming in.
        let click = |d: &Dump, id: &str| -> Option<Dump> {
            d.button(id)?;
            let (x, y) = app.settle().button(id)?.b.centre();
            Some(app.after(|a| {
                a.click(x, y);
                a.rest();
            }))
        };
        let mut d = app.settle();
        for _ in 0..30 {
            if d.button("page-11").is_some() {
                break;
            }
            d = app.after(|a| a.rest());
        }
        d = app.after(|a| {
            a.key("ctrl+shift+c");
            a.rest();
        });
        for _ in 0..20 {
            if d.button("tools-row-moco").is_some() {
                break;
            }
            d = app.after(|a| a.rest());
        }
        if d.button("tools-verb-clean").is_none() || d.button("tools-row-moco").is_none() {
            problems.push(format!("{ctx}: no CLEAN list in the compute window"));
            continue;
        }
        if d.button("tools-verb-proc").is_some() {
            problems.push(format!("{ctx}: PROC on the verb row while following the file"));
        }
        problems.extend(lint(&d, &format!("{ctx} · clean")));
        save(&app, "tools-clean");
        // A group unfolds in place (01 A).
        match click(&d, "tools-group-clean-motion") {
            Some(n) => {
                d = n;
                if d.button("tools-row-locomoco").is_none() {
                    problems.push(format!("{ctx}: MOTION did not unfold"));
                }
                problems.extend(lint(&d, &format!("{ctx} · motion group")));
                save(&app, "tools-group");
            }
            None => {
                problems.push(format!("{ctx}: no MOTION group"));
                d = app.settle();
            }
        }
        // MOCO's card: READ, the rows that stay, MORE, CMD, RUN (02).
        match click(&d, "tools-row-moco") {
            Some(n) => d = n,
            None => {
                problems.push(format!("{ctx}: no MOCO row"));
                continue;
            }
        }
        for id in ["tools-back", "tools-opt-cost-lpa", "tools-more", "tools-cmd", "tools-run"] {
            if d.button(id).is_none() {
                problems.push(format!("{ctx}: no {id} on the MOCO card"));
            }
        }
        problems.extend(lint(&d, &format!("{ctx} · moco card")));
        save(&app, "tools-moco");
        if let Some(n) = click(&d, "tools-opt-cost-lpa") {
            d = n;
            problems.extend(lint(&d, &format!("{ctx} · cost changed")));
        }
        if let Some(n) = click(&d, "tools-more") {
            d = into_view(&app, "tools-run");
            let _ = n;
            problems.extend(lint(&d, &format!("{ctx} · more")));
            save(&app, "tools-more");
        }
        d = app.after(|a| {
            a.wheel_up(size.0 as f32 - 300.0, 300.0, 20);
            a.rest();
        });
        // A small tool lists every option (under twelve).
        if let Some(n) = click(&d, "tools-back") {
            d = n;
        }
        if let Some(n) = click(&d, "tools-row-util_outcount").or_else(|| {
            let d = click(&app.settle(), "tools-group-clean-motion")?;
            click(&d, "tools-row-util_outcount")
        }) {
            d = n;
            if d.button("tools-opt-qthr").is_none() {
                problems.push(format!("{ctx}: OUTCOUNT's options are not listed"));
            }
            problems.extend(lint(&d, &format!("{ctx} · outcount card")));
            save(&app, "tools-outcount");
            if let Some(n) = click(&d, "tools-back") {
                d = n;
            }
        }
        // FIT: GLM lit (the run has events.tsv).
        if let Some(n) = click(&d, "tools-verb-fit") {
            d = n;
            problems.extend(lint(&d, &format!("{ctx} · fit")));
            save(&app, "tools-fit");
        }
        // The subject scope brings PROC in front (ComputeOpen 04).
        if let Some(n) = click(&d, "tools-scope") {
            d = n;
            problems.extend(lint(&d, &format!("{ctx} · scope open")));
            save(&app, "tools-scope");
            if let Some(n) = click(&d, "tools-scope-subject") {
                d = n;
                if d.button("tools-verb-proc").is_none() {
                    problems.push(format!("{ctx}: no PROC for the subject scope"));
                }
                if let Some(n) = click(&d, "tools-verb-test") {
                    d = n;
                    problems.extend(lint(&d, &format!("{ctx} · test dimmed")));
                    save(&app, "tools-test");
                }
                if let Some(n) = click(&d, "tools-verb-proc") {
                    d = n;
                    problems.extend(lint(&d, &format!("{ctx} · proc")));
                    save(&app, "tools-proc");
                }
            }
        } else {
            problems.push(format!("{ctx}: no scope row"));
        }
        drop(app);
    }
    report(problems);
}

/// Collaboration is off until turned on (board CollabSwitch); the app in
/// these tests has it on, as before, unless the settings say otherwise.
fn collab_on(cfg: &std::path::Path) {
    std::fs::create_dir_all(cfg).unwrap();
    let f = cfg.join("interface.json");
    if !f.exists() {
        std::fs::write(f, "{\"collab\": true}\n").unwrap();
    }
}

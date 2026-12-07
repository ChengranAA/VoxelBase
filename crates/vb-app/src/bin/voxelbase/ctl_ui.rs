//! `voxelbase ctl` inside the window (board Ctl 01 A, 03 A, R1, R5): the
//! socket's requests are polled on the window's thread, carried out with
//! `perform`, and answered once the screen has settled. `watch` streams
//! what changes; `wait` holds its answer until loading is done; `run`
//! carries out a file of lines and stops at the first error.

use super::*;
use crate::clock::Instant;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc;
use vb_app::ctl::{Action, CtlError, Reply, Verb};
use vb_app::ctl_wire::{Listener, Pending, Response};

/// How often the window looks at the socket.
const POLL: Duration = Duration::from_millis(15);

/// An answer waiting for the screen to settle.
struct Settling {
    tx: mpsc::Sender<Response>,
    r: Response,
    /// The toast serial when it was asked (a warning shown since rides
    /// along).
    since: u64,
    /// When it was asked, and when the file it opened was ready (the
    /// image on screen; the header's name may still be arriving): the
    /// answer's `ready_ms`, the time a person waits.
    asked: std::time::Instant, // clock: real
    opening: bool,
    ready: Option<f64>,
}

pub(crate) struct CtlState {
    listener: Listener,
    /// Answers held until the screen settles (one frame, and nothing
    /// loading).
    settling: Vec<Settling>,
    /// `wait`: answered when nothing is loading any more.
    waiting: Vec<mpsc::Sender<Response>>,
    /// `watch`: every change, one line each.
    watchers: Vec<mpsc::Sender<Response>>,
    /// What `watch` compares against.
    last: Vec<(&'static str, String)>,
    /// The window's compositor id, for `shot` (learnt at the next frame).
    pub(crate) window: Option<u32>,
    /// `shot`: taken once the screen has settled.
    /// Shots asked for, and whether in device pixels (`--device`).
    shots: Vec<(mpsc::Sender<Response>, PathBuf, bool)>,
    /// The latest commands, newest last (board Ctl 05 A: the title bar's
    /// glyph opens them).
    pub(crate) log: VecDeque<(String, Instant)>,
    /// Since when the 3D pane has been waiting for its first frame.
    d3_since: Option<std::time::Instant>, // clock: real
    /// The window, for `input` and `window size` (learnt at the next frame).
    pub(crate) handle: Option<gpui::AnyWindowHandle>,
    /// The window's size at the last frame (logical pixels) and its scale.
    pub(crate) size: (f32, f32, f32),
    /// `input …`: events for the window, sent between ticks.
    pub(crate) inputs: Vec<InputOp>,
    /// A background window's NSWindow, still to be moved out of sight
    /// (`screenshot::unseen`).
    pub(crate) unseen: Option<usize>,
    /// `run FILE`: scripts being carried out, the first one line by line.
    scripts: VecDeque<Script>,
}

/// A `run FILE` being carried out: one line a tick, each once the screen
/// has settled from the one before (an `open` finished loading), as if
/// typed one after another. It used to run every line at once, so lines
/// after an `open` met the image before it (a note landed there and was
/// lost with it).
struct Script {
    tx: mpsc::Sender<Response>,
    file: String,
    lines: Vec<String>,
    next: usize,
    base: Option<PathBuf>,
    zh: bool,
    out: Vec<String>,
    /// The line that ran last and the toast serial before it: a red toast
    /// since is that line not happening (an open that failed).
    last: Option<(usize, u64)>,
    /// A `shot` line waiting for its picture.
    shot: Option<(usize, mpsc::Receiver<Response>)>,
}

/// One `input` command: what reaches the window as if from the mouse or
/// keyboard (the platform's own events, sent straight to this window: no
/// system permission, no other application touched).
pub(crate) enum InputOp {
    Event(gpui::PlatformInput),
    /// A key, then its text into the focused field when nothing took it.
    Key(gpui::Keystroke),
    Type(String),
    Size(f32, f32),
}

/// `--mods shift+ctrl+alt+cmd`.
pub(crate) fn input_mods(a: &Action) -> gpui::Modifiers {
    let mut m = gpui::Modifiers::default();
    for w in a.value("--mods").unwrap_or("").split(['+', '-', ',']) {
        match w.trim().to_ascii_lowercase().as_str() {
            "shift" => m.shift = true,
            "ctrl" | "control" => m.control = true,
            "alt" | "option" => m.alt = true,
            "cmd" | "super" | "meta" | "platform" => m.platform = true,
            _ => {}
        }
    }
    m
}

/// `ctrl-shift-z`, `escape`, `a`, `shift-a`: a keystroke and the text it
/// types (none with ctrl, alt or cmd).
pub(crate) fn keystroke(text: &str) -> Result<gpui::Keystroke, CtlError> {
    let parts: Vec<&str> = text.split('-').collect();
    let (key, mods) = match parts.split_last() {
        Some((k, m)) if !k.is_empty() => (k.to_string(), m),
        // `ctrl--`: the minus key.
        _ => ("-".to_string(), &parts[..parts.len().saturating_sub(2)]),
    };
    let mut m = gpui::Modifiers::default();
    for w in mods {
        match w.to_ascii_lowercase().as_str() {
            "shift" => m.shift = true,
            "ctrl" | "control" => m.control = true,
            "alt" | "option" => m.alt = true,
            "cmd" | "super" | "meta" | "platform" => m.platform = true,
            "fn" => m.function = true,
            other => {
                return Err(CtlError::failed(format!("不认识的修饰键：{other}"), format!("Unknown modifier: {other}")));
            }
        }
    }
    let key = key.to_ascii_lowercase();
    let typed = !(m.control || m.alt || m.platform);
    let key_char = match key.as_str() {
        "space" if typed => Some(" ".to_string()),
        k if typed && k.chars().count() == 1 => Some(if m.shift { k.to_uppercase() } else { k.to_string() }),
        _ => None,
    };
    Ok(gpui::Keystroke { modifiers: m, key, key_char })
}

impl VoxelBase {
    /// The workspace menu's switch (board Ctl 01 A): remembered, off by
    /// default.
    pub(crate) fn ctl_menu_section(&self, cx: &mut Context<Self>) -> Div {
        let on = self.preferences.ctl;
        let option = |app: &Self, cx: &mut Context<Self>, id: &'static str, label: &'static str, selected: bool| {
            app.menu_control(id, cx)
                .flex_1()
                .h(px(30.0))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(5.0))
                .child(app.menu_dots(id, 1, selected))
                .child(div().text_size(px(11.0)).text_color(c(if selected { TEXT } else { TEXT_3 })).child(label))
        };
        let switch = div()
            .flex()
            // The switch itself stays a person's: `ctl` cannot turn it.
            .child(option(self, cx, "wm-ctl-on", self.tr("启用", "On"), on).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| this.ctl_set(true, cx), // ctl: ui-only
            )))
            .child(option(self, cx, "wm-ctl-off", self.tr("停用", "Off"), !on).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| this.ctl_set(false, cx), // ctl: ui-only
            )));
        let hint = if on {
            self.tr(
                "已启用。只有这台电脑上的你能用 voxelbase ctl 控制这个窗口。",
                "On. Only you, on this computer, can control this window with voxelbase ctl.",
            )
        } else {
            self.tr("已停用。voxelbase --ctl 可只开这一次。", "Off. voxelbase --ctl turns it on for one run.")
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(div().text_size(px(11.0)).text_color(c(TEXT_3)).child(self.tr("允许命令行控制", "Allow command-line control")))
            .child(switch)
            .child(div().text_size(px(11.0)).text_color(c(TEXT_3)).child(ui::prose(hint)))
    }

    /// Turn the switch, remember it, and start or stop listening.
    pub(crate) fn ctl_set(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.preferences.ctl != on {
            let mut p = self.preferences;
            p.ctl = on;
            self.apply_preferences(p, cx);
        }
        if on {
            self.ctl_start(cx);
        } else {
            self.ctl_stop();
        }
        cx.notify();
    }

    /// Start listening (the menu switch, or `--ctl` for this run).
    pub(crate) fn ctl_start(&mut self, cx: &mut Context<Self>) {
        if self.ctl.is_some() {
            return;
        }
        let path = vb_app::ctl_wire::socket_path();
        match Listener::start(path) {
            Ok(listener) => {
                self.ctl = Some(CtlState {
                    listener,
                    settling: Vec::new(),
                    waiting: Vec::new(),
                    watchers: Vec::new(),
                    last: Vec::new(),
                    window: None,
                    shots: Vec::new(),
                    log: VecDeque::new(),
                    d3_since: None,
                    handle: None,
                    size: (0.0, 0.0, 1.0),
                    inputs: Vec::new(),
                    unseen: None,
                    scripts: VecDeque::new(),
                });
                cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
                    loop {
                        cx.background_executor().timer(POLL).await;
                        let alive = this
                            .update(cx, |this: &mut VoxelBase, cx| {
                                if this.ctl.is_none() {
                                    return false;
                                }
                                this.ctl_poll(cx);
                                true
                            })
                            .unwrap_or(false);
                        if !alive {
                            break;
                        }
                        // `input …` asked this tick: to the window, outside
                        // the view's own update.
                        let (handle, ops, unseen) = this
                            .update(cx, |this: &mut VoxelBase, _| {
                                let s = this.ctl.as_mut().unwrap();
                                (s.handle, std::mem::take(&mut s.inputs), s.unseen.take())
                            })
                            .unwrap_or((None, Vec::new(), None));
                        if let Some(native) = unseen {
                            screenshot::unseen(native);
                        }
                        if let Some(handle) = handle {
                            for op in ops {
                                let entity = this.clone();
                                let _ = cx.update_window(handle, move |_, window, cx| {
                                    let type_text = |text: &str, window: &mut Window, cx: &mut App| {
                                        let _ = entity.update(cx, |v: &mut VoxelBase, cx| {
                                            gpui::EntityInputHandler::replace_text_in_range(v, None, text, window, cx);
                                        });
                                    };
                                    match op {
                                        InputOp::Event(e) => {
                                            window.dispatch_event(e, cx);
                                        }
                                        InputOp::Key(k) => {
                                            let text = k.key_char.clone();
                                            let down = gpui::PlatformInput::KeyDown(gpui::KeyDownEvent { keystroke: k.clone(), is_held: false, prefer_character_input: false });
                                            let r = window.dispatch_event(down, cx);
                                            // As the platform does: text only when no binding or handler took the key.
                                            if r.propagate && !r.default_prevented
                                                && let Some(t) = text
                                            {
                                                type_text(&t, window, cx);
                                            }
                                            window.dispatch_event(gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke: k }), cx);
                                        }
                                        InputOp::Type(t) => type_text(&t, window, cx),
                                        InputOp::Size(w, h) => window.resize(gpui::size(px(w), px(h))),
                                    }
                                    window.refresh();
                                });
                            }
                        }
                    }
                })
                .detach();
            }
            Err(e) => {
                let t = format!("{}{e}", self.tr("命令行控制没能打开：", "Command-line control could not start: "));
                self.show_toast(t, false, cx);
            }
        }
    }

    /// Stop listening; the socket file goes with it.
    pub(crate) fn ctl_stop(&mut self) {
        self.ctl = None;
    }

    /// Loading or converting, cortical layers being computed, or the 3D
    /// pane on screen and not drawn yet (at most 15 s): answers wait for
    /// it (R5).
    fn ctl_busy(&mut self) -> bool {
        // The 3D view's first frame, and meshes or thickness built in the
        // background (MESH ••• in the status line): at most 15 s.
        let d3 = (self.viewer.settling_3d() && self.viewer.subjects_shown().is_none() && self.layout().surface.w > 0)
            || self.viewer.surface.building()
            || self.viewer.thickness_building();
        let since = self.ctl.as_mut().map(|s| &mut s.d3_since);
        let d3 = match since {
            Some(t) if d3 => t.get_or_insert_with(std::time::Instant::now).elapsed().as_secs() < 15, // clock: real
            Some(t) => {
                *t = None;
                false
            }
            None => d3,
        };
        // The header's file name still arriving or leaving letter by letter,
        // and drawer pages computed off the window thread (CARPET).
        let header = motion::Motion::playing(&self.motion.arrive).is_some() || self.motion.leaving().is_some();
        let drawer = self.fourd.as_ref().is_some_and(|f| f.drawer.working());
        // The surface gliding along the SURFACE strip (`3d fs …`), or the
        // panes gliding to a new layout (`layout`, `3d on`): a shot taken
        // meanwhile caught a pane floating over the others.
        let glide = self.viewer.surface_gliding()
            || self.swap_gliding()
            // The 3D camera turning (`3d fs flat`, `3d from …`).
            || self.viewer.camera_gliding();
        // Every subject side by side: cells still reading their images.
        let grid = self.viewer.subjects_shown().is_some_and(|s| s.busy());
        // Atlases being looked for or read (`atlas put-back`, a name table):
        // `region` asked next must see them.
        let atlases = self.regions.scanning || !self.regions.pending.is_empty();
        let inputs = self.ctl.as_ref().is_some_and(|s| !s.inputs.is_empty());
        self.nav.opening.is_some() || self.nav.exporting.is_some() || d3 || self.viewer.layers_progress().is_some() || header || drawer || glide || grid || atlases || inputs
    }

    fn ctl_poll(&mut self, cx: &mut Context<Self>) {
        let busy = self.ctl_busy();
        let opening = self.nav.opening.is_some();
        if let Some(s) = self.ctl.as_mut() {
            for w in &mut s.settling {
                if opening {
                    w.opening = true;
                } else if w.opening && w.ready.is_none() {
                    w.ready = Some(w.asked.elapsed().as_secs_f64() * 1e3);
                }
            }
        }
        let zh = self.lang_zh();
        // Answers held from the last tick: a frame has passed since.
        if !busy && let Some(s) = self.ctl.as_mut() {
            let toast = self.toast.clone();
            for Settling { tx, mut r, since, ready, .. } in s.settling.drain(..) {
                if let Some(ms) = ready
                    && let Some(o) = r.json.get_or_insert_with(|| serde_json::json!({})).as_object_mut()
                {
                    o.insert("ready_ms".into(), serde_json::json!(ms.round()));
                }
                // A warning the app showed meanwhile (a segmentation it
                // could not use, …): the person at the terminal sees it too.
                if let Some((text, false, serial)) = &toast
                    && *serial > since
                {
                    if !r.text.is_empty() {
                        r.text.push('\n');
                    }
                    r.text.push_str(&format!("! {text}"));
                    // A red toast is the thing not happening (an open that
                    // failed, …): a script must see it as a failure.
                    if r.code == 0 {
                        r.code = 2;
                    }
                    let mut j = r.json.take().unwrap_or_else(|| serde_json::json!({}));
                    if let Some(o) = j.as_object_mut() {
                        o.insert("warning".into(), serde_json::Value::String(text.clone()));
                    }
                    r.json = Some(j);
                } else if let Some((text, true, serial)) = &toast
                    && *serial > since
                    && r.text.is_empty()
                {
                    // What the command made (an export's file, a new ROI's
                    // name) when it said nothing itself.
                    r.text = text.clone();
                    let mut j = r.json.take().unwrap_or_else(|| serde_json::json!({}));
                    if let Some(o) = j.as_object_mut() {
                        o.insert("note".into(), serde_json::Value::String(text.clone()));
                    }
                    r.json = Some(j);
                }
                let _ = tx.send(r);
            }
            for tx in s.waiting.drain(..) {
                let _ = tx.send(Response::default());
            }
            // Shots asked for last tick: the frame since is on screen.
            let window = s.window;
            for (tx, path, device) in std::mem::take(&mut s.shots) {
                let r = match window.ok_or_else(|| "the window is not on screen yet".to_string()).and_then(|id| screenshot::capture_at(id, &path, device)) {
                    Ok(()) => Response {
                        code: 0,
                        text: path.display().to_string(),
                        json: Some(serde_json::json!({ "file": path })),
                    },
                    Err(e) => answer(Err(CtlError::failed(format!("截图没成：{e}"), format!("Screenshot failed: {e}"))), zh),
                };
                let _ = tx.send(r);
            }
        }
        if !busy {
            self.ctl_script_step(cx);
        }
        // `watch`: what changed since the last tick.
        if self.ctl.as_ref().is_some_and(|s| !s.watchers.is_empty()) {
            let now = self.ctl_watched();
            let s = self.ctl.as_mut().unwrap();
            let mut lines = Vec::new();
            for (k, v) in &now {
                if !s.last.iter().any(|(k2, v2)| k2 == k && v2 == v) {
                    lines.push((*k, v.clone()));
                }
            }
            if !s.last.is_empty() {
                for (k, v) in lines {
                    let r = Response {
                        code: 0,
                        text: format!("{k} {v}"),
                        json: Some(serde_json::json!({ "more": true, "event": k, "value": v })),
                    };
                    s.watchers.retain(|tx| tx.send(r.clone()).is_ok());
                }
            }
            s.last = now;
        }
        loop {
            let Some(p) = self.ctl.as_ref().and_then(|s| s.listener.rx.try_recv().ok()) else {
                break;
            };
            self.ctl_one(p, zh, cx);
        }
    }

    fn ctl_one(&mut self, p: Pending, zh: bool, cx: &mut Context<Self>) {
        let Pending { request, reply } = p;
        let words = if request.words.is_empty() { vec!["help".to_string()] } else { request.words };
        let a = match Action::parse(&words) {
            Ok(a) => a.with_base(request.cwd),
            Err(e) => {
                let _ = reply.send(answer(Err(e), zh));
                return;
            }
        };
        if let Some(s) = self.ctl.as_mut() {
            s.log.push_back((words.join(" "), Instant::now()));
            while s.log.len() > 20 {
                s.log.pop_front();
            }
        }
        let since = self.toast_serial;
        match a.verb {
            Verb::Watch => {
                let first = Response {
                    code: 0,
                    text: String::new(),
                    json: Some(serde_json::json!({ "more": true, "event": "watching" })),
                };
                if reply.send(first).is_ok()
                    && let Some(s) = self.ctl.as_mut()
                {
                    s.watchers.push(reply);
                }
            }
            Verb::Wait => {
                if let Some(s) = self.ctl.as_mut() {
                    s.waiting.push(reply);
                }
            }
            Verb::Shot => {
                if a.value("--pane").is_some() || a.value("--size").is_some() || a.flag("--3d") {
                    let _ = reply.send(answer(Err(CtlError::NotYet(a.verb)), zh));
                } else {
                    match a.path(0) {
                        Ok(path) => {
                            if let Some(s) = self.ctl.as_mut() {
                                s.shots.push((reply, path, a.flag("--device")));
                            }
                        }
                        Err(e) => {
                            let _ = reply.send(answer(Err(e), zh));
                        }
                    }
                }
            }
            Verb::Run => {
                let file = a.path(0).map(|p| p.display().to_string()).unwrap_or_default();
                match std::fs::read_to_string(&file) {
                    Ok(text) => {
                        if let Some(s) = self.ctl.as_mut() {
                            s.scripts.push_back(Script {
                                tx: reply,
                                file,
                                lines: text.lines().map(String::from).collect(),
                                next: 0,
                                base: Some(a.resolve(".")),
                                zh,
                                out: Vec::new(),
                                last: None,
                                shot: None,
                            });
                        }
                    }
                    Err(e) => {
                        let _ = reply.send(answer(Err(CtlError::failed(format!("读不了 {file}：{e}"), format!("Cannot read {file}: {e}"))), zh));
                    }
                }
            }
            _ => {
                let r = if a.verb.spec().consent {
                    // R8: a person agrees in the app; the card is not built
                    // yet, so these stay in the app's hands.
                    Err(CtlError::failed(
                        "这一步要人在 App 里点头，命令行不能替人做",
                        "This needs a person to agree in the app; the command line cannot do it for them",
                    ))
                } else {
                    self.perform(a, cx)
                };
                self.ctl_settle(reply, answer(r, zh), since);
            }
        }
        cx.notify();
    }

    fn ctl_settle(&mut self, tx: mpsc::Sender<Response>, r: Response, since: u64) {
        let opening = self.nav.opening.is_some();
        if let Some(s) = self.ctl.as_mut() {
            s.settling.push(Settling {
                tx,
                r,
                since,
                asked: std::time::Instant::now(), // clock: real
                opening,
                ready: None,
            });
        }
    }

    /// `run FILE`, one step: the line before has settled (this is called
    /// only when nothing is loading); carry out the next one. Stops at the
    /// first error, naming the line.
    fn ctl_script_step(&mut self, cx: &mut Context<Self>) {
        let Some(mut sc) = self.ctl.as_mut().and_then(|s| s.scripts.pop_front()) else { return };
        let fail = |sc: Script, n: usize, mut r: Response| {
            r.text = format!("{}:{}: {}", sc.file, n + 1, r.text);
            if r.code == 0 {
                r.code = 2;
            }
            let _ = sc.tx.send(r);
        };
        if let Some((n, rx)) = sc.shot.take() {
            match rx.try_recv() {
                Ok(r) if r.code == 0 => sc.out.push(r.text),
                Ok(r) => return fail(sc, n, r),
                Err(mpsc::TryRecvError::Empty) => {
                    sc.shot = Some((n, rx));
                    if let Some(s) = self.ctl.as_mut() {
                        s.scripts.push_front(sc);
                    }
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => return fail(sc, n, Response { code: 2, text: "shot".into(), json: None }),
            }
        }
        // The line before showed a red toast meanwhile: it did not happen.
        if let Some((n, since)) = sc.last.take()
            && let Some((text, false, serial)) = &self.toast
            && *serial > since
        {
            let text = text.clone();
            return fail(sc, n, Response { code: 2, text, json: None });
        }
        let zh = sc.zh;
        while sc.next < sc.lines.len() {
            let n = sc.next;
            sc.next += 1;
            let words = match vb_app::ctl::split_line(&sc.lines[n]) {
                Ok(w) if w.is_empty() => continue,
                Ok(w) => w,
                Err(e) => return fail(sc, n, answer(Err(CtlError::Unknown(e.to_string())), zh)),
            };
            let a = match Action::parse(&words) {
                Ok(a) => a.with_base(sc.base.clone()),
                Err(e) => return fail(sc, n, answer(Err(e), zh)),
            };
            let since = self.toast_serial;
            match a.verb {
                // Every line waits for the one before anyway.
                Verb::Wait => continue,
                Verb::Run | Verb::Watch => return fail(sc, n, answer(Err(CtlError::Usage(a.verb, "not inside run".into())), zh)),
                _ if a.verb.spec().consent => return fail(sc, n, answer(Err(CtlError::Usage(a.verb, "not inside run".into())), zh)),
                Verb::Shot => {
                    if a.value("--pane").is_some() || a.value("--size").is_some() || a.flag("--3d") {
                        return fail(sc, n, answer(Err(CtlError::NotYet(a.verb)), zh));
                    }
                    let path = match a.path(0) {
                        Ok(p) => p,
                        Err(e) => return fail(sc, n, answer(Err(e), zh)),
                    };
                    let (tx, rx) = mpsc::channel();
                    sc.shot = Some((n, rx));
                    if let Some(s) = self.ctl.as_mut() {
                        s.shots.push((tx, path, a.flag("--device")));
                    }
                }
                _ => match self.perform(a, cx) {
                    Ok(reply) => {
                        if !reply.text.is_empty() {
                            sc.out.push(reply.text);
                        }
                    }
                    Err(e) => return fail(sc, n, answer(Err(e), zh)),
                },
            }
            // The next line once this one has settled (a frame, nothing
            // loading).
            sc.last = Some((n, since));
            cx.notify();
            if let Some(s) = self.ctl.as_mut() {
                s.scripts.push_front(sc);
            }
            return;
        }
        let _ = sc.tx.send(Response { code: 0, text: sc.out.join("\n"), json: None });
    }

    /// What `watch` reports when it changes.
    fn ctl_watched(&self) -> Vec<(&'static str, String)> {
        let v = &self.viewer;
        let cross = match v.cursor_voxel() {
            Some(x) => format!("{} {} {}", x[0], x[1], x[2]),
            None => "-".into(),
        };
        vec![
            ("file", self.image_path.as_ref().map(|p| p.display().to_string()).unwrap_or_default()),
            ("crosshair", cross),
            ("layout", format!("{:?}", self.arrangement).to_lowercase()),
            ("tool", tool_word(v.edit.tool).into()),
            ("label", v.edit.label.to_string()),
            ("layers", v.overlays.len().to_string()),
            ("unsaved", self.unsaved().to_string()),
            ("loading", self.nav.opening.is_some().to_string()),
        ]
    }

    /// `status`: everything now, as text and JSON.
    pub(crate) fn ctl_status(&self) -> Reply {
        let v = &self.viewer;
        let d = v.image.dims().0;
        let sp = v.image.spacing();
        let vox = v.cursor_voxel();
        let layers: Vec<serde_json::Value> = v
            .overlays
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let st = &l.cutter().style;
                serde_json::json!({
                    "n": i + 1, "name": l.name, "visible": l.visible, "current": i == v.current_overlay,
                    "kind": stat_word(l.cutter()), "threshold": st.threshold, "max": st.max,
                    "p": l.cutter().has_p().then(|| l.cutter().p()).flatten(),
                    "sign": format!("{:?}", st.sign).to_lowercase(), "opacity": (f64::from(st.opacity) * 100.0).round() / 100.0,
                })
            })
            .collect();
        let json = serde_json::json!({
            "file": self.image_path.as_ref().map(|p| p.display().to_string()),
            "dims": d,
            "spacing": sp,
            // A run: its frames and TR (s); what is shown is in `value`.
            "frames": self.fourd.as_ref().map(|f| f.series.frames),
            "tr": self.fourd.as_ref().map(|f| f.series.tr),
            "crosshair_mm": v.cursor,
            "window_size": self.ctl.as_ref().map(|s| [s.size.0, s.size.1]),
            "scale": self.ctl.as_ref().map(|s| s.size.2),
            "space": format!("{:?}", self.image_space_cached()).to_lowercase(),
            "crosshair_voxel": vox,
            "layout": format!("{:?}", self.arrangement).to_lowercase(),
            "main": format!("{:?}", v.active_plane).to_lowercase(),
            "zoom": v.zoom,
            "window": [v.window.0, v.window.1],
            "tool": tool_word(v.edit.tool),
            "label": v.edit.label,
            "radius_mm": v.edit.radius_mm,
            "erase": v.edit.erase,
            "layers": layers,
            "3d": v.surface.shown,
            "unsaved": self.unsaved(),
            "loading": self.nav.opening.is_some(),
            "start_page": self.start,
        });
        let mut t = String::new();
        let file = self.image_path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "-".into());
        t.push_str(&format!("file       {file}\n"));
        t.push_str(&format!("dims       {} × {} × {}  ({:.2} × {:.2} × {:.2} mm)", d[0], d[1], d[2], sp[0], sp[1], sp[2]));
        if let Some(f) = &self.fourd {
            t.push_str(&format!(" × {} frames  (TR {} s)", f.series.frames, f.series.tr));
        }
        t.push('\n');
        t.push_str(&format!("crosshair  {:.1} {:.1} {:.1} mm", v.cursor[0], v.cursor[1], v.cursor[2]));
        if let Some(x) = vox {
            t.push_str(&format!("  (voxel {} {} {})", x[0], x[1], x[2]));
        }
        t.push('\n');
        t.push_str(&format!("layout     {}  main {:?}  zoom {:.2}\n", format!("{:?}", self.arrangement).to_lowercase(), v.active_plane, v.zoom));
        t.push_str(&format!("window     {} {}\n", v.window.0, v.window.1));
        t.push_str(&format!("tool       {}  label {}  radius {} mm{}\n", tool_word(v.edit.tool), v.edit.label, v.edit.radius_mm, if v.edit.erase { "  erase" } else { "" }));
        for (i, l) in v.overlays.iter().enumerate() {
            // What a researcher reads off a layer: the statistic, where
            // it is cut and which side shows.
            let st = &l.cutter().style;
            let p = match l.cutter().has_p().then(|| l.cutter().p()).flatten() {
                Some(p) => format!(" (p {}{})", if l.cutter().p_estimated() { "≈" } else { "" }, vb_app::overlays::show_p(p)),
                None => String::new(),
            };
            t.push_str(&format!(
                "layer {}    {}  {}  ≥ {}{p} {}  {:.0}%{}{}{}\n",
                i + 1,
                l.name,
                stat_word(l.cutter()),
                st.threshold,
                format!("{:?}", st.sign).to_lowercase(),
                st.opacity * 100.0,
                if l.visible { "" } else { "  (hidden)" },
                if i == v.current_overlay { "  ◀" } else { "" },
                // Read on the surfaces: by which way, or why not.
                match (&self.surface_route, i == v.current_overlay && self.on_surface) {
                    (Some(r), true) => format!(
                        "  surface {}{}",
                        if r.route.is_some() { "" } else { "✕ " },
                        if r.words.is_empty() { "same" } else { r.words.as_str() }
                    ),
                    _ => String::new(),
                }
            ));
        }
        // Meshes and the flat maps hung under them (board SurfLayers R1).
        for m in &v.meshes {
            t.push_str(&format!("layer mesh {}{}\n", m.file_name(), if m.visible { "" } else { "  (hidden)" }));
            let two = m.flats.len() > 1 || v.flat_groups().len() > 1;
            for f in &m.flats {
                t.push_str(&format!("layer flat   {}{}\n", f.name, if f.chosen && two { "  ◀" } else { "" }));
            }
        }
        t.push_str(&format!("3d         {}\n", if v.surface.shown { "on" } else { "off" }));
        t.push_str(&format!("unsaved    {}", if self.unsaved() { "yes" } else { "no" }));
        Reply { text: t, json: Some(json) }
    }
}

impl VoxelBase {
    /// The crosshair now, as `ctl` answers after moving it.
    pub(crate) fn ctl_where(&self) -> Reply {
        let v = &self.viewer;
        let c = v.cursor;
        let vox = v.cursor_voxel();
        let mut text = format!("{:.2} {:.2} {:.2} mm", c[0], c[1], c[2]);
        if let Some(x) = vox {
            text.push_str(&format!("  (voxel {} {} {})", x[0], x[1], x[2]));
        }
        Reply { text, json: Some(serde_json::json!({ "mm": c, "voxel": vox })) }
    }

    /// Move the crosshair in voxels; outside the image is refused.
    pub(crate) fn ctl_move_voxel(&mut self, f: impl FnOnce([i64; 3]) -> [i64; 3]) -> Result<(), CtlError> {
        let Some(v) = self.viewer.cursor_voxel() else {
            return Err(CtlError::failed("十字线不在影像里", "The crosshair is outside the image"));
        };
        let to = f(v.map(i64::from));
        let d = self.viewer.image.dims().0;
        if (0..3).any(|i| to[i] < 0 || to[i] >= i64::from(d[i])) {
            return Err(CtlError::failed("出了影像的范围", "Outside the image"));
        }
        self.viewer.cursor = self.viewer.image.affine().apply(to.map(|x| x as f64));
        Ok(())
    }

    /// The voxel axis that pages `plane`'s slices.
    pub(crate) fn ctl_axis(&self, plane: vb_render::Plane) -> usize {
        let world = match plane {
            vb_render::Plane::Sagittal => 0,
            vb_render::Plane::Coronal => 1,
            vb_render::Plane::Axial => 2,
        };
        let a = self.viewer.image.affine();
        let o = a.apply([0.0; 3]);
        (0..3)
            .max_by(|&i, &j| {
                let along = |k: usize| {
                    let mut e = [0.0; 3];
                    e[k] = 1.0;
                    (a.apply(e)[world] - o[world]).abs()
                };
                along(i).total_cmp(&along(j))
            })
            .unwrap_or(2)
    }

    /// `--pane ax|cor|sag`, or the main view.
    pub(crate) fn ctl_plane(&self, pane: Option<&str>) -> Result<vb_render::Plane, CtlError> {
        use vb_render::Plane as P;
        Ok(match pane {
            None => self.viewer.active_plane,
            Some("ax") => P::Axial,
            Some("cor") => P::Coronal,
            Some("sag") => P::Sagittal,
            Some(p) => {
                return Err(CtlError::failed(format!("没有这一格：{p}（ax、cor、sag）"), format!("No such pane: {p} (ax, cor, sag)")));
            }
        })
    }

    /// Three values from `i` on as a point in mm.
    pub(crate) fn ctl_point(&self, a: &Action, i: usize) -> Result<[f64; 3], CtlError> {
        Ok([a.num(i)?, a.num(i + 1)?, a.num(i + 2)?])
    }

    /// Atlas `N` of `atlas list` (1-based) as its path.
    pub(crate) fn ctl_atlas(&self, a: &Action, i: usize) -> Result<PathBuf, CtlError> {
        let n: usize = a.num(i)?;
        self.regions
            .checks
            .get(n.wrapping_sub(1))
            .map(|c| c.path.clone())
            .ok_or_else(|| CtlError::failed(format!("没有第 {n} 个图谱（atlas list）"), format!("No atlas {n} (atlas list)")))
    }

    /// Layer `N` of the words (1-based) as an index.
    /// What can go on the open image (the LAYERS page's "can go on"):
    /// its segmentations, then the runs' coverage. No path is coverage.
    /// The candidates and, after them, the shapes and flat maps beside
    /// the laid surfaces (board SurfLayers 05).
    pub(crate) fn ctl_candidates_all(&self) -> Vec<(String, Option<PathBuf>)> {
        let mut list = self.ctl_candidates();
        for p in self.viewer.surface_candidates() {
            list.push((vb_app::source3d::file_name(&p), Some(p)));
        }
        list
    }

    pub(crate) fn ctl_candidates(&self) -> Vec<(String, Option<PathBuf>)> {
        let mut out: Vec<(String, Option<PathBuf>)> = Vec::new();
        if let Some(e) = self
            .nav
            .ws
            .as_ref()
            .and_then(|ws| ws.images.iter().find(|e| Some(&e.path) == self.image_path.as_ref()))
        {
            for s in &e.segmentations {
                out.push((if s.ours { "voxelbase-edited".into() } else { s.label.clone() }, Some(s.path.clone())));
            }
            for l in self.nav.seg_extra.get(&e.path).into_iter().flatten() {
                if !out.iter().any(|o| o.1.as_ref() == Some(l)) {
                    let name = l.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    out.push((name, Some(l.clone())));
                }
            }
        }
        if self.coverage_offered() {
            out.push(("coverage".into(), None));
        }
        out
    }

    pub(crate) fn ctl_layer(&self, a: &Action, i: usize) -> Result<usize, CtlError> {
        let n: usize = a.num(i)?;
        if n == 0 || n > self.viewer.overlays.len() {
            let m = self.viewer.overlays.len();
            return Err(CtlError::failed(format!("没有第 {n} 层（共 {m} 层）"), format!("No layer {n} (there are {m})")));
        }
        Ok(n - 1)
    }

    /// `value`: the readout line, and each value as JSON.
    /// What a 4D image's number is: one frame or a summary over frames.
    fn ctl_shown(&self) -> Option<String> {
        use crate::fourd::Show as S;
        let f = self.fourd.as_ref()?;
        Some(match f.show {
            S::Frame => format!("frame {}", f.frame + 1),
            S::Mean => "mean".into(),
            S::Tsnr => "tsnr".into(),
            S::SampleMean => "sample mean".into(),
            S::Sbref => "sbref".into(),
        })
    }

    pub(crate) fn ctl_value(&self) -> Reply {
        let v = &self.viewer;
        let at = v.cursor;
        let vox = v.cursor_voxel();
        let image = vox.map(|x| v.image.value(x));
        let layers: Vec<serde_json::Value> = v
            .overlays
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let value = l.value_at(at);
                let p = value.filter(|_| l.cutter().has_p()).and_then(|x| l.cutter().p_at(x.abs()));
                serde_json::json!({ "n": i + 1, "name": l.name, "value": value, "p": p })
            })
            .collect();
        // The number first, saying what it is for a 4D image (a mean, tSNR,
        // one frame) in the words a person reads too, not only in the JSON;
        // then the regions there when atlases are open (that line used to
        // stand in for the number).
        let mut text = match image {
            Some(x) => format!("{x}"),
            None => "-".into(),
        };
        if let Some(shown) = self.ctl_shown() {
            text = format!("{text}  ({shown})");
        }
        // The label there, by name (`17 · Left-Hippocampus`).
        let label = vox.map(|x| v.labels().label(x)).filter(|&l| l != 0);
        if let Some(l) = label {
            text = format!("{text}\nlabel {l} · {}", v.label_name(l));
        }
        // Each layer's value there, with its p where it has one: what the
        // crosshair is put on a peak for.
        for (i, l) in v.overlays.iter().enumerate() {
            let Some(x) = l.value_at(at) else { continue };
            let mut line = format!("layer {}  {}  {x}", i + 1, l.name);
            if let Some(p) = l.cutter().has_p().then(|| l.cutter().p_at(x.abs())).flatten() {
                let approx = if l.cutter().p_estimated() { "≈" } else { "" };
                line.push_str(&format!("  p {approx}{}", vb_app::overlays::show_p(p)));
            }
            text = format!("{text}\n{line}");
        }
        if let Some(regions) = self.readout_line() {
            text = format!("{text}\n{regions}");
        }
        Reply {
            text,
            json: Some(serde_json::json!({ "mm": at, "voxel": vox, "image": image, "shown": self.ctl_shown(), "label": label, "label_name": label.map(|l| v.label_name(l)), "layers": layers })),
        }
    }
}

pub(crate) fn tool_word(t: vb_app::Tool) -> &'static str {
    use vb_app::{BrushKind as B, Tool as T};
    match t {
        T::Navigate => "navigate",
        T::Paint(B::Sphere) => "brush",
        T::Paint(B::Adaptive) => "adaptive",
        T::Paint(B::Geodesic) => "geodesic",
        T::Grow => "grow",
        T::Shrink => "shrink",
        T::Fill => "fill",
        T::Lasso => "lasso",
    }
}

fn answer(r: Result<Reply, CtlError>, zh: bool) -> Response {
    match r {
        Ok(reply) => Response { code: 0, text: reply.text, json: reply.json },
        Err(e) => Response { code: e.exit_code(), text: e.text(zh), json: None },
    }
}

/// A layer's statistic as a researcher names it: `z`, `t(48)`,
/// `f(2,48)`, `r`, `count`, `plain`, or `image` for a scan laid over.
pub(crate) fn stat_word(l: &vb_app::overlays::Layer) -> String {
    if l.kind_word() == "image" {
        return "image".into();
    }
    let w = format!("{:?}", l.stat).to_lowercase();
    match l.dof_text() {
        Some(d) => format!("{w}({d})"),
        None => w,
    }
}

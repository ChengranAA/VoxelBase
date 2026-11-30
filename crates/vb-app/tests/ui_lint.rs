//! UI lint: drive the real window under Xvfb and check, frame by frame,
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
//! Needs `Xvfb`, `xdotool` and ImageMagick `import`; enable with
//! `VB_GUI_TEST=1 cargo test -p vb-app --test ui_lint`.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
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
    let texts: Vec<&Probe> = d
        .of("Text")
        .filter(|p| p.b.w > 0.5)
        .filter(|p| {
            let (x, y) = p.b.centre();
            !tips
                .iter()
                .any(|t| x > t.b.x && x < t.b.right() && y > t.b.y && y < t.b.bottom())
        })
        .collect();
    // Clipped (or scrolled out of sight) on purpose: inside a Clip region.
    // (The visible area comes from that region: it is the clipping box.)
    let on_purpose = |p: &Probe| {
        clips
            .iter()
            .any(|c| c.b.contains(&p.m, 1.0) && p.m.contains(&c.b.intersect(&win), 1.0))
            || scrolls.iter().any(|c| {
                c.b.contains(&p.m, 1.0)
                    && p.m.contains(&c.b.intersect(&win), 1.0)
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
            .of("Panel")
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
        for t in &texts {
            let (cx, cy) = t.b.centre();
            // Only text drawn in the visible part of the button.
            let vb = b.b.intersect(&b.m);
            if !(cx > vb.x && cx < vb.right() && cy > vb.y && cy < vb.bottom()) {
                continue;
            }
            let (l, r) = (t.b.x - b.b.x, b.b.right() - t.b.right());
            if l < 3.0 - TOL || r < 3.0 - TOL {
                out.push(format!(
                    "{ctx}: button {:?} too tight around {:?}: {l:.1} px left, {r:.1} px right",
                    b.id, t.id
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
                "Panel" | "Image" | "Region" | "Overlay" | "Tip" | "Scroll" | "Clip"
            )
        })
        .map(|p| R {
            x: p.b.x - 1.0,
            y: p.b.y - 1.0,
            w: p.b.w + 2.0,
            h: p.b.h + 2.0,
        })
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

// --- The app under Xvfb ------------------------------------------------

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn run(cmd: &mut Command) -> String {
    let out = cmd.output().unwrap_or_else(|e| panic!("{cmd:?}: {e}"));
    assert!(
        out.status.success(),
        "{cmd:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct App {
    display: String,
    window: String,
    shot: PathBuf,
    probe: PathBuf,
    size: (u32, u32),
    _app: Kill,
    _xvfb: Kill,
}

fn scratch(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("vb-lint-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&p).unwrap();
    p
}

impl App {
    fn launch(size: (u32, u32), args: &[&str], dir: &Path) -> Self {
        Self::launch_env(size, args, dir, &[])
    }

    fn launch_env(size: (u32, u32), args: &[&str], dir: &Path, env: &[(&str, &str)]) -> Self {
        let mut xvfb = Command::new("Xvfb")
            .args(["-displayfd", "1", "-screen", "0", "2000x1300x24"])
            .args(["-extension", "COMPOSITE", "-nolisten", "tcp"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("Xvfb");
        let mut line = String::new();
        BufReader::new(xvfb.stdout.take().unwrap())
            .read_line(&mut line)
            .expect("Xvfb display");
        let display = format!(":{}", line.trim());
        let xvfb = Kill(xvfb);
        let probe = dir.join("probe.tsv");
        let _ = std::fs::remove_file(&probe);
        let app = Kill(
            Command::new(env!("CARGO_BIN_EXE_voxelbase"))
                .args(["--size", &format!("{}x{}", size.0, size.1)])
                .args(args)
                .env("DISPLAY", &display)
                .env("XDG_RUNTIME_DIR", dir)
                .env("VOXELBASE_CONFIG", dir.join("config"))
                .env("VOXELBASE_CACHE", dir.join("cache"))
                .env("VOXELBASE_PROBE", &probe)
                .env("VOXELBASE_REDUCED_MOTION", "1")
                .envs(env.iter().copied())
                .env_remove("WAYLAND_DISPLAY")
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .spawn()
                .expect("voxelbase"),
        );
        let window = run(Command::new("timeout")
            .args([
                "30",
                "xdotool",
                "search",
                "--sync",
                "--onlyvisible",
                "--name",
                "^VoxelBase",
            ])
            .env("DISPLAY", &display));
        let window = window.lines().next().unwrap().to_string();
        let a = App {
            display,
            window,
            shot: dir.join("shot.png"),
            probe,
            size,
            _app: app,
            _xvfb: xvfb,
        };
        // GPUI presents its first frame after an input event; rest the
        // pointer on an empty spot of the inspector column.
        a.rest();
        a
    }

    fn xdotool(&self, args: &[&str]) {
        run(Command::new("xdotool")
            .args(args)
            .env("DISPLAY", &self.display));
    }

    fn move_to(&self, x: f32, y: f32) {
        let (x, y) = (x.round().to_string(), y.round().to_string());
        self.xdotool(&["mousemove", "--window", &self.window, &x, &y]);
    }

    /// The pointer where it reveals nothing (bottom of the inspector).
    fn rest(&self) {
        self.move_to(self.size.0 as f32 - 140.0, self.size.1 as f32 - 60.0);
    }

    fn key(&self, k: &str) {
        self.xdotool(&["key", "--window", &self.window, k]);
    }

    fn click(&self, x: f32, y: f32) {
        self.move_to(x, y);
        self.xdotool(&["click", "1"]);
    }

    fn read(&self) -> String {
        std::fs::read_to_string(&self.probe).unwrap_or_default()
    }

    /// The frame once it has stopped changing.
    fn settle(&self) -> Dump {
        let t = Instant::now();
        let mut last = self.read();
        let mut since = Instant::now();
        while t.elapsed() < Duration::from_secs(20) {
            sleep(Duration::from_millis(60));
            let now = self.read();
            if now != last {
                last = now;
                since = Instant::now();
            } else if !last.is_empty() && since.elapsed() > Duration::from_millis(400) {
                break;
            }
        }
        let d = parse(&last);
        assert!(!d.probes.is_empty(), "no probes recorded");
        d
    }

    /// The window's pixels now.
    fn capture(&self) -> vb_render::Image {
        run(Command::new("import")
            .args([
                "-window",
                &self.window,
                &format!("PNG32:{}", self.shot.display()),
            ])
            .env("DISPLAY", &self.display));
        vb_render::Image::load_png(&self.shot).expect("capture")
    }

    /// The settled frame, checked: probes and pixels.
    fn check(&self, ctx: &str) -> Vec<String> {
        let d = self.settle();
        let mut out = lint(&d, ctx);
        out.extend(lint_pixels(&d, &self.capture(), ctx));
        out
    }

    /// Do something, then the settled frame.
    fn after(&self, act: impl FnOnce(&App)) -> Dump {
        act(self);
        sleep(Duration::from_millis(120));
        self.settle()
    }
}

/// Something that opens a panel, menu or input.
type Opener = Box<dyn Fn(&App)>;

fn enabled() -> bool {
    if std::env::var_os("VB_GUI_TEST").is_none() {
        eprintln!("skipping UI lint (set VB_GUI_TEST=1; needs Xvfb, xdotool)");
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
        app.after(|a| a.key("Escape"));
    }
}

fn phantom(size: (u32, u32), test: &str) -> (App, PathBuf) {
    // One directory per test and size: tests run in parallel.
    let dir = scratch(&format!("{test}-{}x{}", size.0, size.1));
    let app = App::launch(size, &["--phantom"], &dir);
    (app, dir)
}

// --- Tests --------------------------------------------------------------

#[test]
fn lint_rules_catch_what_they_should() {
    // Pure check of the rules on hand-written frames (no window needed).
    let frame = "window\t200\t100\n\
        Text\tcut\t150\t10\t80\t12\t0\t0\t200\t100\n\
        Text\tok\t10\t10\t20\t12\t0\t0\t200\t100\n\
        Clip\tpath\t10\t40\t50\t12\t10\t40\t50\t12\n\
        Text\tlong path\t10\t40\t90\t12\t10\t40\t50\t12\n\
        Button\ttight\t100\t60\t30\t16\t0\t0\t200\t100\n\
        Text\tSAVE\t101\t62\t28\t12\t0\t0\t200\t100\n\
        Scroll\tlist\t0\t50\t100\t20\t0\t50\t100\t20\n\
        Text\tbelow\t5\t75\t40\t10\t0\t50\t100\t20\n\
        Text\twide\t5\t55\t140\t10\t0\t50\t100\t20\n\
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
        has("\"wide\" cut off"),
        "cut at the side of a scroll area: {p:?}"
    );
    assert_eq!(p.len(), 4, "{p:?}");
}

#[test]
fn every_state_at_every_size() {
    if !enabled() {
        return;
    }
    let mut problems = Vec::new();
    for size in [
        (1440, 900),
        (1200, 820),
        (1024, 700),
        (880, 620),
        (1920, 1080),
    ] {
        let (app, _dir) = phantom(size, "states");
        sweep(
            &app,
            &format!("phantom {}x{}", size.0, size.1),
            &mut problems,
        );
    }
    report(problems);
}

#[test]
fn busy_states() {
    if !enabled() {
        return;
    }
    // Computing layers, meshing, thickness: pinned at 62 % so their dot
    // bars and labels stay on screen long enough to check, with layers on.
    let mut problems = Vec::new();
    for size in [(1440, 900), (1024, 700), (880, 620)] {
        let dir = scratch(&format!("busy-{}x{}", size.0, size.1));
        let app = App::launch_env(
            size,
            &["--phantom"],
            &dir,
            &[("VOXELBASE_PROBE_PROGRESS", "0.62")],
        );
        app.after(|a| a.key("y"));
        sweep(&app, &format!("busy {}x{}", size.0, size.1), &mut problems);
    }
    report(problems);
}

#[test]
fn the_start_screen() {
    if !enabled() {
        return;
    }
    let mut problems = Vec::new();
    for size in [(1440, 900), (880, 620)] {
        let dir = scratch(&format!("start-{}x{}", size.0, size.1));
        let app = App::launch(size, &[], &dir);
        problems.extend(lint(&app.settle(), &format!("start {}x{}", size.0, size.1)));
    }
    report(problems);
}

#[test]
fn zoom_controls_stay_put() {
    if !enabled() {
        return;
    }
    let (app, _dir) = phantom((1200, 820), "zoom");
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
    report(problems);
}

#[test]
fn buttons_answer_and_toggles_come_back() {
    if !enabled() {
        return;
    }
    let (app, _dir) = phantom((1440, 900), "buttons");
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
            || id == "glyph"
    };
    let ids: Vec<String> = d0
        .of("Button")
        .filter(|p| safe(&p.id))
        .map(|p| p.id.clone())
        .collect();
    assert!(
        ids.len() >= 15,
        "expected the rail, pages and zoom buttons: {ids:?}"
    );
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
        .filter(|id| id.starts_with("page-") || *id == "t-files" || *id == "pen" || *id == "glyph")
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
    let (img, _) = vb_core::synthetic::mp2rage_phantom();
    vb_core::nifti::write_volume(anat.join("sub-01_ses-1_T1w.nii.gz"), &img).unwrap();
    let dims = Dims([40, 30, 20]);
    let frames: Vec<Volume<f32>> = (0..24)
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

    let mut problems = Vec::new();
    for size in [(1440, 900), (1024, 700)] {
        let app = App::launch(size, &[root.to_str().unwrap()], &dir);
        let ctx = format!("bids {}x{}", size.0, size.1);
        problems.extend(lint(&app.settle(), &format!("{ctx} · rest")));
        let d = app.after(|a| {
            a.key("grave");
            a.rest();
        });
        problems.extend(lint(&d, &format!("{ctx} · navigator")));
        drop(app);

        let app = App::launch(size, &[bold.to_str().unwrap()], &dir);
        let ctx = format!("4d {}x{}", size.0, size.1);
        sweep(&app, &ctx, &mut problems);
        let d = app.settle();
        if let Some(b) = d.button("show-menu").map(|p| p.b) {
            let (x, y) = b.centre();
            let m = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            problems.extend(lint(&m, &format!("{ctx} · display menu")));
            app.after(|a| a.key("Escape"));
        } else {
            problems.push(format!("{ctx}: no display menu button on the timeline"));
        }
        if let Some(b) = d.button("to-segment").map(|p| p.b) {
            let (x, y) = b.centre();
            let folded = app.after(|a| {
                a.click(x, y);
                a.rest();
            });
            problems.extend(lint(&folded, &format!("{ctx} · timeline folded")));
        }
    }
    report(problems);
}

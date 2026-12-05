//! End-to-end GUI test: the real GPUI window under Xvfb.
//!
//! Drives the `voxelbase` binary with synthetic X input and checks that the
//! three slice panes on screen match what `Viewer` (the same logic, run
//! offline with the CPU reference renderer) says they should show. This
//! catches shell bugs such as wrong channel order, scaling, offsets, or
//! input mapped to the wrong place.
//!
//! Needs `Xvfb`, `xdotool` and ImageMagick `import`; enable with
//! `VB_GUI_TEST=1 cargo test -p vb-app --test gui`. Failing captures are
//! written to `target/visual-diff/`.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use vb_app::{BrushKind, Button, Layout, Peer, Tool, Viewer};
use vb_core::synthetic::mp2rage_phantom;
use vb_render::Image;

const W: u32 = 1200;
const H: u32 = 820;
const TOL: u8 = 0;
const MAX_BAD_FRACTION: f64 = 0.0;

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Session {
    display: String,
    window: String,
    scratch: PathBuf,
    _app: Kill,
    _xvfb: Kill,
}

/// The author id of test device `n` (what `--author n` signs as).
fn tid(n: u32) -> u32 {
    vb_sync::DeviceKey::test_device(n).author()
}

fn key(n: u32) -> std::sync::Arc<vb_sync::DeviceKey> {
    std::sync::Arc::new(vb_sync::DeviceKey::test_device(n))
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

impl Session {
    fn start() -> Self {
        Self::start_with(&[])
    }

    fn start_with(extra: &[&str]) -> Self {
        // Let Xvfb pick a free display and report it (-displayfd), so stale
        // locks from earlier runs cannot collide with ours.
        let mut xvfb = Command::new("Xvfb")
            .args(["-displayfd", "1", "-screen", "0", "1600x1000x24"])
            // No Composite: forces a plain 24-bit visual, as on most real X servers.
            .args(["-extension", "COMPOSITE", "-nolisten", "tcp"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("Xvfb");
        let mut line = String::new();
        BufReader::new(xvfb.stdout.take().unwrap())
            .read_line(&mut line)
            .expect("Xvfb display");
        let n: u32 = line
            .trim()
            .parse()
            .unwrap_or_else(|_| panic!("Xvfb did not start ({line:?})"));
        let xvfb = Kill(xvfb);
        let display = format!(":{n}");
        let scratch = std::env::temp_dir().join(format!("vb-gui-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        collab_on(&scratch.join("config"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&scratch, std::fs::Permissions::from_mode(0o700)).unwrap();
        }

        let app = Kill(
            Command::new(env!("CARGO_BIN_EXE_voxelbase"))
                .args(["--size", &format!("{W}x{H}")])
                .arg("--phantom")
                .arg("--save")
                .arg(scratch.join("edited.nii.gz"))
                .args(extra)
                .env("DISPLAY", &display)
                .env("XDG_RUNTIME_DIR", &scratch)
                .env("VOXELBASE_CONFIG", scratch.join("config"))
                // The CPU renderer is the reference for pixels (board GPU3D).
                .env("VOXELBASE_3D", "cpu")
                .env_remove("WAYLAND_DISPLAY")
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .spawn()
                .expect("voxelbase"),
        );
        let window = run(Command::new("timeout")
            .args([
                "20",
                "xdotool",
                "search",
                "--sync",
                "--onlyvisible",
                "--name",
                "^VoxelBase$",
            ])
            .env("DISPLAY", &display));
        let window = window.lines().next().unwrap().to_string();
        let s = Session {
            display,
            window,
            scratch,
            _app: app,
            _xvfb: xvfb,
        };
        // Under Xvfb (no window manager) GPUI presents its first frame only
        // after an input event; move into the info pane, which changes nothing.
        s.xdotool(&[
            "mousemove",
            "--window",
            &s.window,
            &format!("{}", W * 3 / 4),
            &format!("{}", H * 3 / 4),
        ]);
        s
    }

    fn xdotool(&self, args: &[&str]) {
        run(Command::new("xdotool")
            .args(args)
            .env("DISPLAY", &self.display));
    }

    fn click(&self, x: u32, y: u32) {
        self.xdotool(&[
            "mousemove",
            "--window",
            &self.window,
            &x.to_string(),
            &y.to_string(),
            "click",
            "1",
        ]);
    }

    /// Click with a modifier key held (e.g. "shift", "alt").
    fn click_with(&self, modifier: &str, x: u32, y: u32) {
        self.xdotool(&[
            "mousemove",
            "--window",
            &self.window,
            &x.to_string(),
            &y.to_string(),
            "keydown",
            modifier,
            "click",
            "1",
            "keyup",
            modifier,
        ]);
    }

    fn wheel(&self, x: u32, y: u32, button: u8) {
        self.xdotool(&[
            "mousemove",
            "--window",
            &self.window,
            &x.to_string(),
            &y.to_string(),
        ]);
        self.xdotool(&["click", &button.to_string()]);
    }

    /// Press at `from`, move to `to` with the button held, release.
    fn drag(&self, from: (u32, u32), to: (u32, u32)) {
        let w = &self.window;
        self.xdotool(&[
            "mousemove",
            "--window",
            w,
            &from.0.to_string(),
            &from.1.to_string(),
        ]);
        self.xdotool(&["mousedown", "1"]);
        self.xdotool(&[
            "mousemove",
            "--window",
            w,
            &to.0.to_string(),
            &to.1.to_string(),
        ]);
        self.xdotool(&["mouseup", "1"]);
    }

    fn key(&self, key: &str) {
        self.xdotool(&["key", "--window", &self.window, key]);
    }

    /// Capture the window, retrying until it equals `expected` or time runs out
    /// (the app needs a moment to process input and present).
    fn capture_matching(&self, name: &str, expected: &Image) {
        self.capture_matching_with(name, expected, None)
    }

    /// For tilted panes: as [`capture_matching`], except that a pixel may
    /// differ when its sample lies within 1/1000 voxel of a voxel boundary
    /// (GPU and CPU round such points either way; both are the nearest
    /// voxel to within float precision). Untilted panes stay exact.
    fn capture_matching_tilted(&self, name: &str, model: &Viewer) {
        self.capture_matching_with(name, &model.compose_cpu(W, H), Some(model))
    }

    fn capture_matching_with(&self, name: &str, expected: &Image, model: Option<&Viewer>) {
        let path = self.scratch.join(format!("{name}.png"));
        let t = Instant::now();
        loop {
            sleep(Duration::from_millis(250));
            run(Command::new("import")
                .args([
                    "-window",
                    &self.window,
                    &format!("PNG32:{}", path.display()),
                ])
                .env("DISPLAY", &self.display));
            let shot = Image::load_png(&path).expect("capture");
            let result = compare_panes(&shot, expected, model);
            if result.is_ok() {
                return;
            }
            if t.elapsed() > Duration::from_secs(8) {
                save_failure(name, &shot, expected);
                panic!("{name}: {}", result.unwrap_err());
            }
        }
    }
}

fn crop(img: &Image, x: u32, y: u32, w: u32, h: u32) -> Image {
    let mut rgba = Vec::with_capacity((4 * w * h) as usize);
    for row in y..y + h {
        let s = (4 * (row * img.width + x)) as usize;
        rgba.extend_from_slice(&img.rgba[s..s + 4 * w as usize]);
    }
    Image {
        width: w,
        height: h,
        rgba,
    }
}

/// Whether the sample of pane pixel (`x`, `y`) lies within 1/1000 voxel of
/// a voxel boundary (on any axis) in a tilted pane of `model`.
fn on_a_boundary(model: &Viewer, plane: vb_render::Plane, r: vb_app::Rect, x: u32, y: u32) -> bool {
    if !model.is_oblique(plane) {
        return false;
    }
    let view = model.view(plane, r);
    let w = view.pixel_to_world(x as f64, y as f64);
    let Some(inv) = model.image.affine().inverse() else {
        return false;
    };
    inv.apply(w)
        .iter()
        .any(|c| ((c - c.floor()) - 0.5).abs() < 1e-3)
}

fn compare_panes(shot: &Image, expected: &Image, model: Option<&Viewer>) -> Result<(), String> {
    if (shot.width, shot.height) != (expected.width, expected.height) {
        return Err(format!(
            "window is {}x{}, expected {}x{}",
            shot.width, shot.height, expected.width, expected.height
        ));
    }
    let layout = Layout::new(W, H);
    for (plane, r) in layout.panes {
        let mut got = crop(shot, r.x, r.y, r.w, r.h);
        let want = crop(expected, r.x, r.y, r.w, r.h);
        // The mini map (bottom-right, while zoomed in) is not part of the
        // rendered slice: compare everything else.
        let m = 92 + 10 + 1;
        for y in r.h.saturating_sub(m)..r.h {
            for x in r.w.saturating_sub(m)..r.w {
                let i = (4 * (y * r.w + x)) as usize;
                got.rgba[i..i + 4].copy_from_slice(&want.rgba[i..i + 4]);
            }
        }
        // The view's rounded bottom corners mask a few pixels: styling,
        // not the slice. Everything else must match exactly.
        let c = 6;
        for y in r.h.saturating_sub(c)..r.h {
            for x in (0..c).chain(r.w.saturating_sub(c)..r.w) {
                let i = (4 * (y * r.w + x)) as usize;
                got.rgba[i..i + 4].copy_from_slice(&want.rgba[i..i + 4]);
            }
        }
        if let Some(m) = model {
            for y in 0..r.h {
                for x in 0..r.w {
                    let i = (4 * (y * r.w + x)) as usize;
                    if got.rgba[i..i + 4] != want.rgba[i..i + 4] && on_a_boundary(m, plane, r, x, y)
                    {
                        got.rgba[i..i + 4].copy_from_slice(&want.rgba[i..i + 4]);
                    }
                }
            }
        }
        let d = got.diff(&want, TOL);
        if d.bad_fraction() > MAX_BAD_FRACTION {
            return Err(format!(
                "{plane:?} pane: {} of {} pixels differ (max {})",
                d.bad_pixels, d.total_pixels, d.max_delta
            ));
        }
    }
    // The info pane must show text, i.e. not be a flat colour.
    let i = layout.inspector;
    let info = crop(shot, i.x, i.y, i.w, i.h);
    let (pixels, _) = info.rgba.as_chunks::<4>();
    if pixels.iter().all(|p| p == &info.rgba[..4]) {
        return Err("info pane is empty".into());
    }
    Ok(())
}

fn save_failure(name: &str, shot: &Image, expected: &Image) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/visual-diff");
    shot.save_png(dir.join(format!("gui-{name}.actual.png")))
        .ok();
    expected
        .save_png(dir.join(format!("gui-{name}.expected.png")))
        .ok();
    if (shot.width, shot.height) == (expected.width, expected.height) {
        shot.diff_image(expected, TOL)
            .save_png(dir.join(format!("gui-{name}.diff.png")))
            .ok();
    }
}

#[test]
fn gui_matches_viewer_logic() {
    if std::env::var_os("VB_GUI_TEST").is_none() {
        eprintln!("skipping GUI test (set VB_GUI_TEST=1; needs Xvfb, xdotool, ImageMagick)");
        return;
    }
    let (img, lab) = mp2rage_phantom();
    let mut model = Viewer::new(img, Some(lab));
    let layout = Layout::new(W, H);
    let s = Session::start();

    s.capture_matching("startup", &model.compose_cpu(W, H));

    // Click in the axial pane.
    let (_, ax) = layout.panes[0];
    let (cx, cy) = (ax.x + ax.w / 3, ax.y + ax.h / 3);
    s.click(cx, cy);
    model.point(&layout, cx as f64, cy as f64);
    s.capture_matching("click_axial", &model.compose_cpu(W, H));

    // Wheel up twice over the coronal pane.
    let (_, co) = layout.panes[1];
    s.wheel(co.x + co.w / 2, co.y + co.h / 2, 4);
    s.wheel(co.x + co.w / 2, co.y + co.h / 2, 4);
    model.scroll(
        &layout,
        (co.x + co.w / 2) as f64,
        (co.y + co.h / 2) as f64,
        2,
    );
    s.capture_matching("wheel_coronal", &model.compose_cpu(W, H));

    // Zoom in and hide labels from the keyboard.
    s.key("plus");
    model.zoom_step(1);
    s.key("l");
    model.show_labels = false;
    s.capture_matching("zoom_hide_labels", &model.compose_cpu(W, H));

    // --- Editing -------------------------------------------------------
    // Labels back on, brush tool, label 7, bigger brush.
    for k in ["l", "t", "7", "bracketright", "bracketright"] {
        s.key(k);
    }
    model.show_labels = true;
    model.edit.tool = model.edit.tool.next();
    model.edit.label = 7;
    model.edit.radius_mm *= 1.25 * 1.25;

    // Drag a stroke across the axial pane.
    let from = (ax.x + ax.w / 2 - 30, ax.y + ax.h / 2);
    let to = (ax.x + ax.w / 2 + 30, ax.y + ax.h / 2 + 10);
    s.drag(from, to);
    model.pointer_down(&layout, from.0 as f64, from.1 as f64, Button::Primary);
    model.pointer_move(&layout, to.0 as f64, to.1 as f64, Some(Button::Primary));
    let op = model.pointer_up().expect("stroke painted something");
    assert!(op.writes.len() > 20);
    s.capture_matching("paint_stroke", &model.compose_cpu(W, H));

    s.key("ctrl+z");
    assert!(model.undo());
    s.capture_matching("undo", &model.compose_cpu(W, H));

    s.key("ctrl+shift+z");
    assert!(model.redo());
    s.capture_matching("redo", &model.compose_cpu(W, H));

    // Save and compare the file with the model's labels.
    s.key("ctrl+s");
    let saved = s.scratch.join("edited.nii.gz");
    let t = Instant::now();
    let labels = loop {
        if let Ok(l) = vb_core::nifti::read_labels(&saved) {
            break l;
        }
        assert!(
            t.elapsed() < Duration::from_secs(8),
            "labels were not saved"
        );
        sleep(Duration::from_millis(200));
    };
    assert_eq!(labels.data, model.seg.labels.to_dense().data);
    assert!(labels.data.contains(&7));

    // --- Cortical layers ----------------------------------------------------
    s.key("y");
    model.toggle_layers();
    s.capture_matching("layers", &model.compose_cpu(W, H));

    // Grow the WM border with layers on: layers update with the edit.
    // (Back to the fitted view first, so the border is on screen.)
    s.key("0");
    model.reset_view();
    for k in ["t", "t", "t", "2"] {
        s.key(k);
    }
    for _ in 0..3 {
        model.edit.tool = model.edit.tool.next();
    }
    assert_eq!(model.edit.tool, Tool::Grow);
    model.edit.label = 2;
    let view = model.view(vb_render::Plane::Axial, ax);
    let edge = model.image.affine().apply([48.0 + 0.62 * 40.0, 48.0, 40.0]);
    let (ex, ey) = view.world_to_pixel(edge);
    let (ex, ey) = (ax.x + ex as u32, ax.y + ey as u32);
    s.drag((ex, ey), (ex, ey + 6));
    model.pointer_down(&layout, ex as f64, ey as f64, Button::Primary);
    model.pointer_move(&layout, ex as f64, (ey + 6) as f64, Some(Button::Primary));
    model.pointer_up().expect("border moved");
    model.take_label_updates();
    s.capture_matching("layers_after_grow", &model.compose_cpu(W, H));

    s.key("u");
    let mut p = model.layer_params;
    p.method = vb_layers::Method::Equidistant;
    model.set_layer_params(p);
    s.capture_matching("layers_equidistant", &model.compose_cpu(W, H));
}

/// Two real windows (each on its own X display) joined to one server:
/// a stroke painted in one appears in the other, and each shows the
/// other's cursor.
#[test]
fn two_windows_collaborate() {
    if std::env::var_os("VB_GUI_TEST").is_none() {
        eprintln!("skipping GUI test (set VB_GUI_TEST=1)");
        return;
    }
    let server = vb_sync::ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let url = server.url();
    let dir = std::env::temp_dir().join(format!("vb-gui-journal-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let j = dir.to_string_lossy().to_string();
    let a = Session::start_with(&[
        "--join",
        &url,
        "--name",
        "ana",
        "--author",
        "1",
        "--journal",
        &j,
    ]);
    let b = Session::start_with(&[
        "--join",
        &url,
        "--name",
        "ben",
        "--author",
        "2",
        "--journal",
        &j,
    ]);

    // Models of both windows: ana is test device 1, ben 2;
    // both start with the crosshair in the same place and announce it.
    let model = || {
        let (img, lab) = mp2rage_phantom();
        Viewer::new(img, Some(lab))
    };
    let (mut ma, mut mb) = (model(), model());
    let start = ma.cursor;
    let peer = |name: &str| Peer {
        name: name.into(),
        cursor: Some(start),
    };
    assert!(ma.join_session(tid(1), &[], [(tid(2), peer("ben"))]));
    assert!(mb.join_session(tid(2), &[], [(tid(1), peer("ana"))]));
    a.capture_matching("collab_a_start", &ma.compose_cpu(W, H));
    b.capture_matching("collab_b_start", &mb.compose_cpu(W, H));

    // Ana paints with label 7.
    let layout = Layout::new(W, H);
    let (_, ax) = layout.panes[0];
    for k in ["t", "7"] {
        a.key(k);
    }
    ma.edit.tool = Tool::Paint(BrushKind::Sphere);
    ma.edit.label = 7;
    let from = (ax.x + ax.w / 2 - 25, ax.y + ax.h / 2 + 5);
    let to = (ax.x + ax.w / 2 + 25, ax.y + ax.h / 2 - 5);
    a.drag(from, to);
    ma.pointer_down(&layout, from.0 as f64, from.1 as f64, Button::Primary);
    ma.pointer_move(&layout, to.0 as f64, to.1 as f64, Some(Button::Primary));
    let op = ma.pointer_up().unwrap();
    a.capture_matching("collab_a_painted", &ma.compose_cpu(W, H));

    // Ben's window shows ana's stroke.
    mb.apply_remote(&op, 1);
    b.capture_matching("collab_b_sees_stroke", &mb.compose_cpu(W, H));

    // Ben moves his crosshair; ana sees his cursor marker move.
    let (_, co) = layout.panes[1];
    let p = (co.x + co.w / 3, co.y + co.h / 3);
    b.click(p.0, p.1);
    mb.point(&layout, p.0 as f64, p.1 as f64);
    ma.peer_cursor(2, mb.cursor);
    a.capture_matching("collab_a_sees_cursor", &ma.compose_cpu(W, H));
}

/// A stroke made offline that collides with a collaborator's: the window
/// flags it after reconnecting, jumps to it and settles it.
#[test]
fn conflict_review() {
    if std::env::var_os("VB_GUI_TEST").is_none() {
        eprintln!("skipping GUI test (set VB_GUI_TEST=1)");
        return;
    }
    let server = vb_sync::ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let url = server.url();
    let layout = Layout::new(W, H);
    let (_, ax) = layout.panes[0];
    let spot = ((ax.x + ax.w / 2 + 20) as f64, (ax.y + ax.h / 2 + 10) as f64);
    let model = |author| {
        let (img, lab) = mp2rage_phantom();
        let mut v = Viewer::new(img, Some(lab));
        assert!(v.join_session(author, &[], []));
        v.edit.tool = Tool::Paint(BrushKind::Sphere);
        v
    };
    let paint = |v: &mut Viewer, label| {
        v.edit.label = label;
        v.pointer_down(&layout, spot.0, spot.1, Button::Primary);
        v.pointer_up().unwrap()
    };
    let room = {
        let (img, _) = mp2rage_phantom();
        let p = vb_store::MemoryPyramid::from_volume(img);
        vb_sync::room_id(&p, &model(tid(9)).seg.labels)
    };

    // Ben paints label 5 and it reaches the server.
    let mut mb = model(tid(2));
    let op_b = paint(&mut mb, 5);
    {
        let ben = vb_sync::SyncClient::start(
            vb_sync::ClientOptions::new(&url, &room, "ben", key(2)),
            [],
            Vec::new(),
        );
        ben.send_op(&op_b);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ben
            .poll()
            .iter()
            .any(|e| matches!(e, vb_sync::Event::Ack { .. }))
        {
            assert!(Instant::now() < deadline, "ben's op was not stored");
            sleep(Duration::from_millis(10));
        }
    }

    // Ana painted label 3 on the same spot while offline (in her journal).
    let mut ma = model(tid(1));
    let op_a = paint(&mut ma, 3);
    let dir = std::env::temp_dir().join(format!("vb-gui-conflict-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let fnv = url.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    }) as u32;
    {
        let (mut j, _) =
            vb_sync::Journal::open(&dir.join(format!("{room}-{fnv:08x}.journal")), Some(tid(1)))
                .unwrap();
        j.record_op(&op_a, None);
    }

    // Her window comes online: gets ben's op (seq 1), sends hers (seq 2).
    let j = dir.to_string_lossy().to_string();
    let a = Session::start_with(&[
        "--join", &url, "--name", "ana", "--author", "1", "--journal", &j,
    ]);
    ma.apply_remote(&op_b, 1);
    ma.acknowledge(op_a.id, 2);
    assert_eq!(
        ma.conflict_count(),
        op_a.writes.len().min(op_b.writes.len())
    );
    // The model painted through pointer events; the window's pointer is
    // elsewhere, so no brush outline.
    ma.hover = None;
    a.capture_matching("conflict_flagged", &ma.compose_cpu(W, H));

    a.key("n");
    assert!(ma.next_conflict());
    a.capture_matching("conflict_focused", &ma.compose_cpu(W, H));

    a.key("m");
    assert!(ma.resolve_conflicts(vb_app::Resolution::KeepMine));
    assert_eq!(ma.conflict_count(), 0);
    a.capture_matching("conflict_kept_mine", &ma.compose_cpu(W, H));

    // The resolution reached the server: a newcomer sees ana's label.
    let mut late = model(tid(3));
    let cai = vb_sync::SyncClient::start(
        vb_sync::ClientOptions::new(&url, &room, "cai", key(3)),
        [],
        Vec::new(),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        for e in cai.poll() {
            if let vb_sync::Event::Op { op, seq } = e {
                late.apply_remote(&op, seq);
            }
        }
        if late.seg.labels.to_dense().data == ma.seg.labels.to_dense().data {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "resolution did not reach the server"
        );
        sleep(Duration::from_millis(20));
    }
}

/// Fill, straight line (shift+click) and label picking (alt+click) in the
/// real window, against the model.
#[test]
fn fill_line_and_pick() {
    if std::env::var_os("VB_GUI_TEST").is_none() {
        eprintln!("skipping GUI test (set VB_GUI_TEST=1)");
        return;
    }
    let (img, lab) = mp2rage_phantom();
    let mut model = Viewer::new(img, Some(lab));
    let layout = Layout::new(W, H);
    let (_, ax) = layout.panes[0];
    let s = Session::start();
    s.capture_matching("tools_start", &model.compose_cpu(W, H));

    // A pixel of the axial pane on grey matter (label 3).
    let gm = (ax.x + ax.w / 2..ax.x + ax.w)
        .map(|x| (x, ax.y + ax.h / 2))
        .find(|&(x, y)| {
            model
                .world_at_pixel(&layout, x as f64, y as f64)
                .is_some_and(|v| model.seg.labels.get(v) == 3)
        })
        .expect("grey matter on the row");

    // Fill the grey-matter ring on this slice with label 7.
    s.key("f");
    s.key("7");
    model.edit.tool = Tool::Fill;
    model.edit.label = 7;
    s.click(gm.0, gm.1);
    model.pointer_down(&layout, gm.0 as f64, gm.1 as f64, Button::Primary);
    assert!(model.pointer_up().expect("filled").writes.len() > 100);
    s.capture_matching("tools_fill", &model.compose_cpu(W, H));

    // Brush, label 9: a dot, then shift+click draws a line to a second point.
    s.key("b");
    s.key("9");
    model.edit.tool = Tool::Paint(BrushKind::Sphere);
    model.edit.label = 9;
    let a = (ax.x + ax.w / 2 - 40, ax.y + ax.h / 2 - 30);
    let b = (ax.x + ax.w / 2 + 40, ax.y + ax.h / 2 + 20);
    s.click(a.0, a.1);
    model.pointer_down(&layout, a.0 as f64, a.1 as f64, Button::Primary);
    model.pointer_up();
    s.click_with("shift", b.0, b.1);
    let shift = vb_app::Mods {
        shift: true,
        alt: false,
    };
    model.pointer_down_with(&layout, b.0 as f64, b.1 as f64, Button::Primary, shift);
    model.pointer_up().expect("line");
    model.hover = Some((b.0 as f64, b.1 as f64));
    s.capture_matching("tools_line", &model.compose_cpu(W, H));

    // Alt+click on the filled ring picks label 7; the next dab paints 7.
    s.click_with("alt", gm.0, gm.1);
    let alt = vb_app::Mods {
        shift: false,
        alt: true,
    };
    model.pointer_down_with(&layout, gm.0 as f64, gm.1 as f64, Button::Primary, alt);
    model.pointer_up();
    assert_eq!(model.edit.label, 7);
    let c = (ax.x + ax.w / 2, ax.y + ax.h / 2);
    s.click(c.0, c.1);
    model.pointer_down(&layout, c.0 as f64, c.1 as f64, Button::Primary);
    model.pointer_up().expect("dab");
    model.hover = Some((c.0 as f64, c.1 as f64));
    s.capture_matching("tools_pick", &model.compose_cpu(W, H));
}

/// Clicking the 3D surface moves the crosshair (and so the slices) to the
/// picked point; dragging rotates without moving it.
#[test]
fn surface_view_picks_and_rotates() {
    if std::env::var_os("VB_GUI_TEST").is_none() {
        eprintln!("skipping GUI test (set VB_GUI_TEST=1)");
        return;
    }
    let (img, lab) = mp2rage_phantom();
    let mut model = Viewer::new(img, Some(lab));
    let layout = Layout::new(W, H);
    let s = Session::start();
    model.update_surface();
    let _ = model.surface_image(layout.surface);
    s.capture_matching("surface_start", &model.compose_cpu(W, H));

    // Click a point on the surface, off-centre.
    let r = layout.surface;
    let p = (r.x + r.w / 2 + 30, r.y + r.h / 2 - 20);
    s.click(p.0, p.1);
    let before = model.cursor;
    model.pointer_down(&layout, p.0 as f64, p.1 as f64, Button::Primary);
    model.pointer_up();
    assert_ne!(model.cursor, before, "the click hit the surface");
    s.capture_matching("surface_pick", &model.compose_cpu(W, H));

    // Drag to rotate: the slices stay where they are.
    s.drag(
        (r.x + r.w / 2, r.y + r.h / 2),
        (r.x + r.w / 2 + 80, r.y + r.h / 2 + 30),
    );
    s.capture_matching("surface_rotated", &model.compose_cpu(W, H));
}

/// 3D QC: colouring keys and the topology check (whose jumps move the
/// slices exactly as in the model).
#[test]
fn qc_colouring_and_topology() {
    if std::env::var_os("VB_GUI_TEST").is_none() {
        eprintln!("skipping GUI test (set VB_GUI_TEST=1)");
        return;
    }
    let (img, lab) = mp2rage_phantom();
    let mut model = Viewer::new(img, Some(lab));
    let layout = Layout::new(W, H);
    let s = Session::start();
    model.update_surface();
    s.capture_matching("qc_start", &model.compose_cpu(W, H));
    s.key("j");
    s.capture_matching("qc_thickness", &model.compose_cpu(W, H));
    s.key("j");
    s.capture_matching("qc_curvature", &model.compose_cpu(W, H));
    // Topology: check, then (if anything is found) jump to the first issue.
    s.key("q");
    model.next_topology_issue();
    s.capture_matching("qc_topology", &model.compose_cpu(W, H));
    if model.topology().is_some_and(|(t, _)| t.issues.len() > 1) {
        s.key("q");
        model.next_topology_issue();
        s.capture_matching("qc_next_issue", &model.compose_cpu(W, H));
    }
    let _ = layout;
}

/// Lasso (P) in the real window, then interpolation between slices (Z).
#[test]
fn lasso_and_interpolation() {
    if std::env::var_os("VB_GUI_TEST").is_none() {
        eprintln!("skipping GUI test (set VB_GUI_TEST=1)");
        return;
    }
    let (img, lab) = mp2rage_phantom();
    let mut model = Viewer::new(img, Some(lab));
    let layout = Layout::new(W, H);
    let (_, ax) = layout.panes[0];
    let s = Session::start();
    s.capture_matching("lasso_start", &model.compose_cpu(W, H));

    // A pentagon outline with label 9.
    s.key("p");
    s.key("9");
    model.edit.tool = Tool::Lasso;
    model.edit.label = 9;
    let (cx, cy) = (ax.x + ax.w / 2, ax.y + ax.h / 2);
    let pts = [
        (cx - 56, cy - 28),
        (cx, cy - 63),
        (cx + 56, cy - 28),
        (cx + 35, cy + 42),
        (cx - 35, cy + 42),
    ];
    s.xdotool(&[
        "mousemove",
        "--window",
        &s.window,
        &pts[0].0.to_string(),
        &pts[0].1.to_string(),
    ]);
    s.xdotool(&["mousedown", "1"]);
    model.pointer_down(&layout, pts[0].0 as f64, pts[0].1 as f64, Button::Primary);
    for p in &pts[1..] {
        s.xdotool(&[
            "mousemove",
            "--window",
            &s.window,
            &p.0.to_string(),
            &p.1.to_string(),
        ]);
        model.pointer_move(&layout, p.0 as f64, p.1 as f64, Some(Button::Primary));
    }
    s.xdotool(&["mouseup", "1"]);
    let op = model.pointer_up().expect("lasso filled");
    assert!(op.writes.len() > 500);
    model.hover = Some((pts[4].0 as f64, pts[4].1 as f64));
    s.capture_matching("lasso_filled", &model.compose_cpu(W, H));

    // Two slices further up, a smaller lasso; Z fills the slice between.
    for _ in 0..2 {
        s.wheel(cx, cy, 4);
    }
    model.scroll(&layout, cx as f64, cy as f64, 2);
    let small = [
        (cx - 20, cy - 10),
        (cx + 20, cy - 10),
        (cx + 20, cy + 15),
        (cx - 20, cy + 15),
    ];
    s.xdotool(&[
        "mousemove",
        "--window",
        &s.window,
        &small[0].0.to_string(),
        &small[0].1.to_string(),
    ]);
    s.xdotool(&["mousedown", "1"]);
    model.pointer_down(
        &layout,
        small[0].0 as f64,
        small[0].1 as f64,
        Button::Primary,
    );
    for p in &small[1..] {
        s.xdotool(&[
            "mousemove",
            "--window",
            &s.window,
            &p.0.to_string(),
            &p.1.to_string(),
        ]);
        model.pointer_move(&layout, p.0 as f64, p.1 as f64, Some(Button::Primary));
    }
    s.xdotool(&["mouseup", "1"]);
    model.pointer_up().expect("second lasso");
    s.key("z");
    model.interpolate_label().expect("interpolated");
    // Show the interpolated slice.
    s.wheel(cx, cy, 5);
    model.scroll(&layout, cx as f64, cy as f64, -1);
    model.hover = Some((small[3].0 as f64, small[3].1 as f64));
    s.capture_matching("lasso_interpolated", &model.compose_cpu(W, H));
}

/// Oblique slice: shift + right drag tilts the axial pane, alt + arrow
/// tilts by 5°, backslash resets.
#[test]
fn oblique_slices() {
    if std::env::var_os("VB_GUI_TEST").is_none() {
        eprintln!("skipping GUI test (set VB_GUI_TEST=1)");
        return;
    }
    let (img, lab) = mp2rage_phantom();
    let mut model = Viewer::new(img, Some(lab));
    let layout = Layout::new(W, H);
    let (_, ax) = layout.panes[0];
    let s = Session::start();
    s.capture_matching_tilted("oblique_start", &model);

    // Horizontal drag only: rotations about one axis add up, so the number
    // of motion events X delivers does not matter.
    let (x, y) = (ax.x + ax.w / 2, ax.y + ax.h / 2);
    s.xdotool(&[
        "mousemove",
        "--window",
        &s.window,
        &x.to_string(),
        &y.to_string(),
    ]);
    s.xdotool(&["keydown", "shift", "mousedown", "3"]);
    s.xdotool(&[
        "mousemove",
        "--window",
        &s.window,
        &(x + 90).to_string(),
        &y.to_string(),
    ]);
    s.xdotool(&["mouseup", "3", "keyup", "shift"]);
    model.pointer_down_with(
        &layout,
        x as f64,
        y as f64,
        Button::Secondary,
        vb_app::Mods {
            shift: true,
            alt: false,
        },
    );
    model.pointer_move(&layout, (x + 90) as f64, y as f64, Some(Button::Secondary));
    model.end_tilt();
    assert!(model.is_oblique(vb_render::Plane::Axial));
    s.capture_matching_tilted("oblique_tilted", &model);

    s.key("alt+Down");
    model.tilt_pane(vb_render::Plane::Axial, 0.0, 5f64.to_radians());
    s.capture_matching_tilted("oblique_pitched", &model);

    s.key("backslash");
    model.reset_tilt(vb_render::Plane::Axial);
    s.capture_matching_tilted("oblique_reset", &model);
}

/// The quick ring: space opens it at the pointer, the dial sets the brush
/// size, a slot picks the brush; painting then matches the model.
#[test]
fn quick_menu() {
    if std::env::var_os("VB_GUI_TEST").is_none() {
        eprintln!("skipping GUI test (set VB_GUI_TEST=1)");
        return;
    }
    use vb_app::quick;
    let (img, lab) = mp2rage_phantom();
    let mut model = Viewer::new(img, Some(lab));
    let layout = Layout::new(W, H);
    let (_, ax) = layout.panes[0];
    let s = Session::start();
    s.capture_matching("quick_start", &model.compose_cpu(W, H));
    let (cx, cy) = (ax.x + ax.w / 2, ax.y + ax.h / 2);
    s.xdotool(&[
        "mousemove",
        "--window",
        &s.window,
        &cx.to_string(),
        &cy.to_string(),
    ]);
    s.key("space");
    // Let the ring appear before clicking on it (busy apps under parallel
    // tests may take a frame or two).
    sleep(Duration::from_millis(400));
    // Dial straight above the centre = half way = sqrt(min·max) mm.
    let dial_y = cy - ((quick::DIAL_R0 + quick::DIAL_R1) / 2.0) as u32;
    s.click(cx, dial_y);
    sleep(Duration::from_millis(200));
    // Top slot: the brush (default menu).
    s.click(cx, cy - quick::SLOT_R as u32);
    sleep(Duration::from_millis(200));
    model.edit.tool = Tool::Paint(BrushKind::Sphere);
    model.edit.radius_mm = quick::dial_radius(0.5);
    // Paint a dab where the ring was.
    s.click(cx + 30, cy);
    model.pointer_down(&layout, (cx + 30) as f64, cy as f64, Button::Primary);
    model
        .pointer_up()
        .expect("painted with the brush chosen from the ring");
    model.hover = Some(((cx + 30) as f64, cy as f64));
    s.capture_matching("quick_painted", &model.compose_cpu(W, H));
}

/// Notes board across two windows: ana pins a note for ben; both panes
/// show the pin (ana's focused), as the models say.
#[test]
fn notes_reach_a_colleague() {
    if std::env::var_os("VB_GUI_TEST").is_none() {
        eprintln!("skipping GUI test (set VB_GUI_TEST=1)");
        return;
    }
    let server = vb_sync::ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let url = server.url();
    let dir = std::env::temp_dir().join(format!("vb-gui-notes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let j = dir.to_string_lossy().to_string();
    let a = Session::start_with(&[
        "--join",
        &url,
        "--name",
        "ana",
        "--author",
        "1",
        "--journal",
        &j,
    ]);
    let b = Session::start_with(&[
        "--join",
        &url,
        "--name",
        "ben",
        "--author",
        "2",
        "--journal",
        &j,
    ]);
    let model = |me: u32, other: (u32, &str)| {
        let (img, lab) = mp2rage_phantom();
        let mut v = Viewer::new(img, Some(lab));
        let start = v.cursor;
        assert!(v.join_session(
            me,
            &[],
            [(
                other.0,
                Peer {
                    name: other.1.into(),
                    cursor: Some(start)
                }
            )]
        ));
        v
    };
    let (mut ma, mut mb) = (
        model(tid(1), (tid(2), "ben")),
        model(tid(2), (tid(1), "ana")),
    );
    a.capture_matching("notes_a_start", &ma.compose_cpu(W, H));

    a.key("semicolon");
    a.xdotool(&[
        "type",
        "--window",
        &a.window,
        "--delay",
        "40",
        "@ben look here",
    ]);
    a.key("Return");
    ma.user_name = "ana".into();
    let id = ma.add_note("@ben look here").unwrap();
    a.capture_matching("notes_a_posted", &ma.compose_cpu(W, H));

    // Ben gets the same note (not focused there).
    let def = ma.take_note_outbox().pop().unwrap();
    assert_eq!(def.id, id);
    mb.apply_note_def(&def, false);
    b.capture_matching("notes_b_received", &mb.compose_cpu(W, H));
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

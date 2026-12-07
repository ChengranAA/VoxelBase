//! Rendering must be trusted: what the window shows in a view is exactly
//! the slice the renderer produced, pixel for pixel, at every display scale.
//!
//! Two layers:
//!
//! 1. **Layout lands on whole pixels** (no window): every view rectangle,
//!    at every display scale, starts and ends on a whole logical pixel that
//!    is also a whole device pixel. The toolkit rounds layout to logical
//!    pixels; a view at x.5 would be moved and stretched by one device
//!    pixel and resampled, smearing every voxel edge (half pixels, dark
//!    seams).
//! 2. **The screen equals the render** (the real window through
//!    `voxelbase ctl`; on X11 at scales 1, 1.5 and 2 via
//!    `GPUI_X11_SCALE_FACTOR`, elsewhere at the display's own scale): each
//!    view's pixels in a window capture are
//!    compared with the CPU reference render of the same layout, at rest
//!    and zoomed to whole and fractional voxel sizes. Only the rounded
//!    bottom corners of a view are left out.
//!
//! Enable the window part with
//! `VB_GUI_TEST=1 cargo test -p vb-app --test pixels`.

mod window;

use std::thread::sleep;
use std::time::{Duration, Instant};

use vb_app::{Layout, Rect, Viewer};
use vb_core::synthetic::mp2rage_phantom;
use vb_render::Image;
use window::Win;

/// Scales the views must be exact at (macOS Retina is 2, Windows has
/// 1.25 / 1.5 / 1.75, some Linux setups 3).
const SCALES: [f64; 7] = [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

fn whole(v: f64) -> bool {
    (v - v.round()).abs() < 1e-6
}

fn on_whole_pixels(r: &Rect, scale: f64) -> Result<(), String> {
    for (name, v) in [("x", r.x), ("y", r.y), ("w", r.w), ("h", r.h)] {
        let logical = v as f64 / scale;
        if !whole(logical) {
            return Err(format!("{name} = {v} device px = {logical} logical px"));
        }
    }
    Ok(())
}

#[test]
fn views_land_on_whole_pixels_at_every_scale() {
    let mut bad = Vec::new();
    for scale in SCALES {
        for w in (640..2700).step_by(37) {
            for h in [480u32, 611, 700, 777, 900, 1011, 1200, 1441] {
                for drawer in [false, true] {
                    for (inset, timeline) in [(0.0, 0.0), (28.0, 0.0), (0.0, 77.0), (28.0, 63.0)] {
                        let (dw, dh) = ((w as f64 * scale) as u32, (h as f64 * scale) as u32);
                        let l = Layout::with_options(dw, dh, scale, drawer, inset, timeline);
                        let rects = l
                            .panes
                            .iter()
                            .map(|(p, r)| (format!("{p:?}"), *r))
                            .chain([("3D".to_string(), l.surface)])
                            .chain(
                                l.frames
                                    .iter()
                                    .enumerate()
                                    .map(|(i, r)| (format!("frame {i}"), *r)),
                            );
                        for (name, r) in rects {
                            if let Err(e) = on_whole_pixels(&r, scale) {
                                bad.push(format!(
                                    "scale {scale}, {w}x{h}, drawer {drawer}, inset {inset}, timeline {timeline}: {name}: {e}"
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    let n = bad.len();
    bad.truncate(12);
    assert!(
        n == 0,
        "{n} view rectangles off the pixel grid, e.g.\n{}",
        bad.join("\n")
    );
}

// --- The window --------------------------------------------------------

/// The app at `logical` size, through `voxelbase ctl` (`window/mod.rs`).
/// On X11 `scale` is forced with GPUI_X11_SCALE_FACTOR; elsewhere the
/// display's own scale is used whatever is asked.
fn open(logical: (u32, u32), scale: f64) -> Win {
    let dir = std::env::temp_dir().join(format!(
        "vb-pixels-{}-{}",
        std::process::id(),
        (scale * 100.0) as u32
    ));
    let _ = std::fs::remove_dir_all(&dir);
    collab_on(&dir.join("config"));
    let factor = scale.to_string();
    let w = Win::open(logical, &["--phantom"], &dir, &[("GPUI_X11_SCALE_FACTOR", factor.as_str())]);
    // The views as the layout below has them: three slices and 3D.
    w.ctl(&["3d", "on"]);
    // Rest the pointer in the inspector column (no brush outline).
    w.move_to(logical.0 - 120, logical.1 - 80);
    w.ctl(&["wait"]);
    w
}

/// Exact, except that Apple's GPU rounds blended overlays (the crosshair
/// over a slice) one level off the CPU reference; a misplaced or resampled
/// voxel is off by far more.
const TOL: u8 = if cfg!(target_os = "macos") { 1 } else { 0 };

/// A differing pixel: x, y, shown, expected.
type Mismatch = (u32, u32, [u8; 4], [u8; 4]);

fn crop(img: &Image, r: Rect) -> Image {
    let mut rgba = Vec::with_capacity((r.w * r.h * 4) as usize);
    for y in r.y..r.y + r.h {
        let s = (4 * (y * img.width + r.x)) as usize;
        rgba.extend_from_slice(&img.rgba[s..s + 4 * r.w as usize]);
    }
    Image {
        width: r.w,
        height: r.h,
        rgba,
    }
}

/// Pixels of a view that differ from the reference (more than `tol` per
/// channel), leaving out the rounded bottom corners. Returns the count and
/// the first few positions.
fn differences(
    got: &Image,
    want: &Image,
    scale: f64,
    tol: u8,
    zoomed: bool,
) -> (usize, Vec<Mismatch>) {
    let corner = (6.0 * scale).ceil() as u32;
    // While zoomed in, the mini map (92 px + 10 px margin, bottom right)
    // sits over the view; it is not part of the slice.
    let map = if zoomed {
        (103.0 * scale).ceil() as u32
    } else {
        0
    };
    let (w, h) = (got.width, got.height);
    let mut n = 0;
    let mut first = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let in_corner =
                y >= h.saturating_sub(corner) && (x < corner || x >= w.saturating_sub(corner));
            let in_map = y >= h.saturating_sub(map) && x >= w.saturating_sub(map);
            if in_corner || in_map {
                continue;
            }
            let i = (4 * (y * w + x)) as usize;
            let (a, b) = (&got.rgba[i..i + 4], &want.rgba[i..i + 4]);
            if (0..3).any(|c| a[c].abs_diff(b[c]) > tol) {
                n += 1;
                if first.len() < 4 {
                    first.push((x, y, [a[0], a[1], a[2], a[3]], [b[0], b[1], b[2], b[3]]));
                }
            }
        }
    }
    (n, first)
}

#[test]
fn the_screen_shows_the_render_exactly() {
    if std::env::var_os("VB_GUI_TEST").is_none() {
        eprintln!("skipping pixel test (set VB_GUI_TEST=1)");
        return;
    }
    let mut problems = Vec::new();
    // Odd logical sizes on purpose: halves appear when splitting them.
    let scales: &[f64] = if cfg!(target_os = "linux") { &[1.0, 1.5, 2.0] } else { &[0.0] };
    for &asked in scales {
        let win = open((1003, 701), asked);
        let scale = win.scale;
        let logical = win.size();
        let (dw, dh) = (
            (logical.0 as f64 * scale).round() as u32,
            (logical.1 as f64 * scale).round() as u32,
        );
        let layout = window::layout(logical.0, logical.1, scale);
        let (img, lab) = mp2rage_phantom();
        let mut model = Viewer::new(img, Some(lab));
        // At rest, then zoomed: whole and fractional pixels per voxel.
        for (step, keys) in [
            ("rest", 0),
            ("zoom 1", 1),
            ("zoom 2", 1),
            ("zoom 3", 1),
            ("zoom 4", 1),
        ] {
            for _ in 0..keys {
                win.key("=");
                model.zoom_step(1);
            }
            let want = model.compose_panes(&layout, |v| {
                vb_render::render_cpu_palette(
                    &*model.image,
                    Some(&*model.display()),
                    v,
                    &model.palette,
                )
            });
            // The app needs a moment; retry until equal or out of time.
            let t = Instant::now();
            let mut last = String::new();
            loop {
                sleep(Duration::from_millis(300));
                let shot = win.capture();
                if (shot.width, shot.height) != (dw, dh) {
                    last = format!(
                        "window is {}x{}, expected {dw}x{dh}",
                        shot.width, shot.height
                    );
                } else {
                    last.clear();
                    for (plane, r, pane) in &want {
                        let (n, first) =
                            differences(&crop(&shot, *r), pane, scale, TOL, step != "rest");
                        if n > 0 {
                            last.push_str(&format!(
                                "\n  {plane:?} view {r:?}: {n} pixels differ, e.g. {first:?}"
                            ));
                        }
                    }
                }
                if last.is_empty() || t.elapsed() > Duration::from_secs(12) {
                    break;
                }
            }
            if !last.is_empty() {
                problems.push(format!("scale {scale}, {step}:{last}"));
                win.capture()
                    .save_png(
                        std::env::temp_dir().join(format!("vb-pixels-fail-{scale}-{step}.png")),
                    )
                    .ok();
            }
        }
    }
    assert!(
        problems.is_empty(),
        "the screen differs from the render:\n{}",
        problems.join("\n")
    );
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

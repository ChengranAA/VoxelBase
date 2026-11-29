//! Headless UI behaviour: random scenarios and edge cases, checked against
//! the invariants in `vb_app::testkit` after every step.
//!
//! A failing random scenario prints its seed and a shrunk action list; add
//! it to `regressions()` below once fixed.

use vb_app::testkit::{Act, CAMERA_RANGE, Harness, Scenario, check_scenario};
use vb_app::{Button, Tool, Viewer};
use vb_core::synthetic::mp2rage_phantom;

fn viewer() -> Viewer {
    let (img, lab) = mp2rage_phantom();
    let mut v = Viewer::new(img, Some(lab));
    v.update_surface();
    v
}

fn harness() -> Harness {
    Harness::new(viewer(), 1200, 900, 1.0)
}

fn surface_center(h: &Harness) -> (f64, f64) {
    let r = h.layout.surface;
    (r.x as f64 + r.w as f64 / 2.0, r.y as f64 + r.h as f64 / 2.0)
}

fn pane_center(h: &Harness, i: usize) -> (f64, f64) {
    let (_, r) = h.layout.panes[i];
    (r.x as f64 + r.w as f64 / 2.0, r.y as f64 + r.h as f64 / 2.0)
}

#[test]
fn random_scenarios_keep_every_invariant() {
    let seeds: u64 = std::env::var("VB_SCENARIOS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(24);
    let mut failures = Vec::new();
    for seed in 1..=seeds {
        let s = Scenario::new(seed, 160);
        if let Err((v, acts)) = check_scenario(&s, &viewer, 40) {
            failures.push(format!("seed {seed}: {v}\n  minimal: {acts:?}"));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// Dragging the 3D view up past the pole, a few pixels at a time, never
/// flips it: every step turns it by a proportional angle.
#[test]
fn orbit_through_the_pole_is_continuous() {
    let mut h = harness();
    let (x, y) = surface_center(&h);
    for dir in [-1.0, 1.0] {
        h.step(&Act::Down {
            x,
            y,
            button: Button::Primary,
            shift: false,
            alt: false,
        })
        .unwrap();
        let mut py = y;
        for _ in 0..400 {
            py += dir * 3.0;
            h.step(&Act::Move {
                x: x + 0.5,
                y: py,
                held: Some(Button::Primary),
            })
            .unwrap_or_else(|e| panic!("{e}"));
        }
        h.step(&Act::Up).unwrap();
    }
}

/// One huge drag (pointer warped across the screen) is fine too.
#[test]
fn huge_orbit_drags_stay_valid() {
    let mut h = harness();
    let (x, y) = surface_center(&h);
    h.step(&Act::Down {
        x,
        y,
        button: Button::Primary,
        shift: false,
        alt: false,
    })
    .unwrap();
    for (dx, dy) in [(1e5, 0.0), (0.0, 1e5), (-3e7, -2e6), (5.0, 5.0)] {
        h.act(&Act::Move {
            x: x + dx,
            y: y + dy,
            held: Some(Button::Primary),
        });
        h.check()
            .unwrap_or_else(|e| panic!("after ({dx}, {dy}): {e}"));
    }
}

#[test]
fn zoom_and_wheel_extremes_stay_in_range() {
    let mut h = harness();
    let (sx, sy) = surface_center(&h);
    for steps in [500, -500, 10_000, -10_000] {
        h.step(&Act::Wheel {
            x: sx,
            y: sy,
            steps,
        })
        .unwrap_or_else(|e| panic!("3D wheel {steps}: {e}"));
    }
    let r = h.v.surface.camera.radius;
    let e = h.v.extent();
    assert!(r >= e / CAMERA_RANGE && r <= e * CAMERA_RANGE);
    let (px, py) = pane_center(&h, 0);
    for steps in [10_000, -10_000, 1] {
        h.step(&Act::Wheel {
            x: px,
            y: py,
            steps,
        })
        .unwrap_or_else(|e| panic!("slice wheel {steps}: {e}"));
    }
    for f in [1e-9, 1e9, f64::MIN_POSITIVE, 0.0] {
        h.step(&Act::Zoom(f))
            .unwrap_or_else(|e| panic!("zoom ×{f}: {e}"));
    }
}

#[test]
fn tiny_windows_and_scale_changes_do_not_break_anything() {
    let mut h = harness();
    h.compose_every = 1;
    for (w, h2, s) in [
        (0, 0, 1.0),
        (1, 1, 1.0),
        (7, 5, 2.0),
        (3000, 40, 3.0),
        (40, 3000, 1.25),
        (1200, 900, 1.0),
    ] {
        h.step(&Act::Resize { w, h: h2, scale: s })
            .unwrap_or_else(|e| panic!("{w}×{h2}@{s}: {e}"));
        for i in 0..3 {
            let (x, y) = pane_center(&h, i);
            h.step(&Act::Down {
                x,
                y,
                button: Button::Primary,
                shift: false,
                alt: false,
            })
            .unwrap();
            h.step(&Act::Move {
                x: x + 3.0,
                y: y + 2.0,
                held: Some(Button::Primary),
            })
            .unwrap();
            h.step(&Act::Up).unwrap();
        }
    }
    h.check_undo_all().unwrap();
}

/// Resizing (or changing display scale) in the middle of a stroke.
#[test]
fn resize_mid_stroke_commits_once() {
    let mut h = harness();
    h.step(&Act::Tool(Tool::Paint(vb_app::BrushKind::Sphere)))
        .unwrap();
    let (x, y) = pane_center(&h, 0);
    h.step(&Act::Down {
        x,
        y,
        button: Button::Primary,
        shift: false,
        alt: false,
    })
    .unwrap();
    h.step(&Act::Move {
        x: x + 20.0,
        y,
        held: Some(Button::Primary),
    })
    .unwrap();
    h.step(&Act::Resize {
        w: 2400,
        h: 1800,
        scale: 2.0,
    })
    .unwrap();
    h.step(&Act::Move {
        x: x * 2.0 + 40.0,
        y: y * 2.0,
        held: Some(Button::Primary),
    })
    .unwrap();
    h.step(&Act::Up).unwrap();
    assert_eq!(h.v.seg.undo_depth(), 1, "one stroke, one undo step");
    h.check_undo_all().unwrap();
}

/// Tilting a pane by huge amounts keeps its frame orthonormal.
#[test]
fn extreme_tilts_keep_frames_orthonormal() {
    let mut h = harness();
    let (x, y) = pane_center(&h, 1);
    h.step(&Act::Down {
        x,
        y,
        button: Button::Secondary,
        shift: true,
        alt: false,
    })
    .unwrap();
    let mut p = (x, y);
    for k in 0..300 {
        p.0 += if k % 2 == 0 { 997.0 } else { -13.0 };
        p.1 += 311.0;
        h.step(&Act::Move {
            x: p.0,
            y: p.1,
            held: Some(Button::Secondary),
        })
        .unwrap_or_else(|e| panic!("{e}"));
    }
    h.step(&Act::Up).unwrap();
    h.compose_every = 1;
    h.step(&Act::ResetTilts).unwrap();
}

/// Strokes started in one pane and dragged into another or outside.
#[test]
fn strokes_leaving_their_pane() {
    for tool in [
        Tool::Paint(vb_app::BrushKind::Sphere),
        Tool::Lasso,
        Tool::Grow,
        Tool::Fill,
    ] {
        let mut h = harness();
        h.step(&Act::Tool(tool)).unwrap();
        let (x0, y0) = pane_center(&h, 0);
        let (x1, y1) = pane_center(&h, 2);
        h.step(&Act::Down {
            x: x0,
            y: y0,
            button: Button::Primary,
            shift: false,
            alt: false,
        })
        .unwrap();
        for k in 1..=20 {
            let t = k as f64 / 20.0;
            h.step(&Act::Move {
                x: x0 + (x1 - x0) * t,
                y: y0 + (y1 - y0) * t,
                held: Some(Button::Primary),
            })
            .unwrap_or_else(|e| panic!("{tool:?}: {e}"));
        }
        h.step(&Act::Move {
            x: -500.0,
            y: -500.0,
            held: Some(Button::Primary),
        })
        .unwrap();
        h.step(&Act::Up).unwrap();
        h.check_undo_all()
            .unwrap_or_else(|e| panic!("{tool:?}: {e}"));
    }
}

/// Wheel zoom keeps the point under the pointer; the steps go through the
/// design's levels; the mini map outlines what the pane shows.
#[test]
fn zoom_at_pointer_steps_and_minimap() {
    let mut h = harness();
    let (_, r) = h.layout.panes[0];
    let (x, y) = (r.x as f64 + r.w as f64 * 0.7, r.y as f64 + r.h as f64 * 0.3);
    for f in [1.1, 1.1, 2.0, 0.5, 4.0, 0.25] {
        h.step(&Act::ZoomAt { x, y, factor: f })
            .unwrap_or_else(|e| panic!("{e}"));
    }
    h.step(&Act::ResetView).unwrap();
    let mut seen = vec![h.v.zoom];
    for _ in 0..12 {
        h.step(&Act::ZoomStep(1)).unwrap();
        seen.push(h.v.zoom);
    }
    assert_eq!(&seen[..11], &Viewer::ZOOM_STEPS[..]);
    assert_eq!(h.v.zoom, 64.0);
    h.step(&Act::ZoomStep(-1)).unwrap();
    assert_eq!(h.v.zoom, 32.0);
    // Mini map: at 4× the outline is about a quarter of the map's width.
    h.step(&Act::ResetView).unwrap();
    for _ in 0..4 {
        h.step(&Act::ZoomStep(1)).unwrap();
    }
    assert_eq!(h.v.zoom, 4.0);
    let (x0, _, x1, _) = h.v.minimap_viewport(vb_render::Plane::Axial, r, 92);
    let frac = (x1 - x0) / 92.0;
    let aspect = r.w as f64 / r.w.min(r.h) as f64;
    assert!((frac - 0.25 * aspect).abs() < 0.05, "{frac}");
    // Panning there moves the view, not the crosshair.
    let c = h.v.cursor;
    let w =
        h.v.minimap_view(vb_render::Plane::Axial, 92)
            .pixel_to_world(10.0, 10.0);
    h.v.pan_to(vb_render::Plane::Axial, w);
    assert_eq!(h.v.cursor, c);
    h.check().unwrap();
}

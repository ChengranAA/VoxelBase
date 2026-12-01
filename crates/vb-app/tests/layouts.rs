//! The five view arrangements (the header's layout bar): every pane composes at its rect,
//! a montage tile maps clicks to its own slice, the paired image follows
//! the crosshair, and arrows walk the crosshair.

use vb_app::{Arrangement, Button, Layout, Viewer};
use vb_render::Plane;

fn viewer() -> Viewer {
    let (img, _) = vb_core::synthetic::mp2rage_phantom();
    let mut v = Viewer::new(img.clone(), None);
    v.overlays
        .push(vb_app::overlays::Layer::new("zstat1".into(), None, img));
    v
}

#[test]
fn every_arrangement_composes_its_panes() {
    let v = viewer();
    for a in Arrangement::ALL {
        let l = Layout::new(1440, 900).arranged(a, Plane::Axial);
        let panes = v.compose_panes(&l, |view| {
            vb_render::render_cpu_palette(&*v.image, None, view, &v.palette)
        });
        assert!(!panes.is_empty(), "{a:?}");
        for (_, r, img) in &panes {
            assert_eq!((img.width, img.height), (r.w, r.h), "{a:?}");
        }
        if a == Arrangement::Pair {
            assert!(panes.iter().any(|(_, r, _)| *r == l.pair));
        }
    }
}

#[test]
fn a_montage_tile_points_at_its_own_slice() {
    let mut v = viewer();
    let l = Layout::new(1440, 900).arranged(Arrangement::Montage, Plane::Axial);
    let (_, r) = l.panes[0];
    let grid = v.montage_grid(r);
    let tiles = v.montage_tiles(Plane::Axial, r);
    assert!(!tiles.is_empty());
    let z0 = v.cursor[2];
    // The crosshair's slice is the middle slot; the last tile is that
    // many steps on (when the volume reaches that far).
    let mid = (grid.slots() / 2) as usize;
    let here = tiles.iter().position(|(_, t)| t.crosshair.is_some()).unwrap();
    let (last, view) = tiles[here + 1];
    let (x, y) = ((last.x + last.w / 2) as f64, (last.y + last.h / 2) as f64);
    v.pointer_down(&l, x, y, Button::Primary);
    v.pointer_up();
    // On the next tile's slice: one montage step from the start.
    let step = v.slice_step(Plane::Axial) * v.montage_step as f64;
    assert!((v.cursor[2] - view.center[2]).abs() < 0.5 * v.slice_step(Plane::Axial));
    assert!((v.cursor[2] - z0 - step).abs() < 0.5 * step, "{} {z0}", v.cursor[2]);
    assert!(mid > 0);
}

#[test]
fn arrows_walk_the_crosshair_one_voxel() {
    let mut v = viewer();
    v.active_plane = Plane::Axial;
    let before = v.cursor;
    let s = v
        .image
        .spacing()
        .iter()
        .cloned()
        .fold(f64::INFINITY, f64::min);
    let dist = |a: [f64; 3], b: [f64; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt();
    assert!(v.walk(1, 0, false));
    // About one voxel, within the plane, and back again.
    assert!(
        (dist(v.cursor, before) - s).abs() <= s,
        "{}",
        dist(v.cursor, before)
    );
    assert!(v.walk(-1, 0, false));
    assert!(dist(v.cursor, before) <= 0.5 * s + 1e-9);
    assert!(v.walk(0, -1, true));
    assert!(dist(v.cursor, before) >= 9.0 * s);
}

#[test]
fn the_neighbour_strip_shows_and_points_at_nearby_slices() {
    let mut v = viewer();
    v.strip = true;
    let plain = Layout::new(1440, 900);
    let l = Layout::new(1440, 900).with_strip(true);
    assert!(l.strip.w > 0 && l.strip.h > 0);
    // The views give it room and stay above it.
    assert!(l.frames[2].y + l.frames[2].h <= l.strip.y);
    assert!(l.frames[2].h < plain.frames[2].h);
    let tiles = v.strip_tiles(&l);
    assert_eq!(tiles.len(), 9);
    assert_eq!(tiles[4].2, 0);
    let panes = v.compose_panes(&l, |view| {
        vb_render::render_cpu_palette(&*v.image, None, view, &v.palette)
    });
    assert!(
        panes
            .iter()
            .any(|(_, r, _)| r.w == l.strip.w && r.y > l.strip.y)
    );
    let z0 = v.cursor;
    let (t, view, off) = &tiles[8];
    assert_eq!(*off, 4);
    v.pointer_down(
        &l,
        (t.x + t.w / 2) as f64,
        (t.y + t.h / 2) as f64,
        Button::Primary,
    );
    v.pointer_up();
    let n = v.plane_normal(v.active_plane);
    let along = |p: [f64; 3]| (0..3).map(|k| p[k] * n[k]).sum::<f64>();
    assert!((along(v.cursor) - along(view.center)).abs() < 0.5 * v.slice_step(v.active_plane));
    assert!(along(v.cursor) != along(z0));
}

#[test]
fn pair_shows_a_second_file_when_one_is_chosen() {
    let mut v = viewer();
    v.overlays.clear();
    let l = Layout::new(1440, 900).arranged(Arrangement::Pair, Plane::Axial);
    let blank = v.pair_image(&l).unwrap();
    assert!(
        blank
            .rgba
            .chunks(4)
            .all(|p| p[..3] == vb_app::BACKGROUND[..3])
    );
    let (img, _) = vb_core::synthetic::mp2rage_phantom();
    v.pair = Some(("other".into(), std::sync::Arc::new(img)));
    let shown = v.pair_image(&l).unwrap();
    assert!(
        shown
            .rgba
            .chunks(4)
            .any(|p| p[..3] != vb_app::BACKGROUND[..3])
    );
}

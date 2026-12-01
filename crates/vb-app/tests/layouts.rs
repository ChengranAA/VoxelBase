//! The five view arrangements (keys 1–5): every pane composes at its rect,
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
    let tiles = v.montage_tiles(Plane::Axial, r);
    assert_eq!(tiles.len(), 9);
    let z0 = v.cursor[2];
    // The middle tile is the crosshair's slice; the last is four steps on.
    let (last, view) = &tiles[8];
    let (x, y) = ((last.x + last.w / 2) as f64, (last.y + last.h / 2) as f64);
    v.pointer_down(&l, x, y, Button::Primary);
    v.pointer_up();
    // On the last tile's slice: four montage steps from the start.
    let step = v.slice_step(Plane::Axial) * v.montage_step as f64;
    assert!((v.cursor[2] - view.center[2]).abs() < 0.5 * v.slice_step(Plane::Axial));
    assert!(
        (v.cursor[2] - z0 - 4.0 * step).abs() < step,
        "{} {z0}",
        v.cursor[2]
    );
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

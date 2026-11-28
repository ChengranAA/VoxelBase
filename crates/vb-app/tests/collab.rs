//! Two viewers editing the same data through a real sync server.

use std::sync::Arc;
use std::time::{Duration, Instant};

use vb_app::{BrushKind, Button, Layout, Session, Tool, Viewer};
use vb_core::{BrickSource, synthetic::mp2rage_phantom};
use vb_store::MemoryPyramid;
use vb_sync::ServerHandle;

fn open() -> (Arc<MemoryPyramid>, Viewer) {
    let (img, lab) = mp2rage_phantom();
    let window = vb_app::auto_window(&img);
    let p = Arc::new(MemoryPyramid::from_volume(img));
    (p.clone(), Viewer::with_source(p, window, Some(lab)))
}

/// Pump both sessions until `done` holds.
fn settle(
    a: (&mut Session, &mut Viewer),
    b: (&mut Session, &mut Viewer),
    done: impl Fn(&Viewer, &Viewer) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        a.0.pump(a.1);
        b.0.pump(b.1);
        if done(a.1, b.1) {
            return;
        }
        assert!(Instant::now() < deadline, "sessions did not settle");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn two_viewers_share_edits_cursors_and_undo() {
    let server = ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let (src_a, mut va) = open();
    let (src_b, mut vb) = open();
    let mut sa = Session::join(&server.url(), "ana", &*src_a, &mut va).unwrap();
    let mut sb = Session::join(&server.url(), "ben", &*src_b as &dyn BrickSource, &mut vb).unwrap();
    assert_ne!(sa.author(), sb.author());

    // Presence and cursors.
    let l = Layout::new(1200, 900);
    va.point(&l, 243.0, 250.0);
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |a, b| {
        b.peers
            .values()
            .any(|p| p.name == "ana" && p.cursor == Some(a.cursor))
            && a.peers.values().any(|p| p.name == "ben")
    });

    // Ana paints, Ben sees it.
    va.edit.tool = Tool::Paint(BrushKind::Sphere);
    va.edit.label = 7;
    va.pointer_down(&l, 273.0, 270.0, Button::Primary);
    va.pointer_move(&l, 313.0, 275.0, Some(Button::Primary));
    va.pointer_up().unwrap();
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |a, b| {
        a.seg.labels.to_dense().data == b.seg.labels.to_dense().data
    });
    assert!(vb.seg.labels.to_dense().data.contains(&7));

    // Ben paints over part of it at the same time Ana paints elsewhere.
    vb.edit.tool = Tool::Paint(BrushKind::Sphere);
    vb.edit.label = 4;
    vb.pointer_down(&l, 293.0, 272.0, Button::Primary);
    vb.pointer_up().unwrap();
    va.pointer_down(&l, 223.0, 350.0, Button::Primary);
    va.pointer_up().unwrap();
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |a, b| {
        let (da, db) = (a.seg.labels.to_dense().data, b.seg.labels.to_dense().data);
        da == db && da.contains(&4)
    });

    // Ana undoes her first stroke: only her voxels Ben did not overwrite go back.
    assert!(va.undo() && va.undo());
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |a, b| {
        a.seg.labels.to_dense().data == b.seg.labels.to_dense().data
    });
    let d = vb.seg.labels.to_dense().data;
    assert!(!d.contains(&7), "ana's strokes are gone");
    assert!(d.contains(&4), "ben's stroke stays");

    // Same picture on both sides (peer markers and brush outlines aside).
    va.peers.clear();
    vb.peers.clear();
    va.hover = None;
    vb.hover = None;
    vb.cursor = va.cursor;
    let d = va
        .compose_cpu(1200, 900)
        .diff(&vb.compose_cpu(1200, 900), 0);
    assert_eq!(d.bad_pixels, 0, "{d:?}");
}

#[test]
fn late_joiner_and_different_data_get_separate_rooms() {
    let server = ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let (src_a, mut va) = open();
    let mut sa = Session::join(&server.url(), "ana", &*src_a, &mut va).unwrap();
    va.edit.tool = Tool::Paint(BrushKind::Sphere);
    va.edit.label = 9;
    let l = Layout::new(1200, 900);
    va.pointer_down(&l, 273.0, 270.0, Button::Primary);
    va.pointer_up().unwrap();
    sa.pump(&mut va);

    // Same data, joining later: gets ana's stroke from history.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (src_c, mut vc) = open();
        let _sc = Session::join(&server.url(), "cai", &*src_c, &mut vc).unwrap();
        if vc.seg.labels.to_dense().data == va.seg.labels.to_dense().data {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }

    // Different initial labels: a different room, nothing shared.
    let (img, _) = mp2rage_phantom();
    let p = Arc::new(MemoryPyramid::from_volume(img));
    let mut vd = Viewer::with_source(p.clone(), (0.0, 1.0), None);
    let sd = Session::join(&server.url(), "dee", &*p, &mut vd).unwrap();
    assert!(vd.seg.labels.to_dense().data.iter().all(|&l| l == 0));
    assert!(vd.peers.is_empty());
    drop(sd);
}

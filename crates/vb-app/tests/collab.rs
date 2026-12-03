//! Two viewers editing the same data through a real sync server.

use std::sync::Arc;
use std::time::{Duration, Instant};

use vb_app::{BrushKind, Button, Layout, Session, SessionOptions, Tool, Viewer};
use vb_core::{BrickSource, synthetic::mp2rage_phantom};
use vb_store::MemoryPyramid;
use vb_sync::ServerHandle;

fn open() -> (Arc<MemoryPyramid>, Viewer) {
    let (img, lab) = mp2rage_phantom();
    let window = vb_app::auto_window(&img);
    let p = Arc::new(MemoryPyramid::from_volume(img));
    (p.clone(), Viewer::with_source(p, window, Some(lab)))
}

fn journal_dir(test: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("vb-collab-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn join(
    url: &str,
    name: &str,
    author: u32,
    dir: &std::path::Path,
    src: &dyn BrickSource,
    v: &mut Viewer,
) -> Session {
    let opts = SessionOptions {
        url: url.into(),
        name: name.into(),
        key: Some(std::sync::Arc::new(vb_sync::DeviceKey::test_device(author))),
        journal_dir: Some(dir.to_path_buf()),
        server_key: None,
    };
    Session::start(&opts, src, v).unwrap()
}

/// Pump one session until `done` holds.
fn settle1(s: &mut Session, v: &mut Viewer, done: impl Fn(&Session, &Viewer) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        s.pump(v);
        if done(s, v) {
            return;
        }
        assert!(Instant::now() < deadline, "session did not settle");
        std::thread::sleep(Duration::from_millis(10));
    }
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
    let dir = journal_dir("share");
    let mut sa = join(&server.url(), "ana", 1, &dir, &*src_a, &mut va);
    let mut sb = join(&server.url(), "ben", 2, &dir.join("b"), &*src_b, &mut vb);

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
    let dir = journal_dir("rooms");
    let mut sa = join(&server.url(), "ana", 1, &dir.join("a"), &*src_a, &mut va);
    va.edit.tool = Tool::Paint(BrushKind::Sphere);
    va.edit.label = 9;
    let l = Layout::new(1200, 900);
    va.pointer_down(&l, 273.0, 270.0, Button::Primary);
    va.pointer_up().unwrap();
    settle1(&mut sa, &mut va, |s, _| s.online() && s.pending() == 0);

    // Same data, joining later: gets ana's stroke from history.
    let (src_c, mut vc) = open();
    let mut sc = join(&server.url(), "cai", 3, &dir.join("c"), &*src_c, &mut vc);
    settle1(&mut sc, &mut vc, |s, _| s.online());
    assert_eq!(vc.seg.labels.to_dense().data, va.seg.labels.to_dense().data);

    // Different initial labels: a different room, nothing shared.
    let (img, _) = mp2rage_phantom();
    let p = Arc::new(MemoryPyramid::from_volume(img));
    let mut vd = Viewer::with_source(p.clone(), (0.0, 1.0), None);
    let mut sd = join(&server.url(), "dee", 4, &dir.join("d"), &*p, &mut vd);
    settle1(&mut sd, &mut vd, |s, _| s.online());
    assert!(vd.seg.labels.to_dense().data.iter().all(|&l| l == 0));
    assert!(vd.peers.is_empty());
}

#[test]
fn starting_never_waits_for_the_server() {
    // Nothing listens on port 1: the session starts at once, offline.
    let (src, mut v) = open();
    let dir = journal_dir("nowait");
    let t = Instant::now();
    let mut s = join("vb://127.0.0.1:1", "ana", 1, &dir, &*src, &mut v);
    assert!(
        // Far below the 5 s connect timeout: starting does not wait for the
        // network (the margin absorbs a busy test machine).
        t.elapsed() < Duration::from_secs(2),
        "start took {:?}",
        t.elapsed()
    );
    settle1(&mut s, &mut v, |s, _| {
        matches!(s.link, vb_app::Link::Offline(_))
    });
    // Editing works offline and queues.
    v.edit.tool = Tool::Paint(BrushKind::Sphere);
    v.edit.label = 5;
    let l = Layout::new(1200, 900);
    v.pointer_down(&l, 273.0, 270.0, Button::Primary);
    v.pointer_up().unwrap();
    s.pump(&mut v);
    assert_eq!(s.pending(), 1);
}

#[test]
fn offline_edits_survive_a_restart_and_sync_later() {
    let dir = journal_dir("restart");
    let l = Layout::new(1200, 900);
    // Edit with no server reachable, then quit.
    let painted = {
        let (src, mut v) = open();
        let mut s = join("vb://127.0.0.1:1", "ana", 1, &dir, &*src, &mut v);
        v.edit.tool = Tool::Paint(BrushKind::Sphere);
        v.edit.label = 6;
        v.pointer_down(&l, 273.0, 270.0, Button::Primary);
        v.pointer_move(&l, 303.0, 280.0, Some(Button::Primary));
        v.pointer_up().unwrap();
        s.pump(&mut v);
        v.seg.labels.to_dense().data
    };
    // Same journal, now pointing at a live server: the URL is part of the
    // journal name, so copy it over the way a user would just come back online.
    let server = ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let url = server.url();
    for e in std::fs::read_dir(&dir).unwrap() {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        let room = name.split('-').next().unwrap().to_string();
        let fnv = url.bytes().fold(0xcbf29ce484222325u64, |h, b| {
            (h ^ b as u64).wrapping_mul(0x100000001b3)
        }) as u32;
        std::fs::rename(&p, dir.join(format!("{room}-{fnv:08x}.journal"))).unwrap();
    }
    let (src, mut v) = open();
    let mut s = join(&url, "ana", 1, &dir, &*src, &mut v);
    assert_eq!(
        v.seg.labels.to_dense().data,
        painted,
        "restored before connecting"
    );
    settle1(&mut s, &mut v, |s, _| s.online() && s.pending() == 0);

    // A collaborator now gets the stroke made offline.
    let (src_b, mut vb) = open();
    let mut sb = join(&url, "ben", 2, &dir.join("b"), &*src_b, &mut vb);
    settle1(&mut sb, &mut vb, |s, _| s.online());
    assert_eq!(vb.seg.labels.to_dense().data, painted);
}

#[test]
fn concurrent_overwrites_are_flagged_and_resolved_over_the_network() {
    let server = ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let dir = journal_dir("conflict");
    let (src_a, mut va) = open();
    let (src_b, mut vb) = open();
    let mut sa = join(&server.url(), "ana", 1, &dir.join("a"), &*src_a, &mut va);
    let mut sb = join(&server.url(), "ben", 2, &dir.join("b"), &*src_b, &mut vb);
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |a, b| {
        !a.peers.is_empty() && !b.peers.is_empty()
    });

    // Both paint the same spot before seeing each other's stroke.
    let l = Layout::new(1200, 900);
    for (v, label) in [(&mut va, 3), (&mut vb, 5)] {
        v.edit.tool = Tool::Paint(BrushKind::Sphere);
        v.edit.label = label;
        v.pointer_down(&l, 300.0, 280.0, Button::Primary);
        v.pointer_up().unwrap();
    }
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |a, b| {
        a.seg.labels.to_dense().data == b.seg.labels.to_dense().data
            && a.conflict_count() > 0
            && a.conflict_count() == b.conflict_count()
    });
    assert!(sa.pending() == 0 && sb.pending() == 0);

    // Whoever lost keeps theirs; both sides end up agreeing, conflict-free.
    // (Which side lost depends on the author ids, which come from the
    // device keys; the phantom has label 3 elsewhere, so look only at the
    // contested voxels.)
    let contested = va.conflict_groups()[0].voxels.clone();
    let loser_is_a = !va.conflict_groups()[0].mine_won;
    let (lv, ls) = if loser_is_a {
        (&mut va, 3u16)
    } else {
        (&mut vb, 5u16)
    };
    assert!(lv.next_conflict());
    assert!(lv.resolve_conflicts(vb_app::Resolution::KeepMine));
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |a, b| {
        a.seg.labels.to_dense().data == b.seg.labels.to_dense().data
            && a.conflict_count() == 0
            && b.conflict_count() == 0
            && contested.iter().all(|&v| a.seg.labels.get(v) == ls)
    });
}

#[test]
fn label_table_edits_reach_collaborators() {
    let server = ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let dir = journal_dir("labels");
    let (src_a, mut va) = open();
    let (src_b, mut vb) = open();
    let mut sa = join(&server.url(), "ana", 1, &dir.join("a"), &*src_a, &mut va);
    let mut sb = join(&server.url(), "ben", 2, &dir.join("b"), &*src_b, &mut vb);
    let id = va.add_label(Some("血管")).unwrap();
    va.edit_label(3, |i| i.locked = true);
    va.cycle_label_color(1);
    va.remove_label(2);
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |a, b| {
        a.label_table() == b.label_table() && b.label_table().get(id).is_some()
    });
    assert_eq!(vb.label_name(id), "血管");
    assert!(vb.label_locked(3));
    assert!(vb.label_table().get(2).is_none());
    assert_eq!(va.palette, vb.palette, "same colours on both sides");
    settle1(&mut sa, &mut va, |s, _| s.pending() == 0);
}

#[test]
fn a_server_that_comes_back_with_another_key_waits_for_the_user() {
    let first = ServerHandle::spawn_with_key(
        "127.0.0.1:0",
        None,
        vb_sync::DeviceKey::from_seed([21; 32]),
    )
    .unwrap();
    let addr = first.addr.to_string();
    let url = first.url();
    let dir = journal_dir("server-key");
    let (src, mut v) = open();
    let mut s = join(&url, "ana", 1, &dir, &*src, &mut v);
    settle1(&mut s, &mut v, |s, _| s.online());

    // Same address, another key (reinstalled, or someone else).
    drop(first);
    let second = ServerHandle::spawn_with_key(&addr, None, vb_sync::DeviceKey::from_seed([22; 32]))
        .unwrap();
    settle1(&mut s, &mut v, |s, _| s.changed_server().is_some());
    let changed = s.changed_server().unwrap();
    assert_eq!(changed.address, addr);
    assert_eq!(changed.code, vb_sync::identity::server_code(&second.key));
    assert!(!s.online());

    // Refusing keeps it offline; nothing connects behind the user's back.
    s.refuse_changed_server();
    assert!(s.changed_server().is_none());
    let until = Instant::now() + Duration::from_millis(500);
    while Instant::now() < until {
        s.pump(&mut v);
        assert!(!s.online());
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn accepting_a_changed_server_key_connects() {
    let first = ServerHandle::spawn_with_key(
        "127.0.0.1:0",
        None,
        vb_sync::DeviceKey::from_seed([23; 32]),
    )
    .unwrap();
    let addr = first.addr.to_string();
    let url = first.url();
    let dir = journal_dir("server-key-accept");
    let (src, mut v) = open();
    let mut s = join(&url, "ana", 1, &dir, &*src, &mut v);
    settle1(&mut s, &mut v, |s, _| s.online());
    drop(first);
    let _second = ServerHandle::spawn_with_key(&addr, None, vb_sync::DeviceKey::from_seed([24; 32]))
        .unwrap();
    settle1(&mut s, &mut v, |s, _| s.changed_server().is_some());
    s.accept_changed_server();
    settle1(&mut s, &mut v, |s, _| s.online());
}

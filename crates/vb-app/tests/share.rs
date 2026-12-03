//! Sharing from this device: the embedded server, the sharer in its own
//! room, a colleague knocking and let in (board ShareRoles S2a, S2b).

use std::sync::Arc;
use std::time::{Duration, Instant};

use vb_app::share::Sharing;
use vb_app::{BrushKind, Button, Layout, Session, SessionOptions, Tool, Viewer};
use vb_core::synthetic::mp2rage_phantom;
use vb_store::MemoryPyramid;

fn open() -> (Arc<MemoryPyramid>, Viewer) {
    let (img, lab) = mp2rage_phantom();
    let window = vb_app::auto_window(&img);
    let p = Arc::new(MemoryPyramid::from_volume(img));
    (p.clone(), Viewer::with_source(p, window, Some(lab)))
}

/// The tests share one process-wide settings directory (this device's
/// key lives there): one at a time.
static CONFIG: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn settle(
    a: (&mut Session, &mut Viewer),
    b: (&mut Session, &mut Viewer),
    done: impl Fn(&Session, &Viewer, &Session, &Viewer) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        a.0.pump(a.1);
        b.0.pump(b.1);
        if done(a.0, a.1, b.0, b.1) {
            return;
        }
        assert!(Instant::now() < deadline, "sessions did not settle");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_colleague_joins_a_share_and_sees_the_sharers_strokes() {
    // This device's key goes to a scratch settings directory, not the keychain.
    let _one = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    let root = std::env::temp_dir().join(format!("vb-share-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    unsafe { std::env::set_var("VOXELBASE_CONFIG", root.join("config")) };

    let (src_a, mut va) = open();
    let share = Sharing::start("陈", "SUB-07", src_a.clone(), &va).unwrap();
    let mut own = share.own_session("陈");
    own.journal_dir = Some(root.join("a"));
    let mut sa = Session::start(&own, &*src_a, &mut va).unwrap();

    // A colleague (another device) on the network, its key pinned from
    // what was announced.
    let (src_b, mut vb) = open();
    let opts = SessionOptions {
        url: format!("vb://127.0.0.1:{}", share.port()),
        name: "李".into(),
        key: Some(Arc::new(vb_sync::DeviceKey::test_device(2))),
        journal_dir: Some(root.join("b")),
        server_key: own.server_key,
    };
    let mut sb = Session::start(&opts, &*src_b, &mut vb).unwrap();
    // It knocks; the sharer sees the same code the colleague's screen shows.
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |sa, _, sb, _| {
        sa.online() && sb.knocking.is_some() && !sa.knocks.is_empty()
    });
    assert!(!sb.online());
    let knock = sa.knocks[0].clone();
    assert_eq!(
        (knock.name.as_str(), Some(&knock.code)),
        ("李", sb.knocking.as_ref())
    );
    sa.admit(knock.key, Some(vb_sync::Role::Edit));
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |sa, _, sb, _| {
        sb.online() && sa.roles.values().any(|r| *r == vb_sync::Role::Edit)
    });
    assert!(sa.knocks.is_empty() && sb.knocking.is_none());
    assert_eq!(sb.role, Some(vb_sync::Role::Edit));

    let l = Layout::new(1200, 900);
    va.edit.tool = Tool::Paint(BrushKind::Sphere);
    va.edit.label = 7;
    va.pointer_down(&l, 300.0, 280.0, Button::Primary);
    va.pointer_up().unwrap();
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |_, a, _, b| {
        a.seg.labels.to_dense().data == b.seg.labels.to_dense().data
    });
    assert!(vb.seg.labels.to_dense().data.contains(&7));

    // Only to look now: every tool only points (ShareRoles 04 B), and a
    // press with the brush leaves the labels as they were.
    let colleague = vb_sync::DeviceKey::test_device(2).author();
    sa.set_role(colleague, vb_sync::Role::View);
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |_, _, sb, vb| {
        sb.role == Some(vb_sync::Role::View) && vb.read_only
    });
    let before = vb.seg.labels.to_dense().data.clone();
    vb.edit.tool = Tool::Paint(BrushKind::Sphere);
    vb.edit.label = 3;
    vb.pointer_down(&l, 500.0, 280.0, Button::Primary);
    let _ = vb.pointer_up();
    assert_eq!(vb.seg.labels.to_dense().data, before);

    // Sent away: refused, and the sharer's list no longer has them.
    sa.send_away(colleague);
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |sa, _, sb, _| {
        sb.refused && !sa.roles.contains_key(&colleague)
    });

    // Nothing about this share was written to the list of known servers.
    assert!(vb_app::known_server_list().is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_colleague_without_the_file_gets_it_from_the_sharer() {
    use vb_core::{BrickCoord, BrickSource};
    let _one = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    let root = std::env::temp_dir().join(format!("vb-fetch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    unsafe { std::env::set_var("VOXELBASE_CONFIG", root.join("config")) };

    let (src_a, mut va) = open();
    let share = Sharing::start("陈", "SUB-07", src_a.clone(), &va).unwrap();
    let mut own = share.own_session("陈");
    own.journal_dir = Some(root.join("a"));
    let mut sa = Session::start(&own, &*src_a, &mut va).unwrap();

    // What the network announced, as the colleague heard it.
    let heard = vb_app::share::Share {
        name: "陈".into(),
        subject: "SUB-07".into(),
        author: 0,
        key: own.server_key.unwrap(),
        room: vb_sync::room_id(&*src_a, &va.seg.labels),
        addrs: vec![format!("127.0.0.1:{}", share.port()).parse().unwrap()],
    };
    let mut fetch = vb_app::share::Fetch::with_key(
        &heard,
        "李",
        Some(Arc::new(vb_sync::DeviceKey::test_device(2))),
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let joined = loop {
        sa.pump(&mut va);
        match fetch.poll() {
            vb_app::share::Fetched::Ready(j) => break *j,
            vb_app::share::Fetched::Failed(e) => panic!("{e}"),
            vb_app::share::Fetched::Waiting => {}
        }
        // Both screens show the code: the sharer lets it in.
        if let (Some(k), Some(code)) = (sa.knocks.first().cloned(), fetch.knocking.clone()) {
            assert_eq!(k.code, code);
            sa.admit(k.key, Some(vb_sync::Role::Edit));
        }
        assert!(Instant::now() < deadline, "the image did not come");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(joined.name, "SUB-07");
    let vol = &joined.opened.source;
    assert_eq!(vol.base_dims(), src_a.base_dims());
    let c = BrickCoord([2, 2, 2]);
    assert_eq!(vol.brick(0, c), src_a.brick(0, c), "voxels come on demand");
    let mut vb = joined.opened.viewer;
    let mut sb = joined.session;
    let probe = [60, 70, 50];
    assert_eq!(vb.seg.labels.get(probe), va.seg.labels.get(probe), "labels as shared");

    // Then it is an ordinary share: the sharer's stroke reaches it.
    let l = Layout::new(1200, 900);
    va.edit.tool = Tool::Paint(BrushKind::Sphere);
    va.edit.label = 7;
    va.pointer_down(&l, 300.0, 280.0, Button::Primary);
    va.pointer_up().unwrap();
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |_, va, _, vb| {
        va.seg.labels.to_dense().data == vb.seg.labels.to_dense().data
    });

    // A layer opened during the share is outside its scope: asked
    // about, and nothing goes until “share” (ShareFiles 02–03′).
    let mut share = share;
    let (map, _) = mp2rage_phantom();
    va.overlays
        .push(vb_app::overlays::Layer::new("t-map".into(), None, map.clone()));
    assert!(share.notice(&va));
    assert_eq!(share.asking.len(), 1);
    assert!(!share.notice(&va), "asked once");
    sb.pump(&mut vb);
    assert!(vb.overlays.is_empty(), "not given yet");
    let uid = share.asking[0].uid;
    va.overlays[0].style.threshold = 123.0;
    share.answer(uid, true, &va);
    assert!(share.asking.is_empty());
    assert_eq!(share.out.len(), 1);
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |_, _, _, vb| {
        vb.overlays.iter().any(|l| l.given.is_some())
    });
    assert_eq!(vb.overlays[0].volume.data, map.data, "the layer, whole");
    assert_eq!(vb.overlays[0].style.threshold, 123.0, "as the sharer set it");
    // The sharer changes its look: the colleague's follows.
    va.overlays[0].style.threshold = 200.0;
    share.notice(&va);
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |_, _, _, vb| {
        vb.overlays[0].style.threshold == 200.0
    });
    assert_eq!(sb.given_news, vec![("t-map".to_string(), true)]);
    sb.given_news.clear();

    // Taken back (04 A): it goes from the colleague's side.
    share.take_back(uid);
    assert_eq!(share.kept.len(), 1);
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |_, _, _, vb| {
        vb.overlays.is_empty()
    });
    assert_eq!(sb.given_news, vec![("t-map".to_string(), false)]);
}

/// Knock on `heard` as device 2 and wait for the image; the sharer lets
/// it in with `role` if it knocks. Whether it knocked.
fn fetch_as_colleague(
    heard: &vb_app::share::Share,
    sa: &mut Session,
    va: &mut Viewer,
    role: vb_sync::Role,
) -> (vb_app::share::Joined, bool) {
    let mut fetch = vb_app::share::Fetch::with_key(
        heard,
        "李",
        Some(Arc::new(vb_sync::DeviceKey::test_device(2))),
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut knocked = false;
    loop {
        sa.pump(va);
        match fetch.poll() {
            vb_app::share::Fetched::Ready(j) => return (*j, knocked),
            vb_app::share::Fetched::Failed(e) => panic!("{e}"),
            vb_app::share::Fetched::Waiting => {}
        }
        if let Some(k) = sa.knocks.first().cloned() {
            knocked = true;
            sa.admit(k.key, Some(role));
        }
        assert!(Instant::now() < deadline, "the image did not come");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn rooms_open_on_demand_follow_across_and_close_when_the_scope_shrinks() {
    use vb_app::share::{Scope, ScopeFile};
    use vb_core::{BrickCoord, BrickSource};
    let _one = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    let root = std::env::temp_dir().join(format!("vb-rooms-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    unsafe { std::env::set_var("VOXELBASE_CONFIG", root.join("config")) };

    // The sharer's subject: two files, the first open.
    let (src_a, mut va) = open();
    let (mut img2, lab2) = mp2rage_phantom();
    img2.data.iter_mut().for_each(|v| *v *= 2.0);
    let w2 = vb_app::auto_window(&img2);
    let src_2 = Arc::new(MemoryPyramid::from_volume(img2));
    let mut va2 = Viewer::with_source(src_2.clone(), w2, Some(lab2));
    let (pa, p2) = (root.join("sub-07/anat/t1.nii"), root.join("sub-07/anat/flair.nii"));

    let mut share = Sharing::start("陈", "SUB-07", src_a.clone(), &va).unwrap();
    share.pin(&pa);
    share.set_scope(
        Scope::Subject,
        "SUB-07".into(),
        vec![
            ScopeFile { name: "anat/t1.nii".into(), path: pa.clone(), bytes: 1 },
            ScopeFile { name: "anat/flair.nii".into(), path: p2.clone(), bytes: 2 },
        ],
    );
    let mut own = share.own_session("陈");
    own.journal_dir = Some(root.join("a"));
    let mut sa = Session::start(&own, &*src_a, &mut va).unwrap();
    let room_a = share.room_of(&pa).unwrap().to_string();
    let (port, key) = (share.port(), own.server_key.unwrap());
    let heard = |room: &str| vb_app::share::Share {
        name: "陈".into(),
        subject: "SUB-07".into(),
        author: 0,
        key,
        room: room.to_string(),
        addrs: vec![format!("127.0.0.1:{port}").parse().unwrap()],
    };

    // The colleague knocks once and is in the first room.
    let (j, knocked) = fetch_as_colleague(&heard(&room_a), &mut sa, &mut va, vb_sync::Role::Edit);
    assert!(knocked);
    let (mut sb, mut vb) = (j.session, j.opened.viewer);
    // Let in: this device is known from now on, with the role given.
    assert_eq!(
        vb_app::known::met(&vb_sync::DeviceKey::test_device(2).public(), "李"),
        vb_app::known::Met::Known(Some(vb_sync::Role::Edit))
    );
    // It sees the scope: the second file not open on the sharer's side.
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |_, _, sb, _| {
        sb.scope.as_ref().is_some_and(|s| s.entries.len() == 2)
    });
    let entry = |s: &Session, name: &str| {
        s.scope
            .as_ref()
            .and_then(|sc| sc.entries.iter().find(|e| e.name == name).map(|e| e.room.clone()))
    };
    assert_eq!(entry(&sb, "anat/flair.nii"), Some(String::new()));

    // It asks for the second file: the sharer reads it and opens its room.
    sb.ask_open("anat/flair.nii");
    let deadline = Instant::now() + Duration::from_secs(10);
    let asked = loop {
        sa.pump(&mut va);
        sb.pump(&mut vb);
        let r = share.take_requests();
        if !r.is_empty() {
            break r;
        }
        assert!(Instant::now() < deadline, "the request did not come");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(asked, vec![p2.clone()]);
    let room_2 = share.offer_file(&p2, src_2.clone(), &va2);
    assert_ne!(room_2, room_a);
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |_, _, sb, _| {
        entry(sb, "anat/flair.nii").as_deref() == Some(room_2.as_str())
    });

    // Into that room: no second knock (the gate is per device).
    let (j2, knocked) = fetch_as_colleague(&heard(&room_2), &mut sa, &mut va, vb_sync::Role::Edit);
    assert!(!knocked, "one knock lets a device into every room");
    let c = BrickCoord([2, 2, 2]);
    assert_eq!(j2.opened.source.brick(0, c), src_2.brick(0, c), "the second file's voxels");
    drop(j2);

    // The sharer moves to the second file; the first file's session says
    // where it went, and the colleague following is asked to go there.
    let mut sa2 = Session::start_in(&own, Some(&room_2), &*src_2, &mut va2).unwrap();
    sa.looking_at = Some(room_2.clone());
    let sharer = sb.sharer().expect("the sharer is known");
    sb.follow(Some(sharer));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        sa.pump(&mut va);
        sa2.pump(&mut va2);
        sb.pump(&mut vb);
        if sb.followed_block.as_deref() == Some(room_2.as_str()) {
            break;
        }
        // The view goes out when it changes: nudge the sharer's crosshair.
        va.cursor[0] += 0.5;
        assert!(Instant::now() < deadline, "the follower was not moved");
        std::thread::sleep(Duration::from_millis(10));
    }

    // The scope shrinks to the first file: the second room is withdrawn
    // and the colleague's scope no longer lists it.
    share.set_scope(
        Scope::Subject,
        "SUB-07".into(),
        vec![ScopeFile { name: "anat/t1.nii".into(), path: pa.clone(), bytes: 1 }],
    );
    assert_eq!(share.room_of(&p2), None);
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |_, _, sb, _| {
        sb.scope.as_ref().is_some_and(|s| s.entries.len() == 1)
            && entry(sb, "anat/flair.nii").is_none()
    });
    drop(sa2);

    // Another share later: the known device knocks without a code to
    // compare, the role it had lit.
    let share2 = Sharing::start("陈", "SUB-08", src_a.clone(), &va).unwrap();
    let mut own2 = share2.own_session("陈");
    own2.journal_dir = Some(root.join("a2"));
    let (src_c, mut vc) = open();
    let mut sc = Session::start(&own2, &*src_c, &mut vc).unwrap();
    let heard2 = vb_app::share::Share {
        name: "陈".into(),
        subject: "SUB-08".into(),
        author: 0,
        key: own2.server_key.unwrap(),
        room: vb_sync::room_id(&*src_c, &vc.seg.labels),
        addrs: vec![format!("127.0.0.1:{}", share2.port()).parse().unwrap()],
    };
    let _fetch = vb_app::share::Fetch::with_key(
        &heard2,
        "李",
        Some(Arc::new(vb_sync::DeviceKey::test_device(2))),
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while sc.knocks.is_empty() {
        sc.pump(&mut vc);
        assert!(Instant::now() < deadline, "no knock");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        sc.knocks[0].met,
        vb_app::known::Met::Known(Some(vb_sync::Role::Edit))
    );
    let _ = std::fs::remove_dir_all(&root);
}

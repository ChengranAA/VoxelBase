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
    let root = std::env::temp_dir().join(format!("vb-share-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    unsafe { std::env::set_var("VOXELBASE_CONFIG", root.join("config")) };

    let share = Sharing::start("陈", "SUB-07").unwrap();
    let (src_a, mut va) = open();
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

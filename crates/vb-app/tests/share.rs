//! Sharing from this device: the embedded server, the sharer in its own
//! room, a colleague joining it (board ShareRoles S2a).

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
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |sa, _, sb, _| {
        sa.online() && sb.online()
    });

    let l = Layout::new(1200, 900);
    va.edit.tool = Tool::Paint(BrushKind::Sphere);
    va.edit.label = 7;
    va.pointer_down(&l, 300.0, 280.0, Button::Primary);
    va.pointer_up().unwrap();
    settle((&mut sa, &mut va), (&mut sb, &mut vb), |_, a, _, b| {
        a.seg.labels.to_dense().data == b.seg.labels.to_dense().data
    });
    assert!(vb.seg.labels.to_dense().data.contains(&7));

    // Nothing about this share was written to the list of known servers.
    assert!(vb_app::known_server_list().is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

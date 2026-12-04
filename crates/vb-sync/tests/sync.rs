//! End-to-end sync over real encrypted connections (QUIC, or TLS on TCP):
//! signatures and device keys, convergence, catch-up by version
//! vector, cursors and presence, persistence, offline editing with resend
//! after reconnect, journal restore, and refusal of bad input.

use std::time::{Duration, Instant};

use vb_core::{Affine, Dims};
use vb_seg::{LabelVolume, OpId, Replica, StrokeOp, brush};
use std::sync::Arc;

use vb_sync::{ClientOptions, DeviceKey, Event, Journal, ServerHandle, SyncClient};

/// Test device `n`'s key (the same every time).
fn key(n: u32) -> Arc<DeviceKey> {
    Arc::new(DeviceKey::test_device(n))
}

/// The author id test device `n` signs for.
fn id(n: u32) -> u32 {
    key(n).author()
}

const T: Duration = Duration::from_secs(10);
const DIMS: Dims = Dims([48, 40, 36]);

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

fn stroke(rng: &mut Rng) -> Vec<([u32; 3], u16)> {
    let c = [
        rng.below(48) as u32,
        rng.below(40) as u32,
        rng.below(36) as u32,
    ];
    let l = 1 + rng.below(3) as u16;
    brush::sphere(c, 1.0 + rng.below(3) as f64, [0.8; 3], DIMS)
        .into_iter()
        .map(|v| (v, l))
        .collect()
}

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("vb-sync-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

struct Member {
    client: SyncClient,
    rep: Replica,
    journal: Option<Journal>,
    online: bool,
}

impl Member {
    fn start(url: &str, room: &str, name: &str, device: u32) -> Self {
        let rep = Replica::new(
            id(device),
            LabelVolume::new(DIMS, Affine::from_spacing([0.8; 3])),
        );
        let client = SyncClient::start(ClientOptions::new(url, room, name, key(device)), [], Vec::new());
        Member {
            client,
            rep,
            journal: None,
            online: false,
        }
    }

    /// Start from a journal: restored labels, version vector and pending ops.
    fn resume(url: &str, room: &str, name: &str, path: &std::path::Path) -> Self {
        // The device's key lives next to its journal: same key, same author.
        let device = Arc::new(DeviceKey::load_or_create(&path.with_extension("key")).unwrap());
        let (journal, restored) = Journal::open(path, Some(device.author())).unwrap();
        let mut rep = Replica::new(
            restored.author,
            LabelVolume::new(DIMS, Affine::from_spacing([0.8; 3])),
        );
        for (op, seq) in &restored.ops {
            match seq {
                Some(s) if op.id.author != restored.author => rep.receive_seq(op, *s),
                Some(s) => {
                    rep.receive(op);
                    rep.ack(op.id, *s);
                }
                None => rep.receive(op),
            }
        }
        let mut opts = ClientOptions::new(url, room, name, device);
        opts.max_backoff = Duration::from_millis(200);
        let client = SyncClient::start(opts, restored.have(), restored.pending());
        Member {
            client,
            rep,
            journal: Some(journal),
            online: false,
        }
    }

    fn edit(&mut self, writes: Vec<([u32; 3], u16)>) -> StrokeOp {
        let op = self.rep.commit(writes);
        if let Some(j) = &mut self.journal {
            j.record_op(&op, None);
        }
        self.client.send_op(&op);
        op
    }

    fn undo(&mut self) {
        if let Some(op) = self.rep.undo() {
            self.client.send_op(&op);
        }
    }

    fn pump(&mut self) -> Vec<Event> {
        let evs = self.client.poll();
        for ev in &evs {
            match ev {
                Event::Op { op, seq } => {
                    self.rep.receive_seq(op, *seq);
                    if let Some(j) = &mut self.journal {
                        j.record_op(op, Some(*seq));
                    }
                }
                Event::Ack { id, seq } => {
                    self.rep.ack(*id, *seq);
                    if let Some(j) = &mut self.journal {
                        j.record_ack(*id, *seq);
                    }
                }
                Event::Online { .. } => self.online = true,
                Event::Offline { .. } => self.online = false,
                _ => {}
            }
        }
        evs
    }

    fn snapshot(&self) -> Vec<u16> {
        self.rep.labels.to_dense().data
    }
}

/// Pump everyone until `done` holds.
fn until(m: &mut [&mut Member], what: &str, mut done: impl FnMut(&[&mut Member]) -> bool) {
    let deadline = Instant::now() + T;
    loop {
        for x in m.iter_mut() {
            x.pump();
        }
        if done(m) {
            // What made it true may have arrived after the pump: take in
            // its events too (the journal records acks from them).
            for x in m.iter_mut() {
                x.pump();
            }
            return;
        }
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn converged(m: &[&mut Member]) -> bool {
    let s0 = m[0].snapshot();
    let h0 = m[0].rep.head();
    m.iter()
        .all(|x| x.snapshot() == s0 && x.client.pending() == 0 && x.rep.head() == h0)
        && s0.iter().any(|&l| l != 0)
}

#[test]
fn three_editors_converge_and_late_joiner_catches_up() {
    let server = ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let url = server.url();
    let (mut a, mut b, mut c) = (
        Member::start(&url, "abc123", "ana", 11),
        Member::start(&url, "abc123", "ben", 22),
        Member::start(&url, "abc123", "cai", 33),
    );

    // Concurrent edits and undos from all three; nobody waits for anybody.
    let mut rng = Rng(0x5eed);
    for round in 0..45 {
        let x = match rng.below(3) {
            0 => &mut a,
            1 => &mut b,
            _ => &mut c,
        };
        if round % 9 == 8 {
            x.undo();
        } else {
            x.edit(stroke(&mut rng));
        }
    }
    until(&mut [&mut a, &mut b, &mut c], "convergence", converged);
    // Everyone agrees on the authoritative version: 45 ops minus empty undos.
    let head = a.rep.head();
    assert!(head > 0 && b.rep.head() == head && c.rep.head() == head);

    // A late joiner gets the full history and matches.
    let mut late = Member::start(&url, "abc123", "dee", 44);
    until(&mut [&mut late], "late joiner", |m| m[0].online);
    assert_eq!(late.snapshot(), a.snapshot());
    assert_eq!(late.rep.head(), head);

    // A different room shares nothing.
    let mut other = Member::start(&url, "ffff", "eve", 55);
    until(&mut [&mut other], "other room", |m| m[0].online);
    assert!(other.snapshot().iter().all(|&l| l == 0));
}

#[test]
fn cursors_and_presence_are_relayed() {
    let server = ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let url = server.url();
    let a = SyncClient::start(ClientOptions::new(&url, "01", "ana", key(1)), [], Vec::new());
    assert!(matches!(a.wait(T), Some(Event::Online { .. })));
    let b = SyncClient::start(ClientOptions::new(&url, "01", "ben", key(2)), [], Vec::new());
    match b.wait(T) {
        Some(Event::Online { peers, .. }) => {
            assert_eq!((peers.len(), peers[0].name.as_str()), (1, "ana"))
        }
        e => panic!("{e:?}"),
    }
    match a.wait(T) {
        Some(Event::PeerJoined { author, name, .. }) => assert_eq!((author, name.as_str()), (id(2), "ben")),
        e => panic!("{e:?}"),
    }
    a.send_cursor([1.0, 2.5, -3.0]);
    match b.wait(T) {
        Some(Event::Cursor { author, world }) => assert_eq!((author, world), (id(1), [1.0, 2.5, -3.0])),
        e => panic!("{e:?}"),
    }
    // A newcomer sees the last cursor of everyone present.
    let c = SyncClient::start(ClientOptions::new(&url, "01", "cai", key(3)), [], Vec::new());
    match c.wait(T) {
        Some(Event::Online { peers, .. }) => {
            assert_eq!(
                peers.iter().find(|p| p.author == id(1)).unwrap().cursor,
                Some([1.0, 2.5, -3.0])
            )
        }
        e => panic!("{e:?}"),
    }
    drop(a);
    let deadline = Instant::now() + T;
    loop {
        match b.wait(deadline.saturating_duration_since(Instant::now())) {
            Some(Event::PeerLeft { author }) if author == id(1) => break,
            Some(_) => continue,
            None => panic!("no PeerLeft"),
        }
    }
}

#[test]
fn history_persists_across_server_restarts() {
    let dir = tmp("persist");
    let snapshot;
    {
        let server = ServerHandle::spawn("127.0.0.1:0", Some(dir.clone())).unwrap();
        let mut a = Member::start(&server.url(), "beef", "ana", 7);
        let mut rng = Rng(7);
        for _ in 0..5 {
            a.edit(stroke(&mut rng));
        }
        until(&mut [&mut a], "acks", |m| {
            m[0].client.pending() == 0 && m[0].rep.head() == 5
        });
        snapshot = a.snapshot();
    }
    let server = ServerHandle::spawn("127.0.0.1:0", Some(dir.clone())).unwrap();
    let mut c = Member::start(&server.url(), "beef", "cai", 9);
    until(&mut [&mut c], "replay", |m| m[0].online);
    assert_eq!(c.snapshot(), snapshot);
    assert_eq!(c.rep.head(), 5);
}

#[test]
fn edits_made_offline_reach_everyone_after_reconnect() {
    // Bind a port, then free it, so the "network" can come and go on one address.
    // The server keeps its key across the restart (clients pinned it).
    let server_key = || DeviceKey::from_seed([9; 32]);
    let server = ServerHandle::spawn_with_key("127.0.0.1:0", None, server_key()).unwrap();
    let addr = server.addr;
    let url = server.url();
    let dir = tmp("offline");
    let mut a = Member::resume(&url, "cafe", "ana", &dir.join("a.journal"));
    let mut b = Member::resume(&url, "cafe", "ben", &dir.join("b.journal"));
    until(&mut [&mut a, &mut b], "online", |m| {
        m.iter().all(|x| x.online)
    });
    let mut rng = Rng(42);
    a.edit(stroke(&mut rng));
    until(&mut [&mut a, &mut b], "first sync", converged);

    // The server goes away; both keep editing.
    drop(server);
    until(&mut [&mut a, &mut b], "offline", |m| {
        m.iter().all(|x| !x.online)
    });
    for _ in 0..4 {
        a.edit(stroke(&mut rng));
        b.edit(stroke(&mut rng));
    }
    assert_eq!((a.client.pending(), b.client.pending()), (4, 4));
    assert_ne!(a.snapshot(), b.snapshot());

    // It comes back on the same address: pending ops are resent, then exchanged.
    let server = ServerHandle::spawn_with_key(&addr.to_string(), None, server_key()).unwrap();
    // A fresh server knows nothing: clients' version vectors are ahead of it, so
    // everything they hold with a seq is older history this server lacks — only
    // the pending ops travel. Check the two still converge on those.
    until(&mut [&mut a, &mut b], "reconnect and converge", |m| {
        m.iter().all(|x| x.online && x.client.pending() == 0) && m[0].snapshot() == m[1].snapshot()
    });
    assert_eq!(a.rep.head(), 8, "the new server numbered the 8 resent ops");
    drop(server);
}

#[test]
fn a_restart_resumes_from_the_journal_without_duplicates() {
    let dir = tmp("journal");
    let server = ServerHandle::spawn("127.0.0.1:0", Some(dir.join("srv"))).unwrap();
    let url = server.url();
    let path = dir.join("ana.journal");
    let mut rng = Rng(3);
    let (author, before);
    {
        let mut a = Member::resume(&url, "d00d", "ana", &path);
        author = a.rep.author();
        assert_ne!(author, 0, "a random identity was chosen");
        until(&mut [&mut a], "online", |m| m[0].online);
        for _ in 0..3 {
            a.edit(stroke(&mut rng));
        }
        until(&mut [&mut a], "acks", |m| m[0].client.pending() == 0);
        // Two more that never reach the server (we quit before they are sent).
        drop(std::mem::replace(
            &mut a.client,
            SyncClient::start(
                ClientOptions::new(
                    "vb://127.0.0.1:1",
                    "d00d",
                    "ana",
                    Arc::new(DeviceKey::load_or_create(&path.with_extension("key")).unwrap()),
                ),
                [],
                Vec::new(),
            ),
        ));
        for _ in 0..2 {
            a.edit(stroke(&mut rng));
        }
        before = a.snapshot();
    }
    let mut a = Member::resume(&url, "d00d", "ana", &path);
    assert_eq!(a.rep.author(), author, "identity persists");
    assert_eq!(a.snapshot(), before, "labels restored from the journal");
    assert_eq!(a.client.pending(), 2);
    until(&mut [&mut a], "resend", |m| {
        m[0].online && m[0].client.pending() == 0
    });
    // New edits continue the author's clock: no lamport is reused.
    let next = a.edit(stroke(&mut rng));
    assert!(next.id.lamport > 5);

    // Someone else joining sees exactly 6 ops, once each.
    let mut b = Member::start(&url, "d00d", "ben", 99);
    until(&mut [&mut a, &mut b], "converge", converged);
    assert_eq!(b.rep.head(), 6);
}

#[test]
fn duplicate_identities_and_forged_authors_are_refused() {
    let server = ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let url = server.url();
    let a = SyncClient::start(ClientOptions::new(&url, "02", "ana", key(5)), [], Vec::new());
    assert!(matches!(a.wait(T), Some(Event::Online { .. })));
    let twin = SyncClient::start(ClientOptions::new(&url, "02", "ana2", key(5)), [], Vec::new());
    match twin.wait(T) {
        Some(Event::Error(e)) => assert!(e.contains("already connected"), "{e}"),
        e => panic!("{e:?}"),
    }
    drop(twin);

    let b = SyncClient::start(ClientOptions::new(&url, "02", "ben", key(6)), [], Vec::new());
    assert!(matches!(b.wait(T), Some(Event::Online { .. })));
    let _ = a.wait(T); // PeerJoined(ben)
    let forged = StrokeOp {
        id: OpId {
            lamport: 99,
            author: id(6),
        },
        base: 0,
        writes: vec![([1, 1, 1], 5)],
    };
    a.send_op(&forged);
    loop {
        match a.wait(T) {
            Some(Event::Error(e)) => {
                assert!(e.contains("author"), "{e}");
                break;
            }
            Some(_) => continue,
            None => panic!("no error"),
        }
    }
    assert!(
        b.poll().iter().all(|e| !matches!(e, Event::Op { .. })),
        "forged op not relayed"
    );
}

#[test]
fn bad_rooms_are_refused() {
    let server = ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let c = SyncClient::start(
        ClientOptions::new(&server.url(), "../etc", "x", key(1)),
        [],
        Vec::new(),
    );
    loop {
        match c.wait(T) {
            Some(Event::Error(e)) => {
                assert!(e.contains("invalid room"), "{e}");
                break;
            }
            Some(Event::Offline { .. }) => continue,
            e => panic!("{e:?}"),
        }
    }
}

#[test]
fn a_server_with_another_key_is_refused() {
    let server = ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let mut opts = ClientOptions::new(&server.url(), "aa", "x", key(1));
    // The device knew another key for this address.
    opts.server_key = Some(DeviceKey::from_seed([1; 32]).public());
    let c = SyncClient::start(opts, [], Vec::new());
    match c.wait(T) {
        Some(Event::ServerKeyChanged { shown }) => assert_eq!(shown, server.key),
        e => panic!("{e:?}"),
    }
    // Nothing more until someone decides.
    assert!(c.wait(Duration::from_millis(500)).is_none());
    assert!(!c.online());
    // Accepting the key it showed connects.
    c.trust_server(server.key);
    match c.wait(T) {
        Some(Event::Online { server: k, .. }) => assert_eq!(k, server.key),
        e => panic!("{e:?}"),
    }
    // With the right one it connects, and reports the key it proved.
    let mut opts = ClientOptions::new(&server.url(), "aa", "x", key(2));
    opts.server_key = Some(server.key);
    let c = SyncClient::start(opts, [], Vec::new());
    match c.wait(T) {
        Some(Event::Online { server: k, .. }) => assert_eq!(k, server.key),
        e => panic!("{e:?}"),
    }
}

/// A raw connection as device `n`, for sending what the client never would.
fn raw(server: &ServerHandle, n: u32) -> (tokio::runtime::Runtime, vb_sync::transport::Link) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let link = rt
        .block_on(vb_sync::transport::connect(
            &server.url(),
            &key(n),
            Some(server.key),
            Duration::from_secs(2),
        ))
        .unwrap();
    (rt, link)
}

fn errors_until_refused(
    rt: &tokio::runtime::Runtime,
    link: &mut vb_sync::transport::Link,
    msg: vb_sync::protocol::ClientMsg,
) -> String {
    use vb_sync::protocol::{ServerMsg, decode, encode};
    use vb_sync::transport::{read_frame, write_frame};
    rt.block_on(async {
        write_frame(&mut link.writer, &encode(&msg)).await.unwrap();
        loop {
            let b = tokio::time::timeout(T, read_frame(&mut link.reader))
                .await
                .expect("an answer")
                .unwrap()
                .expect("open");
            if let ServerMsg::Error(e) = decode::<ServerMsg>(&b).unwrap() {
                return e;
            }
        }
    })
}

#[test]
fn unsigned_or_misplaced_ops_and_borrowed_identities_are_refused() {
    use vb_sync::protocol::{ClientMsg, PROTOCOL, Signed, StrokeWire};
    let server = ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let join = |author: u32| ClientMsg::Join {
        room: "0a".into(),
        name: "mallory".into(),
        protocol: PROTOCOL,
        author,
        have: vec![],
    };
    // Claiming someone else's author id: refused at the door.
    let (rt, mut link) = raw(&server, 7);
    let e = errors_until_refused(&rt, &mut link, join(id(8)));
    assert!(e.contains("not the one this device key signs for"), "{e}");

    // In the room, as itself: an op signed for another room, then one
    // whose stroke was changed after signing.
    let (rt, mut link) = raw(&server, 7);
    rt.block_on(vb_sync::transport::write_frame(
        &mut link.writer,
        &vb_sync::protocol::encode(&join(id(7))),
    ))
    .unwrap();
    let op = StrokeWire::encode(&StrokeOp {
        id: OpId {
            lamport: 1,
            author: id(7),
        },
        base: 0,
        writes: vec![([1, 1, 1], 3)],
    });
    let elsewhere = Signed::sign(op.clone(), "0b", &key(7));
    let e = errors_until_refused(&rt, &mut link, ClientMsg::Op(elsewhere));
    assert!(e.contains("signature"), "{e}");
    let mut altered = Signed::sign(op, "0a", &key(7));
    altered.body.runs[0].label = 9;
    let e = errors_until_refused(&rt, &mut link, ClientMsg::Op(altered));
    assert!(e.contains("signature"), "{e}");

    // Nothing of it reached the room.
    let b = SyncClient::start(ClientOptions::new(&server.url(), "0a", "ben", key(9)), [], Vec::new());
    match b.wait(T) {
        Some(Event::Online { head, .. }) => assert_eq!(head, 0),
        e => panic!("{e:?}"),
    }
}

#[test]
fn an_unreachable_server_means_offline_not_an_error() {
    let c = SyncClient::start(
        ClientOptions::new("vb://127.0.0.1:1", "aa", "x", key(1)),
        [],
        Vec::new(),
    );
    assert!(matches!(c.wait(T), Some(Event::Offline { .. })));
    assert!(!c.online());
    c.send_op(&StrokeOp {
        id: OpId {
            lamport: 1,
            author: id(1),
        },
        base: 0,
        writes: vec![],
    });
    assert_eq!(c.pending(), 1);
}

fn label(rep: &mut Replica, id: u16, name: &str) -> vb_seg::LabelDef {
    rep.define_label(id, Some(vb_seg::LabelInfo::new(name, [10, 20, 30])))
}

impl Member {
    fn pump_labels(&mut self) {
        for ev in self.pump() {
            if let Event::Label(d) = ev {
                self.rep.receive_label(&d);
            }
        }
    }
}

#[test]
fn label_tables_converge_persist_and_survive_offline_edits() {
    let dir = tmp("labels");
    let server = ServerHandle::spawn("127.0.0.1:0", Some(dir.join("srv"))).unwrap();
    let url = server.url();
    let mut a = Member::start(&url, "1abe1", "ana", 1);
    let mut b = Member::start(&url, "1abe1", "ben", 2);
    let deadline = Instant::now() + T;
    while !(a.online && b.online) {
        a.pump_labels();
        b.pump_labels();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    // Concurrent definitions of the same new label, plus one each.
    let da = label(&mut a.rep, 4, "hippocampus");
    let db = label(&mut b.rep, 4, "amygdala");
    let d5 = label(&mut a.rep, 5, "putamen");
    let d6 = b.rep.define_label(
        6,
        Some(vb_seg::LabelInfo {
            locked: true,
            ..vb_seg::LabelInfo::new("vessel", [200, 0, 0])
        }),
    );
    for (m, d) in [(&a, &da), (&b, &db), (&a, &d5), (&b, &d6)] {
        m.client.send_label(d);
    }
    let deadline = Instant::now() + T;
    while !(a.rep.table == b.rep.table
        && a.rep.table.len() == 3
        && a.client.pending_labels() == 0
        && b.client.pending_labels() == 0)
    {
        a.pump_labels();
        b.pump_labels();
        assert!(Instant::now() < deadline, "tables did not converge");
        std::thread::sleep(Duration::from_millis(5));
    }
    // Same lamport: the higher author wins.
    let winner = if id(2) > id(1) { "amygdala" } else { "hippocampus" };
    assert_eq!(a.rep.table.get(4).unwrap().name, winner);
    assert!(a.rep.table.is_locked(6));

    // A late joiner gets the table with its welcome.
    let mut c = Member::start(&url, "1abe1", "cai", 3);
    let deadline = Instant::now() + T;
    while c.rep.table != a.rep.table {
        c.pump_labels();
        assert!(Instant::now() < deadline, "late joiner lacks the table");
        std::thread::sleep(Duration::from_millis(5));
    }

    // Offline: a deletion made while the server is down reaches everyone later.
    let table = a.rep.table.clone();
    drop((a, b, c));
    drop(server);
    let mut off = Member::start("vb://127.0.0.1:1", "1abe1", "ana", 1);
    for d in table.defs() {
        off.rep.receive_label(&d);
    }
    let del = off.rep.define_label(5, None);
    off.client.send_label(&del);
    assert_eq!(off.client.pending_labels(), 1);
    let pending = vec![del];
    drop(off);

    // Server back (persisted table); ana reconnects with her queued change.
    let server = ServerHandle::spawn("127.0.0.1:0", Some(dir.join("srv"))).unwrap();
    let mut a = Member::start(&server.url(), "1abe1", "ana", 1);
    for d in table.defs() {
        a.rep.receive_label(&d);
    }
    for d in &pending {
        a.rep.receive_label(d);
        a.client.send_label(d);
    }
    let mut d = Member::start(&server.url(), "1abe1", "dee", 4);
    let deadline = Instant::now() + T;
    while !(d.rep.table.get(5).is_none()
        && d.rep.table.get(4).is_some()
        && a.client.pending_labels() == 0)
    {
        a.pump_labels();
        d.pump_labels();
        assert!(Instant::now() < deadline, "deletion did not propagate");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        d.rep.table.get(4).unwrap().name,
        winner,
        "table persisted across restart"
    );
}

#[test]
fn label_changes_with_a_foreign_author_are_refused() {
    let server = ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let a = SyncClient::start(
        ClientOptions::new(&server.url(), "77", "ana", key(5)),
        [],
        Vec::new(),
    );
    assert!(matches!(a.wait(T), Some(Event::Online { .. })));
    a.send_label(&vb_seg::LabelDef {
        id: 9,
        stamp: OpId {
            lamport: 3,
            author: id(6),
        },
        info: None,
    });
    loop {
        match a.wait(T) {
            Some(Event::Error(e)) => {
                assert!(e.contains("author"), "{e}");
                break;
            }
            Some(_) => continue,
            None => panic!("no error"),
        }
    }
}

#[test]
fn notes_reach_everyone_converge_and_persist() {
    let dir = tmp("notes");
    let server = ServerHandle::spawn("127.0.0.1:0", Some(dir.join("srv"))).unwrap();
    let url = server.url();
    let mut a = Member::start(&url, "4073", "ana", 1);
    let mut b = Member::start(&url, "4073", "ben", 2);
    let pump = |m: &mut Member| {
        for ev in m.pump() {
            if let Event::Note(d) = ev {
                m.rep.receive_note(&d);
            }
        }
    };
    let note = |text: &str| vb_seg::Note {
        at: [1.0, -2.0, 3.5],
        text: text.into(),
        author_name: "ana".into(),
        created: 1_700_000_000,
        to: Some("ben".into()),
        resolved: false,
        resolved_by: None,
        // The frame crosses too (issue #22).
        frame: Some(31),
    };
    let d = a.rep.add_note(note("WM border leaks here"));
    a.client.send_note(&d);
    let deadline = Instant::now() + T;
    while b.rep.notes.get(d.id).is_none() {
        pump(&mut a);
        pump(&mut b);
        assert!(Instant::now() < deadline, "note did not arrive");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(b.rep.notes.get(d.id).unwrap().to.as_deref(), Some("ben"));
    // Ben resolves it while Ana edits the text: the later change wins on both sides.
    let mut resolved = b.rep.notes.get(d.id).unwrap().clone();
    resolved.resolved = true;
    resolved.resolved_by = Some("ben".into());
    let r = b.rep.update_note(d.id, Some(resolved));
    b.client.send_note(&r);
    let e = a
        .rep
        .update_note(d.id, Some(note("WM border leaks here (slice 40)")));
    a.client.send_note(&e);
    let deadline = Instant::now() + T;
    while !(a.rep.notes == b.rep.notes
        && a.client.pending_notes() == 0
        && b.client.pending_notes() == 0)
    {
        pump(&mut a);
        pump(&mut b);
        assert!(Instant::now() < deadline, "boards did not converge");
        std::thread::sleep(Duration::from_millis(5));
    }
    let board = a.rep.notes.clone();
    drop((a, b));
    drop(server);
    // Persisted: a newcomer after a restart gets the board.
    let server = ServerHandle::spawn("127.0.0.1:0", Some(dir.join("srv"))).unwrap();
    let mut c = Member::start(&server.url(), "4073", "cai", 3);
    let deadline = Instant::now() + T;
    while c.rep.notes != board {
        pump(&mut c);
        assert!(Instant::now() < deadline, "board not persisted");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The next event `pick` wants (others are skipped), within `T`.
fn wait_for<R>(c: &SyncClient, mut pick: impl FnMut(Event) -> Option<R>) -> R {
    let deadline = Instant::now() + T;
    loop {
        match c.wait(deadline.saturating_duration_since(Instant::now())) {
            Some(e) => {
                if let Some(r) = pick(e) {
                    return r;
                }
            }
            None => panic!("timed out"),
        }
    }
}

fn one_voxel(author: u32, lamport: u64) -> StrokeOp {
    StrokeOp {
        base: 0,
        id: OpId { lamport, author },
        writes: vec![([1, 2, 3], 1)],
    }
}

#[test]
fn a_share_lets_people_in_only_when_the_sharer_says_so() {
    use vb_sync::Role;
    let server = ServerHandle::spawn_share("127.0.0.1:0", DeviceKey::test_device(1)).unwrap();
    let url = server.url();
    let a = SyncClient::start(ClientOptions::new(&url, "01", "ana", key(1)), [], Vec::new());
    assert_eq!(
        wait_for(&a, |e| match e {
            Event::Online { role, .. } => Some(role),
            _ => None,
        }),
        Role::Edit,
        "the sharer is always in"
    );

    // ben knocks: both screens show the same code.
    let b = SyncClient::start(ClientOptions::new(&url, "01", "ben", key(2)), [], Vec::new());
    let shown = wait_for(&b, |e| match e {
        Event::Knocking { code } => Some(code),
        Event::Online { .. } => panic!("in without knocking"),
        _ => None,
    });
    let (who, asked) = wait_for(&a, |e| match e {
        Event::Knock { key, name, code } => {
            assert_eq!(name, "ben");
            Some((key, code))
        }
        _ => None,
    });
    assert_eq!((who, &asked), (key(2).public(), &shown));

    // In to look: painting is refused, nothing reaches the sharer.
    a.admit(who, Some(Role::View));
    assert_eq!(
        wait_for(&b, |e| match e {
            Event::Online { role, .. } => Some(role),
            _ => None,
        }),
        Role::View
    );
    wait_for(&a, |e| match e {
        Event::PeerJoined { role, .. } => {
            assert_eq!(role, Role::View);
            Some(())
        }
        _ => None,
    });
    b.send_op(&one_voxel(id(2), 1));
    wait_for(&b, |e| match e {
        Event::Error(m) => {
            assert!(m.contains("role"), "{m}");
            Some(())
        }
        _ => None,
    });

    // Allowed to edit now: the next stroke goes through.
    a.admit(who, Some(Role::Edit));
    wait_for(&b, |e| match e {
        Event::Role { author, role } => {
            assert_eq!((author, role), (id(2), Role::Edit));
            Some(())
        }
        _ => None,
    });
    b.send_op(&one_voxel(id(2), 2));
    wait_for(&a, |e| match e {
        Event::Op { op, .. } => {
            assert_eq!(op.id.lamport, 2);
            Some(())
        }
        _ => None,
    });

    // Sent away: out at once, and a new knock from the same device is refused.
    a.admit(who, None);
    wait_for(&b, |e| matches!(e, Event::Refused).then_some(()));
    wait_for(&a, |e| match e {
        Event::PeerLeft { author } => {
            assert_eq!(author, id(2));
            Some(())
        }
        _ => None,
    });
    let again = SyncClient::start(ClientOptions::new(&url, "01", "ben", key(2)), [], Vec::new());
    wait_for(&again, |e| match e {
        Event::Refused => Some(()),
        Event::Knocking { .. } | Event::Online { .. } => panic!("{e:?}"),
        _ => None,
    });
}

#[test]
fn knocks_wait_for_the_sharer_and_go_away_with_the_knocker() {
    let server = ServerHandle::spawn_share("127.0.0.1:0", DeviceKey::test_device(1)).unwrap();
    let url = server.url();
    // Knocking before the sharer is even there.
    let c = SyncClient::start(ClientOptions::new(&url, "01", "cai", key(3)), [], Vec::new());
    wait_for(&c, |e| matches!(e, Event::Knocking { .. }).then_some(()));
    let a = SyncClient::start(ClientOptions::new(&url, "01", "ana", key(1)), [], Vec::new());
    let who = wait_for(&a, |e| match e {
        Event::Knock { key, .. } => Some(key),
        _ => None,
    });
    assert_eq!(who, key(3).public());
    drop(c);
    wait_for(&a, |e| match e {
        Event::KnockGone { key } => {
            assert_eq!(key, who);
            Some(())
        }
        _ => None,
    });

    // Refused while knocking.
    let d = SyncClient::start(ClientOptions::new(&url, "01", "dai", key(4)), [], Vec::new());
    let who = wait_for(&a, |e| match e {
        Event::Knock { key, .. } => Some(key),
        _ => None,
    });
    a.admit(who, None);
    wait_for(&d, |e| match e {
        Event::Refused => Some(()),
        Event::Online { .. } => panic!("let in"),
        _ => None,
    });
}

#[test]
fn a_lab_server_has_no_gate() {
    let server = ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let b = SyncClient::start(ClientOptions::new(&server.url(), "01", "ben", key(2)), [], Vec::new());
    assert_eq!(
        wait_for(&b, |e| match e {
            Event::Online { role, .. } => Some(role),
            Event::Knocking { .. } => panic!("knocked on a lab server"),
            _ => None,
        }),
        vb_sync::Role::Edit
    );
}

/// A small image whose voxels say where they are.
struct Ramp(vb_core::Dims);

impl vb_core::BrickSource for Ramp {
    fn level_count(&self) -> u32 {
        2
    }
    fn base_dims(&self) -> vb_core::Dims {
        self.0
    }
    fn base_affine(&self) -> vb_core::Affine {
        vb_core::Affine::from_spacing([1.0, 1.0, 2.0])
    }
    fn brick(&self, level: u32, c: vb_core::BrickCoord) -> Arc<[f32]> {
        let o = c.origin();
        let s = vb_core::BRICK_SIZE;
        (0..vb_core::BRICK_VOXELS as u32)
            .map(|i| {
                let v = [o[0] + i % s, o[1] + (i / s) % s, o[2] + i / (s * s)];
                (level * 1000 + v[0] + 100 * v[1] + 10000 * v[2]) as f32
            })
            .collect::<Vec<_>>()
            .into()
    }
}

#[test]
fn a_share_serves_its_image_to_those_let_in() {
    use vb_core::{BrickCoord, BrickSource, IntensitySource};
    use vb_sync::Role;
    let server = ServerHandle::spawn_share("127.0.0.1:0", DeviceKey::test_device(1)).unwrap();
    let dims = vb_core::Dims([40, 33, 5]);
    let mut labels = vb_core::Volume::filled(dims, vb_core::Affine::from_spacing([1.0; 3]), 0u16);
    labels.set([39, 32, 4], 7);
    let image: Arc<dyn BrickSource> = Arc::new(Ramp(dims));
    server.offer(
        "01",
        vb_sync::Offer::new("t1.nii.gz", image.clone(), (0.0, 9.0), &labels, "x".into()),
    );
    let url = server.url();
    let a = SyncClient::start(ClientOptions::new(&url, "01", "ana", key(1)), [], Vec::new());
    wait_for(&a, |e| matches!(e, Event::Online { .. }).then_some(()));
    let b = SyncClient::start(ClientOptions::new(&url, "01", "ben", key(2)), [], Vec::new());
    let who = wait_for(&a, |e| match e {
        Event::Knock { key, .. } => Some(key),
        _ => None,
    });
    a.admit(who, Some(Role::Follow));
    wait_for(&b, |e| matches!(e, Event::Online { .. }).then_some(()));

    b.ask_image();
    let wire = wait_for(&b, |e| match e {
        Event::Image(w) => Some(w.expect("the room shares an image")),
        _ => None,
    });
    assert_eq!((wire.name.as_str(), wire.dims, wire.levels), ("t1.nii.gz", dims.0, 2));
    assert_eq!(vb_sync::image::labels_volume(&wire).data, labels.data);

    let remote = b.remote_image(&wire);
    assert!(remote.fetch_level(1, Duration::from_secs(10)));
    for c in [[0, 0, 0], [1, 1, 0]] {
        assert_eq!(remote.brick(0, BrickCoord(c)), image.brick(0, BrickCoord(c)));
    }
    assert_eq!(remote.value([39, 32, 4]), 39.0 + 3200.0 + 40000.0);
    assert_eq!(remote.base_affine(), image.base_affine());
    // A tool's box comes in one go.
    let before = remote.bricks_here();
    remote.prefetch([0, 0, 0], [39, 32, 4]);
    assert!(remote.bricks_here() >= before.max(4));
    assert_eq!(remote.value([33, 1, 0]), image.brick(0, BrickCoord([1, 0, 0]))[1 + 32]);
}

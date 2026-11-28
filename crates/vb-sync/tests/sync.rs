//! End-to-end sync over real WebSockets: convergence, history replay,
//! cursors and presence, persistence across restarts, author checks.

use std::time::{Duration, Instant};

use vb_core::{Affine, Dims};
use vb_seg::{LabelVolume, Replica, StrokeOp, brush};
use vb_sync::{Event, ServerHandle, SyncClient};

const T: Duration = Duration::from_secs(10);
const DIMS: Dims = Dims([48, 40, 36]);

fn replica_for(author: u32) -> Replica {
    Replica::new(
        author,
        LabelVolume::new(DIMS, Affine::from_spacing([0.8; 3])),
    )
}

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
    let l = rng.below(4) as u16;
    brush::sphere(c, 1.0 + rng.below(3) as f64, [0.8; 3], DIMS)
        .into_iter()
        .map(|v| (v, l))
        .collect()
}

struct Member {
    client: SyncClient,
    rep: Replica,
}

impl Member {
    fn join(url: &str, room: &str, name: &str) -> Self {
        let (client, welcome) = SyncClient::connect(url, room, name, T).unwrap();
        let mut rep = replica_for(0);
        assert!(rep.set_author(welcome.author));
        for op in &welcome.history {
            rep.receive(op);
        }
        Member { client, rep }
    }

    fn edit(&mut self, writes: Vec<([u32; 3], u16)>) -> StrokeOp {
        let op = self.rep.commit(writes);
        self.client.send_op(&op);
        op
    }

    fn undo(&mut self) {
        if let Some(op) = self.rep.undo() {
            self.client.send_op(&op);
        }
    }

    fn snapshot(&self) -> Vec<u16> {
        self.rep.labels.to_dense().data
    }
}

#[test]
fn three_editors_converge_and_late_joiner_catches_up() {
    let server = ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let url = server.url();
    let mut m: Vec<Member> = ["ana", "ben", "cai"]
        .iter()
        .map(|n| Member::join(&url, "abc123", n))
        .collect();
    let authors: std::collections::BTreeSet<u32> = m.iter().map(|x| x.client.author).collect();
    assert_eq!(authors.len(), 3, "distinct author ids");

    // Concurrent edits and undos from all three; nobody waits for anybody.
    let mut rng = Rng(0x5eed);
    for round in 0..45 {
        let i = rng.below(3) as usize;
        if round % 9 == 8 {
            m[i].undo();
        } else {
            m[i].edit(stroke(&mut rng));
        }
    }

    // Apply what arrives until all replicas agree.
    let deadline = Instant::now() + T;
    loop {
        for x in m.iter_mut() {
            for ev in x.client.poll() {
                if let Event::Op(op) = ev {
                    x.rep.receive(&op);
                }
            }
        }
        let s0 = m[0].snapshot();
        if m.iter().all(|x| x.snapshot() == s0) && s0.iter().any(|&l| l != 0) {
            break;
        }
        assert!(Instant::now() < deadline, "replicas did not converge");
        std::thread::sleep(Duration::from_millis(20));
    }

    // A late joiner gets the full history and matches.
    let late = Member::join(&url, "abc123", "dee");
    assert_eq!(late.snapshot(), m[0].snapshot());
    assert!(!authors.contains(&late.client.author));

    // A different room shares nothing.
    let other = Member::join(&url, "ffff", "eve");
    assert!(other.snapshot().iter().all(|&l| l == 0));
}

#[test]
fn cursors_and_presence_are_relayed() {
    let server = ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let url = server.url();
    let (a, _) = SyncClient::connect(&url, "01", "ana", T).unwrap();
    let (b, wb) = SyncClient::connect(&url, "01", "ben", T).unwrap();
    assert_eq!(wb.peers.len(), 1);
    assert_eq!(wb.peers[0].name, "ana");
    match a.wait(T) {
        Some(Event::PeerJoined { author, name }) => {
            assert_eq!((author, name.as_str()), (b.author, "ben"))
        }
        e => panic!("{e:?}"),
    }
    a.send_cursor([1.0, 2.5, -3.0]);
    match b.wait(T) {
        Some(Event::Cursor { author, world }) => {
            assert_eq!((author, world), (a.author, [1.0, 2.5, -3.0]))
        }
        e => panic!("{e:?}"),
    }
    // A newcomer sees the last cursor of everyone present.
    let (_c, wc) = SyncClient::connect(&url, "01", "cai", T).unwrap();
    let ana = wc.peers.iter().find(|p| p.author == a.author).unwrap();
    assert_eq!(ana.cursor, Some([1.0, 2.5, -3.0]));

    let a_id = a.author;
    drop(a);
    let deadline = Instant::now() + T;
    loop {
        match b.wait(deadline.saturating_duration_since(Instant::now())) {
            Some(Event::PeerLeft { author }) if author == a_id => break,
            Some(_) => continue,
            None => panic!("no PeerLeft"),
        }
    }
}

#[test]
fn history_persists_across_restarts_and_authors_stay_unique() {
    let dir = std::env::temp_dir().join(format!("vb-sync-persist-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let first_author;
    let snapshot;
    {
        let server = ServerHandle::spawn("127.0.0.1:0", Some(dir.clone())).unwrap();
        let mut a = Member::join(&server.url(), "beef", "ana");
        first_author = a.client.author;
        let mut rng = Rng(7);
        for _ in 0..5 {
            a.edit(stroke(&mut rng));
        }
        // Ops are sent asynchronously: rejoin until the server has them all.
        let mut b = Member::join(&server.url(), "beef", "ben");
        let deadline = Instant::now() + T;
        while b.snapshot() != a.snapshot() {
            drop(b);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(20));
            b = Member::join(&server.url(), "beef", "ben");
        }
        snapshot = a.snapshot();
    }
    let server = ServerHandle::spawn("127.0.0.1:0", Some(dir.clone())).unwrap();
    let c = Member::join(&server.url(), "beef", "cai");
    assert_eq!(c.snapshot(), snapshot);
    assert!(
        c.client.author > first_author,
        "author ids are not reused after restart"
    );
}

#[test]
fn ops_with_a_foreign_author_are_rejected() {
    let server = ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let url = server.url();
    let (a, _) = SyncClient::connect(&url, "02", "ana", T).unwrap();
    let (b, _) = SyncClient::connect(&url, "02", "ben", T).unwrap();
    let _ = a.wait(T); // PeerJoined(ben)
    let forged = StrokeOp {
        id: vb_seg::OpId {
            lamport: 99,
            author: b.author,
        },
        writes: vec![([1, 1, 1], 5)],
    };
    a.send_op(&forged);
    match a.wait(T) {
        Some(Event::Error(e)) => assert!(e.contains("author"), "{e}"),
        e => panic!("{e:?}"),
    }
    assert_eq!(
        b.wait(Duration::from_millis(300)),
        None,
        "forged op not relayed"
    );
}

#[test]
fn bad_rooms_and_protocols_are_refused() {
    let server = ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    let err = SyncClient::connect(&server.url(), "../etc", "x", T)
        .err()
        .unwrap();
    assert!(err.to_string().contains("invalid room"), "{err}");
}

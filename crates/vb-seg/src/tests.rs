use vb_core::{Affine, Dims, Volume, Voxel};

use crate::brush::{self, AdaptiveBrush, rim};
use crate::{LabelVolume, Replica, StrokeOp};

const DIMS: Dims = Dims([40, 36, 34]); // spans several bricks, non-multiple of 32

fn empty() -> LabelVolume {
    LabelVolume::new(DIMS, Affine::from_spacing([0.8, 0.8, 0.8]))
}

/// Small deterministic xorshift so tests need no extra dependency.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn random_stroke(rng: &mut Rng) -> Vec<(Voxel, u16)> {
    let c = [
        rng.below(40) as u32,
        rng.below(36) as u32,
        rng.below(34) as u32,
    ];
    let label = rng.below(4) as u16;
    brush::sphere(c, 1.0 + rng.below(4) as f64, [0.8; 3], DIMS)
        .into_iter()
        .map(|v| (v, label))
        .collect()
}

fn snapshot(lv: &LabelVolume) -> Vec<u16> {
    lv.to_dense().data
}

#[test]
fn replicas_converge_regardless_of_arrival_order() {
    let mut rng = Rng(0x9e3779b97f4a7c15);
    let mut authors: Vec<Replica> = (1..=3).map(|a| Replica::new(a, empty())).collect();
    let mut log: Vec<StrokeOp> = Vec::new();

    // Authors edit concurrently; each sees only some of the others' ops.
    for round in 0..60 {
        let a = rng.below(3) as usize;
        let op = if round % 7 == 6 {
            authors[a]
                .undo()
                .unwrap_or_else(|| authors[a].commit(random_stroke(&mut rng)))
        } else {
            authors[a].commit(random_stroke(&mut rng))
        };
        log.push(op.clone());
        for (b, r) in authors.iter_mut().enumerate() {
            if b != a && rng.below(2) == 0 {
                r.receive(&op);
            }
        }
    }
    // Eventually everyone receives everything (duplicates included).
    for r in authors.iter_mut() {
        for op in &log {
            r.receive(op);
        }
    }
    let reference = snapshot(&authors[0].labels);
    assert!(reference.iter().any(|&l| l != 0));
    for r in &authors[1..] {
        assert_eq!(snapshot(&r.labels), reference);
    }

    // A fresh observer receiving the log shuffled converges too.
    for seed in 1..5u64 {
        let mut shuffled = log.clone();
        let mut r2 = Rng(seed * 7919);
        for i in (1..shuffled.len()).rev() {
            shuffled.swap(i, r2.below(i as u64 + 1) as usize);
        }
        let mut obs = Replica::new(99, empty());
        for op in &shuffled {
            obs.receive(op);
        }
        assert_eq!(snapshot(&obs.labels), reference);
    }
}

#[test]
fn undo_only_reverts_own_voxels_still_owned() {
    let mut alice = Replica::new(1, empty());
    let mut bob = Replica::new(2, empty());

    let a = alice.commit((0..10).map(|i| ([i, 5, 5], rim::GM)).collect());
    bob.receive(&a);
    // Bob overwrites half of Alice's stroke.
    let b = bob.commit((5..10).map(|i| ([i, 5, 5], rim::WM_BORDER)).collect());
    alice.receive(&b);

    let u = alice.undo().unwrap();
    bob.receive(&u);
    for r in [&alice, &bob] {
        for i in 0..5 {
            assert_eq!(r.labels.get([i, 5, 5]), 0, "alice's voxel {i} reverted");
        }
        for i in 5..10 {
            assert_eq!(
                r.labels.get([i, 5, 5]),
                rim::WM_BORDER,
                "bob's voxel {i} kept"
            );
        }
    }

    let re = alice.redo().unwrap();
    bob.receive(&re);
    assert_eq!(alice.labels.get([2, 5, 5]), rim::GM);
    assert_eq!(bob.labels.get([2, 5, 5]), rim::GM);
    assert_eq!(alice.labels.get([7, 5, 5]), rim::WM_BORDER);
}

/// Overlapping own strokes: undoing the later one gives the voxels back to
/// the earlier one, so undoing that too restores the start exactly
/// (found by the headless scenario tests: an undo op used to keep those
/// voxels as its own, so the earlier stroke's undo skipped them).
#[test]
fn undoing_overlapping_own_strokes_restores_the_start() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    for _ in 0..40 {
        let mut r = Replica::new(1, empty());
        let mut peer = Replica::new(2, empty());
        let start = snapshot(&r.labels);
        let n = 2 + rng.below(5) as usize;
        let mut ops = Vec::new();
        for _ in 0..n {
            ops.push(r.commit(random_stroke(&mut rng)));
            // Undo / redo in between, too.
            if rng.below(3) == 0 {
                ops.extend(r.undo());
                if rng.below(2) == 0 {
                    ops.extend(r.redo());
                }
            }
        }
        while let Some(u) = r.undo() {
            ops.push(u);
        }
        assert_eq!(snapshot(&r.labels), start, "everything undone");
        // A collaborator receiving the same ops sees the same.
        for op in &ops {
            peer.receive(op);
        }
        assert_eq!(snapshot(&peer.labels), start);
        // And redoing everything brings the last state back on both.
        let mut redone = Vec::new();
        while let Some(o) = r.redo() {
            redone.push(o);
        }
        for op in &redone {
            peer.receive(op);
        }
        assert_eq!(snapshot(&peer.labels), snapshot(&r.labels));
    }
}

#[test]
fn undo_falls_back_to_late_arriving_older_op() {
    let mut alice = Replica::new(1, empty());
    let mut bob = Replica::new(2, empty());
    // Bob paints first (lamport 1) but his op reaches Alice late.
    let b = bob.commit(vec![([3, 3, 3], rim::WM_BORDER)]);
    let a1 = alice.commit(vec![([0, 0, 0], rim::GM)]);
    let a2 = alice.commit(vec![([3, 3, 3], rim::GM)]); // lamport 2 > bob's 1
    alice.receive(&b); // loses at [3,3,3], but is what a2 should fall back to
    bob.receive(&a1);
    bob.receive(&a2);
    assert_eq!(alice.labels.get([3, 3, 3]), rim::GM);

    let u = alice.undo().unwrap();
    bob.receive(&u);
    assert_eq!(alice.labels.get([3, 3, 3]), rim::WM_BORDER);
    assert_eq!(bob.labels.get([3, 3, 3]), rim::WM_BORDER);
}

#[test]
fn sparse_storage_and_dirty_bricks() {
    let mut r = Replica::new(1, empty());
    assert_eq!(r.labels.allocated_bricks(), 0);
    r.commit(vec![([1, 1, 1], 3), ([35, 1, 1], 3)]);
    assert_eq!(r.labels.allocated_bricks(), 2);
    assert_eq!(r.labels.take_dirty().len(), 2);
    assert!(r.labels.take_dirty().is_empty());
}

#[test]
fn dense_roundtrip() {
    let mut dense = Volume::filled(DIMS, Affine::IDENTITY, 0u16);
    dense.set([39, 35, 33], 2);
    dense.set([0, 0, 0], 1);
    let lv = LabelVolume::from_dense(&dense);
    assert_eq!(lv.to_dense().data, dense.data);
    // Any real op beats the loaded state.
    let mut r = Replica::new(1, lv);
    r.commit(vec![([0, 0, 0], 3)]);
    assert_eq!(r.labels.get([0, 0, 0]), 3);
    let _ = r.undo();
    assert_eq!(r.labels.get([0, 0, 0]), 1);
}

/// Two-tissue phantom: "WM" (bright) for x < 20, "GM" (darker) otherwise, plus noise.
fn phantom() -> Volume<f32> {
    let mut rng = Rng(42);
    let mut v = Volume::filled(DIMS, Affine::from_spacing([0.8; 3]), 0f32);
    let [nx, ny, nz] = DIMS.0;
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let base = if i < 20 { 3000.0 } else { 2000.0 };
                let noise = (rng.below(200) as f32) - 100.0;
                v.set([i, j, k], base + noise);
            }
        }
    }
    v
}

#[test]
fn adaptive_brush_stops_at_tissue_boundary() {
    let img = phantom();
    let brush = AdaptiveBrush {
        radius_mm: 6.0,
        ..Default::default()
    };
    let center = [17, 18, 17]; // in WM, 3 voxels from the boundary
    let voxels = brush.voxels(&img, center);
    let plain = brush::sphere(center, 6.0, [0.8; 3], DIMS);

    assert!(voxels.iter().all(|v| v[0] < 20), "never leaks into GM");
    let wm_in_sphere = plain.iter().filter(|v| v[0] < 20).count();
    assert!(
        voxels.len() as f64 > 0.9 * wm_in_sphere as f64,
        "fills most of the WM part"
    );
    assert!(plain.len() > voxels.len());
}

#[test]
fn protected_labels_are_not_overwritten() {
    let mut r = Replica::new(1, empty());
    r.commit((0..10).map(|i| ([i, 0, 0], rim::WM_BORDER)).collect());
    let stroke = brush::sphere([5, 0, 0], 4.0, [0.8; 3], DIMS);
    let allowed = brush::without_protected(&r.labels, stroke, &[rim::WM_BORDER]);
    r.commit(allowed.into_iter().map(|v| (v, rim::GM)).collect());
    for i in 0..10 {
        assert_eq!(r.labels.get([i, 0, 0]), rim::WM_BORDER);
    }
    assert_eq!(r.labels.get([5, 1, 0]), rim::GM);
}

mod smart {
    use super::*;
    use crate::boundary::{BoundaryNudge, Direction};
    use crate::geodesic::GeodesicBrush;

    #[test]
    fn geodesic_fills_a_sphere_in_homogeneous_tissue() {
        let img = phantom();
        let b = GeodesicBrush {
            radius_mm: 4.0,
            ..Default::default()
        };
        let c = [8, 18, 17]; // deep in WM
        let got = b.voxels(&img, c);
        let sphere = brush::sphere(c, 4.0, [0.8; 3], DIMS);
        assert!(
            got.len() as f64 > 0.8 * sphere.len() as f64,
            "{} vs {}",
            got.len(),
            sphere.len()
        );
        assert!(got.len() <= sphere.len());
    }

    #[test]
    fn geodesic_stops_at_edges() {
        let img = phantom();
        let b = GeodesicBrush {
            radius_mm: 6.0,
            ..Default::default()
        };
        let got = b.voxels(&img, [17, 18, 17]);
        assert!(got.iter().all(|v| v[0] < 20));
        assert!(got.len() > 100);
    }

    #[test]
    fn geodesic_does_not_jump_a_thin_dark_sulcus() {
        // Same intensity on both sides of a single dark voxel plane.
        let mut img = phantom();
        for k in 0..34 {
            for j in 0..36 {
                img.set([10, j, k], 800.0);
                for i in 11..20 {
                    img.set([i, j, k], 3000.0);
                }
            }
        }
        let got = GeodesicBrush {
            radius_mm: 5.0,
            ..Default::default()
        }
        .voxels(&img, [8, 18, 17]);
        assert!(got.iter().all(|v| v[0] < 10), "crossed the sulcus");
    }

    fn wm_block() -> LabelVolume {
        let mut dense = Volume::filled(DIMS, Affine::from_spacing([0.8; 3]), rim::GM);
        for k in 0..34 {
            for j in 0..36 {
                for i in 0..20 {
                    dense.set([i, j, k], rim::WM_BORDER);
                }
            }
        }
        LabelVolume::from_dense(&dense)
    }

    fn nudge(direction: Direction, steps: u32) -> BoundaryNudge {
        BoundaryNudge {
            radius_mm: 3.0,
            label: rim::WM_BORDER,
            replace_with: rim::GM,
            direction,
            steps,
            protect: vec![rim::CSF_BORDER],
        }
    }

    #[test]
    fn grow_moves_boundary_out_inside_sphere_only() {
        let lv = wm_block();
        let w = nudge(Direction::Grow, 1).writes(&lv, [0.8; 3], [20, 18, 17]);
        assert!(!w.is_empty());
        assert!(w.iter().all(|&(v, l)| v[0] == 20 && l == rim::WM_BORDER));
        let sphere = brush::sphere([20, 18, 17], 3.0, [0.8; 3], DIMS);
        assert!(w.iter().all(|(v, _)| sphere.contains(v)));

        let mut r = Replica::new(1, lv);
        r.commit(w);
        assert_eq!(r.labels.get([20, 18, 17]), rim::WM_BORDER);
        assert_eq!(r.labels.get([21, 18, 17]), rim::GM);
        assert_eq!(r.labels.get([20, 2, 2]), rim::GM, "outside the brush");
    }

    #[test]
    fn shrink_two_steps_and_protection() {
        let lv = wm_block();
        let w = nudge(Direction::Shrink, 2).writes(&lv, [0.8; 3], [19, 18, 17]);
        let xs: std::collections::BTreeSet<u32> = w.iter().map(|(v, _)| v[0]).collect();
        assert_eq!(xs.into_iter().collect::<Vec<_>>(), vec![18, 19]);
        assert!(w.iter().all(|&(_, l)| l == rim::GM));

        let mut r = Replica::new(1, lv);
        r.commit(vec![([20, 18, 17], rim::CSF_BORDER)]);
        let w = nudge(Direction::Grow, 1).writes(&r.labels, [0.8; 3], [20, 18, 17]);
        assert!(
            !w.iter().any(|(v, _)| *v == [20, 18, 17]),
            "CSF is protected"
        );
    }
}

/// Concurrency, conflicts and authoritative versions, with a minimal
/// in-memory stand-in for the sync server (it numbers ops in arrival order).
mod conflicts {
    use super::*;
    use crate::{OpId, Resolution, StrokeOp};

    #[derive(Default)]
    struct Server {
        log: Vec<StrokeOp>,
    }

    impl Server {
        /// Store an op, return its authoritative sequence number.
        fn submit(&mut self, op: &StrokeOp) -> u64 {
            if let Some(i) = self.log.iter().position(|o| o.id == op.id) {
                return i as u64 + 1; // duplicates keep their first number
            }
            self.log.push(op.clone());
            self.log.len() as u64
        }

        /// Deliver everything `r` has not seen yet (own ops as acks).
        fn sync(&self, r: &mut Replica) {
            for (i, op) in self.log.iter().enumerate() {
                let seq = i as u64 + 1;
                if seq <= r.head() {
                    continue;
                }
                if op.id.author == r.author() {
                    r.ack(op.id, seq);
                } else {
                    r.receive_seq(op, seq);
                }
            }
        }
    }

    fn voxels(x0: u32, x1: u32) -> Vec<Voxel> {
        (x0..x1).map(|x| [x, 5, 5]).collect()
    }

    fn paint(r: &mut Replica, vs: &[Voxel], label: u16) -> StrokeOp {
        r.commit(vs.iter().map(|&v| (v, label)).collect())
    }

    #[test]
    fn offline_edits_of_the_same_voxels_conflict_and_converge() {
        let mut srv = Server::default();
        let (mut a, mut b) = (Replica::new(1, empty()), Replica::new(2, empty()));
        // Both offline, painting overlapping voxels differently.
        let oa = paint(&mut a, &voxels(0, 10), 3);
        let ob = paint(&mut b, &voxels(5, 15), 7);
        assert_eq!((oa.base, ob.base), (0, 0));
        // Both come online; the server numbers them in arrival order.
        srv.submit(&oa);
        srv.submit(&ob);
        srv.sync(&mut a);
        srv.sync(&mut b);
        assert_eq!(
            snapshot(&a.labels),
            snapshot(&b.labels),
            "replicas converge"
        );
        assert_eq!(
            (a.head(), b.head()),
            (2, 2),
            "both at the authoritative head"
        );

        // Equal lamport: higher author id wins, everyone agrees.
        assert_eq!(a.labels.get([7, 5, 5]), 7);
        let (ca, cb) = (a.conflicts(), b.conflicts());
        assert_eq!(ca.len(), 5, "only the overlap is in conflict");
        assert_eq!(ca, cb, "both sides see the same conflicts");
        assert!(ca.iter().all(|c| c.winner == ob.id
            && c.loser == oa.id
            && c.loser_label == 3
            && c.winner_label == 7));
    }

    #[test]
    fn deliberate_overwrites_are_not_conflicts() {
        let mut srv = Server::default();
        let (mut a, mut b) = (Replica::new(1, empty()), Replica::new(2, empty()));
        let oa = paint(&mut a, &voxels(0, 10), 3);
        srv.submit(&oa);
        srv.sync(&mut a);
        srv.sync(&mut b);
        // B has seen A's stroke, then fixes part of it.
        let ob = paint(&mut b, &voxels(5, 15), 7);
        assert_eq!(ob.base, 1);
        srv.submit(&ob);
        srv.sync(&mut a);
        srv.sync(&mut b);
        assert_eq!(a.labels.get([6, 5, 5]), 7);
        assert!(a.conflicts().is_empty());
        assert!(b.conflicts().is_empty());
    }

    #[test]
    fn a_late_ack_clears_a_false_positive() {
        let mut srv = Server::default();
        let (mut a, mut b) = (Replica::new(1, empty()), Replica::new(2, empty()));
        let oa = paint(&mut a, &voxels(0, 4), 3);
        srv.submit(&oa);
        srv.sync(&mut b); // B saw A's op...
        let ob = paint(&mut b, &voxels(0, 4), 7);
        srv.submit(&ob);
        // ...but A receives B's op before its own ack.
        a.receive_seq(&ob, 2);
        assert!(!a.conflicts().is_empty(), "unknown yet whether B saw A");
        a.ack(oa.id, 1);
        assert!(a.conflicts().is_empty(), "the ack shows B had seen A");
        assert_eq!(a.head(), 2);
    }

    #[test]
    fn head_only_advances_over_contiguous_sequences() {
        let mut r = Replica::new(1, empty());
        let op = |l| StrokeOp {
            id: OpId {
                lamport: l,
                author: 9,
            },
            base: 0,
            writes: vec![],
        };
        r.receive_seq(&op(2), 2);
        assert_eq!(r.head(), 0, "seq 1 still missing");
        r.receive_seq(&op(3), 3);
        assert_eq!(r.head(), 0);
        r.receive_seq(&op(1), 1);
        assert_eq!(r.head(), 3);
        // New ops record what was fully seen.
        assert_eq!(r.commit(vec![([0, 0, 0], 1)]).base, 3);
    }

    #[test]
    fn keep_mine_wins_everywhere_and_ends_the_conflict() {
        let mut srv = Server::default();
        let (mut a, mut b) = (Replica::new(1, empty()), Replica::new(2, empty()));
        let oa = paint(&mut a, &voxels(0, 10), 3);
        let ob = paint(&mut b, &voxels(5, 15), 7);
        srv.submit(&oa);
        srv.submit(&ob);
        srv.sync(&mut a);
        srv.sync(&mut b);

        // A lost the overlap and keeps its label.
        let fix = a
            .resolve(None, Resolution::KeepMine)
            .expect("relabels the overlap");
        assert_eq!(fix.writes.len(), 5);
        assert!(fix.base >= 2, "the fix has seen both sides");
        srv.submit(&fix);
        srv.sync(&mut a);
        srv.sync(&mut b);
        assert_eq!(snapshot(&a.labels), snapshot(&b.labels));
        assert_eq!(
            b.labels.get([7, 5, 5]),
            3,
            "A's label now wins for everyone"
        );
        assert!(a.conflicts().is_empty());
        assert!(
            b.conflicts().is_empty(),
            "the fix was not concurrent with B's stroke"
        );
        // The fix is an ordinary edit: A can undo it.
        assert!(a.undo().is_some());
        assert_eq!(a.labels.get([7, 5, 5]), 7);
    }

    #[test]
    fn accept_theirs_from_the_winning_side() {
        let mut srv = Server::default();
        let (mut a, mut b) = (Replica::new(1, empty()), Replica::new(2, empty()));
        let oa = paint(&mut a, &voxels(0, 10), 3);
        let ob = paint(&mut b, &voxels(5, 15), 7);
        srv.submit(&oa);
        srv.submit(&ob);
        srv.sync(&mut a);
        srv.sync(&mut b);
        assert!(a.conflicts().iter().all(|c| c.winner.author == 2));
        // B won the overlap but defers to A.
        let fix = b
            .resolve(Some(&[[6, 5, 5], [7, 5, 5]]), Resolution::AcceptTheirs)
            .unwrap();
        assert_eq!(fix.writes, vec![([6, 5, 5], 3), ([7, 5, 5], 3)]);
        assert_eq!(
            b.conflicts().len(),
            3,
            "only the chosen voxels were settled"
        );
        srv.submit(&fix);
        srv.sync(&mut a);
        assert_eq!(a.labels.get([6, 5, 5]), 3);
        assert_eq!(a.conflicts().len(), 3, "A still sees the unresolved ones");
    }

    #[test]
    fn undoing_a_conflicting_stroke_removes_its_conflicts() {
        let mut srv = Server::default();
        let (mut a, mut b) = (Replica::new(1, empty()), Replica::new(2, empty()));
        let oa = paint(&mut a, &voxels(0, 10), 3);
        let ob = paint(&mut b, &voxels(5, 15), 7);
        srv.submit(&oa);
        srv.submit(&ob);
        srv.sync(&mut a);
        srv.sync(&mut b);
        assert!(!b.conflicts().is_empty());
        let u = b.undo().unwrap();
        assert!(
            b.conflicts().is_empty(),
            "the winning stroke no longer owns the voxels"
        );
        srv.submit(&u);
        srv.sync(&mut a);
        assert!(a.conflicts().is_empty());
        assert_eq!(a.labels.get([7, 5, 5]), 3, "A's stroke shows again");
    }

    #[test]
    fn duplicate_delivery_is_harmless() {
        let mut srv = Server::default();
        let (mut a, mut b) = (Replica::new(1, empty()), Replica::new(2, empty()));
        let oa = paint(&mut a, &voxels(0, 10), 3);
        assert_eq!(srv.submit(&oa), 1);
        assert_eq!(srv.submit(&oa), 1, "resent op keeps its number");
        srv.sync(&mut b);
        b.receive_seq(&oa, 1);
        b.receive(&oa);
        assert_eq!(b.labels.get([3, 5, 5]), 3);
        assert_eq!(srv.log.len(), 1);
        let _ = &mut a;
    }
}

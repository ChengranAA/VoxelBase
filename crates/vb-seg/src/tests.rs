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

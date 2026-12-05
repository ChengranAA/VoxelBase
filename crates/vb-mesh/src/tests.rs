use std::collections::HashMap;

use vb_core::{Affine, Dims, Voxel};
use vb_seg::{LabelVolume, OpId, StrokeOp};

use super::*;
use vb_core::LabelSource;

fn volume(dims: [u32; 3], spacing: [f64; 3], f: impl Fn([f64; 3]) -> u16) -> LabelVolume {
    let mut l = LabelVolume::new(Dims(dims), Affine::from_spacing(spacing));
    let mut writes = Vec::new();
    for k in 0..dims[2] {
        for j in 0..dims[1] {
            for i in 0..dims[0] {
                let x = f([i as f64, j as f64, k as f64]);
                if x != 0 {
                    writes.push(([i, j, k], x));
                }
            }
        }
    }
    l.apply(&StrokeOp {
        id: OpId {
            lamport: 1,
            author: 9,
        },
        base: 0,
        writes,
    });
    l.take_dirty();
    l
}

fn ball(c: [f64; 3], r: f64) -> impl Fn([f64; 3]) -> u16 {
    move |p| u16::from((0..3).map(|a| (p[a] - c[a]).powi(2)).sum::<f64>() <= r * r)
}

fn mesher(l: &LabelVolume, set: LabelSet) -> SurfaceMesher {
    let mut m = SurfaceMesher::new(l.dims(), l.affine, set);
    m.rebuild(l);
    m
}

/// (V, E, F, every edge used by exactly two triangles in opposite directions).
fn topology(m: &Chunk) -> (i64, i64, i64, bool) {
    let mut directed: HashMap<(u32, u32), u32> = HashMap::new();
    for t in m.indices.as_chunks::<3>().0 {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            *directed.entry((a, b)).or_default() += 1;
        }
    }
    let manifold = directed
        .iter()
        .all(|(&(a, b), &n)| n == 1 && directed.get(&(b, a)) == Some(&1));
    let e = directed.len() as i64 / 2;
    (
        m.positions.len() as i64,
        e,
        (m.indices.len() / 3) as i64,
        manifold,
    )
}

fn euler(m: &Chunk) -> i64 {
    let (v, e, f, _) = topology(m);
    v - e + f
}

/// Triangles as sorted cell triples (rotation-normalised, orientation kept).
fn canonical(m: &Chunk) -> Vec<[[i32; 3]; 3]> {
    let mut out: Vec<[[i32; 3]; 3]> = m
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| {
            let c = [
                m.cells[t[0] as usize],
                m.cells[t[1] as usize],
                m.cells[t[2] as usize],
            ];
            let i = (0..3).min_by_key(|&i| c[i]).unwrap();
            [c[i], c[(i + 1) % 3], c[(i + 2) % 3]]
        })
        .collect();
    out.sort();
    out
}

#[test]
fn a_ball_gives_a_closed_oriented_sphere() {
    let c = [20.0, 21.0, 19.0];
    let l = volume([40, 42, 38], [1.0; 3], ball(c, 9.5));
    let m = mesher(&l, LabelSet::NonZero).welded();
    let (_, _, f, manifold) = topology(&m);
    assert!(manifold, "closed and consistently oriented");
    assert_eq!(euler(&m), 2, "genus 0");
    assert!(f > 1000);
    for (p, n) in m.positions.iter().zip(&m.normals) {
        let d = [0, 1, 2].map(|a| p[a] as f64 - c[a]);
        let r = d.iter().map(|x| x * x).sum::<f64>().sqrt();
        assert!((8.5..=10.5).contains(&r), "vertex at radius {r}");
        let out = (0..3).map(|a| d[a] * n[a] as f64).sum::<f64>() / r;
        assert!(out > 0.3, "normal points outwards ({out})");
        let len = n.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((len - 1.0).abs() < 1e-4);
    }
    // Faces wind counter-clockwise seen from outside.
    for t in m.indices.as_chunks::<3>().0 {
        let [a, b, cc] = [0, 1, 2].map(|i| m.positions[t[i] as usize].map(|v| v as f64));
        let n = render_cross(sub3(b, a), sub3(cc, a));
        let mid = [0, 1, 2].map(|k| (a[k] + b[k] + cc[k]) / 3.0 - c[k]);
        assert!(n.iter().zip(mid).map(|(x, y)| x * y).sum::<f64>() > 0.0);
    }
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn render_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[test]
fn a_torus_has_euler_characteristic_zero() {
    let (c, big, small) = ([24.0, 24.0, 12.0], 12.0, 4.5);
    let l = volume([48, 48, 24], [1.0; 3], move |p| {
        let q = ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)).sqrt() - big;
        u16::from(q * q + (p[2] - c[2]).powi(2) <= small * small)
    });
    let m = mesher(&l, LabelSet::NonZero).welded();
    assert!(topology(&m).3);
    assert_eq!(euler(&m), 0);
}

#[test]
fn separate_components_add_up_and_cross_brick_borders() {
    // Two balls, one straddling the corner where 8 bricks meet.
    let l = volume([70, 70, 70], [1.0; 3], |p| {
        ball([32.0, 32.0, 32.0], 6.0)(p) | ball([55.0, 12.0, 50.0], 5.0)(p)
    });
    let m = mesher(&l, LabelSet::NonZero);
    assert_eq!(m.chunks().count(), 8, "the first ball spans 8 bricks");
    let w = m.welded();
    assert!(topology(&w).3);
    assert_eq!(euler(&w), 4);
}

#[test]
fn shapes_touching_the_volume_edge_are_closed() {
    let l = volume([20, 20, 20], [1.0; 3], |p| {
        u16::from(p[0] < 5.0 && p[2] > 14.0)
    });
    let w = mesher(&l, LabelSet::NonZero).welded();
    assert!(topology(&w).3);
    assert_eq!(euler(&w), 2);
}

#[test]
fn label_sets_select_what_is_inside() {
    let l = volume([30, 30, 30], [1.0; 3], |p| {
        ball([15.0; 3], 10.0)(p) + ball([15.0; 3], 5.0)(p)
    });
    // NonZero: the outer ball. Only(2): the inner one. Only(1): a shell (two surfaces).
    let outer = mesher(&l, LabelSet::NonZero).welded();
    let inner = mesher(&l, LabelSet::Only(vec![2])).welded();
    let shell = mesher(&l, LabelSet::Only(vec![1])).welded();
    assert_eq!((euler(&outer), euler(&inner), euler(&shell)), (2, 2, 4));
    assert!(outer.positions.len() > inner.positions.len());
    assert_eq!(
        shell.positions.len(),
        outer.positions.len() + inner.positions.len()
    );
    // Vertex labels: inner sphere vertices take the inner label.
    assert!(inner.labels.iter().all(|&l| l == 2));
    assert!(shell.labels.iter().all(|&l| l == 1));
}

#[test]
fn empty_volumes_have_no_surface() {
    let l = volume([40, 40, 40], [1.0; 3], |_| 0);
    let m = mesher(&l, LabelSet::NonZero);
    assert_eq!(m.triangle_count(), 0);
    assert_eq!(m.chunks().count(), 0);
}

#[test]
fn anisotropic_voxels_scale_positions_and_keep_unit_normals() {
    let sp = [0.5, 0.8, 1.2];
    let l = volume([40, 30, 20], sp, ball([20.0, 15.0, 10.0], 6.0));
    let w = mesher(&l, LabelSet::NonZero).welded();
    let (mn, mx) = w
        .positions
        .iter()
        .fold(([f32::MAX; 3], [f32::MIN; 3]), |(mn, mx), p| {
            (
                [0, 1, 2].map(|a| mn[a].min(p[a])),
                [0, 1, 2].map(|a| mx[a].max(p[a])),
            )
        });
    for a in 0..3 {
        let extent = (mx[a] - mn[a]) as f64 / sp[a];
        assert!((10.0..=13.0).contains(&extent), "axis {a}: {extent} voxels");
    }
    assert!(
        w.normals
            .iter()
            .all(|n| (n.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 1e-4)
    );
}

#[test]
fn incremental_updates_equal_a_full_rebuild() {
    let mut l = volume(
        [70, 66, 40],
        [0.8, 0.8, 0.8],
        ball([30.0, 30.0, 20.0], 14.0),
    );
    let mut m = mesher(&l, LabelSet::NonZero);
    let mut seed = 0x1234_5678u64;
    let mut rnd = |n: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as u32
    };
    for step in 0..12u64 {
        // A random small block of a random label (including 0 = erase).
        let c = [rnd(70), rnd(66), rnd(40)];
        let label = rnd(3) as u16;
        let mut writes: Vec<(Voxel, u16)> = Vec::new();
        for dz in 0..4 {
            for dy in 0..5 {
                for dx in 0..6 {
                    let v = [c[0] + dx, c[1] + dy, c[2] + dz];
                    if v[0] < 70 && v[1] < 66 && v[2] < 40 {
                        writes.push((v, label));
                    }
                }
            }
        }
        l.apply(&StrokeOp {
            id: OpId {
                lamport: 2 + step,
                author: 1,
            },
            base: 0,
            writes,
        });
        let dirty = l.take_dirty();
        let redone = m.update(&l, dirty);
        assert!(
            redone <= 27 * 8,
            "only the neighbourhood is re-meshed ({redone})"
        );
        assert_eq!(
            canonical(&m.welded()),
            canonical(&mesher(&l, LabelSet::NonZero).welded()),
            "step {step}"
        );
    }
}

#[test]
fn updating_bumps_the_generation() {
    let l = volume([20, 20, 20], [1.0; 3], ball([10.0; 3], 4.0));
    let mut m = mesher(&l, LabelSet::NonZero);
    let g = m.generation();
    m.update(&l, [vb_core::BrickCoord([0, 0, 0])]);
    assert!(m.generation() > g);
    assert_eq!(m.update(&l, []), 0);
}

// --- Rendering ---------------------------------------------------------------

fn sphere_view() -> (SurfaceMesher, Camera) {
    let l = volume([40, 40, 40], [1.0; 3], ball([20.0; 3], 10.0));
    let m = mesher(&l, LabelSet::NonZero);
    let cam = Camera {
        target: [20.0; 3],
        yaw: 0.3,
        pitch: 0.4,
        radius: 20.0,
    };
    (m, cam)
}

#[test]
fn a_sphere_renders_as_a_shaded_disc() {
    let (m, cam) = sphere_view();
    let f = render(m.chunks(), &cam, 200, 160, [1, 2, 3], |_, _, _| {
        [200, 100, 50]
    });
    assert_eq!((f.width, f.height, f.rgba.len()), (200, 160, 200 * 160 * 4));
    // Projected radius ≈ 10 mm × (160 / 40) px/mm = 40 px.
    let expected = std::f64::consts::PI * 40.0f64.powi(2);
    let got = f.covered() as f64;
    assert!((got / expected - 1.0).abs() < 0.08, "{got} vs {expected}");
    let px = |x: u32, y: u32| &f.rgba[(4 * (y * 200 + x)) as usize..][..3];
    assert_eq!(px(2, 2), [1, 2, 3], "background");
    // The centre faces the light: bright; the rim is darker.
    let centre = px(100, 80)[0];
    let rim = px(100 + 38, 80)[0];
    assert!(centre > 190 && rim < centre, "{centre} {rim}");
}

#[test]
fn picking_returns_the_front_surface_point() {
    let (m, cam) = sphere_view();
    let f = render(m.chunks(), &cam, 200, 160, [0; 3], |_, _, _| [255; 3]);
    let p = f.pick(100, 80).expect("hit");
    let (_, _, fwd) = cam.basis();
    let d = [0, 1, 2].map(|a| p[a] - 20.0);
    let r = d.iter().map(|x| x * x).sum::<f64>().sqrt();
    assert!((9.0..=10.8).contains(&r), "on the sphere ({r})");
    assert!(
        (0..3).map(|a| d[a] * fwd[a]).sum::<f64>() < -8.0,
        "on the near side"
    );
    assert_eq!(f.pick(1, 1), None);
    assert_eq!(f.pick(500, 1), None);
    // Projecting the pick lands back on the pixel.
    let (x, y, _) = cam.project(p, 200, 160);
    assert!((x - 100.5).abs() < 1.0 && (y - 80.5).abs() < 1.0, "{x} {y}");
}

#[test]
fn nearer_surfaces_hide_farther_ones() {
    // Two balls on the view axis; from either side the near one is picked.
    let l = volume([60, 30, 30], [1.0; 3], |p| {
        ball([15.0, 15.0, 15.0], 6.0)(p) + 2 * ball([45.0, 15.0, 15.0], 6.0)(p)
    });
    let m = mesher(&l, LabelSet::NonZero);
    for (yaw, near_label) in [(0.0, 2u16), (std::f64::consts::PI, 1u16)] {
        let cam = Camera {
            target: [30.0, 15.0, 15.0],
            yaw,
            pitch: 0.0,
            radius: 32.0,
        };
        let colours = |_: usize, c: &Chunk, i: usize| {
            if c.labels[i] == 1 {
                [255, 0, 0]
            } else {
                [0, 0, 255]
            }
        };
        let f = render(m.chunks(), &cam, 100, 100, [0; 3], colours);
        let i = 4 * (50 * 100 + 50);
        let px = &f.rgba[i..i + 3];
        if near_label == 1 {
            assert!(px[0] > 0 && px[2] == 0, "{px:?}");
        } else {
            assert!(px[2] > 0 && px[0] == 0, "{px:?}");
        }
    }
}

#[test]
fn orbiting_keeps_a_sphere_the_same_size() {
    let (m, mut cam) = sphere_view();
    let base = render(m.chunks(), &cam, 120, 120, [0; 3], |_, _, _| [255; 3]).covered() as f64;
    for _ in 0..5 {
        cam.orbit(37.0, -23.0);
        let n = render(m.chunks(), &cam, 120, 120, [0; 3], |_, _, _| [255; 3]).covered() as f64;
        assert!((n / base - 1.0).abs() < 0.05);
    }
    // The turn goes on over the top: pitch wraps, the basis stays whole.
    for _ in 0..40 {
        cam.orbit(0.0, 13.0);
        assert!(cam.pitch.abs() <= std::f64::consts::PI);
        let (r, u, f) = cam.basis();
        for v in [r, u, f] {
            assert!(((0..3).map(|a| v[a] * v[a]).sum::<f64>() - 1.0).abs() < 1e-9);
        }
    }
}

#[test]
fn turning_over_the_top_is_continuous() {
    let (_, mut cam) = sphere_view();
    cam.pitch = 1.5;
    let mut eye = cam.eye();
    for _ in 0..30 {
        cam.orbit(0.0, 2.0);
        let e = cam.eye();
        let step: f64 = (0..3).map(|a| (e[a] - eye[a]).powi(2)).sum::<f64>().sqrt();
        assert!(step < 0.03, "a 2 px drag moved the eye by {step}");
        eye = e;
    }
    assert!(cam.pitch.cos() < 0.0, "past the pole: {}", cam.pitch);
}

#[test]
fn orbiting_about_a_point_keeps_it_in_place_on_screen() {
    let (_, mut cam) = sphere_view();
    let pivot = [26.0, 17.0, 22.0];
    let before = cam.project(pivot, 300, 200);
    for (dx, dy) in [(40.0, 0.0), (-13.0, 31.0), (0.0, 200.0)] {
        cam.orbit_about(pivot, dx, dy);
        let after = cam.project(pivot, 300, 200);
        assert!((after.0 - before.0).abs() < 1e-6 && (after.1 - before.1).abs() < 1e-6);
    }
}

#[test]
fn panning_moves_the_point_under_the_pointer_with_it() {
    let (_, mut cam) = sphere_view();
    let p = [23.0, 18.0, 21.0];
    let (x, y, _) = cam.project(p, 300, 200);
    cam.pan(25.0, -10.0, 300, 200);
    let (x2, y2, _) = cam.project(p, 300, 200);
    assert!((x2 - x - 25.0).abs() < 1e-6 && (y2 - y + 10.0).abs() < 1e-6);
}

#[test]
fn lerp_ends_where_it_should_and_turns_the_short_way() {
    let (_, a) = sphere_view();
    let b = Camera {
        target: [0.0, 5.0, 9.0],
        yaw: a.yaw + 6.0,
        pitch: -0.2,
        radius: 40.0,
    };
    assert_eq!(a.lerp(&b, 0.0).target, a.target);
    let end = a.lerp(&b, 1.0);
    assert!((end.radius - 40.0).abs() < 1e-9);
    let e = |c: &Camera| c.eye();
    let d: f64 = (0..3).map(|k| (e(&end)[k] - e(&b)[k]).abs()).sum();
    assert!(d < 1e-9);
    // 6 rad forward is 0.28 rad back: half-way is barely turned.
    assert!((a.lerp(&b, 0.5).yaw - a.yaw).abs() < 0.2);
}

#[test]
fn a_see_through_surface_shows_what_is_inside() {
    // A small ball (label 2) inside a hollow one (label 1).
    let l = volume([40, 40, 40], [1.0; 3], |p| {
        if ball([20.0; 3], 5.0)(p) != 0 {
            2
        } else if ball([20.0; 3], 13.0)(p) != 0 && ball([20.0; 3], 10.0)(p) == 0 {
            1
        } else {
            0
        }
    });
    let m = mesher(&l, LabelSet::NonZero);
    let cam = Camera {
        target: [20.0; 3],
        yaw: 0.3,
        pitch: 0.2,
        radius: 20.0,
    };
    let colours = |_: usize, c: &Chunk, i: usize| {
        if c.labels[i] == 2 { [0, 0, 255] } else { [255, 0, 0] }
    };
    let centre = |f: &Frame| f.rgba[4 * (50 * 100 + 50)..][..3].to_vec();
    let solid = render(m.chunks(), &cam, 100, 100, [0; 3], colours);
    assert_eq!(centre(&solid)[2], 0, "solid: only the outer surface");
    let glass = |_: usize, l: u16| if l == 1 { 0.3 } else { 1.0 };
    let look = Look {
        light: Some([0.0, 0.0, 1.0]),
        opacity: Some(&glass),
        ..Look::PLAIN
    };
    let f = render_with(m.chunks(), &cam, 100, 100, [0; 3], colours, None, look);
    let c = centre(&f);
    assert!(c[2] > 60 && c[0] > 0, "the inner ball through the outer: {c:?}");
    // The pick goes through the glass to the solid ball.
    let p = f.pick(50, 50).unwrap();
    let r: f64 = (0..3).map(|a| (p[a] - 20.0).powi(2)).sum::<f64>().sqrt();
    assert!(r < 7.0, "picked the inner ball ({r})");
    // Gone: as if hidden.
    let gone = |_: usize, l: u16| if l == 1 { 0.0 } else { 1.0 };
    let look = Look {
        light: None,
        opacity: Some(&gone),
        ..Look::PLAIN
    };
    let f = render_with(m.chunks(), &cam, 100, 100, [0; 3], colours, None, look);
    assert_eq!(centre(&f)[0], 0);
}

#[test]
fn a_light_from_one_side_shades_the_other_darker() {
    let (m, cam) = sphere_view();
    let (r, _, f) = cam.basis();
    // From the right, a little in front.
    let l = [0, 1, 2].map(|k| r[k] * 0.9 - f[k] * 0.44);
    let look = Look {
        light: Some(l),
        ..Look::PLAIN
    };
    let fr = render_with(m.chunks(), &cam, 200, 160, [0; 3], |_, _, _| [200; 3], None, look);
    let px = |x: u32| fr.rgba[(4 * (80 * 200 + x)) as usize];
    assert!(px(130) > px(70) + 40, "right {} left {}", px(130), px(70));
}

#[test]
fn a_soft_light_lifts_the_shadow_side_and_gloss_adds_a_highlight() {
    let (m, cam) = sphere_view();
    let (r, _, f) = cam.basis();
    let l = [0, 1, 2].map(|k| r[k] * 0.9 - f[k] * 0.44);
    let shot = |soft: f32, gloss: f32| {
        let look = Look {
            light: Some(l),
            soft,
            gloss,
            ..Look::PLAIN
        };
        render_with(m.chunks(), &cam, 200, 160, [0; 3], |_, _, _| [160; 3], None, look)
    };
    let px = |fr: &Frame, x: u32| fr.rgba[(4 * (80 * 200 + x)) as usize];
    let (hard, soft) = (shot(0.0, 0.0), shot(1.0, 0.0));
    assert!(px(&soft, 70) > px(&hard, 70) + 20, "shadow side: hard {} soft {}", px(&hard, 70), px(&soft, 70));
    let brightest = |fr: &Frame| fr.rgba.chunks(4).map(|p| p[0]).max().unwrap_or(0);
    assert!(brightest(&shot(0.35, 1.0)) > brightest(&shot(0.35, 0.0)) + 20);
}

#[test]
fn smoothing_brings_a_ball_closer_to_a_sphere() {
    let c = [20.0, 21.0, 19.0];
    let l = volume([40, 42, 38], [1.0; 3], ball(c, 9.5));
    let spread = |k: u32| {
        let mut m = SurfaceMesher::new(l.dims(), l.affine, LabelSet::NonZero);
        m.smoothing = k;
        m.rebuild(&l);
        let w = m.welded();
        let r: Vec<f64> = w
            .positions
            .iter()
            .map(|p| {
                (0..3)
                    .map(|a| (p[a] as f64 - c[a]).powi(2))
                    .sum::<f64>()
                    .sqrt()
            })
            .collect();
        let mean = r.iter().sum::<f64>() / r.len() as f64;
        let sd = (r.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / r.len() as f64).sqrt();
        (sd, euler(&w), topology(&w).3)
    };
    let (rough, e0, ok0) = spread(0);
    let (smooth, e2, ok2) = spread(2);
    assert!(smooth < rough * 0.8, "{smooth} vs {rough}");
    assert_eq!(
        (e0, e2, ok0, ok2),
        (2, 2, true, true),
        "smoothing keeps the topology"
    );
}

#[test]
fn half_resolution_keeps_shape_and_topology_with_fewer_triangles() {
    let c = [30.0, 31.0, 29.0];
    let l = volume([60, 62, 58], [0.7; 3], ball(c, 14.0));
    let full = mesher(&l, LabelSet::NonZero);
    let mut half = SurfaceMesher::new(l.dims(), l.affine, LabelSet::NonZero);
    half.set_level(1);
    half.rebuild(&l);
    let w = half.welded();
    assert!(topology(&w).3);
    assert_eq!(euler(&w), 2);
    let ratio = full.triangle_count() as f64 / half.triangle_count() as f64;
    assert!((3.0..5.0).contains(&ratio), "{ratio}");
    for p in &w.positions {
        let r = (0..3)
            .map(|a| (p[a] as f64 / 0.7 - c[a]).powi(2))
            .sum::<f64>()
            .sqrt();
        assert!((12.0..=16.0).contains(&r), "radius {r} voxels");
    }
}

#[test]
fn a_two_voxel_shell_survives_half_resolution() {
    // Thin cortex: pooling keeps any in-set child, so the shell stays closed.
    let c = [24.0; 3];
    let l = volume([48, 48, 48], [1.0; 3], move |p| {
        let r = (0..3).map(|a| (p[a] - c[a]).powi(2)).sum::<f64>().sqrt();
        u16::from((15.0..17.0).contains(&r)) * 3
    });
    let mut half = SurfaceMesher::new(l.dims(), l.affine, LabelSet::Only(vec![3]));
    half.set_level(1);
    half.rebuild(&l);
    let w = half.welded();
    assert!(topology(&w).3);
    assert_eq!(euler(&w), 4, "inner and outer surface");
    assert!(w.labels.iter().all(|&x| x == 3));
}

#[test]
fn half_resolution_updates_incrementally_too() {
    let mut l = volume([90, 70, 50], [0.7; 3], ball([45.0, 35.0, 25.0], 18.0));
    let mut m = SurfaceMesher::new(l.dims(), l.affine, LabelSet::NonZero);
    m.set_level(1);
    m.rebuild(&l);
    for (step, (c, label)) in [
        ([10u32, 30, 20], 2u16),
        ([40, 35, 25], 0),
        ([70, 60, 45], 1),
    ]
    .into_iter()
    .enumerate()
    {
        let writes: Vec<(Voxel, u16)> = (0..6)
            .flat_map(|d| (0..5).map(move |e| ([c[0] + d, c[1] + e, c[2] + d % 3], label)))
            .collect();
        l.apply(&StrokeOp {
            id: OpId {
                lamport: 10 + step as u64,
                author: 1,
            },
            base: 0,
            writes,
        });
        let dirty = l.take_dirty();
        m.update(&l, dirty);
        let mut fresh = SurfaceMesher::new(l.dims(), l.affine, LabelSet::NonZero);
        fresh.set_level(1);
        fresh.rebuild(&l);
        assert_eq!(
            canonical(&m.welded()),
            canonical(&fresh.welded()),
            "step {step}"
        );
    }
}

#[test]
fn a_snapshot_meshes_like_its_source() {
    let l = volume([70, 40, 40], [1.0; 3], |p| {
        ball([20.0; 3], 8.0)(p) + 2 * ball([50.0, 20.0, 20.0], 6.0)(p)
    });
    let snap = LabelSnapshot::of(&l);
    assert_eq!(snap.dims(), l.dims());
    for v in [[20, 20, 20], [50, 20, 20], [0, 0, 0], [69, 39, 39]] {
        assert_eq!(snap.label(v), l.get(v));
    }
    let a = mesher(&l, LabelSet::NonZero).welded();
    let mut m = SurfaceMesher::new(l.dims(), l.affine, LabelSet::NonZero);
    m.rebuild(&snap);
    assert_eq!(canonical(&a), canonical(&m.welded()));
    // empty_like keeps the configuration but no surface.
    let e = m.empty_like();
    assert_eq!((e.triangle_count(), e.level(), e.smoothing), (0, 0, 2));
}

// --- Curvature ---------------------------------------------------------------

fn mean_curvature_near(m: &Chunk, c: [f64; 3], r_mm: f64, tol: f64) -> f64 {
    let ks: Vec<f64> = m
        .positions
        .iter()
        .zip(&m.curvature)
        .filter(|(p, _)| {
            ((0..3)
                .map(|a| (p[a] as f64 - c[a]).powi(2))
                .sum::<f64>()
                .sqrt()
                - r_mm)
                .abs()
                < tol
        })
        .map(|(_, &k)| k as f64)
        .collect();
    assert!(ks.len() > 50);
    ks.iter().sum::<f64>() / ks.len() as f64
}

#[test]
fn curvature_of_a_ball_is_one_over_its_radius() {
    for (r_vox, sp) in [(8.0, 1.0), (14.0, 0.7)] {
        let c = [24.0, 24.0, 24.0];
        let l = volume([48, 48, 48], [sp; 3], ball(c, r_vox));
        let w = mesher(&l, LabelSet::NonZero).welded();
        let r_mm = r_vox * sp;
        let k = mean_curvature_near(&w, c.map(|x| x * sp), r_mm, 1.5 * sp);
        // Estimator reads ~20 % high on voxel spheres (see mesh_chunk).
        let kr = k * r_mm;
        assert!((0.9..1.5).contains(&kr), "R = {r_mm} mm: k·R = {kr}");
    }
    // Scale: a sphere twice as big is half as curved.
    let k_of = |r: f64| {
        let l = volume([48, 48, 48], [1.0; 3], ball([24.0; 3], r));
        let w = mesher(&l, LabelSet::NonZero).welded();
        w.curvature.iter().map(|&k| k as f64).sum::<f64>() / w.curvature.len() as f64
    };
    let ratio = k_of(8.0) / k_of(16.0);
    assert!((1.8..2.3).contains(&ratio), "{ratio}");
}

#[test]
fn a_cavity_curves_the_other_way() {
    // Everything inside the box except a spherical hole: the hole's wall is concave.
    let c = [24.0; 3];
    let l = volume([48, 48, 48], [1.0; 3], move |p| 1 - ball(c, 9.0)(p));
    let w = mesher(&l, LabelSet::NonZero).welded();
    let k = mean_curvature_near(&w, c, 9.0, 1.5);
    assert!((-1.5..-0.9).contains(&(k * 9.0)), "{k}");
}

// --- Topology ----------------------------------------------------------------

#[test]
fn a_ball_is_one_genus_zero_component_without_issues() {
    let l = volume([40, 40, 40], [1.0; 3], ball([20.0; 3], 10.0));
    let t = mesher(&l, LabelSet::NonZero).topology();
    assert_eq!(t.components.len(), 1);
    let c = &t.components[0];
    assert_eq!((c.euler, c.closed, c.genus), (2, true, Some(0)));
    assert!(
        (c.area_mm2 / (4.0 * std::f64::consts::PI * 100.0) - 1.0).abs() < 0.15,
        "{}",
        c.area_mm2
    );
    assert_eq!(t.bad_edges, 0);
    assert!(t.issues.is_empty());
}

fn torus(c: [f64; 3], big: f64, small: f64) -> impl Fn([f64; 3]) -> u16 {
    move |p| {
        let q = ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)).sqrt() - big;
        u16::from(q * q + (p[2] - c[2]).powi(2) <= small * small)
    }
}

#[test]
fn a_handle_is_reported_and_disappears_when_filled() {
    let c = [24.0, 24.0, 12.0];
    let mut l = volume([48, 48, 24], [1.0; 3], torus(c, 10.0, 4.0));
    let mut m = mesher(&l, LabelSet::NonZero);
    let t = m.topology();
    assert_eq!(t.components.len(), 1);
    assert_eq!(t.components[0].genus, Some(1));
    let handle = t
        .issues
        .iter()
        .find(|i| matches!(i.kind, IssueKind::Handle { genus: 1 }))
        .expect("handle");
    // The anchor lies on the surface.
    let a = handle.at;
    let q = ((a[0] - c[0]).powi(2) + (a[1] - c[1]).powi(2)).sqrt() - 10.0;
    assert!((q * q + (a[2] - c[2]).powi(2)).sqrt() < 5.5);
    // Fill the hole: genus 0, incrementally.
    let mut writes = Vec::new();
    for z in 9..16u32 {
        for y in 14..35u32 {
            for x in 14..35u32 {
                if ((x as f64 - c[0]).powi(2) + (y as f64 - c[1]).powi(2)).sqrt() < 10.0 {
                    writes.push(([x, y, z], 1u16));
                }
            }
        }
    }
    l.apply(&StrokeOp {
        id: OpId {
            lamport: 5,
            author: 1,
        },
        base: 0,
        writes,
    });
    let dirty = l.take_dirty();
    m.update(&l, dirty);
    let t = m.topology();
    assert_eq!(t.components[0].genus, Some(0));
    assert!(t.issues.is_empty(), "{:?}", t.issues);
}

#[test]
fn small_islands_are_reported_where_they_are() {
    let l = volume([60, 40, 40], [1.0; 3], |p| {
        ball([20.0; 3], 12.0)(p) | ball([50.0, 20.0, 20.0], 1.5)(p)
    });
    let t = mesher(&l, LabelSet::NonZero).topology();
    assert_eq!(t.components.len(), 2);
    assert!(t.components[0].area_mm2 > t.components[1].area_mm2);
    let islands: Vec<_> = t
        .issues
        .iter()
        .filter(|i| matches!(i.kind, IssueKind::Island { .. }))
        .collect();
    assert_eq!(islands.len(), 1);
    let at = islands[0].at;
    assert!(
        (at[0] - 50.0).abs() < 3.0 && (at[1] - 20.0).abs() < 3.0,
        "{at:?}"
    );
}

#[test]
fn voxels_touching_along_an_edge_are_flagged() {
    // Two blocks sharing only one voxel edge.
    let l = volume([20, 20, 20], [1.0; 3], |p| {
        let a = (4.0..10.0).contains(&p[0])
            && (4.0..10.0).contains(&p[1])
            && (4.0..14.0).contains(&p[2]);
        let b = (10.0..16.0).contains(&p[0])
            && (10.0..16.0).contains(&p[1])
            && (4.0..14.0).contains(&p[2]);
        u16::from(a || b)
    });
    let mut m = SurfaceMesher::new(l.dims(), l.affine, LabelSet::NonZero);
    m.smoothing = 0;
    m.rebuild(&l);
    let t = m.topology();
    let nm: usize = t
        .issues
        .iter()
        .filter_map(|i| match i.kind {
            IssueKind::NonManifold { count } => Some(count),
            _ => None,
        })
        .sum();
    assert!(t.bad_edges > 0 && nm == t.bad_edges, "{t:?}");
    // Reported near the shared edge (x = y = 10).
    let at = t
        .issues
        .iter()
        .find(|i| matches!(i.kind, IssueKind::NonManifold { .. }))
        .unwrap()
        .at;
    assert!(
        (at[0] - 9.5).abs() < 2.0 && (at[1] - 9.5).abs() < 2.0,
        "{at:?}"
    );
}

#[test]
fn an_empty_surface_has_no_topology() {
    let l = volume([10, 10, 10], [1.0; 3], |_| 0);
    assert_eq!(
        mesher(&l, LabelSet::NonZero).topology(),
        Topology::default()
    );
}

#[test]
fn zoom_keeps_the_point_under_the_pointer() {
    let mut c = Camera {
        target: [10.0, -4.0, 3.0],
        yaw: 0.7,
        pitch: 0.3,
        radius: 50.0,
    };
    let (w, h) = (400, 300);
    let p = [22.0, 1.0, -6.0];
    let (x, y, _) = c.project(p, w, h);
    c.zoom_at(x, y, w, h, 0.5);
    let (x2, y2, _) = c.project(p, w, h);
    assert!(
        (x - x2).abs() < 1e-9 && (y - y2).abs() < 1e-9,
        "{x},{y} → {x2},{y2}"
    );
    assert_eq!(c.radius, 25.0);
}

/// The graphics card's frame against the CPU's (board GPU3D 05: a couple of
/// grey levels apart, the same depth and label). Skipped without a card.
#[cfg(feature = "gpu")]
#[test]
fn the_graphics_card_draws_what_the_cpu_draws() {
    let Some(gpu) = crate::gpu::shared() else {
        eprintln!("no graphics card: skipped");
        return;
    };
    let mut gpu = gpu.lock().unwrap();
    let l = volume([40, 40, 40], [1.0; 3], |p| {
        if ball([20.0; 3], 5.0)(p) != 0 {
            2
        } else if ball([20.0; 3], 13.0)(p) != 0 && ball([20.0; 3], 10.0)(p) == 0 {
            1
        } else {
            0
        }
    });
    let m = mesher(&l, LabelSet::NonZero);
    let chunks: Vec<&Chunk> = m.chunks().collect();
    let cam = Camera {
        target: [20.0; 3],
        yaw: 0.7,
        pitch: 0.35,
        radius: 18.0,
    };
    let colours = |_: usize, c: &Chunk, i: usize| {
        if c.labels[i] == 2 { [40, 90, 230] } else { [230, 80, 60] }
    };
    let (r, _, f) = cam.basis();
    let light = [0, 1, 2].map(|k| r[k] * 0.6 - f[k] * 0.8);
    let glass = |_: usize, l: u16| if l == 1 { 0.35 } else { 1.0 };
    let cuts = [
        None,
        Some(Cutaway::Plane {
            at: [20.0; 3],
            normal: [0.3, -0.5, 0.81],
        }),
        Some(Cutaway::Corner {
            at: [21.0, 19.0, 20.5],
            away: [1.0, -1.0, 1.0],
        }),
    ];
    let looks = [
        Look::PLAIN,
        Look {
            light: Some(light),
            soft: 0.8,
            gloss: 0.7,
            ..Look::PLAIN
        },
        Look {
            light: Some(light),
            opacity: Some(&glass),
            ..Look::PLAIN
        },
    ];
    let (w, h) = (160u32, 120u32);
    for (ci, cut) in cuts.iter().enumerate() {
        for (li, look) in looks.iter().enumerate() {
            let removed = cut.map(|c| move |p: [f32; 3]| c.removed(p.map(f64::from)));
            let clip = removed.as_ref().map(|f| f as &(dyn Fn([f32; 3]) -> bool + Sync));
            let cpu = render_with(chunks.iter().copied(), &cam, w, h, [10; 3], colours, clip, *look);
            let t = std::time::Instant::now();
            let g = gpu
                .render(&chunks, &cam, w, h, [10; 3], &colours, cut.as_ref(), *look)
                .unwrap();
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            let n = (w * h) as usize;
            // Pixels on a triangle's edge may fall to the other triangle:
            // count the ones off by more than a couple of levels.
            let off = (0..n)
                .filter(|&i| (0..3).any(|k| (cpu.rgba[4 * i + k] as i32 - g.rgba[4 * i + k] as i32).abs() > 2))
                .count();
            let covered = |f: &Frame| f.depth.iter().filter(|d| d.is_finite()).count();
            let lab_off = (0..n).filter(|&i| cpu.label[i] != g.label[i]).count();
            let z_off = (0..n)
                .filter(|&i| {
                    let (a, b) = (cpu.depth[i], g.depth[i]);
                    a.is_finite() != b.is_finite() || (a.is_finite() && (a - b).abs() > 0.05)
                })
                .count();
            let world_off = (0..n)
                .filter(|&i| cpu.depth[i].is_finite() && g.depth[i].is_finite())
                .filter(|&i| (0..3).any(|k| (cpu.world[i][k] - g.world[i][k]).abs() > 0.05))
                .count();
            eprintln!(
                "cut {ci} look {li}: {ms:.1} ms, covered cpu {} gpu {}, colour off {off}, depth off {z_off}, label off {lab_off}, world off {world_off}",
                covered(&cpu),
                covered(&g)
            );
            let edge = n / 100;
            assert!(off <= edge, "cut {ci} look {li}: {off} pixels differ");
            assert!(z_off <= edge && lab_off <= edge && world_off <= edge);
        }
    }
}

/// A ribbon over a ball's surface: white the surface pulled 2 mm in, pial
/// the surface; values past the threshold everywhere in the left half.
#[cfg(test)]
fn ribbon_ball() -> (SurfaceMesher, crate::ribbon::Ribbon) {
    use crate::ribbon::{Combine, Grid, LUT_N, Ribbon, RibbonMesh, Test};
    let l = volume([40, 40, 40], [1.0; 3], ball([20.0; 3], 12.0));
    let m = mesher(&l, LabelSet::NonZero);
    let meshes = m
        .chunks()
        .map(|c| {
            let white: Vec<[f32; 3]> = c
                .positions
                .iter()
                .map(|p| {
                    let d = [p[0] - 20.0, p[1] - 20.0, p[2] - 20.0];
                    let r = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
                    std::array::from_fn(|k| 20.0 + d[k] * (r - 2.0) / r)
                })
                .collect();
            Some(std::sync::Arc::new(RibbonMesh::new(&white, &c.positions, &c.indices)))
        })
        .collect();
    let mut v = vb_core::Volume::filled(Dims([40, 40, 40]), Affine::IDENTITY, 0.0f32);
    for z in 0..40 {
        for y in 0..40 {
            for x in 0..18 {
                v.set([x, y, z], 5.0);
            }
        }
    }
    let lut = (0..LUT_N).map(|i| [(i / 4) as u8, 200, 255 - (i / 4) as u8]).collect();
    let r = Ribbon {
        key: 7,
        meshes,
        value: Grid::new(std::sync::Arc::new(v), true).unwrap(),
        own: Test {
            threshold: 3.0,
            positive: true,
            negative: true,
        },
        hang: None,
        kept: None,
        layers: (0, 4),
        combine: Combine::Mean,
        lut,
        lut_max: 6.0,
        cpu: Default::default(),
    };
    (m, r)
}

/// Board SurfStats 03 A on the CPU: the left half takes the ribbon's
/// colour, the right half keeps its own.
#[test]
fn the_ribbon_colours_where_the_volume_passes() {
    let (m, r) = ribbon_ball();
    let chunks: Vec<&Chunk> = m.chunks().collect();
    let want = r.lookup(5.0);
    let (mut left, mut right) = (0, 0);
    for (k, c) in chunks.iter().enumerate() {
        for (i, p) in c.positions.iter().enumerate() {
            let got = r.vertex_colour(k, i);
            if p[0] < 16.0 {
                assert_eq!(got, Some(want), "left at {p:?}");
                left += 1;
            } else if p[0] > 19.5 {
                assert_eq!(got, None, "right at {p:?}");
                right += 1;
            }
        }
    }
    assert!(left > 50 && right > 50);
}

/// The card reads the ribbon per pixel as the CPU does per vertex: where
/// the value is the same all along, the same picture (board GPU3D 05).
#[cfg(feature = "gpu")]
#[test]
fn the_graphics_card_reads_the_ribbon() {
    let Some(gpu) = crate::gpu::shared() else {
        eprintln!("no graphics card: skipped");
        return;
    };
    let mut gpu = gpu.lock().unwrap();
    let (m, r) = ribbon_ball();
    let chunks: Vec<&Chunk> = m.chunks().collect();
    let cam = Camera {
        target: [20.0; 3],
        // Facing the half (x < 18) that holds the value.
        yaw: std::f64::consts::PI + 0.2,
        pitch: 0.1,
        radius: 30.0,
    };
    let own = |_: usize, _: &Chunk, _: usize| [90u8, 90, 90];
    let look = Look {
        ribbon: Some(&r),
        ..Look::PLAIN
    };
    let (w, h) = (160u32, 120u32);
    let cpu_col = |k: usize, c: &Chunk, i: usize| r.vertex_colour(k, i).unwrap_or_else(|| own(k, c, i));
    let cpu = render_with(chunks.iter().copied(), &cam, w, h, [10; 3], cpu_col, None, Look::PLAIN);
    let g = gpu.render(&chunks, &cam, w, h, [10; 3], &own, None, look).unwrap();
    let n = (w * h) as usize;
    let off = (0..n)
        .filter(|&i| (0..3).any(|k| (cpu.rgba[4 * i + k] as i32 - g.rgba[4 * i + k] as i32).abs() > 3))
        .count();
    // Its own grey has red = blue; the ribbon's colours do not.
    let tinted = (0..n)
        .filter(|&i| (g.rgba[4 * i + 2] as i32 - g.rgba[4 * i] as i32).abs() > 40)
        .count();
    eprintln!("ribbon: {off} pixels differ, {tinted} take its colour");
    assert!(tinted > n / 20, "the ribbon shows on the card");
    // Only along the edge where the value stops (per vertex it fades over
    // a triangle, per pixel it stops at the voxel).
    assert!(off <= n / 25, "{off} pixels differ");
}

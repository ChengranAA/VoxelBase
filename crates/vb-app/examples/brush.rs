//! A large brush dragged across a large volume: the time of each pointer
//! move (with the overlay bricks it dirties copied out, as the GPU upload
//! does) and of the pointer up (the commit).
//!
//! `cargo run --release -p vb-app --example brush -- [NX NY NZ] [SPACING_MM] [RADIUS_MM]`

use std::time::Instant;

use vb_app::{BrushKind, Button, Layout, Tool, Viewer};
use vb_core::{Affine, Dims, Volume};

fn main() {
    let a: Vec<f64> = std::env::args().skip(1).filter_map(|s| s.parse().ok()).collect();
    let dims = if a.len() >= 3 { [a[0] as u32, a[1] as u32, a[2] as u32] } else { [480, 560, 480] };
    let spacing = a.get(3).copied().unwrap_or(0.3);
    let radius = a.get(4).copied().unwrap_or(8.0);
    let affine = Affine::from_spacing([spacing; 3]);
    let t = Instant::now();
    let mut img = Volume::filled(Dims(dims), affine, 0f32);
    for (i, x) in img.data.iter_mut().enumerate() {
        *x = (i % 977) as f32;
    }
    println!(
        "volume {}x{}x{} at {spacing} mm ({:.0} M voxels), built in {:.0} ms",
        dims[0],
        dims[1],
        dims[2],
        dims.iter().map(|&d| d as f64).product::<f64>() / 1e6,
        t.elapsed().as_secs_f64() * 1e3
    );
    let mut v = Viewer::new(img, None);
    v.edit.tool = Tool::Paint(match std::env::var("BRUSH").as_deref() {
        Ok("a") => BrushKind::Adaptive,
        Ok("g") => BrushKind::Geodesic,
        _ => BrushKind::Sphere,
    });
    v.edit.radius_mm = radius;
    v.edit.label = 1;
    if let Ok(deg) = std::env::var("TILT") {
        let d: f64 = deg.parse().unwrap();
        v.tilt_pane(vb_render::Plane::Axial, d.to_radians(), (d * 0.4).to_radians());
    }
    let surf = std::env::var_os("SURF").is_some();
    if surf {
        v.surface.shown = true;
        v.surface.set_background(true);
        v.wait_surface();
    }
    v.take_label_updates();
    let layout = Layout::new(1440, 900);
    let (_, r) = layout.panes[0];
    let (x0, y) = ((r.x + r.w / 4) as f64, (r.y + r.h / 2) as f64);
    let mut buf = vec![0u16; vb_core::BRICK_VOXELS];

    let mut times = Vec::new();
    let t = Instant::now();
    v.pointer_down(&layout, x0, y, Button::Primary);
    let mut upload = |v: &mut Viewer| {
        if surf {
            v.update_surface();
        }
        let dirty = v.take_label_updates();
        let d = v.display();
        for c in &dirty {
            d.copy_brick(*c, &mut buf);
        }
        dirty.len()
    };
    let n0 = upload(&mut v);
    times.push(t.elapsed().as_secs_f64() * 1e3);
    let mut bricks = n0;
    let moves = 60;
    for i in 1..=moves {
        let t = Instant::now();
        let x = x0 + i as f64 * (r.w as f64 / 2.0) / moves as f64;
        v.pointer_move(&layout, x, y + (i as f64 * 0.7).sin() * 30.0, Some(Button::Primary));
        bricks += upload(&mut v);
        times.push(t.elapsed().as_secs_f64() * 1e3);
    }
    let t = Instant::now();
    v.pointer_up();
    let up_ms = t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    let n = upload(&mut v);
    let up_upload = t.elapsed().as_secs_f64() * 1e3;

    let mut sorted = times.clone();
    sorted.sort_by(f64::total_cmp);
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    println!("radius {radius} mm, {} pointer events, {bricks} brick uploads", times.len());
    println!(
        "move: mean {mean:.1} ms, median {:.1} ms, max {:.1} ms, last {:.1} ms",
        sorted[sorted.len() / 2],
        sorted[sorted.len() - 1],
        times[times.len() - 1]
    );
    println!("pointer up (commit): {up_ms:.1} ms, frame after (upload, 3D): {up_upload:.1} ms ({n} bricks)");
    let (mut count, mut sum) = (0u64, 0u64);
    v.seg.labels.for_each_labelled(|p, _| {
        count += 1;
        sum = sum.wrapping_add(u64::from(p[0]) * 7919 + u64::from(p[1]) * 104729 + u64::from(p[2]) * 1299709);
    });
    println!("undo depth {}, painted {count} voxels, checksum {sum}", v.seg.undo_depth());
}

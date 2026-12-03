//! Startup, connection and memory benchmark on a 7T-sized volume.
//!
//! `cargo run --release -p vb-app --example startup -- [DIR] [UNI.nii.gz [INV2.nii.gz]]`
//!
//! With a real MP2RAGE UNI image (e.g. OpenNeuro ds001168, 0.7 mm, 7T) it
//! derives crude rim labels once (GM by intensity inside an INV2 brain
//! mask, plus WM / CSF border voxels) — realistic in size and surface
//! complexity, not an accurate segmentation. Without one it generates a
//! folded-cortex phantom. Then it reports wall time and resident memory for
//! every phase the app goes through before its first frame, plus a 3D
//! re-mesh after an edit. `BENCH_FRESH=1` rebuilds the brick cache.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use vb_app::{BrushKind, Button, Layout, Session, SessionOptions, Tool, Viewer};
use vb_core::{Affine, Dims, Volume};

fn status(key: &str) -> u64 {
    if let Ok(s) = std::fs::read_to_string("/proc/self/status") {
        return s
            .lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
            .unwrap_or(0);
    }
    // No /proc (macOS): current RSS from ps; the peak is the highest seen.
    static PEAK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let rss = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
        .unwrap_or(0);
    let peak = PEAK.fetch_max(rss, std::sync::atomic::Ordering::Relaxed).max(rss);
    if key == "VmHWM:" { peak } else { rss }
}

struct Report {
    t0: Instant,
    last: Instant,
}

impl Report {
    fn phase(&mut self, name: &str) {
        let now = Instant::now();
        println!(
            "{name:<34} {:>8.1} ms  (total {:>7.1} ms)   RSS {:>6} MB   peak {:>6} MB",
            ms(now - self.last),
            ms(now - self.t0),
            status("VmRSS:") / 1024,
            status("VmHWM:") / 1024
        );
        self.last = now;
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn hash(i: u64) -> u64 {
    let mut x = i.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x ^= x >> 29;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^ (x >> 32)
}

/// Ellipsoidal "brain" with a folded 2.5 mm cortex.
fn generate(dims: [u32; 3], spacing: f64) -> (Volume<f32>, Volume<u16>) {
    let affine = Affine::from_spacing([spacing; 3]);
    let mut img = Volume::filled(Dims(dims), affine, 0f32);
    let mut lab = Volume::filled(Dims(dims), affine, 0u16);
    let c = dims.map(|d| d as f64 * spacing / 2.0);
    let radii = [c[0] * 0.8, c[1] * 0.8, c[2] * 0.8];
    let thick = 2.5;
    for k in 0..dims[2] {
        for j in 0..dims[1] {
            for i in 0..dims[0] {
                let p = [i, j, k].map(|x| x as f64 * spacing);
                let d = [0, 1, 2].map(|a| (p[a] - c[a]) / radii[a]);
                let r = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-9);
                let (th, ph) = ((d[2] / r).acos(), d[1].atan2(d[0]));
                let fold = 1.0 + 0.07 * (9.0 * th).sin() * (11.0 * ph).sin();
                let rmm = r * radii.iter().sum::<f64>() / 3.0; // ≈ mm from centre
                let outer = radii.iter().sum::<f64>() / 3.0 * fold;
                let n = hash((i as u64) | (j as u64) << 20 | (k as u64) << 40);
                let noise = (n % 200) as f32 - 100.0;
                let (v, l) = if rmm < outer - thick {
                    (3000.0, if rmm > outer - thick - spacing { 2 } else { 0 })
                } else if rmm < outer {
                    (2000.0, if rmm > outer - spacing { 1 } else { 3 })
                } else if rmm < outer + 3.0 {
                    (800.0, 0)
                } else {
                    ((n % 4000) as f32, 0)
                };
                img.set([i, j, k], v + noise);
                lab.set([i, j, k], l);
            }
        }
    }
    (img, lab)
}

fn percentile(mut v: Vec<f32>, q: f64) -> f32 {
    let i = ((v.len() - 1) as f64 * q) as usize;
    *v.select_nth_unstable_by(i, f32::total_cmp).1
}

/// Crude rim labels from UNI (+ INV2 for the head mask).
fn auto_labels(uni: &Volume<f32>, inv2: Option<&Volume<f32>>) -> Volume<u16> {
    let n = uni.data.len();
    let mask: Vec<bool> = match inv2 {
        Some(m) => {
            let t = 0.25 * percentile(m.data.iter().step_by(7).copied().collect(), 0.99);
            m.data.iter().map(|&x| x > t).collect()
        }
        None => vec![true; n],
    };
    let inside: Vec<f32> = (0..n)
        .step_by(7)
        .filter(|&i| mask[i])
        .map(|i| uni.data[i])
        .collect();
    let (gm, wm) = (percentile(inside.clone(), 0.45), percentile(inside, 0.75));
    let class: Vec<u8> = (0..n)
        .map(|i| match uni.data[i] {
            _ if !mask[i] => 0,
            x if x >= wm => 2,
            x if x >= gm => 1,
            _ => 0,
        })
        .collect();
    let [nx, ny, nz] = uni.dims.0.map(|d| d as usize);
    let mut lab = Volume::filled(uni.dims, uni.affine, 0u16);
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                let i = x + nx * (y + ny * z);
                let near = |c: u8| {
                    [
                        (1i64, 0i64, 0i64),
                        (-1, 0, 0),
                        (0, 1, 0),
                        (0, -1, 0),
                        (0, 0, 1),
                        (0, 0, -1),
                    ]
                    .iter()
                    .any(|&(dx, dy, dz)| {
                        let (a, b, cc) = (x as i64 + dx, y as i64 + dy, z as i64 + dz);
                        a >= 0
                            && b >= 0
                            && cc >= 0
                            && (a as usize) < nx
                            && (b as usize) < ny
                            && (cc as usize) < nz
                            && class[a as usize + nx * (b as usize + ny * cc as usize)] == c
                    })
                };
                let l = match class[i] {
                    2 if near(1) => 2, // WM border
                    1 if near(0) => 1, // CSF border
                    1 => 3,            // GM
                    _ => 0,
                };
                lab.data[i] = l;
            }
        }
    }
    lab
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = PathBuf::from(
        args.first()
            .cloned()
            .unwrap_or_else(|| "target/bench-data".into()),
    );
    std::fs::create_dir_all(&dir).unwrap();
    let (image, labels, dims) = match args.get(1) {
        Some(uni) => {
            let image = PathBuf::from(uni);
            let labels = dir.join("rim_auto.nii.gz");
            let u = vb_core::nifti::read_volume(&image).unwrap();
            if !labels.exists() {
                eprintln!("deriving labels from {} …", image.display());
                let inv2 = args.get(2).map(|p| vb_core::nifti::read_volume(p).unwrap());
                vb_core::nifti::write_volume(&labels, &auto_labels(&u, inv2.as_ref())).unwrap();
            }
            (image, labels, u.dims.0)
        }
        None => {
            let dims = [256, 320, 288];
            let tag = format!("{}x{}x{}", dims[0], dims[1], dims[2]);
            let image = dir.join(format!("brain_{tag}.nii"));
            let labels = dir.join(format!("brain_{tag}_rim.nii.gz"));
            if !image.exists() || !labels.exists() {
                eprintln!("generating {tag} …");
                let (img, lab) = generate(dims, 0.7);
                vb_core::nifti::write_volume(&image, &img).unwrap();
                vb_core::nifti::write_volume(&labels, &lab).unwrap();
            }
            (image, labels, dims)
        }
    };
    let tag = format!("{}x{}x{}", dims[0], dims[1], dims[2]);
    let voxels = dims.iter().map(|&d| d as u64).product::<u64>();
    println!(
        "volume {tag} = {:.1} M voxels ({} MB as f32)\n",
        voxels as f64 / 1e6,
        (voxels * 4) >> 20
    );

    let cache = dir.join("cache");
    let fresh = std::env::var_os("BENCH_FRESH").is_some();
    if fresh {
        let _ = std::fs::remove_dir_all(&cache);
    }
    let t0 = Instant::now();
    let mut r = Report { t0, last: t0 };
    r.phase("start");
    let store = vb_store::open_or_convert(&image, Some(&cache), |_| {}).unwrap();
    r.phase(if fresh {
        "convert to brick cache"
    } else {
        "open brick cache"
    });
    let store = Arc::new(store);
    let lab = vb_core::nifti::read_labels(&labels).unwrap();
    r.phase("read labels (.nii.gz)");
    let window = store.window();
    let mut viewer = Viewer::with_source(store.clone(), window, Some(lab));
    r.phase("viewer (sparse labels)");

    let jdir = dir.join("journal");
    let _ = std::fs::remove_dir_all(&jdir);
    let server = vb_sync::ServerHandle::spawn("127.0.0.1:0", None).unwrap();
    r.phase("(local sync server up)");
    let opts = SessionOptions {
        url: server.url(),
        name: "bench".into(),
        key: Some(std::sync::Arc::new(vb_sync::DeviceKey::test_device(1))),
        journal_dir: Some(jdir),
        server_key: None,
    };
    let mut session = Session::start(&opts, &*store, &mut viewer).unwrap();
    r.phase("session start (room id, journal)");
    while !session.online() {
        session.pump(&mut viewer);
        std::thread::sleep(Duration::from_millis(1));
    }
    r.phase("connected and caught up");

    let layout = Layout::new(1440, 900);
    let display = viewer.display();
    let panes = viewer.compose_panes(&layout, |v| {
        vb_render::render_cpu(&*viewer.image, Some(&*display), v)
    });
    drop(display);
    assert_eq!(panes.len(), 3);
    r.phase("first frame: 3 slices (CPU)");

    let mut gpu = match vb_render::GpuContext::headless() {
        Ok(ctx) => {
            let mut g =
                vb_render::SliceRenderer::new(ctx, store.clone(), vb_render::DEFAULT_POOL_BYTES)
                    .unwrap();
            g.set_labels(Some(&*viewer.display())).unwrap();
            r.phase(&format!("GPU init ({})", g.adapter_info().name));
            Some(g)
        }
        Err(e) => {
            println!("(no GPU: {e})");
            None
        }
    };

    viewer.update_surface();
    r.phase(&format!(
        "3D: start mesh (background: {})",
        viewer.surface.building()
    ));
    viewer.wait_surface();
    r.phase(&format!(
        "3D: mesh ready ({} resolution)",
        if viewer.surface.full_detail() {
            "full"
        } else {
            "half"
        }
    ));
    let img = viewer.surface_image(layout.surface).unwrap();
    assert!(img.width > 0);
    r.phase("3D surface: first render");
    println!("{:>34} {} triangles", "", viewer.surface.triangle_count());

    // A brush stroke: incremental 3D update.
    viewer.edit.tool = Tool::Paint(BrushKind::Sphere);
    viewer.edit.three_d = true;
    viewer.edit.radius_mm = 3.0;
    viewer.edit.label = 3;
    let (_, ax) = layout.panes[0];
    let (x, y) = ((ax.x + ax.w / 3) as f64, (ax.y + ax.h / 2) as f64);
    viewer.pointer_down(&layout, x, y, Button::Primary);
    viewer.pointer_move(&layout, x + 40.0, y, Some(Button::Primary));
    viewer.pointer_up();
    r.phase("brush stroke");
    let n = viewer.update_surface();
    r.phase(&format!("3D re-mesh after stroke ({n} bricks)"));
    let _ = viewer.surface_image(layout.surface);
    r.phase("3D re-render");

    viewer.set_surface_coloring(vb_app::Coloring::Thickness);
    r.phase(&format!(
        "3D: thickness on (background: {})",
        viewer.thickness_building()
    ));
    viewer.wait_thickness();
    r.phase("3D: thickness field ready");
    viewer.toggle_layers();
    r.phase("cortical layers (equivolume, whole volume)");
    viewer.toggle_layers();
    let _ = viewer.surface_image(layout.surface);
    r.phase("3D: thickness-coloured render");
    viewer.set_surface_coloring(vb_app::Coloring::Curvature);
    let _ = viewer.surface_image(layout.surface);
    r.phase("3D: curvature-coloured render");
    let t = viewer.check_topology();
    let genus: u32 = t.components.iter().filter_map(|c| c.genus).sum();
    let summary = format!(
        "{} components, genus {genus}, {} bad edges, {} issues",
        t.components.len(),
        t.bad_edges,
        t.issues.len()
    );
    r.phase("3D: topology check (half resolution)");
    println!("{:>34} {summary}", "");
    viewer.set_surface_coloring(vb_app::Coloring::Labels);

    // Browse: 150 axial slices through the CPU path (brick cache fills).
    let (_, ax) = layout.panes[0];
    for _ in 0..150 {
        viewer.scroll(&layout, (ax.x + 5) as f64, (ax.y + 5) as f64, 1);
        let display = viewer.display();
        let _ = viewer.compose_panes(&layout, |v| {
            vb_render::render_cpu(&*viewer.image, Some(&*display), v)
        });
    }
    r.phase("150 slices browsed (CPU)");

    // The same through the GPU path the app uses (bricks wait to be resident).
    if let Some(g) = gpu.as_mut() {
        let mut worst = Duration::ZERO;
        for _ in 0..150 {
            let t = Instant::now();
            viewer.scroll(&layout, (ax.x + 5) as f64, (ax.y + 5) as f64, -1);
            g.prepare(&viewer.views_in(&layout), Some(Duration::from_secs(2)));
            let _ = viewer.compose_panes(&layout, |v| g.render(v).unwrap());
            worst = worst.max(t.elapsed());
        }
        r.phase(&format!("150 slices browsed (GPU, worst {:.1} ms)", ms(worst)));
    }

    viewer.surface.set_full_detail(true);
    viewer.update_surface();
    viewer.wait_surface();
    r.phase(&format!(
        "3D: full-resolution mesh ({} triangles)",
        viewer.surface.triangle_count()
    ));
    let _ = viewer.surface_image(layout.surface);
    r.phase("3D: full-resolution render");
    let n = viewer.check_topology().issues.len();
    r.phase(&format!("3D: topology check (full resolution, {n} issues)"));
    drop(session);
    drop(server);
}

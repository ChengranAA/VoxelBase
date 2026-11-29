//! Cortical layers in the viewer: live updates while editing, equal to a
//! full recompute, and drawn identically on GPU and CPU.

use std::sync::Arc;
use std::time::{Duration, Instant};

use vb_app::{Button, Layout, Tool, Viewer};
use vb_core::{LabelSource, SEQUENTIAL_LABEL_BASE, synthetic::mp2rage_phantom};
use vb_layers::{LayerField, Method};
use vb_seg::brush::rim;

const W: u32 = 600;
const H: u32 = 500;

fn viewer() -> Viewer {
    let (img, lab) = mp2rage_phantom();
    Viewer::new(img, Some(lab))
}

/// The viewer's layers equal a fresh full computation on `labels`.
fn assert_fresh(v: &Viewer, labels: &(dyn LabelSource + Sync), what: &str) {
    let f = v.layer_field().expect("layers shown");
    let mut fresh = LayerField::new(v.image.dims(), v.image.affine(), f.params());
    fresh.compute_all(labels);
    let [nx, ny, nz] = v.image.dims().0;
    let mut n = 0;
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                let p = [x, y, z];
                assert_eq!(f.layer(p), fresh.layer(p), "{what}: layer at {p:?}");
                n += (f.layer(p) != 0) as usize;
            }
        }
    }
    assert!(n > 1000, "{what}: only {n} voxels have layers");
}

#[test]
fn layers_follow_edits_live() {
    let mut v = viewer();
    v.toggle_layers();
    assert!(v.layers_shown());
    assert!(v.status().contains("layer"), "{}", v.status());
    let l = Layout::new(W, H);

    // Grow the WM border, with layers on, one dab at a time.
    v.edit.tool = Tool::Grow;
    v.edit.label = rim::WM_BORDER;
    v.edit.radius_mm = 3.0;
    let (_, r) = l.panes[0];
    let view = v.view(vb_render::Plane::Axial, r);
    let p = v.image.affine().apply([48.0 + 0.62 * 40.0, 48.0, 40.0]);
    let (px, py) = view.world_to_pixel(p);
    let (px, py) = (px + r.x as i64, py + r.y as i64);
    v.take_label_updates();
    v.pointer_down(&l, px as f64, py as f64, Button::Primary);
    let t = Instant::now();
    let changed = v.take_label_updates();
    let dt = t.elapsed();
    eprintln!(
        "layer update during stroke: {:.0} ms, {} bricks",
        dt.as_secs_f64() * 1e3,
        changed.len()
    );
    assert!(!changed.is_empty(), "preview updates layers");
    assert_fresh(&v, &v.labels(), "during stroke");

    v.pointer_up().unwrap();
    v.take_label_updates();
    assert_fresh(&v, &v.seg.labels, "after commit");

    assert!(v.undo());
    v.take_label_updates();
    assert_fresh(&v, &v.seg.labels, "after undo");

    // Method switch recomputes everything.
    let generation = v.display_generation;
    let mut p = v.layer_params;
    p.method = Method::Equidistant;
    p.layers = 4;
    v.set_layer_params(p);
    assert!(v.display_generation > generation);
    assert_eq!(v.layer_field().unwrap().params().layers, 4);
    assert_fresh(&v, &v.seg.labels, "equidistant");

    v.toggle_layers();
    assert!(!v.layers_shown());
}

#[test]
fn layers_render_the_same_on_gpu_and_cpu() {
    let mut v = viewer();
    v.toggle_layers();
    v.label_opacity = 1.0;
    // Sequential colours show up in the CPU frame.
    let frame = v.compose_cpu(W, H);
    let display = v.display();
    let any_layer =
        (0..v.image.dims().0[0]).any(|x| display.label([x, 48, 40]) > SEQUENTIAL_LABEL_BASE);
    assert!(any_layer);
    drop(display);

    let Ok(ctx) = vb_render::GpuContext::headless() else {
        eprintln!("skipping GPU half: no adapter");
        return;
    };
    let (img, _) = mp2rage_phantom();
    let src = Arc::new(vb_store::MemoryPyramid::from_volume(img));
    let mut r = vb_render::SliceRenderer::new(ctx, src, 64 << 20).unwrap();
    r.set_labels(Some(&*v.display())).unwrap();
    let views = v.views(W, H);
    assert!(r.prepare(&views, Some(Duration::from_secs(20))).complete());
    let gpu = v.compose(W, H, |view| r.render(view).unwrap());
    let d = gpu.diff(&frame, 2);
    assert!(d.bad_fraction() < 0.002, "{d:?}");

    // Edit with layers on: only changed layer bricks go to the GPU.
    let l = Layout::new(W, H);
    v.edit.tool = Tool::Shrink;
    v.edit.label = rim::WM_BORDER;
    v.edit.radius_mm = 3.0;
    let (_, pr) = l.panes[0];
    let view = v.view(vb_render::Plane::Axial, pr);
    let (px, py) = view.world_to_pixel(v.image.affine().apply([48.0 + 0.58 * 40.0, 48.0, 40.0]));
    let (px, py) = (px + pr.x as i64, py + pr.y as i64);
    v.pointer_down(&l, px as f64, py as f64, Button::Primary);
    v.pointer_up().unwrap();
    let changed = v.take_label_updates();
    assert!(!changed.is_empty());
    r.update_label_bricks(&*v.display(), changed).unwrap();
    v.hover = None;
    let gpu = v.compose(W, H, |view| r.render(view).unwrap());
    let d = gpu.diff(&v.compose_cpu(W, H), 2);
    assert!(d.bad_fraction() < 0.002, "{d:?}");
}

/// In the background, turning layers on does not block; edits made while
/// the field computes are in the result; cancelling leaves nothing behind.
#[test]
fn background_layers_include_edits_made_meanwhile() {
    let mut v = viewer();
    v.compute_in_background = true;
    v.toggle_layers();
    assert!(v.layers_shown(), "on while computing");
    assert!(v.layer_field().is_none(), "nothing shown yet");
    assert!(v.layers_progress().is_some());
    // Edit while the worker runs: grow the WM border at one spot.
    let l = Layout::new(W, H);
    v.edit.tool = Tool::Grow;
    v.edit.label = rim::WM_BORDER;
    v.edit.radius_mm = 3.0;
    let (_, r) = l.panes[0];
    let view = v.view(vb_render::Plane::Axial, r);
    let p = v.image.affine().apply([48.0 + 0.62 * 40.0, 48.0, 40.0]);
    let (px, py) = view.world_to_pixel(p);
    v.pointer_down(
        &l,
        (px + r.x as i64) as f64,
        (py + r.y as i64) as f64,
        Button::Primary,
    );
    v.pointer_up();
    v.take_label_updates();
    v.wait_layers();
    assert!(v.layers_progress().is_none());
    assert_fresh(&v, &v.seg.labels, "after background compute + edit");

    // New parameters: the old field stays on screen until the new one.
    let mut p = v.layer_params;
    p.layers = 4;
    v.set_layer_params(p);
    assert!(v.layer_field().is_some_and(|f| f.params().layers != 4));
    v.wait_layers();
    assert_eq!(v.layer_field().unwrap().params().layers, 4);
    assert_fresh(&v, &v.seg.labels, "after new parameters");

    // Toggling off mid-computation cancels it.
    v.toggle_layers();
    v.toggle_layers();
    v.toggle_layers();
    assert!(!v.layers_shown());
    v.wait_layers();
    assert!(v.layer_field().is_none());
}

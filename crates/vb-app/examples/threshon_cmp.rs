//! One axial slice of a layer cut by another, for comparing with other
//! viewers: `threshon_cmp UNDER COLOUR CUT THRESHOLD Z OUT.png [hard]`.
use vb_app::overlays::{Layer, hang};
use vb_render::{Plane, View, composite, render_cpu};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let under = vb_core::nifti::read_frame(std::path::Path::new(&a[1]), 0).unwrap().1;
    let mut list = vec![
        Layer::open(std::path::Path::new(&a[2])).unwrap(),
        Layer::open(std::path::Path::new(&a[3])).unwrap(),
    ];
    list[1].style.threshold = a[4].parse().unwrap();
    hang(&mut list, 1, 0, false).unwrap();
    list[0].was = None;
    list[0].mix = 1.0;
    let z: f64 = a[5].parse().unwrap();
    let view = View::orthogonal(Plane::Axial, [-1.0, -1.0, z], 0.25, 384, 448);
    let mut img = render_cpu(&under, None, &view);
    if a.get(7).is_some_and(|e| e == "hard") {
        list[0].style.edge = vb_render::Edge::Hard;
    }
    let d = list[0].drawn();
    composite(&mut img, &view, &[d.overlay()]);
    img.save_png(&a[6]).unwrap();
}

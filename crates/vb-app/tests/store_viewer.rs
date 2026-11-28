//! A viewer on an out-of-core brick store behaves exactly like one on the
//! same volume held in memory.

use std::sync::Arc;

use vb_app::{BrushKind, Button, Layout, Tool, Viewer};
use vb_core::{nifti, synthetic::mp2rage_phantom};

#[test]
fn store_backed_viewer_matches_in_memory() {
    let dir = std::env::temp_dir().join(format!("vb-app-store-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (img, lab) = mp2rage_phantom();
    let src = dir.join("uni.nii.gz");
    nifti::write_volume(&src, &img).unwrap();
    let store = vb_store::open_or_convert(&src, Some(&dir.join("cache")), |_| {}).unwrap();
    // NIfTI-1 stores the affine as f32, so compare against what was read back.
    let mem = nifti::read_volume(&src).unwrap();
    let window = store.window();

    let mut a = Viewer::with_source(Arc::new(mem), window, Some(lab.clone()));
    let mut b = Viewer::with_source(Arc::new(store), window, Some(lab));
    let layout = Layout::new(1200, 900);
    assert_eq!(a.compose_cpu(1200, 900), b.compose_cpu(1200, 900));

    for v in [&mut a, &mut b] {
        v.edit.tool = Tool::Paint(BrushKind::Geodesic);
        v.edit.label = 7;
        v.edit.radius_mm = 4.0;
        v.pointer_down(&layout, 273.0, 270.0, Button::Primary);
        v.pointer_move(&layout, 303.0, 280.0, Some(Button::Primary));
    }
    let (oa, ob) = (a.pointer_up().unwrap(), b.pointer_up().unwrap());
    assert_eq!(oa.writes, ob.writes);
    assert!(!oa.writes.is_empty());
    assert_eq!(a.status(), b.status());
    assert_eq!(a.compose_cpu(1200, 900), b.compose_cpu(1200, 900));
}

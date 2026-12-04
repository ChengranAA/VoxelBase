//! Collaboration turned off (board CollabSwitch 03 B): the device's key
//! and what it knew are gone; turned on again it is a new device.

#[test]
fn turning_collaboration_off_leaves_no_trace() {
    let root = std::env::temp_dir().join(format!("vb-collab-off-{}", std::process::id()));
    let cfg = root.join("config");
    std::fs::create_dir_all(&cfg).unwrap();
    // SAFETY: this test binary runs this one test.
    unsafe { std::env::set_var("VOXELBASE_CONFIG", &cfg) };
    let first = vb_app::this_device().unwrap().fingerprint;
    for name in ["servers.json", "devices.json", "share-cache.json"] {
        std::fs::write(cfg.join(name), "{}\n").unwrap();
    }
    std::fs::write(cfg.join("interface.json"), "{\"language\": \"en\"}\n").unwrap();
    vb_app::forget_collaboration().unwrap();
    for name in ["device.key", "servers.json", "devices.json", "share-cache.json"] {
        assert!(!cfg.join(name).exists(), "{name} is still there");
    }
    // Other settings stay.
    assert!(cfg.join("interface.json").exists());
    // Again with nothing there: fine.
    vb_app::forget_collaboration().unwrap();
    assert_ne!(vb_app::this_device().unwrap().fingerprint, first);
    let _ = std::fs::remove_dir_all(&root);
}

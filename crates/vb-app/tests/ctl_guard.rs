//! Board Ctl 02′ G3: every button goes through the command table. Buttons
//! that do not yet are counted per file in `ctl_bypass.txt`; a new one
//! fails here (go through `perform`, or mark a handler that only moves the
//! interface with `// ctl: ui-only`).

use std::collections::BTreeMap;
use std::path::Path;

#[test]
fn no_new_buttons_bypass_the_table() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let base: BTreeMap<String, usize> = include_str!("ctl_bypass.txt")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let (f, n) = l.rsplit_once(' ').unwrap();
            (f.to_string(), n.parse().unwrap())
        })
        .collect();
    let mut files: Vec<_> = std::fs::read_dir(root.join("src/bin/voxelbase")).unwrap().flatten().map(|e| e.path()).collect();
    files.push(root.join("src/bin/voxelbase.rs"));
    let mut problems = Vec::new();
    for f in files.iter().filter(|f| f.extension().is_some_and(|e| e == "rs")) {
        let n = vb_app::ctl::bypasses(&std::fs::read_to_string(f).unwrap());
        let name = f.strip_prefix(root.join("src/bin")).unwrap().display().to_string();
        let allowed = base.get(&name).copied().unwrap_or(0);
        if n > allowed {
            problems.push(format!("{name}: {n} handlers bypass `perform` (allowed {allowed})"));
        } else if n < allowed {
            problems.push(format!("{name}: {n} < {allowed}, lower ctl_bypass.txt (cargo run -p vb-app --example ctl_doc)"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

//! Write `docs/CTL.md` from the command table (board Ctl 02′ G2), and the
//! count of buttons that still bypass it (G3).
//!
//! `cargo run -p vb-app --example ctl_doc`

use std::path::Path;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let doc = root.join("../../docs/CTL.md");
    std::fs::write(&doc, vb_app::ctl::markdown()).expect("write docs/CTL.md");
    println!("wrote {}", doc.display());
    let mut lines = Vec::new();
    let dir = root.join("src/bin/voxelbase");
    let mut files: Vec<_> = std::fs::read_dir(&dir).expect("shell sources").flatten().map(|e| e.path()).collect();
    files.push(root.join("src/bin/voxelbase.rs"));
    files.sort();
    for f in files.iter().filter(|f| f.extension().is_some_and(|e| e == "rs")) {
        let n = vb_app::ctl::bypasses(&std::fs::read_to_string(f).expect("read"));
        if n > 0 {
            let name = f.strip_prefix(root.join("src/bin")).unwrap().display().to_string();
            lines.push(format!("{name} {n}"));
        }
    }
    let base = root.join("tests/ctl_bypass.txt");
    // The baseline only goes down: a new bypass is fixed, not recorded.
    let old = std::fs::read_to_string(&base).unwrap_or_default();
    let had = |name: &str| -> Option<usize> {
        old.lines().filter(|l| !l.starts_with('#')).find_map(|l| {
            let (f, n) = l.rsplit_once(' ')?;
            (f == name).then(|| n.parse().ok()).flatten()
        })
    };
    let grew: Vec<&String> = lines
        .iter()
        .filter(|l| {
            let (f, n) = l.rsplit_once(' ').unwrap();
            !old.is_empty() && n.parse::<usize>().unwrap() > had(f).unwrap_or(0)
        })
        .collect();
    if !grew.is_empty() {
        eprintln!("more handlers bypass `perform` than before; route them through it:");
        for l in grew {
            eprintln!("  {l}");
        }
        std::process::exit(1);
    }
    let head = "# Buttons that still change things without going through `perform` (board\n# Ctl 02′ G3), per file. tests/ctl_guard.rs fails if a count grows; lower\n# it as handlers move to `perform`: cargo run -p vb-app --example ctl_doc\n";
    std::fs::write(&base, format!("{head}{}\n", lines.join("\n"))).expect("write baseline");
    println!("wrote {}", base.display());
}

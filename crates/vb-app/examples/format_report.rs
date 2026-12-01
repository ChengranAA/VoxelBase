//! Open every image a folder lists, the way the app does, and report which
//! open and why the others do not.
//!
//! ```text
//! cargo run --release -p vb-app --example format_report -- <folder>
//! ```
//!
//! The folder is scanned like File ▸ Open Folder (`Workspace::for_input`);
//! each entry then goes through `open::open_entry`, the app's own reader,
//! with no cache and no labels. Entries the navigator already marks as
//! unreadable are reported with that reason without being read.

use std::path::Path;
use std::time::Instant;

use vb_app::files::Workspace;

fn main() {
    let Some(root) = std::env::args().nth(1) else {
        eprintln!("usage: format_report <folder>");
        std::process::exit(2);
    };
    let root = Path::new(&root);
    let (ws, _) = match Workspace::for_input(root) {
        Ok(found) => found,
        Err(e) => {
            eprintln!("scan failed: {e}");
            std::process::exit(1);
        }
    };
    println!("{} entries in {}", ws.images.len(), root.display());
    let (mut ok, mut listed, mut failed) = (0, 0, 0);
    for entry in &ws.images {
        let rel = entry.rel.display().to_string();
        let group = if entry.group.is_empty() {
            "-"
        } else {
            &entry.group
        };
        if let Some(issue) = entry.issue() {
            listed += 1;
            println!("LISTED  {rel}  [{group}]  {}", issue.sentence());
            continue;
        }
        let t = Instant::now();
        match vb_app::open::open_entry(&entry.path, Some(entry), None, false, None, |_| {}) {
            Ok(opened) => {
                ok += 1;
                let dims = opened.viewer.image.dims();
                let run = opened
                    .series
                    .as_ref()
                    .map(|s| format!(" · {} frames", s.frames))
                    .unwrap_or_default();
                println!(
                    "OK      {rel}  [{group}]  {}×{}×{}{run}  {:.2} s",
                    dims.0[0],
                    dims.0[1],
                    dims.0[2],
                    t.elapsed().as_secs_f64()
                );
                for w in opened.warnings {
                    println!("        warning: {w}");
                }
            }
            Err(e) => {
                failed += 1;
                println!("FAILED  {rel}  [{group}]  {e}");
            }
        }
    }
    println!("{ok} open, {listed} listed as unreadable, {failed} failed");
}

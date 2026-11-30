//! Rule M1 (docs/design/motion.md): the shell has one clock.
//!
//! Every animation reads time through `clock::Instant` (and seeds through
//! `clock::seed`), so a test can freeze or step it. Outside
//! `src/bin/voxelbase/clock.rs`, any `std::time::Instant`, `Instant::now`
//! from std, or `SystemTime` in the shell fails this test unless the line
//! says `clock: real` (things that must follow real time: GPU image
//! release, performance timing).

use std::path::Path;

fn sources(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Wall-clock reads in `src` (tests excluded): (line, text).
fn wall_clock(src: &str) -> Vec<(usize, String)> {
    let src = match src.find("#[cfg(test)]") {
        Some(i) => &src[..i],
        None => src,
    };
    let mut imports_std_instant = false;
    let mut out = Vec::new();
    for (i, line) in src.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        if line.contains("clock: real") {
            continue;
        }
        let import = code.contains("use std::time::") && code.contains("Instant");
        imports_std_instant |= import;
        let bad = import
            || code.contains("std::time::Instant")
            || code.contains("SystemTime")
            || (imports_std_instant && code.contains("Instant::now"));
        if bad {
            out.push((i + 1, line.trim().to_string()));
        }
    }
    out
}

#[test]
fn the_shell_reads_time_only_through_its_clock() {
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/bin");
    let mut files = Vec::new();
    sources(&bin, &mut files);
    let mut problems = Vec::new();
    for f in files {
        if f.ends_with("voxelbase/clock.rs") {
            continue;
        }
        let src = std::fs::read_to_string(&f).unwrap();
        for (line, text) in wall_clock(&src) {
            problems.push(format!("{}:{line}: {text}", f.display()));
        }
    }
    assert!(
        problems.is_empty(),
        "read time through clock::Instant / clock::seed, or mark the line `// clock: real`:\n{}",
        problems.join("\n")
    );
}

#[test]
fn the_check_catches_wall_clock_reads() {
    assert_eq!(wall_clock("let t = std::time::Instant::now();").len(), 1);
    assert_eq!(
        wall_clock("use std::time::{Duration, Instant};\nlet t = Instant::now();").len(),
        2
    );
    assert_eq!(wall_clock("let s = SystemTime::now();").len(), 1);
    assert!(wall_clock("let t = std::time::Instant::now(); // clock: real").is_empty());
    assert!(wall_clock("use super::clock::Instant;\nlet t = Instant::now();").is_empty());
    assert!(wall_clock("// std::time::Instant in a comment").is_empty());
}

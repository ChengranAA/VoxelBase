//! Two runs of one PROC analysis, compared (board ProcCompare, issue
//! #11): can they be compared (01), the difference B − A and the voxels
//! that cross a threshold (03), the first stage whose outputs differ (04),
//! and where each came from (05). Nothing is rerun: only the outputs both
//! folders already hold are read (C6).

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use vb_core::Volume;

/// Where a run came from (05): its folder, the ffs commit, the recipe and
/// the arguments it ran with, as its record (`vb_run.json`) has them;
/// threads only when the arguments say.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Prov {
    pub folder: PathBuf,
    pub commit: Option<String>,
    pub recipe: Option<String>,
    pub threads: Option<String>,
    pub argv: Vec<String>,
}

impl Prov {
    /// The run in `dir` (a subject's PROC folder).
    pub fn read(dir: &Path) -> Prov {
        let rec: Option<crate::compute::run::Record> = std::fs::read_to_string(dir.join("vb_run.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
        let argv = rec.as_ref().map(|r| r.argv.clone()).unwrap_or_default();
        let after = |pred: &dyn Fn(&str) -> bool| {
            argv.iter()
                .position(|a| pred(a))
                .and_then(|i| argv.get(i + 1).cloned())
        };
        Prov {
            folder: dir.to_path_buf(),
            commit: rec.map(|r| r.commit).filter(|c| !c.is_empty()),
            recipe: after(&|a| a == "-recipe"),
            threads: after(&|a| {
                let a = a.to_ascii_lowercase();
                a.starts_with('-') && (a.contains("thread") || a.contains("ncpu") || a == "-jobs")
            }),
            argv,
        }
    }

    /// The rows of the provenance card: key, A, B (05).
    pub fn rows(a: &Prov, b: &Prov) -> Vec<(&'static str, String, String)> {
        let o = |v: &Option<String>| v.clone().unwrap_or_else(|| "—".into());
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        vec![
            ("FFS", o(&a.commit), o(&b.commit)),
            ("RECIPE", o(&a.recipe), o(&b.recipe)),
            ("THREADS", o(&a.threads), o(&b.threads)),
            ("ARGS", a.argv.join(" "), b.argv.join(" ")),
            ("FOLDER", name(&a.folder), name(&b.folder)),
        ]
    }
}

/// One stage's outputs in both runs (04).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Stage {
    /// `stage06.align_runs`, or `final` for what no stage names.
    pub name: String,
    /// Files in both runs.
    pub files: usize,
    /// Files only one run has.
    pub only_one: usize,
    /// Every file in both is byte for byte the same (04 · 3 A).
    pub same: bool,
    /// Files whose bytes differ but whose values and grid are the same:
    /// only the header's or table's words changed (issue #11).
    pub metadata_only: usize,
    /// Files whose values differ.
    pub numeric: usize,
    /// Images whose grid or affine differ.
    pub spatial: usize,
    /// Files whose bytes differ but which could not be read as numbers:
    /// not known to differ in result, said apart (issue #11).
    pub unread: usize,
    /// Over the files that differ: the largest |B − A| and the voxels
    /// (over all frames) that differ.
    pub max_abs: f64,
    pub voxels: u64,
    /// The largest difference of one affine element (images whose grid
    /// moved).
    pub max_affine: f64,
}

impl Stage {
    /// A result differs here: values, grid, or a file only one run has —
    /// not only bytes of metadata, nor bytes it could not read.
    pub fn result_differs(&self) -> bool {
        self.numeric > 0 || self.spatial > 0 || self.only_one > 0
    }
}

/// How one file differs between the runs, once its bytes do.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Change {
    /// Values and grid the same; only words around them changed.
    Metadata,
    /// Values differ: the largest |B − A| and how many.
    Numeric(f64, u64),
    /// The grid moved: the largest affine element difference, and the
    /// values' difference when they can still be compared.
    Spatial(f64, f64, u64),
    /// Can't be read as numbers: counted as differing.
    Opaque,
}

/// The stage a file belongs to: `stage06.align_runs.r01.nii.gz` →
/// `stage06.align_runs`.
fn stage_of(name: &str) -> String {
    if name.starts_with("stage") {
        let mut parts = name.splitn(3, '.');
        let a = parts.next().unwrap_or("");
        match parts.next() {
            Some(b) if !b.is_empty() && !b.starts_with("nii") => format!("{a}.{b}"),
            _ => a.to_string(),
        }
    } else {
        "final".into()
    }
}

/// Files under `dir`, relative, a few folders down.
fn files(dir: &Path) -> Vec<PathBuf> {
    fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if depth > 0 {
                    walk(root, &p, depth - 1, out);
                }
            } else if let Ok(r) = p.strip_prefix(root) {
                out.push(r.to_path_buf());
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, 3, &mut out);
    out.sort();
    out
}

/// The run's own bookkeeping, not an output.
fn bookkeeping(rel: &Path) -> bool {
    let n = rel.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    n.starts_with("vb_") || n.starts_with("proc_") || n.ends_with(".log") || n.ends_with(".sh")
}

fn same_bytes(a: &Path, b: &Path) -> bool {
    let (Ok(ma), Ok(mb)) = (std::fs::metadata(a), std::fs::metadata(b)) else {
        return false;
    };
    if ma.len() != mb.len() {
        return false;
    }
    let (Ok(fa), Ok(fb)) = (std::fs::File::open(a), std::fs::File::open(b)) else {
        return false;
    };
    let (mut ra, mut rb) = (std::io::BufReader::new(fa), std::io::BufReader::new(fb));
    let (mut ba, mut bb) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    loop {
        let n = match ra.read(&mut ba) {
            Ok(n) => n,
            Err(_) => return false,
        };
        if n == 0 {
            return rb.read(&mut bb[..1]).ok() == Some(0);
        }
        if rb.read_exact(&mut bb[..n]).is_err() || ba[..n] != bb[..n] {
            return false;
        }
    }
}

fn is_nifti(p: &Path) -> bool {
    let n = p.to_string_lossy().to_ascii_lowercase();
    // FFS writes its stage outputs as `.nii.zst` (issue #11).
    n.ends_with(".nii") || n.ends_with(".nii.gz") || n.ends_with(".nii.zst")
}

/// Two images, every frame: values, then grid. None when one cannot be
/// read.
fn image_change(a: &Path, b: &Path) -> Option<Change> {
    use vb_core::nifti::SliceReader;
    let mut ra = SliceReader::open(a, 0).ok()?;
    let mut rb = SliceReader::open(b, 0).ok()?;
    let (ha, hb) = (ra.header().clone(), rb.header().clone());
    let moved = (0..3)
        .flat_map(|r| (0..4).map(move |c| (r, c)))
        .map(|(r, c)| (ha.affine.0[r][c] - hb.affine.0[r][c]).abs())
        .fold(0.0f64, f64::max);
    if ha.dims != hb.dims || ha.frames != hb.frames {
        return Some(Change::Spatial(moved, 0.0, 0));
    }
    let (mut max, mut n) = (0.0f64, 0u64);
    for f in 0..ha.frames {
        if f > 0 {
            ra.next_frame();
            rb.next_frame();
        }
        loop {
            let (va, vb) = (ra.read_slices(8).ok()?, rb.read_slices(8).ok()?);
            if va.is_empty() {
                break;
            }
            for (x, y) in va.iter().zip(&vb) {
                if x.to_bits() != y.to_bits() {
                    n += 1;
                    let d = (*y as f64 - *x as f64).abs();
                    if d.is_finite() && d > max {
                        max = d;
                    }
                }
            }
        }
    }
    Some(if moved > 1e-6 {
        Change::Spatial(moved, max, n)
    } else if n > 0 {
        Change::Numeric(max, n)
    } else {
        Change::Metadata
    })
}

/// A text table (motion, affine `.1D`, `.txt`, `.tsv`): its numbers in
/// order, comment lines (`#`) and the words between them left out.
fn numbers(p: &Path) -> Option<Vec<f64>> {
    let text = std::fs::read_to_string(p).ok()?;
    Some(
        text.lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .flat_map(|l| l.split(|c: char| c.is_whitespace() || c == ',' || c == ';'))
            .filter_map(|t| t.parse::<f64>().ok())
            .collect(),
    )
}

/// How two files whose bytes differ differ.
fn change(a: &Path, b: &Path) -> Change {
    if is_nifti(a) {
        return image_change(a, b).unwrap_or(Change::Opaque);
    }
    match (numbers(a), numbers(b)) {
        (Some(x), Some(y)) if x.len() != y.len() => Change::Numeric(f64::NAN, x.len().abs_diff(y.len()) as u64),
        (Some(x), Some(y)) if !x.is_empty() => {
            let (mut max, mut n) = (0.0f64, 0u64);
            for (p, q) in x.iter().zip(&y) {
                if p.to_bits() != q.to_bits() {
                    n += 1;
                    let d = (q - p).abs();
                    if d.is_finite() && d > max {
                        max = d;
                    }
                }
            }
            if n == 0 { Change::Metadata } else { Change::Numeric(max, n) }
        }
        _ => Change::Opaque,
    }
}

/// Every stage's outputs in the two run folders, in stage order (04).
pub fn stages(a: &Path, b: &Path) -> Vec<Stage> {
    let (fa, fb) = (files(a), files(b));
    let mut by: BTreeMap<String, Stage> = BTreeMap::new();
    let all: std::collections::BTreeSet<&PathBuf> = fa.iter().chain(fb.iter()).collect();
    for rel in all {
        if bookkeeping(rel) {
            continue;
        }
        let name = rel.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let key = stage_of(&name);
        let st = by.entry(key.clone()).or_insert_with(|| Stage { name: key, same: true, ..Default::default() });
        let (pa, pb) = (a.join(rel), b.join(rel));
        if !(pa.is_file() && pb.is_file()) {
            st.only_one += 1;
            st.same = false;
            continue;
        }
        st.files += 1;
        if same_bytes(&pa, &pb) {
            continue;
        }
        st.same = false;
        let mut values = |m: f64, n: u64| {
            if m.is_finite() {
                st.max_abs = st.max_abs.max(m);
            }
            st.voxels += n;
        };
        match change(&pa, &pb) {
            Change::Metadata => st.metadata_only += 1,
            Change::Numeric(m, n) => {
                values(m, n);
                st.numeric += 1;
            }
            Change::Spatial(moved, m, n) => {
                values(m, n);
                st.spatial += 1;
                st.max_affine = st.max_affine.max(moved);
            }
            Change::Opaque => st.unread += 1,
        }
    }
    // `final` (what no stage names) last.
    let mut out: Vec<Stage> = by.into_values().collect();
    out.sort_by_key(|s| (s.name == "final", s.name.clone()));
    out
}

/// The first stage whose results differ: values, grid or a missing file,
/// not only metadata (issue #11).
pub fn first_differing(stages: &[Stage]) -> Option<usize> {
    stages.iter().position(Stage::result_differs)
}

/// The first stage whose bytes differ at all (perhaps metadata only).
pub fn first_bytes_differing(stages: &[Stage]) -> Option<usize> {
    stages.iter().position(|s| !s.same)
}

/// Sub-bricks matched by name (01, C3): pairs of frame indices, and the
/// names only one side has.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Pairing {
    pub matched: Vec<(String, usize, usize)>,
    pub only_a: Vec<String>,
    pub only_b: Vec<String>,
}

pub fn match_bricks(a: &[String], b: &[String]) -> Pairing {
    let mut p = Pairing::default();
    for (i, n) in a.iter().enumerate() {
        match b.iter().position(|m| m == n) {
            Some(j) => p.matched.push((n.clone(), i, j)),
            None => p.only_a.push(n.clone()),
        }
    }
    p.only_b = b.iter().filter(|m| !a.contains(m)).cloned().collect();
    p
}

/// B − A on A's grid (C2, C4); voxels of B are taken nearest in mm when
/// the grids differ. Outside both, 0.
pub fn difference(a: &Volume<f32>, b: &Volume<f32>) -> Volume<f32> {
    let same_grid = a.dims == b.dims && a.affine == b.affine;
    let mut out = Volume::filled(a.dims, a.affine, 0.0f32);
    if same_grid {
        for (o, (x, y)) in out.data.iter_mut().zip(a.data.iter().zip(&b.data)) {
            *o = if x.is_finite() && y.is_finite() { y - x } else { 0.0 };
        }
        return out;
    }
    let Some(to_b) = b.affine.inverse() else {
        return out;
    };
    let [nx, ny, nz] = a.dims.0;
    let [bx, by, bz] = b.dims.0;
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                let w = a.affine.apply([x as f64, y as f64, z as f64]);
                let v = to_b.apply(w);
                let r = [v[0].round(), v[1].round(), v[2].round()];
                if r.iter().any(|c| *c < 0.0)
                    || r[0] >= bx as f64
                    || r[1] >= by as f64
                    || r[2] >= bz as f64
                {
                    continue;
                }
                let i = a.dims.index([x, y, z]);
                let j = b.dims.index([r[0] as u32, r[1] as u32, r[2] as u32]);
                let (p, q) = (a.data[i], b.data[j]);
                if p.is_finite() && q.is_finite() {
                    out.data[i] = q - p;
                }
            }
        }
    }
    out
}

/// One statistic's voxels on either side of `threshold` (03): those only
/// A passes, those only B passes (|value| ≥ threshold), and the largest
/// |B − A|. `diff` is [`difference`] of the two.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Crossing {
    pub name: String,
    pub threshold: f32,
    pub only_a: Vec<usize>,
    pub only_b: Vec<usize>,
    pub max_abs: f32,
}

pub fn crossings(name: &str, a: &Volume<f32>, diff: &Volume<f32>, threshold: f32) -> Crossing {
    let mut c = Crossing { name: name.into(), threshold, ..Default::default() };
    for (i, (&x, &d)) in a.data.iter().zip(&diff.data).enumerate() {
        if !x.is_finite() {
            continue;
        }
        let y = x + d;
        let (pa, pb) = (x.abs() >= threshold, y.abs() >= threshold);
        if pa && !pb {
            c.only_a.push(i);
        } else if pb && !pa {
            c.only_b.push(i);
        }
        if d.abs() > c.max_abs {
            c.max_abs = d.abs();
        }
    }
    c
}

/// The comparison as written beside the difference map (05 · 4 A).
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Report {
    pub a: Prov,
    pub b: Prov,
    pub file: String,
    pub pairing: Pairing,
    pub crossings: Vec<CrossingCount>,
    pub stages: Vec<Stage>,
    /// The first stage whose values, grid or files differ.
    pub first_differing_stage: Option<String>,
    /// The first stage whose bytes differ at all (perhaps metadata only).
    pub first_bytes_differing_stage: Option<String>,
}

/// A crossing as counts, for the report.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct CrossingCount {
    pub name: String,
    pub threshold: f32,
    pub only_a: usize,
    pub only_b: usize,
    pub max_abs: f32,
}

impl From<&Crossing> for CrossingCount {
    fn from(c: &Crossing) -> Self {
        CrossingCount {
            name: c.name.clone(),
            threshold: c.threshold,
            only_a: c.only_a.len(),
            only_b: c.only_b.len(),
            max_abs: c.max_abs,
        }
    }
}

/// Write the difference map and its JSON beside it, neither over a file
/// that is there (as the depth CSV does).
pub fn export(path: &Path, diff: &Volume<f32>, forms: vb_core::nifti::Forms, report: &Report) -> Result<PathBuf, String> {
    let json = path.with_extension("").with_extension("json");
    let json = if path.to_string_lossy().ends_with(".nii.gz") {
        PathBuf::from(path.to_string_lossy().trim_end_matches(".nii.gz").to_string() + ".json")
    } else {
        json
    };
    if path.exists() || json.exists() {
        return Err(format!("{} exists", if path.exists() { path } else { &json }.display()));
    }
    vb_core::nifti::write_volume_in(path, diff, forms).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(report).map_err(|e| e.to_string())?;
    std::fs::write(&json, text).map_err(|e| e.to_string())?;
    Ok(json)
}

/// Whether a file name is a statistics output: `stats.*`, or FFS's own
/// `stageNN.stats-*` (`stage12.stats-reml.task-flanker.nii.gz`, issue #11).
fn is_stats(n: &str) -> bool {
    let rest = match n.strip_prefix("stage") {
        Some(r) => r.trim_start_matches(|c: char| c.is_ascii_digit()).strip_prefix('.').unwrap_or(n),
        None => n,
    };
    rest.starts_with("stats.") || rest.starts_with("stats-")
}

/// The statistics files a PROC run folder holds, relative; REML before
/// OLS, as the final result.
pub fn stats_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = files(dir)
        .into_iter()
        .filter(|r| {
            let n = r.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            is_stats(&n) && (is_nifti(r) || n.ends_with(".HEAD"))
        })
        .collect();
    v.sort_by_key(|r| !r.to_string_lossy().to_ascii_lowercase().contains("reml"));
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use vb_core::{Affine, Dims};

    fn vol(v: &[f32]) -> Volume<f32> {
        Volume { dims: Dims([v.len() as u32, 1, 1]), affine: Affine::from_spacing([1.0; 3]), data: v.to_vec() }
    }

    #[test]
    fn stage_names() {
        assert_eq!(stage_of("stage06.align_runs.r01.nii.gz"), "stage06.align_runs");
        assert_eq!(stage_of("stage02.moco.task-loc.run-02.motion.1D"), "stage02.moco");
        assert_eq!(stage_of("stats.sub-01_REML.nii"), "final");
        assert!(is_stats("stage12.stats-reml.task-flanker.nii.gz"));
        assert!(is_stats("stats.reml.task-flanker.nii.gz"));
        assert!(!is_stats("stage06.align_runs.r01.nii.gz"));
        assert!(!is_stats("stage12.statsfoo.nii"));
    }

    #[test]
    fn bricks_by_name() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let p = match_bricks(&s(&["Full_Fstat", "inc#0_Coef", "inc#0_Tstat"]), &s(&["inc#0_Tstat", "Full_Fstat", "con#0_Tstat"]));
        assert_eq!(p.matched, [("Full_Fstat".into(), 0, 1), ("inc#0_Tstat".into(), 2, 0)]);
        assert_eq!(p.only_a, ["inc#0_Coef"]);
        assert_eq!(p.only_b, ["con#0_Tstat"]);
    }

    #[test]
    fn crossings_count_each_side() {
        // Issue #11: voxels that change sides of |T| = 3.1.
        let a = vol(&[3.0, 3.2, -3.2, 0.0, 5.0]);
        let b = vol(&[3.15, 3.05, -3.0, 0.0, 5.0]);
        let d = difference(&a, &b);
        let c = crossings("T", &a, &d, 3.1);
        assert_eq!(c.only_b, [0]);
        assert_eq!(c.only_a, [1, 2]);
        assert!((c.max_abs - 0.2).abs() < 1e-5);
    }

    #[test]
    fn the_first_stage_that_differs() {
        let root = std::env::temp_dir().join(format!("vb-compare-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        for d in [&a, &b] {
            std::fs::write(d.join("stage01.tshift.txt"), "same").unwrap();
            std::fs::write(d.join("vb_run.json"), if d == &a { "a" } else { "b" }).unwrap();
        }
        let v = vol(&[1.0, 2.0, 3.0]);
        let mut w = v.clone();
        w.data[1] = 2.5;
        vb_core::nifti::write_volume(a.join("stage06.align_runs.r01.nii"), &v).unwrap();
        vb_core::nifti::write_volume(b.join("stage06.align_runs.r01.nii"), &w).unwrap();
        std::fs::write(a.join("stage07.blur.txt"), "x").unwrap();
        let s = stages(&a, &b);
        let names: Vec<_> = s.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["stage01.tshift", "stage06.align_runs", "stage07.blur"], "bookkeeping left out");
        assert!(s[0].same);
        assert_eq!(first_differing(&s), Some(1));
        assert_eq!((s[1].voxels, s[1].max_abs), (1, 0.5));
        assert_eq!(s[2].only_one, 1);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn metadata_alone_is_not_a_result_difference() {
        // Issue #11: stage02's bytes differ (a date in the header and a
        // comment in the motion table) but its numbers don't; stage06's
        // affine moved.
        let root = std::env::temp_dir().join(format!("vb-compare-meta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("stage02.moco.motion.1D"), "# run at 10:00\n0.1 0.2 0.3\n").unwrap();
        std::fs::write(b.join("stage02.moco.motion.1D"), "# run at 11:00\n0.1 0.2 0.3\n").unwrap();
        let v = vol(&[1.0, 2.0, 3.0]);
        vb_core::nifti::write_volume(a.join("stage02.moco.mean.nii"), &v).unwrap();
        vb_core::nifti::write_volume(b.join("stage02.moco.mean.nii"), &v).unwrap();
        // FFS's own compressed outputs: the same values, written at
        // different levels so the bytes differ.
        vb_core::nifti::write_volume(a.join("stage02.moco.max.nii.zst"), &v).unwrap();
        let raw = std::fs::read(a.join("stage02.moco.max.nii.zst")).unwrap();
        let plain = zstd::decode_all(&raw[..]).unwrap();
        std::fs::write(b.join("stage02.moco.max.nii.zst"), zstd::encode_all(&plain[..], 19).unwrap()).unwrap();
        // The same values, a different description in the header.
        let pb = b.join("stage02.moco.mean.nii");
        let mut bytes = std::fs::read(&pb).unwrap();
        bytes[148..152].copy_from_slice(b"note");
        std::fs::write(&pb, bytes).unwrap();
        let mut w = v.clone();
        w.affine.0[0][3] += 0.008;
        vb_core::nifti::write_volume(a.join("stage06.align_runs.r02.nii"), &v).unwrap();
        vb_core::nifti::write_volume(b.join("stage06.align_runs.r02.nii"), &w).unwrap();
        let s = stages(&a, &b);
        assert_eq!(s[0].name, "stage02.moco");
        assert!(!s[0].same && !s[0].result_differs());
        assert_eq!(s[0].metadata_only, 3, "the .nii.zst too");
        assert_eq!(first_bytes_differing(&s), Some(0));
        assert_eq!(first_differing(&s), Some(1));
        assert_eq!(s[1].spatial, 1);
        assert!((s[1].max_affine - 0.008).abs() < 1e-6);
        std::fs::remove_dir_all(&root).ok();
    }
}

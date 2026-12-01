//! Opt-in: every volume reader against other software, on real files.
//!
//! `tools/real-readers/prepare.sh OUT` gathers real files read by NiBabel
//! (Philips PAR/REC, MINC 1, MGH) and a real template (AFNI's TT_N27)
//! written by AFNI, ANTs/ITK (NRRD, MetaImage), MRtrix and FreeSurfer;
//! NiBabel's reading of each is the reference. Then:
//!
//!     VOXELBASE_REAL_READERS=OUT cargo test -p vb-app --test real_readers -- --ignored

use std::collections::HashMap;

use std::path::{Path, PathBuf};

#[test]
#[ignore = "requires fixtures from tools/real-readers/prepare.sh"]
fn readers_agree_with_other_software() {
    let dir =
        PathBuf::from(std::env::var_os("VOXELBASE_REAL_READERS").expect("VOXELBASE_REAL_READERS"));
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_suffix(".txt")
                .map(str::to_string)
        })
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no fixtures in {}", dir.display());
    let mut problems = Vec::new();
    for name in &names {
        let r = Reference::read(&dir, name);
        // The file under test: the source a tool wrote, or the file itself.
        let file = std::fs::read_to_string(dir.join(format!("{name}.src")))
            .map(|s| PathBuf::from(s.trim()))
            .unwrap_or_else(|_| r.path.clone());
        problems.extend(check(name, &file, &r));
        println!("{name}: {} checked against NiBabel", file.display());
    }
    assert!(
        problems.is_empty(),
        "{} problems:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

struct Reference {
    path: PathBuf,
    kind: String,
    shape: [u32; 3],
    frames: usize,
    zooms: [f64; 3],
    affine: [[f64; 4]; 4],
    data: Vec<f32>,
}

impl Reference {
    fn read(dir: &Path, name: &str) -> Self {
        let text = std::fs::read_to_string(dir.join(format!("{name}.txt"))).unwrap();
        let kv: HashMap<&str, &str> = text.lines().filter_map(|l| l.split_once(' ')).collect();
        let nums = |k: &str| -> Vec<f64> {
            kv[k]
                .split_whitespace()
                .map(|v| v.parse().unwrap())
                .collect()
        };
        let s = nums("shape");
        let z = nums("zooms");
        let a = nums("affine");
        let bytes = std::fs::read(dir.join(format!("{name}.f32"))).unwrap();
        Reference {
            path: PathBuf::from(kv["path"]),
            kind: kv["kind"].to_string(),
            shape: [s[0] as u32, s[1] as u32, s[2] as u32],
            frames: nums("frames")[0] as usize,
            zooms: [z[0], z[1], z[2]],
            affine: std::array::from_fn(|i| std::array::from_fn(|j| a[i * 4 + j])),
            data: bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect(),
        }
    }
}

fn check(name: &str, file: &Path, r: &Reference) -> Vec<String> {
    let mut out = Vec::new();
    let frames = vb_app::volumes::frames(file);
    if frames != Some(r.frames) {
        out.push(format!("{name}: {frames:?} frames, NiBabel {}", r.frames));
    }
    let v = match vb_app::volumes::read_frame(file, 0) {
        Ok(v) => v,
        Err(e) => return vec![format!("{name}: not read: {e}")],
    };
    let n = |d: [u32; 3]| d.iter().map(|&x| x as usize).product::<usize>();
    if n(v.dims.0) != n(r.shape) {
        return vec![format!(
            "{name}: grid {:?}, NiBabel {:?}",
            v.dims.0, r.shape
        )];
    }
    let (lo, hi) = r
        .data
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), &x| (a.min(x), b.max(x)));
    // Scaled integers come back as floats in both readers.
    let tol = 1e-4 * (hi - lo).abs().max(1.0);
    if r.kind == "data" {
        // No orientation in the format: same order, same voxel size.
        if v.dims.0 != r.shape {
            out.push(format!(
                "{name}: grid {:?}, NiBabel {:?}",
                v.dims.0, r.shape
            ));
        }
        let s = v.affine.spacing();
        if (0..3).any(|k| (s[k] - r.zooms[k]).abs() > 1e-4) {
            out.push(format!("{name}: voxel size {s:?}, NiBabel {:?}", r.zooms));
        }
        if let Some((i, a, b)) = v
            .data
            .iter()
            .zip(&r.data)
            .enumerate()
            .find(|(_, (a, b))| (*a - *b).abs() > tol)
            .map(|(i, (a, b))| (i, *a, *b))
        {
            out.push(format!("{name}: voxel {i} is {a} here, {b} in NiBabel"));
        }
        return out;
    }
    // Every voxel here, at its world position, is the voxel of NiBabel's
    // grid there with the same value (the axis order may differ).
    let to_theirs = vb_core::Affine(r.affine).inverse().unwrap();
    let [w, h, _] = v.dims.0;
    let [sx, sy, sz] = r.shape;
    for (i, &mine) in v.data.iter().enumerate() {
        let p = [
            (i % w as usize) as f64,
            ((i / w as usize) % h as usize) as f64,
            (i / (w * h) as usize) as f64,
        ];
        let q = to_theirs.apply(v.affine.apply(p));
        let k = q.map(f64::round);
        let inside = (0..3).all(|a| (q[a] - k[a]).abs() < 1e-3)
            && k[0] >= 0.0
            && k[1] >= 0.0
            && k[2] >= 0.0
            && k[0] < sx as f64
            && k[1] < sy as f64
            && k[2] < sz as f64;
        if !inside {
            out.push(format!(
                "{name}: voxel {p:?} lands at {q:?} in NiBabel's grid {:?} (here {:?}, NiBabel {:?})",
                r.shape, v.affine.0, r.affine
            ));
            break;
        }
        let j = k[0] as usize + sx as usize * (k[1] as usize + sy as usize * k[2] as usize);
        if (mine - r.data[j]).abs() > tol {
            out.push(format!(
                "{name}: voxel {p:?} is {mine} here, {} in NiBabel",
                r.data[j]
            ));
            break;
        }
    }
    out
}

/// A BrainVoyager VMR of the Colin27 brain in MNI space
/// (`VOXELBASE_REAL_BV_MNI_VMR`) over AFNI's Colin27 in MNI space
/// (`VOXELBASE_REAL_MNI`, read by the AFNI reader checked above): in
/// world coordinates the two brains overlap, and better than with any
/// axis mirrored.
#[test]
#[ignore = "requires BrainVoyager's and AFNI's Colin27 templates"]
fn an_mni_vmr_lands_on_afnis_mni_template() {
    let vmr = PathBuf::from(
        std::env::var_os("VOXELBASE_REAL_BV_MNI_VMR").expect("VOXELBASE_REAL_BV_MNI_VMR"),
    );
    let mni = PathBuf::from(std::env::var_os("VOXELBASE_REAL_MNI").expect("VOXELBASE_REAL_MNI"));
    let v = vb_app::volumes::read_frame(&vmr, 0).unwrap();
    let n = vb_app::volumes::read_frame(&mni, 0).unwrap();
    let to_n = n.affine.inverse().unwrap();
    let dv = v.dims.0.map(|x| x as usize);
    let dn = n.dims.0.map(|x| x as usize);
    let r_with = |mirror: [f64; 3]| -> (f64, usize) {
        let (mut sx, mut sy, mut sxx, mut syy, mut sxy, mut k) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0f64);
        for z in (0..dv[2]).step_by(2) {
            for y in (0..dv[1]).step_by(2) {
                for x in (0..dv[0]).step_by(2) {
                    let a = v.data[x + dv[0] * (y + dv[1] * z)] as f64;
                    if a <= 0.0 {
                        continue;
                    }
                    let w = v.affine.apply([x as f64, y as f64, z as f64]);
                    let q = to_n.apply([w[0] * mirror[0], w[1] * mirror[1], w[2] * mirror[2]]);
                    let i = q.map(|c| c.round());
                    if (0..3).any(|c| i[c] < 0.0 || i[c] >= dn[c] as f64) {
                        continue;
                    }
                    let b = n.data[i[0] as usize + dn[0] * (i[1] as usize + dn[1] * i[2] as usize)]
                        as f64;
                    sx += a;
                    sy += b;
                    sxx += a * a;
                    syy += b * b;
                    sxy += a * b;
                    k += 1.0;
                }
            }
        }
        let cov = sxy / k - sx / k * sy / k;
        let r = cov / ((sxx / k - (sx / k).powi(2)).sqrt() * (syy / k - (sy / k).powi(2)).sqrt());
        (r, k as usize)
    };
    let (r, k) = r_with([1.0, 1.0, 1.0]);
    println!("VMR {dv:?} over MNI {dn:?}: r = {r:.3} over {k} brain voxels");
    assert!(
        k > 10_000,
        "the VMR's brain mostly falls outside the template ({k} voxels)"
    );
    assert!(
        r > 0.5,
        "the VMR's brain does not land on the template (r = {r:.3})"
    );
    for (axis, m) in [
        ("left-right", [-1.0, 1.0, 1.0]),
        ("front-back", [1.0, -1.0, 1.0]),
        ("up-down", [1.0, 1.0, -1.0]),
    ] {
        let (rm, _) = r_with(m);
        println!("mirrored {axis}: r = {rm:.3}");
        assert!(r > rm, "mirroring {axis} fits better ({rm:.3} > {r:.3})");
    }
}

/// BrainVoyager's maps and surfaces on one subject
/// (`VOXELBASE_REAL_BV_SUBJECT`: a folder with `anat/*.vmr`, `anat/*.srf`,
/// `func/*.vmp`, `func/*.smp`, as in BrainVoyager's NB_GSGData sample): the
/// map grid sits inside the anatomy, the surface lies on the brain, and the
/// surface map has one value per vertex.
#[test]
#[ignore = "requires a BrainVoyager subject with VMR, VMP, SRF and SMP"]
fn brainvoyager_maps_and_surfaces_fit_their_anatomy() {
    let dir = PathBuf::from(
        std::env::var_os("VOXELBASE_REAL_BV_SUBJECT").expect("VOXELBASE_REAL_BV_SUBJECT"),
    );
    let find = |sub: &str, ext: &str| -> PathBuf {
        std::fs::read_dir(dir.join(sub))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)))
            .unwrap_or_else(|| panic!("no .{ext} in {sub}"))
    };
    let anat = vb_core::bv::read_vmr(find("anat", "vmr")).unwrap();
    let to_anat = anat.affine.inverse().unwrap();
    let d = anat.dims.0.map(|x| x as f64);
    let at = |w: [f64; 3]| -> Option<f32> {
        let q = to_anat.apply(w).map(f64::round);
        (0..3).all(|c| q[c] >= 0.0 && q[c] < d[c]).then(|| {
            anat.data
                [q[0] as usize + d[0] as usize * (q[1] as usize + d[1] as usize * q[2] as usize)]
        })
    };
    // VMP: its maps. The first (an omnibus F map) has its strongest values
    // (top 1 %) on the anatomy. Maps are not masked, so weak values fill
    // the whole box; the anatomy is a whole head, so this places the map
    // only roughly (moved 20 mm it is printed, not judged: moving it
    // forward keeps posterior peaks inside the head).
    let vmp = find("func", "vmp");
    let h = vb_core::bv::read_vmp_header(&vmp).unwrap();
    println!("VMP {:?}: {:?}", h.dims.0, h.names);
    assert!(!h.names.is_empty());
    for k in 0..h.names.len() {
        let m = vb_core::bv::read_vmp_map(&vmp, k).unwrap();
        assert!(m.data.iter().all(|v| v.is_finite()) && m.data.iter().any(|v| v.abs() > 0.0));
        if k > 0 {
            continue;
        }
        let [w, hh, _] = m.dims.0.map(|x| x as usize);
        let mut order: Vec<usize> = (0..m.data.len()).collect();
        order.sort_by(|&a, &b| m.data[b].abs().total_cmp(&m.data[a].abs()));
        let top = &order[..m.data.len() / 100];
        let on_brain = |shift: [f64; 3]| {
            top.iter()
                .filter(|&&i| {
                    let p = [(i % w) as f64, ((i / w) % hh) as f64, (i / (w * hh)) as f64];
                    let q = m.affine.apply(p);
                    at([q[0] + shift[0], q[1] + shift[1], q[2] + shift[2]]).is_some_and(|a| a > 0.0)
                })
                .count()
        };
        let here = on_brain([0.0; 3]);
        println!(
            "map 0 {:?}: {here} of the {} strongest voxels over anatomy",
            h.names[0],
            top.len()
        );
        assert!(
            here * 10 >= top.len() * 9,
            "the strongest voxels miss the anatomy"
        );
        for axis in 0..3 {
            for sign in [-1.0, 1.0] {
                let mut s = [0.0; 3];
                s[axis] = 20.0 * sign;
                let moved = on_brain(s);
                println!("  moved {s:?}: {moved}");
            }
        }
    }
    // SRF: vertices on the brain (anatomy around them is not empty).
    let (verts, tris) = vb_core::bv::read_srf(find("anat", "srf")).unwrap();
    let near_brain = verts
        .iter()
        .filter(|v| {
            let c = v.map(f64::from);
            (-1..=1).any(|dx| {
                (-1..=1).any(|dy| {
                    (-1..=1).any(|dz| {
                        at([c[0] + dx as f64, c[1] + dy as f64, c[2] + dz as f64])
                            .is_some_and(|a| a > 0.0)
                    })
                })
            })
        })
        .count();
    println!(
        "SRF: {} vertices, {} triangles, {near_brain} on the brain",
        verts.len(),
        tris.len()
    );
    assert!(
        near_brain * 100 >= verts.len() * 95,
        "only {near_brain} of {} vertices on the brain",
        verts.len()
    );
    assert!(tris.iter().flatten().all(|&i| (i as usize) < verts.len()));
    // SMP: one value per vertex in every map.
    let smp = vb_core::bv::read_smp(find("func", "smp")).unwrap();
    println!(
        "SMP: {:?}",
        smp.iter()
            .map(|(n, v)| (n.as_str(), v.len()))
            .collect::<Vec<_>>()
    );
    assert!(!smp.is_empty());
    for (name, values) in &smp {
        assert_eq!(values.len(), verts.len(), "SMP map {name:?}");
    }
}

/// GIfTI files from NiBabel's test data against NiBabel's reading of them
/// (`tools/real-readers/gifti_reference.py` into `VOXELBASE_REAL_READERS`):
/// vertices, triangles, per-vertex arrays and label tables.
#[test]
#[ignore = "requires fixtures from tools/real-readers/gifti_reference.py"]
fn gifti_agrees_with_nibabel() {
    let dir =
        PathBuf::from(std::env::var_os("VOXELBASE_REAL_READERS").expect("VOXELBASE_REAL_READERS"));
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_suffix(".giftxt")
                .map(str::to_string)
        })
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no GIfTI fixtures in {}", dir.display());
    let f32s = |p: PathBuf| -> Vec<f32> {
        std::fs::read(p)
            .unwrap_or_default()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect()
    };
    let mut problems = Vec::new();
    for name in &names {
        let text = std::fs::read_to_string(dir.join(format!("{name}.giftxt"))).unwrap();
        let path = text.lines().find_map(|l| l.strip_prefix("path ")).unwrap();
        let g = match vb_mesh::gifti::read_gifti(path) {
            Ok(g) => g,
            Err(e) => {
                // A mesh whose triangles point past its vertices is refused
                // here (NiBabel loads it unchecked): fine when it really does.
                let bad = text
                    .lines()
                    .find_map(|l| l.strip_prefix("mesh "))
                    .is_some_and(|m| {
                        let n: usize = m.split_whitespace().next().unwrap().parse().unwrap();
                        std::fs::read(dir.join(format!("{name}.tris.u32")))
                            .unwrap()
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .any(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize >= n)
                    });
                if bad && e.to_string().contains("out of range") {
                    println!("{name}: refused, as its triangles point past its vertices");
                } else {
                    problems.push(format!("{name}: not read: {e}"));
                }
                continue;
            }
        };
        if let Some(m) = text.lines().find_map(|l| l.strip_prefix("mesh ")) {
            let points = f32s(dir.join(format!("{name}.points.f32")));
            let tris: Vec<u32> = std::fs::read(dir.join(format!("{name}.tris.u32")))
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect();
            match &g.mesh {
                None => problems.push(format!("{name}: no mesh, NiBabel {m}")),
                Some(mesh) => {
                    let mine: Vec<f32> = mesh.positions.iter().flatten().copied().collect();
                    let off = mine
                        .iter()
                        .zip(&points)
                        .map(|(a, b)| (a - b).abs())
                        .fold(0.0, f32::max);
                    if mine.len() != points.len() || off > 1e-4 {
                        problems.push(format!(
                            "{name}: vertices differ ({} vs {}, off {off})",
                            mine.len(),
                            points.len()
                        ));
                    }
                    let mt: Vec<u32> = mesh.triangles.iter().flatten().copied().collect();
                    if mt != tris {
                        problems.push(format!("{name}: triangles differ"));
                    }
                }
            }
        }
        let counts: Vec<usize> = text
            .lines()
            .find_map(|l| l.strip_prefix("arrays"))
            .unwrap_or("")
            .split_whitespace()
            .map(|v| v.parse().unwrap())
            .collect();
        let all = f32s(dir.join(format!("{name}.arrays.f32")));
        let mut at = 0;
        if g.arrays.len() != counts.len() {
            problems.push(format!(
                "{name}: {} arrays, NiBabel {}",
                g.arrays.len(),
                counts.len()
            ));
        }
        for (k, (&n, mine)) in counts.iter().zip(&g.arrays).enumerate() {
            let theirs = &all[at..at + n];
            at += n;
            let off = mine
                .iter()
                .zip(theirs)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            if mine.len() != n || off > 1e-5 * theirs.iter().fold(1.0f32, |m, v| m.max(v.abs())) {
                problems.push(format!(
                    "{name}: array {k} differs ({} vs {n} values, off {off})",
                    mine.len()
                ));
            }
        }
        let labels: Vec<(i32, [u8; 3])> = text
            .lines()
            .filter_map(|l| l.strip_prefix("label "))
            .map(|l| {
                let v: Vec<i64> = l.split_whitespace().map(|x| x.parse().unwrap()).collect();
                (v[0] as i32, [v[1] as u8, v[2] as u8, v[3] as u8])
            })
            .collect();
        if g.labels != labels {
            problems.push(format!(
                "{name}: label table differs ({} vs {} entries)",
                g.labels.len(),
                labels.len()
            ));
        }
        println!("{name}: checked");
    }
    assert!(
        problems.is_empty(),
        "{} problems:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

/// CIFTI-2 against NiBabel (`tools/real-readers/cifti_reference.py` into
/// `VOXELBASE_REAL_READERS`): files NiBabel wrote, and Connectome
/// Workbench files (Conte69 32k_fs_LR from NiBabel's nitest-cifti2 data)
/// described by it: every surface structure's first map, vertex by vertex
/// (the medial wall's gaps included), and the label table.
#[test]
#[ignore = "requires fixtures from tools/real-readers/cifti_reference.py"]
fn cifti_agrees_with_nibabels_writer() {
    let dir =
        PathBuf::from(std::env::var_os("VOXELBASE_REAL_READERS").expect("VOXELBASE_REAL_READERS"));
    let mut problems = Vec::new();
    let mut seen = 0;
    let mut kinds: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_str()?.to_string();
            Some(
                n.strip_prefix("cifti-")?
                    .strip_suffix(".cifref")?
                    .to_string(),
            )
        })
        .collect();
    kinds.sort();
    for kind in &kinds {
        let Ok(text) = std::fs::read_to_string(dir.join(format!("cifti-{kind}.cifref"))) else {
            continue;
        };
        seen += 1;
        let path = text.lines().find_map(|l| l.strip_prefix("path ")).unwrap();
        let c = match vb_app::cifti::read(Path::new(path)) {
            Ok(c) => c,
            Err(e) => {
                problems.push(format!("{kind}: not read: {e}"));
                continue;
            }
        };
        let mut lines = text.lines();
        let mut want = Vec::new();
        while let Some(l) = lines.next() {
            if let Some(s) = l.strip_prefix("surface ") {
                let name = s.split_whitespace().next().unwrap().to_string();
                let values: Vec<f32> = lines
                    .next()
                    .unwrap()
                    .strip_prefix("values ")
                    .unwrap()
                    .split_whitespace()
                    .map(|v| v.parse().unwrap())
                    .collect();
                want.push((name, values));
            }
        }
        let names = |v: &[(String, Vec<f32>)]| v.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
        let got: Vec<(String, Vec<f32>)> = c
            .surfaces
            .iter()
            .map(|s| (s.structure.clone(), s.values.clone()))
            .collect();
        if names(&got) != names(&want) {
            problems.push(format!(
                "{kind}: structures {:?}, NiBabel {:?}",
                names(&got),
                names(&want)
            ));
            continue;
        }
        for ((name, mine), (_, theirs)) in got.iter().zip(&want) {
            let same = mine.len() == theirs.len()
                && mine
                    .iter()
                    .zip(theirs)
                    .all(|(a, b)| (a.is_nan() && b.is_nan()) || (a - b).abs() < 1e-6);
            if !same {
                problems.push(format!(
                    "{kind}: {name} values differ ({} vs {} vertices)",
                    mine.len(),
                    theirs.len()
                ));
            }
        }
        let labels: Vec<(i32, [u8; 3])> = text
            .lines()
            .filter_map(|l| l.strip_prefix("label "))
            .map(|l| {
                let v: Vec<i64> = l.split_whitespace().map(|x| x.parse().unwrap()).collect();
                (v[0] as i32, [v[1] as u8, v[2] as u8, v[3] as u8])
            })
            .collect();
        if c.labels != labels {
            problems.push(format!("{kind}: labels {:?}, NiBabel {labels:?}", c.labels));
        }
        println!("{kind}: checked");
    }
    assert!(seen > 0, "no CIFTI fixtures in {}", dir.display());
    assert!(
        problems.is_empty(),
        "{} problems:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

/// BrainVoyager against bvbabel, an independent reader and writer
/// (`tools/real-readers/bv_reference.py` into `VOXELBASE_REAL_READERS`): a
/// real VMR and VMP read by bvbabel, and a VTC bvbabel wrote from a real
/// BOLD run, in RAS order; and every volume in bvbabel's own test data
/// (`bvbabel_testdata.py`), first and last frame. Ours, put in RAS order by our own axis
/// directions, must hold exactly the same values: this checks the data and
/// which way every axis points (left-right included).
#[test]
#[ignore = "requires fixtures from tools/real-readers/bv_reference.py"]
fn brainvoyager_agrees_with_bvbabel() {
    let dir =
        PathBuf::from(std::env::var_os("VOXELBASE_REAL_READERS").expect("VOXELBASE_REAL_READERS"));
    let mut problems = Vec::new();
    let mut seen = 0;
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| {
            let n = e.ok()?.file_name().into_string().ok()?;
            Some(n.strip_prefix("bv-")?.strip_suffix(".bvref")?.to_string())
        })
        .collect();
    names.sort();
    for name in names {
        let text = std::fs::read_to_string(dir.join(format!("bv-{name}.bvref"))).unwrap();
        seen += 1;
        let kv: HashMap<&str, &str> = text.lines().filter_map(|l| l.split_once(' ')).collect();
        let path = Path::new(kv["path"]);
        let shape: Vec<usize> = kv["shape"]
            .split_whitespace()
            .map(|v| v.parse().unwrap())
            .collect();
        let frames: usize = kv["frames"].parse().unwrap();
        let frame: usize = kv["frame"].parse().unwrap();
        let theirs: Vec<f32> = std::fs::read(dir.join(format!("bv-{name}.f32")))
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        if vb_app::volumes::frames(path) != Some(frames) {
            problems.push(format!(
                "{name}: {:?} frames, bvbabel {frames}",
                vb_app::volumes::frames(path)
            ));
        }
        let v = vb_app::volumes::read_frame(path, frame).unwrap();
        let d = v.dims.0.map(|x| x as usize);
        // For each RAS axis: the grid axis that runs along it, and whether
        // it runs forwards.
        let along: [(usize, bool); 3] = std::array::from_fn(|a| {
            let g = (0..3)
                .max_by(|&i, &j| v.affine.0[a][i].abs().total_cmp(&v.affine.0[a][j].abs()))
                .unwrap();
            (g, v.affine.0[a][g] > 0.0)
        });
        let ras_shape: Vec<usize> = (0..3).map(|a| d[along[a].0]).collect();
        if ras_shape != shape {
            problems.push(format!(
                "{name}: in RAS order {ras_shape:?}, bvbabel {shape:?}"
            ));
            continue;
        }
        let mut bad = None;
        'all: for z in 0..shape[2] {
            for y in 0..shape[1] {
                for x in 0..shape[0] {
                    let r = [x, y, z];
                    let mut c = [0; 3];
                    for a in 0..3 {
                        let (g, fwd) = along[a];
                        c[g] = if fwd { r[a] } else { d[g] - 1 - r[a] };
                    }
                    let mine = v.data[c[0] + d[0] * (c[1] + d[1] * c[2])];
                    let t = theirs[x + shape[0] * (y + shape[1] * z)];
                    if (mine - t).abs() > 1e-4 * t.abs().max(1.0) {
                        bad = Some((r, mine, t));
                        break 'all;
                    }
                }
            }
        }
        if let Some((r, mine, t)) = bad {
            problems.push(format!(
                "{name}: RAS voxel {r:?} is {mine} here, {t} in bvbabel"
            ));
        }
        println!("{name}: checked ({shape:?}, frame {frame} of {frames})");
    }
    assert!(seen > 0, "no BrainVoyager fixtures in {}", dir.display());
    assert!(
        problems.is_empty(),
        "{} problems:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

/// Surfaces and surface maps from bvbabel's own test data
/// (`tools/real-readers/bvbabel_testdata.py` into `VOXELBASE_REAL_READERS`):
/// every SRF must have bvbabel's vertices (taken from the BV system to RAS
/// the way ours does) and triangles, every SMP its maps, names and values.
#[test]
#[ignore = "requires fixtures from tools/real-readers/bvbabel_testdata.py"]
fn brainvoyager_surfaces_agree_with_bvbabel() {
    let dir =
        PathBuf::from(std::env::var_os("VOXELBASE_REAL_READERS").expect("VOXELBASE_REAL_READERS"));
    let f32s = |p: PathBuf| -> Vec<f32> {
        std::fs::read(p)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect()
    };
    let mut problems = Vec::new();
    let mut seen = 0;
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".meshref") || n.ends_with(".smpref"))
        .collect();
    files.sort();
    for file in files {
        seen += 1;
        let text = std::fs::read_to_string(dir.join(&file)).unwrap();
        let kv: HashMap<&str, &str> = text.lines().filter_map(|l| l.split_once(' ')).collect();
        let path = Path::new(kv["path"]);
        let stem = file.rsplit_once('.').unwrap().0;
        let count = |k: &str| kv[k].parse::<usize>().unwrap();
        if file.ends_with(".meshref") {
            let (verts, tris) = vb_core::bv::read_srf(path).unwrap();
            if verts.len() != count("vertices") || tris.len() != count("triangles") {
                problems.push(format!(
                    "{stem}: {} vertices, {} triangles here; bvbabel {} and {}",
                    verts.len(),
                    tris.len(),
                    count("vertices"),
                    count("triangles")
                ));
                continue;
            }
            let m = vb_core::bv::system_to_ras();
            let xyz = f32s(dir.join(format!("{stem}.xyz.f32")));
            let worst = verts
                .iter()
                .zip(xyz.as_chunks::<3>().0)
                .map(|(mine, t)| {
                    let r = m.apply(t.map(f64::from));
                    (0..3)
                        .map(|a| (mine[a] as f64 - r[a]).abs())
                        .fold(0.0, f64::max)
                })
                .fold(0.0, f64::max);
            if worst > 1e-3 {
                problems.push(format!("{stem}: vertices off by up to {worst} mm"));
            }
            let theirs: Vec<u32> = std::fs::read(dir.join(format!("{stem}.tri.u32")))
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| u32::from_le_bytes(*b))
                .collect();
            if tris.as_flattened() != theirs.as_slice() {
                problems.push(format!("{stem}: triangles differ"));
            }
            println!("{stem}: checked ({} vertices)", verts.len());
        } else {
            let maps = vb_core::bv::read_smp(path).unwrap();
            let names: Vec<&str> = kv["names"].split('\t').collect();
            let mine: Vec<&str> = maps.iter().map(|(n, _)| n.as_str()).collect();
            if mine != names {
                problems.push(format!("{stem}: maps {mine:?}, bvbabel {names:?}"));
                continue;
            }
            let theirs = f32s(dir.join(format!("{stem}.f32")));
            let nv = count("vertices");
            for (k, (name, values)) in maps.iter().enumerate() {
                if values.as_slice() != &theirs[k * nv..(k + 1) * nv] {
                    problems.push(format!("{stem}: map {k} ({name}) values differ"));
                }
            }
            println!("{stem}: checked ({} maps)", maps.len());
        }
    }
    assert!(
        seen > 0,
        "no BrainVoyager surface fixtures in {}",
        dir.display()
    );
    assert!(
        problems.is_empty(),
        "{} problems:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

//! How a volume layer is read on the surfaces (board SurfStats 07): the
//! volume never moves; each vertex's white and pial points are carried to
//! the volume's space and read there. P0 the same anatomy (read as they
//! are), P1 a template through the anatomy's way to MNI, P2 a registration
//! file, P4 a template surface on a template volume (≈). No way: the
//! surface does not read it (decisions 8 A, 9 A), unless asked.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use vb_core::Affine;

use crate::i18n::tr;
use crate::meshes::MeshLayer;
use crate::space::Space;

/// A point of the anatomy's world → the layer's world.
pub type Carry = Arc<dyn Fn([f64; 3]) -> Option<[f64; 3]> + Send + Sync>;

/// The way found.
#[derive(Clone)]
pub enum Route {
    /// Read the points as they are; `approx`: only roughly the same space.
    Same { approx: bool },
    /// Through `file`.
    Through { file: PathBuf, approx: bool, carry: Carry },
}

/// What was found: the way (None: the surface does not read the layer),
/// the row's last words, and the hover's.
#[derive(Clone)]
pub struct RouteCheck {
    pub route: Option<Route>,
    pub words: String,
    pub why: String,
}

impl RouteCheck {
    fn none(words: &str, why: String) -> RouteCheck {
        RouteCheck {
            route: None,
            words: words.to_string(),
            why,
        }
    }

    fn same(approx: bool, words: &str, why: String) -> RouteCheck {
        RouteCheck {
            route: Some(Route::Same { approx }),
            words: words.to_string(),
            why,
        }
    }

    /// The file read through, for the cache key.
    pub fn file(&self) -> Option<&Path> {
        match &self.route {
            Some(Route::Through { file, .. }) => Some(file),
            _ => None,
        }
    }
}

/// A grid: its size and voxel → world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub dims: [u32; 3],
    pub affine: Affine,
}

impl Grid {
    fn centre(&self) -> [f64; 3] {
        self.affine.apply(self.dims.map(|d| (f64::from(d) - 1.0) / 2.0))
    }

    /// World extent along each axis (mm).
    fn extent(&self) -> [f64; 3] {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for c in 0..8 {
            let v: [f64; 3] = std::array::from_fn(|a| if (c >> a) & 1 == 1 { f64::from(self.dims[a]) - 1.0 } else { 0.0 });
            let p = self.affine.apply(v);
            for a in 0..3 {
                lo[a] = lo[a].min(p[a]);
                hi[a] = hi[a].max(p[a]);
            }
        }
        std::array::from_fn(|a| hi[a] - lo[a])
    }

    fn same_as(&self, o: &Grid) -> bool {
        self.dims == o.dims && (0..3).all(|r| (0..4).all(|c| (self.affine.0[r][c] - o.affine.0[r][c]).abs() < 1e-3))
    }
}

/// P0: whether the FreeSurfer surfaces were made on this anatomy: the
/// reconstruction volume in their trailer sits where the image does
/// (centres < 2 mm apart, the same extent within a fifth). Err: why not.
/// Ok without a FreeSurfer reference (nothing to check against).
pub fn mesh_on_anatomy(meshes: &[MeshLayer], base: &Grid) -> Result<(), String> {
    let Some(g) = meshes.iter().filter(|m| m.placed()).find_map(|m| m.reference) else {
        return Ok(());
    };
    let rec = Grid {
        dims: g.dims.0,
        affine: g.vox_to_scanner,
    };
    let (a, b) = (rec.centre(), base.centre());
    let d = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    let (ea, eb) = (rec.extent(), base.extent());
    let similar = (0..3).all(|k| (ea[k] - eb[k]).abs() <= 0.2 * ea[k].max(eb[k]).max(1.0));
    if d < 2.0 && similar {
        Ok(())
    } else {
        Err(format!(
            "{} {d:.1} mm{}",
            tr(
                "网格的重建体积和底图不是同一个解剖像：中心差",
                "The surfaces were not made on this image: their reconstruction volume's centre is off by"
            ),
            if similar { "" } else { tr("，范围也不一样", ", and its extent differs") }
        ))
    }
}

/// The T1 an ffs work folder aligned everything to (`stage09.anat_head`,
/// the input voxel for voxel), for a layer ffs wrote from stage 10 on:
/// its final runs and statistics, on the warpmaster grid, which keeps
/// that T1's world however it was cropped. None outside an ffs folder.
pub fn ffs_anatomy(layer: &Path) -> Option<(PathBuf, Grid)> {
    let name = layer.file_name()?.to_str()?;
    let stage: u32 = name.strip_prefix("stage")?.get(..2)?.parse().ok()?;
    if stage < 10 {
        return None;
    }
    let anat = layer.parent()?.join("stage09.anat_head.nii.gz");
    let h = vb_core::nifti::read_header(&anat).ok()?;
    Some((anat, Grid { dims: h.dims.0, affine: h.affine }))
}

/// FreeSurfer surfaces with a reconstruction volume, made on `anat`.
fn mesh_made_on(meshes: &[MeshLayer], anat: &Grid) -> bool {
    meshes.iter().any(|m| m.placed() && m.reference.is_some()) && mesh_on_anatomy(meshes, anat).is_ok()
}

/// The space of the surfaces (their files say it, as SpaceCheck reads).
fn mesh_space(meshes: &[MeshLayer]) -> Space {
    let m = meshes.iter().filter(|m| m.placed()).collect::<Vec<_>>();
    if m.iter().any(|m| m.reference.is_some()) {
        return m
            .iter()
            .map(|m| crate::space::of_path(&m.path))
            .find(|s| matches!(s, Space::Template(_)))
            .unwrap_or(Space::Native(None));
    }
    m.iter()
        .map(|m| crate::space::of_path(&m.path))
        .find(|s| *s != Space::Unknown)
        .unwrap_or(Space::Unknown)
}

fn is_mni(s: &Space) -> bool {
    matches!(s, Space::Template(t) if {
        let t = t.to_ascii_lowercase();
        t.starts_with("mni") || t.starts_with("icbm")
    })
}

/// The layer is on the anatomy's own grid or says it is in its space
/// (`space-T1w`, `space-anat`, a FreeSurfer `mri/` volume).
fn on_anatomy(layer: Option<&Path>, grid: &Grid, base: &Grid) -> bool {
    if grid.same_as(base) {
        return true;
    }
    let Some(p) = layer else { return false };
    let name = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let stem = name.split('.').next().unwrap_or("");
    let says = stem.split('_').find_map(|e| e.strip_prefix("space-"));
    if says.is_some_and(|s| matches!(s, "t1w" | "t2w" | "anat" | "orig" | "fsnative")) {
        return true;
    }
    p.parent().and_then(|d| d.file_name()).is_some_and(|d| d == "mri")
}

/// Everything the way depends on.
pub struct Ask<'a> {
    pub base: Option<&'a Path>,
    pub base_space: &'a Space,
    pub base_grid: Grid,
    pub layer: Option<&'a Path>,
    pub layer_space: &'a Space,
    pub layer_grid: Grid,
    pub meshes: &'a [MeshLayer],
    /// "仍然叠上" for this pair.
    pub anyway: bool,
}

/// The way a layer is read on the surfaces (07).
pub fn route(a: &Ask) -> RouteCheck {
    if a.anyway {
        return RouteCheck::same(
            false,
            tr("仍然叠上", "shown anyway"),
            tr("按扫描仪坐标叠上，只对这一对。", "Read at scanner coordinates, for this pair only.").into(),
        );
    }
    let mesh = mesh_space(a.meshes);
    let no_way = tr("没有路", "no way");
    match mesh {
        // P4: a template surface reads a template volume, roughly.
        Space::Template(t) => {
            if is_mni(a.layer_space) {
                return RouteCheck::same(
                    true,
                    "≈",
                    format!(
                        "{t} {}",
                        tr(
                            "大致在 MNI305，不完全是 MNI152：读得出，但只是大致。",
                            "is roughly MNI305, not quite MNI152: read, but only roughly."
                        )
                    ),
                );
            }
            return RouteCheck::none(
                no_way,
                format!("{t} {}", tr("是模板表面，不读本人的体积。", "is a template surface: it does not read a subject's volume.")),
            );
        }
        // P5: a plain mesh says nothing of where it is.
        Space::Unknown => {
            return RouteCheck::none(
                tr("未核实", "unverified"),
                tr(
                    "这个网格没说它在哪个空间（OBJ、STL、不说空间的 GIfTI）：不读统计。",
                    "This mesh does not say its space (OBJ, STL, a GIfTI that says none): no statistics on it.",
                )
                .into(),
            );
        }
        Space::Native(_) => {}
    }
    if let Err(why) = mesh_on_anatomy(a.meshes, &a.base_grid) {
        // The base is an ffs output: on the T1 the surfaces were made on
        // when ffs's record of it is (SurfFfs 02 A).
        let ffs = a.base.and_then(ffs_anatomy).is_some_and(|(_, g)| mesh_made_on(a.meshes, &g));
        if !ffs {
            return RouteCheck::none(tr("网格不在这张底图上", "surfaces not on this image"), why);
        }
    }
    // P1: a template volume, through the anatomy's way to MNI.
    if is_mni(a.layer_space) {
        let to = a.base.and_then(crate::atlas::find_to_mni).map(Arc::new);
        return match to {
            Some(t) => {
                let name = file_label(&t.file);
                let approx = t.affine_only;
                let words = format!("{} {name}{}", tr("经", "via"), if approx { " ≈" } else { "" });
                let why = format!("{}", t.file.display());
                let carry: Carry = {
                    let t = t.clone();
                    Arc::new(move |p| t.apply(p))
                };
                RouteCheck {
                    route: Some(Route::Through {
                        file: t.file.clone(),
                        approx,
                        carry,
                    }),
                    words,
                    why,
                }
            }
            None => RouteCheck::none(
                no_way,
                tr(
                    "这张图在 MNI 里，底图旁找不到到 MNI 的变换（fMRIPrep 的 xfm.h5、FreeSurfer 的 talairach.xfm）。",
                    "This map is in MNI, and next to the image there is no way to MNI (fMRIPrep's xfm.h5, FreeSurfer's talairach.xfm).",
                )
                .into(),
            ),
        };
    }
    if let Space::Template(t) = a.layer_space {
        return RouteCheck::none(no_way, format!("{t}: {}", tr("没有到本人的路。", "no way to the subject.")));
    }
    if let (Space::Native(Some(x)), Space::Native(Some(y))) = (a.base_space, a.layer_space)
        && x != y
    {
        return RouteCheck::none(tr("不同被试", "other subject"), format!("{y} ≠ {x}"));
    }
    // P0: on the anatomy itself.
    if on_anatomy(a.layer, &a.layer_grid, &a.base_grid) {
        return RouteCheck::same(false, "", String::new());
    }
    // An ffs output: already on the T1 ffs recorded (SurfFfs 01 A).
    if let Some((anat, g)) = a.layer.and_then(ffs_anatomy)
        && (g.same_as(&a.base_grid) || mesh_made_on(a.meshes, &g))
    {
        return RouteCheck::same(
            false,
            "ffs → T1w",
            format!("{} {}", tr("ffs 已把它配准到", "ffs aligned it to"), anat.display()),
        );
    }
    // P2: a registration file to the anatomy.
    if let Some(p) = a.layer
        && let Some(r) = find_registration(p, &a.layer_grid, a.meshes, &a.base_grid)
    {
        return r;
    }
    RouteCheck::none(
        tr("未配准到 T1w", "not registered to T1w"),
        tr(
            "和底图同一被试，但不是同一个参考像，旁边也没有配准文件（from-boldref_to-T1w、.lta、register.dat、.aff12.1D）：切片照画，表面不读。",
            "Same subject as the image but not the same reference, and no registration file beside it (from-boldref_to-T1w, .lta, register.dat, .aff12.1D): the slices draw it, the surfaces do not read it.",
        )
        .into(),
    )
}

fn file_label(p: &Path) -> String {
    let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    // fMRIPrep names are long: the part that says what it is.
    if n.ends_with("_xfm.h5") {
        return "xfm.h5".into();
    }
    if n.contains("from-") && n.ends_with("_xfm.txt") {
        return n
            .split('_')
            .filter(|e| e.starts_with("from-") || e.starts_with("to-"))
            .collect::<Vec<_>>()
            .join("_");
    }
    n
}

fn lps(p: [f64; 3]) -> [f64; 3] {
    [-p[0], -p[1], p[2]]
}

fn numbers(text: &str) -> Vec<f64> {
    text.split(|c: char| c.is_whitespace() || c == ',')
        .filter_map(|t| t.parse::<f64>().ok())
        .collect()
}

fn affine12(n: &[f64]) -> Option<Affine> {
    (n.len() >= 12).then(|| {
        Affine([
            [n[0], n[1], n[2], n[3]],
            [n[4], n[5], n[6], n[7]],
            [n[8], n[9], n[10], n[11]],
            [0.0, 0.0, 0.0, 1.0],
        ])
    })
}

/// An ITK affine text file (fMRIPrep's `from-boldref_to-T1w…_xfm.txt`):
/// the point map it holds, in LPS.
pub fn read_itk_txt(text: &str) -> Option<Affine> {
    let line = |k: &str| text.lines().find_map(|l| l.trim().strip_prefix(k).map(numbers));
    let p = line("Parameters:")?;
    let f = line("FixedParameters:").unwrap_or_default();
    if p.len() != 12 {
        return None;
    }
    let c = if f.len() >= 3 { [f[0], f[1], f[2]] } else { [0.0; 3] };
    let m = [[p[0], p[1], p[2]], [p[3], p[4], p[5]], [p[6], p[7], p[8]]];
    let off: [f64; 3] = std::array::from_fn(|r| p[9 + r] + c[r] - (0..3).map(|k| m[r][k] * c[k]).sum::<f64>());
    Some(Affine([
        [m[0][0], m[0][1], m[0][2], off[0]],
        [m[1][0], m[1][1], m[1][2], off[1]],
        [m[2][0], m[2][1], m[2][2], off[2]],
        [0.0, 0.0, 0.0, 1.0],
    ]))
}

/// A FreeSurfer LTA read: the RAS → RAS map from its source to its
/// destination, and both volumes' sizes.
pub type Lta = (Affine, Option<[u32; 3]>, Option<[u32; 3]>);

/// Read a FreeSurfer LTA.
pub fn read_lta(text: &str) -> Option<Lta> {
    let kind = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("type").map(|r| numbers(r.trim_start_matches([' ', '=']))))
        .and_then(|n| n.first().copied())
        .unwrap_or(1.0) as i32;
    // The matrix follows "1 4 4".
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let at = lines.iter().position(|l| numbers(l) == [1.0, 4.0, 4.0])?;
    let m: Vec<f64> = lines[at + 1..at + 5].iter().flat_map(|l| numbers(l)).collect();
    if m.len() < 16 {
        return None;
    }
    let mat = Affine([
        [m[0], m[1], m[2], m[3]],
        [m[4], m[5], m[6], m[7]],
        [m[8], m[9], m[10], m[11]],
        [0.0, 0.0, 0.0, 1.0],
    ]);
    // A volume info block: its vox → RAS and size.
    let block = |head: &str| -> Option<(Affine, [u32; 3])> {
        let i = lines.iter().position(|l| l.starts_with(head))?;
        let get = |k: &str| {
            lines[i + 1..]
                .iter()
                .take(12)
                .find_map(|l| l.strip_prefix(k).map(|r| numbers(r.trim_start_matches([' ', '=']))))
        };
        let dims = get("volume")?;
        let vs = get("voxelsize")?;
        let (x, y, z, c) = (get("xras")?, get("yras")?, get("zras")?, get("cras")?);
        if dims.len() < 3 || vs.len() < 3 || x.len() < 3 || y.len() < 3 || z.len() < 3 || c.len() < 3 {
            return None;
        }
        let mm: [[f64; 3]; 3] = std::array::from_fn(|r| [x[r] * vs[0], y[r] * vs[1], z[r] * vs[2]]);
        let p0: [f64; 3] = std::array::from_fn(|r| c[r] - (0..3).map(|k| mm[r][k] * dims[k] / 2.0).sum::<f64>());
        Some((
            Affine([
                [mm[0][0], mm[0][1], mm[0][2], p0[0]],
                [mm[1][0], mm[1][1], mm[1][2], p0[1]],
                [mm[2][0], mm[2][1], mm[2][2], p0[2]],
                [0.0, 0.0, 0.0, 1.0],
            ]),
            [dims[0] as u32, dims[1] as u32, dims[2] as u32],
        ))
    };
    let src = block("src volume info");
    let dst = block("dst volume info");
    let ras = if kind == 0 {
        // Voxel → voxel: through both volumes' geometry.
        let (s, d) = (src?, dst?);
        d.0.compose(mat).compose(s.0.inverse()?)
    } else {
        mat
    };
    Some((ras, src.map(|s| s.1), dst.map(|d| d.1)))
}

/// FreeSurfer's tkregister vox → RAS of a grid.
fn tkr(g: &Grid) -> Affine {
    let col = |c: usize| (0..3).map(|r| g.affine.0[r][c].powi(2)).sum::<f64>().sqrt();
    let (dx, dy, dz) = (col(0), col(1), col(2));
    let [nx, ny, nz] = g.dims.map(f64::from);
    Affine([
        [-dx, 0.0, 0.0, dx * nx / 2.0],
        [0.0, 0.0, dz, -dz * nz / 2.0],
        [0.0, -dy, 0.0, dy * ny / 2.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

/// A registration file beside the layer (P2), as the way from the
/// anatomy's points to the layer's.
fn find_registration(layer: &Path, grid: &Grid, meshes: &[MeshLayer], base: &Grid) -> Option<RouteCheck> {
    let dir = layer.parent()?;
    let name = layer.file_name()?.to_string_lossy().to_string();
    let ents: Vec<&str> = name.split(['_', '.']).filter(|e| e.contains('-')).collect();
    let mut dirs = vec![dir.to_path_buf()];
    if let Some(up) = dir.parent() {
        dirs.push(up.to_path_buf());
    }
    let mut files: Vec<PathBuf> = dirs
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|rd| rd.flatten().map(|e| e.path()))
        .filter(|p| p.is_file())
        .collect();
    // The ones sharing most of the layer's entities first.
    let shared = |p: &Path| {
        let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        ents.iter().filter(|e| n.contains(*e)).count()
    };
    files.sort_by_key(|p| std::cmp::Reverse(shared(p)));
    let via = |file: &Path, approx: bool, carry: Carry| RouteCheck {
        words: format!("{} {}", tr("经", "via"), file_label(file)),
        why: format!("{}", file.display()),
        route: Some(Route::Through {
            file: file.to_path_buf(),
            approx,
            carry,
        }),
    };
    for f in &files {
        let n = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let read = || std::fs::read_to_string(f).ok();
        // fMRIPrep: from-boldref_to-T1w maps T1w points to the bold's (ITK, LPS).
        if n.contains("from-boldref_to-T1w") && n.ends_with("_xfm.txt") {
            let Some(m) = read().as_deref().and_then(read_itk_txt) else {
                continue;
            };
            return Some(via(f, false, Arc::new(move |p| Some(lps(m.apply(lps(p)))))));
        }
        if n.ends_with(".lta") {
            let Some((ras, src, dst)) = read().as_deref().and_then(read_lta) else {
                continue;
            };
            // Source → destination; the layer is the one of its size.
            let m = if dst == Some(grid.dims) && src != Some(grid.dims) {
                ras
            } else {
                let Some(i) = ras.inverse() else { continue };
                i
            };
            return Some(via(f, false, Arc::new(move |p| Some(m.apply(p)))));
        }
        if n == "register.dat" || n.ends_with(".register.dat") || n.ends_with("_register.dat") {
            let Some(text) = read() else { continue };
            let nums: Vec<f64> = text.lines().skip(4).take(4).flat_map(numbers).collect();
            let Some(r) = affine12(&nums) else { continue };
            // Anatomy tkRAS → the layer's tkRAS.
            let shift = meshes
                .iter()
                .find_map(|m| m.reference)
                .map(|g| {
                    let (a, b) = (g.vox_to_scanner.apply([0.0; 3]), g.vox_to_tkr.apply([0.0; 3]));
                    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
                })
                .unwrap_or_else(|| base.centre());
            let Some(inv) = tkr(grid).inverse() else { continue };
            let to = grid.affine.compose(inv).compose(r);
            return Some(via(
                f,
                false,
                Arc::new(move |p| Some(to.apply([p[0] - shift[0], p[1] - shift[1], p[2] - shift[2]]))),
            ));
        }
        // ffs's own matrices (stageNN.…) are already applied to what it
        // wrote; never read them again.
        let ffs_own = n.strip_prefix("stage").is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()));
        if n.ends_with(".aff12.1D") && !ffs_own {
            let Some(text) = read() else { continue };
            let rows: Vec<Vec<f64>> = text
                .lines()
                .filter(|l| !l.trim_start().starts_with('#'))
                .map(numbers)
                .filter(|v| v.len() >= 12)
                .collect();
            // One row a volume is motion, not a registration.
            let [row] = rows.as_slice() else { continue };
            let Some(m) = affine12(row) else {
                continue;
            };
            // AFNI maps base → source (DICOM order): the anatomy as base;
            // an anat2epi matrix the other way.
            let low = n.to_ascii_lowercase();
            let m = if low.contains("anat2") || low.starts_with("anat_al") {
                let Some(i) = m.inverse() else { continue };
                i
            } else {
                m
            };
            return Some(via(f, false, Arc::new(move |p| Some(lps(m.apply(lps(p)))))));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_files_read() {
        let itk = "#Insight Transform File V1.0\nTransform: AffineTransform_double_3_3\nParameters: 1 0 0 0 1 0 0 0 1 2 3 4\nFixedParameters: 0 0 0\n";
        let m = read_itk_txt(itk).unwrap();
        assert_eq!(m.apply([0.0; 3]), [2.0, 3.0, 4.0]);
        let lta = "type      = 1 # LINEAR_RAS_TO_RAS\nnxforms   = 1\nmean      = 0.0 0.0 0.0\nsigma     = 1.0\n1 4 4\n1 0 0 5\n0 1 0 0\n0 0 1 0\n0 0 0 1\nsrc volume info\nvalid = 1\nfilename = epi.nii\nvolume = 64 64 30\nvoxelsize = 3 3 3\nxras   = -1 0 0\nyras   = 0 1 0\nzras   = 0 0 1\ncras   = 0 0 0\ndst volume info\nvalid = 1\nfilename = T1.mgz\nvolume = 256 256 256\nvoxelsize = 1 1 1\nxras   = -1 0 0\nyras   = 0 0 -1\nzras   = 0 1 0\ncras   = 0 0 0\n";
        let (ras, src, dst) = read_lta(lta).unwrap();
        assert_eq!(ras.apply([0.0; 3]), [5.0, 0.0, 0.0]);
        assert_eq!((src, dst), (Some([64, 64, 30]), Some([256, 256, 256])));
    }

    #[test]
    fn ffs_outputs_are_on_the_t1_it_recorded_and_its_matrices_are_not_read() {
        let dir = std::env::temp_dir().join(format!("vb-ffs-route-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let anat = vb_core::Volume::<f32>::filled(vb_core::Dims([8, 6, 8]), Affine::IDENTITY, 0.0);
        vb_core::nifti::write_volume(dir.join("stage09.anat_head.nii.gz"), &anat).unwrap();
        let (_, g) = ffs_anatomy(&dir.join("stage12.stats-ols.task-x.nii.gz")).unwrap();
        assert_eq!(g.dims, [8, 6, 8]);
        assert!(ffs_anatomy(&dir.join("stage02.moco.task-x_mean.nii.zst")).is_none());
        assert!(ffs_anatomy(&dir.join("sub-01_task-x_bold.nii.gz")).is_none());
        // A motion file (a row a volume) and ffs's own matrix: no way.
        std::fs::write(dir.join("stage09.anat.aff12.1D"), "1 0 0 5 0 1 0 0 0 0 1 0\n").unwrap();
        std::fs::write(dir.join("moco.task-x.aff12.1D"), "1 0 0 0 0 1 0 0 0 0 1 0\n1 0 0 1 0 1 0 0 0 0 1 0\n").unwrap();
        let other = Grid { dims: [2, 2, 2], affine: Affine::IDENTITY };
        assert!(find_registration(&dir.join("stage12.stats-ols.task-x.nii.gz"), &other, &[], &g).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_grid_is_on_the_anatomy_by_itself_or_by_its_name() {
        let g = Grid {
            dims: [10, 10, 10],
            affine: Affine::IDENTITY,
        };
        let other = Grid {
            dims: [5, 5, 5],
            affine: Affine::IDENTITY,
        };
        assert!(on_anatomy(None, &g, &g));
        assert!(!on_anatomy(None, &other, &g));
        assert!(on_anatomy(Some(Path::new("/d/sub-01_space-T1w_desc-x_stat.nii.gz")), &other, &g));
        assert!(!on_anatomy(Some(Path::new("/d/sub-01_task-a_bold.nii.gz")), &other, &g));
    }
}

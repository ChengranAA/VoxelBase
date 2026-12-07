//! Depth profiles (board "Depth", P3 · DEPTH): how a map's values change
//! from the WM border to the CSF border in one piece of cortex.
//!
//! The piece is an ROI when the crosshair is inside one (a mask layer),
//! else the patch of layered grey matter around the crosshair grown
//! through grey matter only, within a radius: unlike a sphere it does not
//! jump across a sulcus to the opposite bank. Values are taken before any
//! display threshold. Each layer of the field is one bin: mean, standard
//! error and voxel count.

use std::collections::VecDeque;

use vb_core::{Affine, Volume, Voxel};
use vb_layers::LayerField;

/// One depth bin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bin {
    /// Layer number, 1 next to the WM border.
    pub layer: u16,
    /// Bin centre on the 0 (WM) … 1 (CSF) axis.
    pub depth: f32,
    pub mean: f64,
    /// Standard error of the mean (0 with fewer than two voxels).
    pub se: f64,
    pub n: usize,
}

/// Where the profile is taken.
#[derive(Debug, Clone, PartialEq)]
pub enum Region {
    /// Voxels of a mask layer equal to its value at the crosshair.
    Roi { name: String, value: f32 },
    /// Grey matter connected to the crosshair within this radius (mm).
    Patch { radius_mm: f64 },
}

/// Layered voxels of `field` (on the grid `affine`) for `region`, by
/// layer (index 0 = layer 1). `roi` gives the mask layer's volume for a
/// [`Region::Roi`].
pub fn region_voxels(
    field: &LayerField,
    affine: &Affine,
    center: [f64; 3],
    region: &Region,
    roi: Option<&Volume<f32>>,
) -> Vec<Vec<Voxel>> {
    let n = field.params().layers as usize;
    let mut out = vec![Vec::new(); n];
    let push = |out: &mut Vec<Vec<Voxel>>, v: Voxel| {
        let l = field.layer(v) as usize;
        if (1..=n).contains(&l) {
            out[l - 1].push(v);
        }
    };
    let d = field.dims().0;
    match region {
        Region::Roi { value, .. } => {
            let Some(mask) = roi else {
                return out;
            };
            let to_mask = mask.affine.inverse().map(|m| m.compose(*affine));
            let Some(to_mask) = to_mask else {
                return out;
            };
            let md = mask.dims.0;
            for z in 0..d[2] {
                for y in 0..d[1] {
                    for x in 0..d[0] {
                        let v = [x, y, z];
                        if field.layer(v) == 0 {
                            continue;
                        }
                        let q = to_mask
                            .apply([x as f64, y as f64, z as f64])
                            .map(|c| c.round());
                        if (0..3).all(|a| q[a] >= 0.0 && q[a] < md[a] as f64)
                            && mask.get(q.map(|c| c as u32)) == *value
                        {
                            push(&mut out, v);
                        }
                    }
                }
            }
        }
        Region::Patch { radius_mm } => {
            let Some(inv) = affine.inverse() else {
                return out;
            };
            let r2 = radius_mm * radius_mm;
            let near = |v: Voxel| {
                let w = affine.apply(v.map(|c| c as f64));
                (0..3).map(|a| (w[a] - center[a]).powi(2)).sum::<f64>() <= r2
            };
            // Start at the layered voxel nearest the crosshair (it may sit
            // just outside the grey matter).
            let c = inv.apply(center);
            let sp = affine.spacing();
            let reach = [0, 1, 2].map(|a| (radius_mm / sp[a]).ceil() as i64);
            let mut seed: Option<(f64, Voxel)> = None;
            for z in (c[2].round() as i64 - reach[2]).max(0)
                ..=(c[2].round() as i64 + reach[2]).min(d[2] as i64 - 1)
            {
                for y in (c[1].round() as i64 - reach[1]).max(0)
                    ..=(c[1].round() as i64 + reach[1]).min(d[1] as i64 - 1)
                {
                    for x in (c[0].round() as i64 - reach[0]).max(0)
                        ..=(c[0].round() as i64 + reach[0]).min(d[0] as i64 - 1)
                    {
                        let v = [x as u32, y as u32, z as u32];
                        if field.layer(v) == 0 {
                            continue;
                        }
                        let w = affine.apply([x as f64, y as f64, z as f64]);
                        let dist: f64 = (0..3).map(|a| (w[a] - center[a]).powi(2)).sum();
                        if dist <= r2 && seed.is_none_or(|(b, _)| dist < b) {
                            seed = Some((dist, v));
                        }
                    }
                }
            }
            let Some((_, seed)) = seed else {
                return out;
            };
            // Grow through layered voxels (26-neighbourhood) inside the
            // radius.
            let idx = |v: Voxel| {
                (v[2] as usize * d[1] as usize + v[1] as usize) * d[0] as usize + v[0] as usize
            };
            let mut seen = std::collections::HashSet::new();
            let mut queue = VecDeque::from([seed]);
            seen.insert(idx(seed));
            while let Some(v) = queue.pop_front() {
                push(&mut out, v);
                for dz in -1i64..=1 {
                    for dy in -1i64..=1 {
                        for dx in -1i64..=1 {
                            let q = [v[0] as i64 + dx, v[1] as i64 + dy, v[2] as i64 + dz];
                            if (0..3).any(|a| q[a] < 0 || q[a] >= d[a] as i64) {
                                continue;
                            }
                            let q = q.map(|c| c as u32);
                            if field.layer(q) != 0 && near(q) && seen.insert(idx(q)) {
                                queue.push_back(q);
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

/// The profile of `value` (a voxel of the field's grid → the map's value
/// there, `None` outside the map) over `region` (by layer).
pub fn profile(region: &[Vec<Voxel>], value: impl Fn(Voxel) -> Option<f32>) -> Vec<Bin> {
    let n = region.len().max(1);
    region
        .iter()
        .enumerate()
        .map(|(k, vs)| {
            let xs: Vec<f64> = vs
                .iter()
                .filter_map(|&v| value(v))
                .filter(|x| x.is_finite())
                .map(f64::from)
                .collect();
            let m = xs.len();
            let mean = if m == 0 {
                0.0
            } else {
                xs.iter().sum::<f64>() / m as f64
            };
            let se = if m < 2 {
                0.0
            } else {
                let var = xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (m - 1) as f64;
                (var / m as f64).sqrt()
            };
            Bin {
                layer: k as u16 + 1,
                depth: (k as f32 + 0.5) / n as f32,
                mean,
                se,
                n: m,
            }
        })
        .collect()
}

/// Whether a volume reads as a mask or label map (an ROI): every sampled
/// value a whole number, few distinct values, some of them non-zero.
pub fn is_mask(v: &Volume<f32>) -> bool {
    let mut distinct = std::collections::BTreeSet::new();
    let step = (v.data.len() / 20_000).max(1);
    for &x in v.data.iter().step_by(step) {
        if !x.is_finite() || x.fract() != 0.0 {
            return false;
        }
        distinct.insert(x as i64);
        if distinct.len() > 64 {
            return false;
        }
    }
    distinct.iter().any(|&x| x != 0)
}

/// `depth,mean,se,n` lines, one per bin, for each named series. A bin
/// with no voxels leaves mean and se empty: 0 would read as a value.
pub fn csv(series: &[(String, Vec<Bin>)]) -> String {
    let mut out = String::from("series,layer,depth,mean,se,n\n");
    for (name, bins) in series {
        for b in bins {
            let (mean, se) = if b.n == 0 { (String::new(), String::new()) } else { (b.mean.to_string(), b.se.to_string()) };
            out.push_str(&format!(
                "{},{},{:.4},{},{},{}\n",
                name.replace(',', ";"),
                b.layer,
                b.depth,
                mean,
                se,
                b.n
            ));
        }
    }
    out
}

/// How a profile was taken, for the JSON beside its CSV (issue #12): the
/// CSV alone cannot tell two profiles apart.
pub struct Settings<'a> {
    pub image: Option<&'a std::path::Path>,
    /// The segmentation the layers come from.
    pub labels: Option<&'a std::path::Path>,
    pub params: vb_layers::LayerParams,
    pub region: &'a Region,
    /// The file an ROI's mask was read from (issue #24: two masks of one
    /// name are told apart by their file and its digest).
    pub roi_file: Option<&'a std::path::Path>,
    /// The crosshair, scanner mm.
    pub seed: [f64; 3],
    /// Each series: its name and the file it was read from.
    pub series: Vec<(String, Option<std::path::PathBuf>)>,
}

/// A file's SHA-256, hex.
fn sha256(path: &std::path::Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path).ok()?;
    Some(Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect())
}

/// The settings as JSON.
pub fn sidecar(s: &Settings) -> serde_json::Value {
    use serde_json::json;
    let path = |p: Option<&std::path::Path>| p.map(|p| p.to_string_lossy().to_string());
    let region = match s.region {
        Region::Roi { name, value } => json!({
            "kind": "roi",
            "mask": name,
            "value": value,
            "file": path(s.roi_file),
            "sha256": s.roi_file.and_then(sha256),
        }),
        Region::Patch { radius_mm } => json!({ "kind": "patch", "radius_mm": radius_mm }),
    };
    let method = match s.params.method {
        vb_layers::Method::Equidistant => "equidistant",
        vb_layers::Method::Equivolume => "equivolume",
    };
    json!({
        "image": path(s.image),
        "coordinate_space": "scanner RAS mm of the image (its NIfTI sform/qform)",
        "seed_mm": s.seed,
        "region": region,
        "layers": {
            "method": method,
            "count": s.params.layers,
            "max_thickness_mm": s.params.max_thickness_mm,
            "segmentation": path(s.labels),
        },
        "series": s.series.iter().map(|(n, f)| json!({ "name": n, "file": path(f.as_deref()) })).collect::<Vec<_>>(),
        "columns": "series, layer (1 next to the WM border), depth (0 WM … 1 CSF), mean, se, n (voxels)",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vb_core::{Dims, LabelSource};
    use vb_layers::LayerParams;

    /// A slab cortex along x: x 2–3 WM border (2), 4–11 GM (3), 12 CSF
    /// border (1); and a second "bank" at x 15–22 GM beyond a CSF gap.
    struct Slabs(Dims);
    impl LabelSource for Slabs {
        fn dims(&self) -> Dims {
            self.0
        }
        fn label(&self, v: Voxel) -> u16 {
            match v[0] {
                2..=3 => 2,
                4..=11 => 3,
                12..=13 => 1,
                14 => 0,
                15 => 1,
                16..=22 => 3,
                23..=24 => 2,
                _ => 0,
            }
        }
    }

    #[test]
    fn a_patch_keeps_to_its_bank_and_bins_by_depth() {
        let dims = Dims([26, 12, 12]);
        let mut field = LayerField::new(dims, Affine::IDENTITY, LayerParams::default());
        field.compute_all(&Slabs(dims));
        let n = field.params().layers as usize;
        let region = region_voxels(
            &field,
            &Affine::IDENTITY,
            [8.0, 6.0, 6.0],
            &Region::Patch { radius_mm: 12.0 },
            None,
        );
        let all: Vec<Voxel> = region.iter().flatten().copied().collect();
        assert!(!all.is_empty());
        assert!(
            all.iter().all(|v| v[0] <= 13),
            "never the other bank: {:?}",
            all.iter().map(|v| v[0]).max()
        );
        // A map rising with depth (x): the profile rises from WM to CSF.
        let p = profile(&region, |v| Some(v[0] as f32));
        assert_eq!(p.len(), n);
        let filled: Vec<&Bin> = p.iter().filter(|b| b.n > 0).collect();
        assert!(filled.len() >= 3);
        assert!(filled.windows(2).all(|w| w[1].mean >= w[0].mean), "{p:?}");
        // An ROI mask covering y < 6 only.
        let mut mask = Volume::filled(dims, Affine::IDENTITY, 0.0f32);
        for z in 0..12 {
            for y in 0..6 {
                for x in 0..26 {
                    mask.set([x, y, z], 4.0);
                }
            }
        }
        assert!(is_mask(&mask));
        let roi = region_voxels(
            &field,
            &Affine::IDENTITY,
            [8.0, 2.0, 6.0],
            &Region::Roi {
                name: "roi".into(),
                value: 4.0,
            },
            Some(&mask),
        );
        let roi: Vec<Voxel> = roi.into_iter().flatten().collect();
        assert!(!roi.is_empty() && roi.iter().all(|v| v[1] < 6));
        let text = csv(&[("z".into(), p)]);
        assert!(text.starts_with("series,layer,depth,mean,se,n\nz,1,"));
        // The settings beside it tell two profiles apart (issue #12).
        let params = vb_layers::LayerParams { layers: 6, method: vb_layers::Method::Equivolume, ..field.params() };
        let j = sidecar(&Settings {
            image: Some(std::path::Path::new("/d/sub-01_T1w.nii.gz")),
            labels: Some(std::path::Path::new("/d/rim.nii.gz")),
            params,
            region: &Region::Patch { radius_mm: 10.0 },
            roi_file: None,
            seed: [1.0, 2.0, 3.0],
            series: vec![("z".into(), Some("/d/z.nii.gz".into()))],
        });
        assert_eq!(j["layers"]["method"], "equivolume");
        assert_eq!(j["layers"]["count"], 6);
        assert_eq!(j["region"]["radius_mm"], 10.0);
        assert_eq!(j["seed_mm"][2], 3.0);
        assert_eq!(j["layers"]["segmentation"], "/d/rim.nii.gz");
        // Two ROIs of one name from two folders (issue #24).
        let dir = std::env::temp_dir().join(format!("vb-depth-roi-{}", std::process::id()));
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let (fa, fb) = (a.join("mask.nii"), b.join("mask.nii"));
        std::fs::write(&fa, b"ten").unwrap();
        std::fs::write(&fb, b"fifteen").unwrap();
        let roi = Region::Roi { name: "mask".into(), value: 1.0 };
        let side = |f: &std::path::Path| {
            sidecar(&Settings {
                image: None,
                labels: None,
                params,
                region: &roi,
                roi_file: Some(f),
                seed: [0.0; 3],
                series: vec![],
            })
        };
        let (ja, jb) = (side(&fa), side(&fb));
        assert_ne!(ja, jb);
        assert_eq!(ja["region"]["file"], fa.to_string_lossy().as_ref());
        assert_eq!(ja["region"]["sha256"].as_str().map(str::len), Some(64));
        assert_ne!(ja["region"]["sha256"], jb["region"]["sha256"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

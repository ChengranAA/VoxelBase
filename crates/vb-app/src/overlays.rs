//! Image layers over the underlay while browsing (HANDOFF §7.21, board
//! Layers): statistical maps with an AFNI-style threshold, their p and q at
//! that threshold, clusters that follow the threshold, and the value of
//! every layer at the crosshair. UI-free; the shell draws the layer card,
//! the 01 LAYERS and 02 CLUSTER pages from this.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use vb_core::{IntensitySource, Volume};
use vb_render::{Edge, OverlayMap, OverlayStyle, Sign};

/// What the values of a layer are, for the threshold readout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stat {
    /// z scores: p and q are shown.
    Z,
    /// t scores (shown like z: the degrees of freedom are not in the file).
    T,
    /// Correlations: |r|, no p.
    R,
    /// Any other values.
    Plain,
    /// Whole-number counts (how many runs cover a voxel): `N ≥ 1`, no p.
    Count,
}

impl Stat {
    /// Guess from the file name (`zstat1`, `tstat`, `_corr`) and the range.
    pub fn guess(name: &str, range: (f32, f32)) -> Stat {
        let n = name.to_ascii_lowercase();
        if n.contains("zstat") || n.contains("zscore") || n.contains("_z.") || n.ends_with("_z") {
            Stat::Z
        } else if n.contains("tstat") || n.contains("_t.") {
            Stat::T
        } else if n.contains("corr") || (range.0 >= -1.0 && range.1 <= 1.0) {
            Stat::R
        } else if n.contains("stat") || range.0 < 0.0 {
            Stat::Z
        } else {
            Stat::Plain
        }
    }

    /// Symbol before the threshold: `Z ≥`, `T ≥`, `|r| ≥`, `≥`.
    pub fn symbol(self) -> &'static str {
        match self {
            Stat::Z => "Z",
            Stat::T => "T",
            Stat::R => "|R|",
            Stat::Plain => "V",
            Stat::Count => "N",
        }
    }

    /// The kind word on the layer card and the layer table.
    pub fn kind(self) -> &'static str {
        match self {
            Stat::Count => "count",
            _ => "stat",
        }
    }

    /// The threshold as shown: counts as the smallest whole number that
    /// passes it.
    pub fn show_threshold(self, t: f32) -> String {
        match self {
            Stat::R => format!("{t:.2}"),
            Stat::Count => format!("{}", (t.ceil().max(0.0)) as i64),
            _ => format!("{t:.1}"),
        }
    }

    /// Threshold step for T / ⇧T and − +.
    pub fn step(self) -> f32 {
        match self {
            Stat::R => 0.05,
            Stat::Count => 1.0,
            _ => 0.1,
        }
    }
}

/// One cluster of supra-threshold voxels.
#[derive(Debug, Clone, PartialEq)]
pub struct Cluster {
    pub voxels: usize,
    /// Signed peak value.
    pub peak: f32,
    /// Peak position, world mm.
    pub at: [f64; 3],
}

/// Clusters cached for (threshold bits, sign, smallest size).
type ClusterCache = Option<(u32, Sign, usize, Arc<Vec<Cluster>>)>;
/// The voxels of clusters of at least the smallest size (1, else 0),
/// cached for (threshold bits, sign, smallest size).
type KeptCache = Option<(u32, Sign, usize, Arc<Volume<f32>>)>;

/// What to draw for a layer: its volume and look, and, with a layer
/// hanging under it, that layer's volume, threshold and sign, read at every
/// pixel (board ThreshOn; as AFNI's THR ON).
#[derive(Clone)]
pub struct Drawn {
    pub volume: Arc<Volume<f32>>,
    pub style: OverlayStyle,
    pub cut: Option<DrawnCut>,
}

#[derive(Clone)]
pub struct DrawnCut {
    pub volume: Arc<Volume<f32>>,
    pub threshold: f32,
    pub sign: Sign,
    pub mask: bool,
    /// The layer's own clusters (MIN): coloured as without a cut.
    pub own: bool,
}

impl Drawn {
    pub fn overlay(&self) -> vb_render::Overlay<'_> {
        vb_render::Overlay {
            source: &*self.volume,
            style: self.style,
            cut: self.cut.as_ref().map(|c| vb_render::Cut {
                source: &*c.volume,
                threshold: c.threshold,
                sign: c.sign,
                sampling: if c.mask {
                    vb_render::Sampling::Nearest
                } else {
                    self.style.sampling
                },
                own: c.own,
            }),
        }
    }

    /// Something that changes whenever what is drawn does (3D caches).
    pub fn key(&self) -> usize {
        let mut k = Arc::as_ptr(&self.volume) as usize;
        if let Some(c) = &self.cut {
            k ^= (Arc::as_ptr(&c.volume) as usize).rotate_left(17)
                ^ (c.threshold.to_bits() as usize).rotate_left(5)
                ^ c.sign as usize;
        }
        k
    }
}

/// One overlay layer.
pub struct Layer {
    pub name: String,
    pub path: Option<PathBuf>,
    pub volume: Arc<Volume<f32>>,
    pub style: OverlayStyle,
    pub visible: bool,
    /// The current subject has no such file (a recipe layer): kept in the
    /// list, not drawn.
    pub missing: bool,
    pub stat: Stat,
    /// Finite min and max.
    pub range: (f32, f32),
    /// Voxels with a finite, non-zero value (the number of tests for q).
    tests: usize,
    clusters: Mutex<ClusterCache>,
}

impl Layer {
    pub fn new(name: String, path: Option<PathBuf>, volume: Volume<f32>) -> Layer {
        let range = volume.range();
        let range = if range.0.is_finite() {
            range
        } else {
            (0.0, 0.0)
        };
        let stat = Stat::guess(&name, range);
        let tests = volume
            .data
            .iter()
            .filter(|v| v.is_finite() && **v != 0.0)
            .count();
        let peak = range.0.abs().max(range.1.abs()).max(1e-6);
        let (threshold, max) = match stat {
            Stat::R => (0.3f32.min(peak * 0.5), 1.0f32.min(peak)),
            Stat::Plain => (peak * 0.25, peak),
            Stat::Count => (0.5, peak),
            Stat::Z | Stat::T => (3.1f32.min(peak * 0.5), peak.max(3.2)),
        };
        let style = OverlayStyle {
            threshold,
            max,
            map: if stat == Stat::R {
                OverlayMap::Coolwarm
            } else {
                OverlayMap::Hot
            },
            sign: if range.0 < 0.0 {
                Sign::Both
            } else {
                Sign::Positive
            },
            // Hard and in blocks, as AFNI and ffs open (board ThreshMore
            // 03 B).
            edge: Edge::Hard,
            sampling: vb_render::Sampling::Nearest,
            ..OverlayStyle::default()
        };
        Layer {
            name,
            path,
            volume: Arc::new(volume),
            style,
            visible: true,
            missing: false,
            stat,
            range,
            tests,
            clusters: Mutex::new(None),
            kept: Mutex::new(None),
            by: By::Stat,
            range_mode: Range::Auto,
            min_cluster: 0,
            frames: crate::volumes::numbered(1),
            frame: 0,
            dof: None,
            on: None,
            follows: true,
            was: None,
            mix: 1.0,
        }
    }

    /// Read a NIfTI file (its first frame) as a layer.
    pub fn open(path: &Path) -> Result<Layer, String> {
        // An AFNI statistics dataset shows its statistic sub-brick.
        let frame = if vb_core::volfmt::detect(path) == Some(vb_core::volfmt::Format::Afni) {
            crate::volumes::stat_frame(path)
        } else {
            0
        };
        let volume = crate::volumes::read_frame(path, frame)?;
        let file = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().to_string());
        let name = vb_core::nifti::file_stem(&file)
            .map(str::to_string)
            .or_else(|| file.rsplit_once('.').map(|(s, _)| s.to_string()))
            .unwrap_or_else(|| file.clone());
        Ok(Layer::new(name, Some(path.to_path_buf()), volume))
    }

    /// Value at world position `p` (nearest voxel), if inside the grid.
    pub fn value_at(&self, p: [f64; 3]) -> Option<f32> {
        let inv = self.volume.affine.inverse()?;
        let v = inv.apply(p).map(|x| x.round());
        let d = self.volume.dims.0;
        if (0..3).any(|a| v[a] < 0.0 || v[a] >= d[a] as f64) {
            return None;
        }
        Some(self.volume.value(v.map(|x| x as u32)))
    }

    /// Raise (`steps` > 0) or lower the threshold.
    pub fn nudge_threshold(&mut self, steps: i32) {
        let step = self.stat.step();
        let t = (self.style.threshold + step * steps as f32).max(0.0);
        self.style.threshold = (t / step).round() * step;
        if self.style.max <= self.style.threshold {
            self.style.max = self.style.threshold + step;
        }
    }

    /// Two-sided (Sign::Both) or one-sided p of the threshold, for z (and
    /// t, as z).
    pub fn p(&self) -> Option<f64> {
        if !matches!(self.stat, Stat::Z | Stat::T) {
            return None;
        }
        let tail = 0.5 * erfc(self.style.threshold as f64 / std::f64::consts::SQRT_2);
        Some(match self.style.sign {
            Sign::Both => 2.0 * tail,
            _ => tail,
        })
    }

    /// Benjamini–Hochberg q at the threshold: p × tests / voxels shown.
    pub fn q(&self) -> Option<f64> {
        let p = self.p()?;
        let shown = self.volume.data.iter().filter(|&&v| self.supra(v)).count();
        Some((p * self.tests as f64 / shown.max(1) as f64).min(1.0))
    }

    fn supra(&self, v: f32) -> bool {
        v.is_finite() && self.style.sign.allows(v) && v.abs() >= self.style.threshold
    }

    /// Clusters at the current threshold and sign (face-connected, one
    /// sign each), largest first. Cached until the threshold or sign
    /// changes.
    pub fn clusters(&self) -> Arc<Vec<Cluster>> {
        let key = (self.style.threshold.to_bits(), self.style.sign, self.min_cluster);
        let mut cache = self.clusters.lock().unwrap();
        if let Some((t, s, m, c)) = &*cache
            && (*t, *s, *m) == key
        {
            return c.clone();
        }
        let (_, mut found) = self.find_clusters();
        found.retain(|c| c.voxels >= self.min_cluster);
        found.sort_by(|a, b| {
            b.voxels
                .cmp(&a.voxels)
                .then(b.peak.abs().total_cmp(&a.peak.abs()))
        });
        let found = Arc::new(found);
        *cache = Some((key.0, key.1, key.2, found.clone()));
        found
    }

    /// The voxels in clusters of at least `min_cluster` voxels: 1, else 0.
    pub fn kept(&self) -> Arc<Volume<f32>> {
        let key = (self.style.threshold.to_bits(), self.style.sign, self.min_cluster);
        let mut cache = self.kept.lock().unwrap();
        if let Some((t, s, m, v)) = &*cache
            && (*t, *s, *m) == key
        {
            return v.clone();
        }
        let (labels, found) = self.find_clusters();
        let big: Vec<bool> = found.iter().map(|c| c.voxels >= self.min_cluster).collect();
        let data = labels
            .iter()
            .map(|&l| if l > 0 && big[l as usize - 1] { 1.0 } else { 0.0 })
            .collect();
        let v = Arc::new(Volume {
            dims: self.volume.dims,
            affine: self.volume.affine,
            data,
        });
        *cache = Some((key.0, key.1, key.2, v.clone()));
        v
    }

    /// Every voxel's cluster (1-based index into the list, 0 for none)
    /// and the clusters in the order found.
    fn find_clusters(&self) -> (Vec<u32>, Vec<Cluster>) {
        let [w, h, d] = self.volume.dims.0.map(|x| x as usize);
        let data = &self.volume.data;
        let mut label = vec![0u32; data.len()];
        let mut out = Vec::new();
        let mut stack = Vec::new();
        for start in 0..data.len() {
            if label[start] > 0 || !self.supra(data[start]) {
                continue;
            }
            let positive = data[start] > 0.0;
            let id = out.len() as u32 + 1;
            label[start] = id;
            stack.push(start);
            let (mut n, mut peak, mut at) = (0usize, 0.0f32, start);
            while let Some(i) = stack.pop() {
                n += 1;
                if data[i].abs() > peak.abs() {
                    peak = data[i];
                    at = i;
                }
                let (x, y, z) = (i % w, (i / w) % h, i / (w * h));
                let mut visit = |j: usize| {
                    if label[j] == 0 && self.supra(data[j]) && (data[j] > 0.0) == positive {
                        label[j] = id;
                        stack.push(j);
                    }
                };
                if x > 0 {
                    visit(i - 1);
                }
                if x + 1 < w {
                    visit(i + 1);
                }
                if y > 0 {
                    visit(i - w);
                }
                if y + 1 < h {
                    visit(i + w);
                }
                if z > 0 {
                    visit(i - w * h);
                }
                if z + 1 < d {
                    visit(i + w * h);
                }
            }
            let v = [at % w, (at / w) % h, at / (w * h)].map(|c| c as f64);
            out.push(Cluster {
                voxels: n,
                peak,
                at: self.volume.affine.apply(v),
            });
        }
        (label, out)
    }
}

    /// The overlay for the renderer.
    pub fn overlay(&self) -> vb_render::Overlay<'_> {
        vb_render::Overlay {
            source: &*self.volume,
            style: self.style,
        }
    }
}

/// Complementary error function (Numerical Recipes erfcc, |error| < 1.2e-7).
pub fn erfc(x: f64) -> f64 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.5 * z);
    let r = t
        * (-z * z - 1.265_512_23
            + t * (1.000_023_68
                + t * (0.374_091_96
                    + t * (0.096_784_18
                        + t * (-0.186_288_06
                            + t * (0.278_868_07
                                + t * (-1.135_203_98
                                    + t * (1.488_515_87
                                        + t * (-0.822_152_23 + t * 0.170_872_77)))))))))
            .exp();
    if x >= 0.0 { r } else { 2.0 - r }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vb_core::{Affine, Dims};

    fn blobs() -> Volume<f32> {
        let dims = Dims([20, 20, 10]);
        let mut v = Volume {
            dims,
            affine: Affine::IDENTITY,
            data: vec![0.5; dims.len()],
        };
        // A 3×3×3 positive blob peaking at 6 and a 2×2×1 negative one.
        for z in 2..5 {
            for y in 2..5 {
                for x in 2..5 {
                    v.set([x, y, z], 4.0);
                }
            }
        }
        v.set([3, 3, 3], 6.0);
        for (x, y) in [(10, 10), (11, 10), (10, 11), (11, 11)] {
            v.set([x, y, 5], -3.5);
        }
        v
    }

    #[test]
    fn a_hung_layer_cuts_the_one_above() {
        // Colour: 2 everywhere; cut: blobs (z 4–6 in a cube, −3.5 apart).
        let dims = Dims([20, 20, 10]);
        let colour = Volume {
            dims,
            affine: Affine::IDENTITY,
            data: vec![2.0; dims.len()],
        };
        let mut list = vec![
            Layer::new("cope1".into(), None, colour),
            Layer::new("zstat1".into(), None, blobs()),
        ];
        list[1].style.threshold = 3.0;
        list[1].style.sign = Sign::Positive;
        assert_eq!(hang(&mut list, 1, 0, false), Some(0));
        assert_eq!(list.len(), 1);
        let d = list[0].drawn();
        let cut = d.cut.as_ref().expect("cut by zstat1");
        assert_eq!((cut.threshold, cut.sign), (3.0, Sign::Positive));
        assert_eq!(list[0].cut_at([3.0, 3.0, 3.0]), Some((6.0, true)), "inside the positive blob");
        assert_eq!(list[0].cut_at([10.0, 10.0, 5.0]), Some((-3.5, false)), "negative blob: + only");
        assert_eq!(list[0].cut_at([15.0, 15.0, 8.0]), Some((0.5, false)), "below threshold");
        // Both signs: the negative blob stays too.
        list[0].cutter_mut().style.sign = Sign::Both;
        assert_eq!(list[0].cut_at([10.0, 10.0, 5.0]), Some((-3.5, true)));
        // Out again: right under, drawn as itself.
        assert_eq!(unhang(&mut list, 0, false), Some(1));
        assert!(list[0].on.is_none() && list[1].name == "zstat1");
        assert!(list[0].drawn().cut.is_none());
        // A layer goes under itself only as a copy.
        assert!(!can_hang(&list, 0, 0, false));
        assert_eq!(hang(&mut list, 1, 1, true), Some(1));
        assert_eq!(list.len(), 2);
        assert!(list[1].drawn().cut.is_some());
        // Taken out, a copy of the same file goes away (here no file: kept).
        list[1].path = Some("cope1.nii".into());
        list[1].on.as_mut().unwrap().path = Some("cope1.nii".into());
        assert_eq!(unhang(&mut list, 1, false), None);
        assert_eq!(list.len(), 2);
        assert!(list[1].on.is_none());
    }

    #[test]
    fn p_and_q_follow_the_threshold() {
        let mut l = Layer::new("zstat1".into(), None, blobs());
        assert_eq!(l.stat, Stat::Z);
        assert_eq!(l.style.sign, Sign::Both);
        assert!(
            (l.style.threshold - 3.0).abs() < 1e-6,
            "{}",
            l.style.threshold
        );
        l.style.threshold = 1.96;
        assert!((l.p().unwrap() - 0.05).abs() < 1e-3);
        l.style.sign = Sign::Positive;
        assert!((l.p().unwrap() - 0.025).abs() < 1e-3);
        let q = l.q().unwrap();
        assert!(q > l.p().unwrap() && q <= 1.0);
        l.nudge_threshold(3);
        assert!(
            (l.style.threshold - 2.3).abs() < 1e-5,
            "{}",
            l.style.threshold
        );
    }

    #[test]
    fn clusters_split_by_sign_and_follow_the_threshold() {
        let mut l = Layer::new("zstat1".into(), None, blobs());
        l.style.threshold = 3.1;
        let c = l.clusters();
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].voxels, 27);
        assert_eq!(c[0].peak, 6.0);
        assert_eq!(c[0].at, [3.0, 3.0, 3.0]);
        assert_eq!(c[1].voxels, 4);
        assert_eq!(c[1].peak, -3.5);
        l.style.sign = Sign::Positive;
        assert_eq!(l.clusters().len(), 1);
        l.style.threshold = 5.0;
        assert_eq!(l.clusters()[0].voxels, 1);
        assert_eq!(l.value_at([3.0, 3.0, 3.0]), Some(6.0));
        assert_eq!(l.value_at([-5.0, 3.0, 3.0]), None);
    }

    #[test]
    fn erfc_matches_known_values() {
        assert!((erfc(0.0) - 1.0).abs() < 1e-7);
        assert!((erfc(1.0) - 0.157_299_207).abs() < 1e-6);
        assert!((erfc(-1.0) - 1.842_700_793).abs() < 1e-6);
    }

    #[test]
    fn counts_read_as_whole_numbers() {
        assert_eq!(Stat::Count.kind(), "count");
        assert_eq!(Stat::Z.kind(), "stat");
        assert_eq!(Stat::Count.symbol(), "N");
        assert_eq!(Stat::Count.show_threshold(0.5), "1");
        assert_eq!(Stat::Count.show_threshold(2.0), "2");
        assert_eq!(Stat::R.show_threshold(0.3), "0.30");
        assert_eq!(Stat::Z.show_threshold(3.1), "3.1");
    }
}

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
    /// t scores: p from their degrees of freedom when the file gives
    /// them, else as z (shown ≈, board ColorMaps T1).
    T,
    /// F statistics: p only from the file's degrees of freedom.
    F,
    /// Correlations: |r|, no p.
    R,
    /// Any other values.
    Plain,
    /// Whole-number counts (how many runs cover a voxel): `N ≥ 1`, no p.
    Count,
}

impl Stat {
    /// Guess from the file name (`zstat1`, `tstat`, `spmT_0001`, `_corr`)
    /// and the range. A name that says no statistic is plain values, even
    /// with "stat" in it or values below zero (issue #4: a tSNR
    /// `…_statmap` is not a Z): no p, no q.
    pub fn guess(name: &str, range: (f32, f32)) -> Stat {
        let n = name.to_ascii_lowercase();
        if n.contains("zstat") || n.contains("zscore") || n.contains("_z.") || n.ends_with("_z") {
            Stat::Z
        } else if n.contains("tstat") || n.contains("_t.") || n.starts_with("spmt_") {
            Stat::T
        } else if n.contains("fstat") || n.contains("_f.") || n.starts_with("spmf_") {
            Stat::F
        } else if n.contains("corr") || (range.0 >= -1.0 && range.1 <= 1.0) {
            Stat::R
        } else {
            Stat::Plain
        }
    }

    /// Symbol before the threshold: `Z ≥`, `T ≥`, `|r| ≥`, `≥`.
    pub fn symbol(self) -> &'static str {
        match self {
            Stat::Z => "Z",
            Stat::T => "T",
            Stat::F => "F",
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

/// The threshold a map named `name` with values in `range` opens with
/// (a surface statistic gets the volume layer's).
pub fn automatic_threshold(name: &str, range: (f32, f32)) -> f32 {
    Layer::automatic(Stat::guess(name, range), range).0
}

/// What the threshold is set by (board ThreshMore 02 BY): the statistic
/// itself, its p, or its q. Only z and t have p and q.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum By {
    #[default]
    Stat,
    P,
    Q,
}

/// Where the colours run (board ThreshMore 02 RANGE): from the threshold
/// to MAX, from 0 to MAX whatever the threshold (±, as a symmetric range
/// in AFNI), or between two fixed values that stay across frames.
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Range {
    #[default]
    Auto,
    Zero,
    Fixed(f32, f32),
}

/// A typed threshold (board ThreshMore 04): a value of the statistic, or a
/// p or q (`p .001`, `p<0.001`, `q 1e-2`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Typed {
    Value(f32),
    P(f64),
    Q(f64),
}

/// Read a typed threshold; None when it is not one.
pub fn parse_threshold(text: &str) -> Option<Typed> {
    let t = text.trim().to_ascii_lowercase();
    let (kind, rest) = match t.chars().next()? {
        c @ ('p' | 'q') => (Some(c), &t[1..]),
        'z' | 't' => (None, &t[1..]),
        _ => (None, &t[..]),
    };
    let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || "<>=≤≥".contains(c));
    let v: f64 = rest.trim().parse().ok()?;
    if !v.is_finite() {
        return None;
    }
    match kind {
        Some(_) if !(v > 0.0 && v < 1.0) => None,
        Some('p') => Some(Typed::P(v)),
        Some(_) => Some(Typed::Q(v)),
        None if v >= 0.0 => Some(Typed::Value(v as f32)),
        None => None,
    }
}

/// A p or q as written on the card: `.0010`, `.0500`, `1e-5`.
pub fn show_p(p: f64) -> String {
    if p >= 0.000_05 {
        let s = format!("{p:.4}");
        s.trim_start_matches('0').to_string()
    } else {
        format!("{p:.0e}")
    }
}

/// How a layer looks beyond its threshold, sign and map (board
/// ThreshMore), as a folder remembers it per file.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Look {
    pub by: By,
    pub range: Range,
    /// "hard", "linear" or "quad".
    pub edge: String,
    pub outline: bool,
    pub min: usize,
    /// "block", "smooth" or "auto".
    pub grid: String,
    /// The colour map's key (`OverlayMap::key`); empty: the layer's own.
    pub map: String,
    pub reverse: bool,
    /// 0: continuous; else that many blocks (board ColorMaps 03).
    pub bands: u8,
    /// None: the layer's own (0.9).
    pub opacity: Option<f32>,
    /// Only the edge where the layer crosses its threshold (ColorMaps T6).
    pub edges: bool,
    /// How clusters join (6, 18); 0: the default, 26 (board ClusterJoin).
    pub join: u8,
}

/// One cluster of supra-threshold voxels.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cluster {
    pub voxels: usize,
    /// Signed peak value.
    pub peak: f32,
    /// Peak position, world mm.
    pub at: [f64; 3],
    /// On a surface (board SurfStats 05 A): cortical area (mm², on the
    /// mid-thickness), corrected α, hemisphere, the peak vertex (mesh,
    /// vertex), and the area MIN by α asks of its hemisphere.
    pub area: Option<f64>,
    pub alpha: Option<f64>,
    pub hemi: Option<String>,
    pub vertex: Option<(usize, u32)>,
    pub need: Option<f64>,
}

impl Cluster {
    /// Whether MIN keeps it: by the area its hemisphere's table asks for
    /// at α, else by voxels.
    pub fn big_enough(&self, min_voxels: usize) -> bool {
        match self.need {
            Some(n) => self.area.unwrap_or(0.0) >= n,
            None => self.voxels >= min_voxels,
        }
    }
}

/// Clusters cached for (threshold bits, sign, smallest size, the region
/// limited to).
type ClusterCache = Option<(u32, Sign, usize, usize, Arc<Vec<Cluster>>)>;
/// The voxels of clusters of at least the smallest size (1, else 0),
/// cached for (threshold bits, sign, smallest size, the region limited to).
type KeptCache = Option<(u32, Sign, usize, usize, Arc<Volume<f32>>)>;
/// Which voxels lie inside the hanging mask, cached for (its volume, its
/// threshold bits, its sign).
type InsideCache = Option<(Arc<Volume<f32>>, u32, Sign, Arc<Vec<bool>>)>;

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
    /// Limited to a region (MaskFD 01 A): nothing outside it.
    pub inside: bool,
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
                inside: c.inside,
            }),
        }
    }

    /// Something that changes whenever what is drawn does (3D caches).
    pub fn key(&self) -> usize {
        let mut k = Arc::as_ptr(&self.volume) as usize;
        if let Some(c) = &self.cut {
            k ^= (Arc::as_ptr(&c.volume) as usize).rotate_left(17)
                ^ (c.threshold.to_bits() as usize).rotate_left(5)
                ^ c.sign as usize
                ^ (c.inside as usize) << 3;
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
    /// Its space is not the base's (board SpaceCheck 02 A): kept in the
    /// list, not drawn, until asked or the base agrees.
    pub held: bool,
    pub stat: Stat,
    /// Finite min and max.
    pub range: (f32, f32),
    /// Voxels with a finite, non-zero value (the number of tests for q).
    tests: usize,
    clusters: Mutex<ClusterCache>,
    kept: Mutex<KeptCache>,
    /// What the threshold is set by (ThreshMore BY).
    pub by: By,
    /// Where the colours run (ThreshMore RANGE).
    pub range_mode: Range,
    /// Clusters smaller than this many voxels are not drawn nor listed
    /// (ThreshMore MIN); 0: any.
    pub min_cluster: usize,
    /// Which neighbours join a cluster: 6 (faces), 18 (edges) or 26
    /// (corners, as FSL's cluster; board ClusterJoin 01 A).
    pub join: u8,
    /// A surface statistic laid on the slices (board SurfStats 04 A): its
    /// meshes, where its clusters are found (05 A).
    pub on_mesh: Option<Arc<crate::surfstats::OnMesh>>,
    /// MIN by corrected α (05 A, with a SurfClustSim table).
    pub min_alpha: Option<f64>,
    /// A name for every frame of the file (sub-brick labels, else 01,
    /// 02…); one for a single volume.
    pub frames: Vec<String>,
    /// The frame the layer shows (the one in `volume`).
    pub frame: usize,
    /// Degrees of freedom of a t (`[df, 0]`) or an F (`[df1, df2]`), as
    /// the file says (board ColorMaps T1); None when it does not.
    pub dof: Option<[f64; 2]>,
    /// The layer hanging under this one (board ThreshOn): its values,
    /// threshold and sign decide which voxels of this one stay; it is not
    /// drawn itself.
    pub on: Option<Box<Layer>>,
    /// The hanging layer limits this one rather than cutting it (board
    /// MaskFD 01): this layer keeps its own threshold, BY and p, and shows
    /// only inside the hanging one. Guessed when hung (a mask limits, a
    /// statistic cuts); its row's last word switches it.
    pub limit: bool,
    inside: Mutex<InsideCache>,
    /// Whether the hanging layer's frame steps with this one's (, .), or
    /// stays where it is.
    pub follows: bool,
    /// While a cut comes or goes (`nest.cut`): the look before, fading out
    /// as `mix` goes 0 → 1.
    pub was: Option<Drawn>,
    pub mix: f32,
    /// This layer's own number in this run (a copy gets a new one): what
    /// a share asks about and gives (ShareFiles 02).
    pub uid: u64,
    /// On a joined share: the item it came in as (taken back with it).
    pub given: Option<u32>,
}

/// A file name that says it is a scan (a BIDS suffix of raw data), not a
/// map computed from one.
pub fn is_scan(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let n = n.trim_end_matches(".gz").trim_end_matches(".nii");
    const SUFFIXES: [&str; 14] = [
        "_bold", "_sbref", "_boldref", "_t1w", "_t2w", "_flair", "_pdw", "_t2starw", "_epi", "_dwi", "_inplanet2", "_magnitude", "_magnitude1", "_magnitude2",
    ];
    SUFFIXES.iter().any(|s| n.ends_with(s))
}

/// The next layer's `uid`.
fn next_uid() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Layer {
    pub fn new(name: String, path: Option<PathBuf>, volume: Volume<f32>) -> Layer {
        let range = volume.range();
        let range = if range.0.is_finite() {
            range
        } else {
            (0.0, 0.0)
        };
        // Only 0 and 1: a mask, whatever its name or range say (MaskFD
        // 01′: a mask limits, a statistic cuts).
        let binary = range.1 > 0.0
            && volume
                .data
                .iter()
                .all(|v| !v.is_finite() || *v == 0.0 || *v == 1.0);
        let stat = if binary { Stat::Plain } else { Stat::guess(&name, range) };
        let tests = volume
            .data
            .iter()
            .filter(|v| v.is_finite() && **v != 0.0)
            .count();
        let (threshold, max) = Self::automatic(stat, range);
        // A scan, not a statistic (`…_bold`, `…_T1w`): laid over another
        // to see whether they line up, so grey and half through, its
        // background left out. It used to come in as a hot statistic
        // thresholded at a quarter of its peak, an orange slab over the
        // anatomy.
        if !binary && stat == Stat::Plain && is_scan(&name) {
            let peak = range.1.max(1e-6);
            return Layer::new_styled(name, path, volume, stat, range, tests, OverlayStyle {
                threshold: peak * 0.15,
                max: peak,
                map: OverlayMap::Gray,
                sign: Sign::Positive,
                edge: Edge::Hard,
                sampling: vb_render::Sampling::Nearest,
                opacity: 0.5,
                ..OverlayStyle::default()
            });
        }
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
        Layer::new_styled(name, path, volume, stat, range, tests, style)
    }

    /// The kind word on the layer card: a scan laid over is an image, not
    /// a statistic.
    pub fn kind_word(&self) -> &'static str {
        if self.stat == Stat::Plain && is_scan(&self.name) { "image" } else { self.stat.kind() }
    }

    fn new_styled(name: String, path: Option<PathBuf>, volume: Volume<f32>, stat: Stat, range: (f32, f32), tests: usize, style: OverlayStyle) -> Layer {
        Layer {
            name,
            path,
            volume: Arc::new(volume),
            style,
            visible: true,
            missing: false,
            held: false,
            stat,
            range,
            tests,
            clusters: Mutex::new(None),
            kept: Mutex::new(None),
            limit: false,
            inside: Mutex::new(None),
            by: By::Stat,
            range_mode: Range::Auto,
            min_cluster: 0,
            join: 26,
            on_mesh: None,
            min_alpha: None,
            frames: crate::volumes::numbered(1),
            frame: 0,
            dof: None,
            on: None,
            follows: true,
            was: None,
            mix: 1.0,
            uid: next_uid(),
            given: None,
        }
    }

    /// Read a NIfTI file (its first frame) as a layer.
    pub fn open(path: &Path) -> Result<Layer, String> {
        // An AFNI statistics dataset (.HEAD, or a NIfTI with AFNI's
        // extension) shows its statistic sub-brick.
        let frame = crate::volumes::stat_frame(path);
        let volume = crate::volumes::read_frame(path, frame)?;
        let file = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().to_string());
        let name = vb_core::nifti::file_stem(&file)
            .map(str::to_string)
            .or_else(|| file.rsplit_once('.').map(|(s, _)| s.to_string()))
            .unwrap_or_else(|| file.clone());
        let mut l = Layer::new(name, Some(path.to_path_buf()), volume);
        l.frames = crate::volumes::frame_names(path);
        l.frame = frame.min(l.frames.len() - 1);
        let was = l.stat;
        l.take_frame_stat(path, l.frame);
        if l.stat != was {
            let (t, m) = Self::automatic(l.stat, l.range);
            l.style.threshold = t;
            l.style.max = m;
            l.style.map = l.natural_map();
        }
        Ok(l)
    }

    /// Another layer showing the same file and frame with the same look
    /// (an ⌥ drag hangs a copy, board ThreshOn 01).
    pub fn copy(&self) -> Layer {
        let mut l = Layer::new(self.name.clone(), self.path.clone(), (*self.volume).clone());
        l.style = self.style;
        l.stat = self.stat;
        l.by = self.by;
        l.range_mode = self.range_mode;
        l.min_cluster = self.min_cluster;
        l.join = self.join;
        l.min_alpha = self.min_alpha;
        l.frames = self.frames.clone();
        l.frame = self.frame;
        l.dof = self.dof;
        l.limit = self.limit;
        l.visible = self.visible;
        l
    }

    /// Show frame `k` of the file (read from disk). A named frame guesses
    /// its statistic again; when that changes, the threshold starts over.
    pub fn set_frame(&mut self, k: usize) -> Result<(), String> {
        let k = k.min(self.frames.len().saturating_sub(1));
        if k == self.frame {
            return Ok(());
        }
        let Some(path) = self.path.clone() else {
            return Err("no file".into());
        };
        let volume = crate::volumes::read_frame(&path, k)?;
        let range = volume.range();
        self.range = if range.0.is_finite() { range } else { (0.0, 0.0) };
        self.tests = volume.data.iter().filter(|v| v.is_finite() && **v != 0.0).count();
        self.volume = Arc::new(volume);
        self.frame = k;
        *self.clusters.lock().unwrap() = None;
        *self.kept.lock().unwrap() = None;
        // BY P keeps the p across frames, BY the statistic its value,
        // while both are statistics (board ColorMaps T5 A).
        let (old_stat, old_dof) = (self.stat, self.dof);
        let old_p = self.p();
        let keep_p = if self.by == By::P { old_p } else { None };
        let was_stat = self.has_p();
        if self.frames[k].parse::<usize>().is_err() {
            self.stat = Stat::guess(&self.frames[k], self.range);
            self.dof = None;
        }
        self.take_frame_stat(&path, k);
        if (self.stat, self.dof) != (old_stat, old_dof) {
            match keep_p {
                Some(p) if self.has_p() => {
                    self.type_threshold(Typed::P(p));
                }
                // Another kind of statistic (t ↔ F, z ↔ F): a value of
                // one means nothing in the other — its p carries over
                // (t ≥ 2.3 at p .01 is F(1, ·) ≥ 5.3, not F ≥ 2.3).
                _ if was_stat && self.has_p() && self.stat != old_stat && old_p.is_some() => {
                    let by = self.by;
                    self.type_threshold(Typed::P(old_p.unwrap_or(0.001)));
                    self.by = by;
                }
                _ if was_stat && self.has_p() => {
                    if self.style.max <= self.style.threshold {
                        self.style.max = self.style.threshold + self.stat.step();
                    }
                }
                _ if self.stat != old_stat => {
                    let (t, m) = Self::automatic(self.stat, self.range);
                    self.style.threshold = t;
                    // A fixed range stays across frames (ThreshMore RANGE).
                    if !matches!(self.range_mode, Range::Fixed(..)) {
                        self.style.max = m;
                    }
                }
                _ => {}
            }
            if !self.has_p() {
                self.by = By::Stat;
            }
        }
        Ok(())
    }

    /// The layer whose values, threshold and sign decide what is drawn:
    /// the hanging one when it cuts, else this one (R1, R2; MaskFD 01).
    pub fn cutter(&self) -> &Layer {
        match &self.on {
            Some(on) if !self.limit => on,
            _ => self,
        }
    }

    pub fn cutter_mut(&mut self) -> &mut Layer {
        if self.on.is_some() && !self.limit {
            self.on.as_deref_mut().unwrap()
        } else {
            self
        }
    }

    /// Whether the hanging layer limits this one (MaskFD 01).
    pub fn limited(&self) -> bool {
        self.limit && self.on.is_some()
    }

    /// Switch the hanging layer between cutting and limiting, the look
    /// before fading out (`nest.cut`).
    pub fn set_limit(&mut self, limit: bool) {
        if self.on.is_none() || self.limit == limit {
            return;
        }
        self.was = Some(self.drawn());
        self.mix = 0.0;
        self.limit = limit;
    }

    /// Per voxel of this layer: inside the hanging layer it is limited to
    /// (read in mm at this layer's voxels, R3). None when not limited.
    pub fn inside(&self) -> Option<Arc<Vec<bool>>> {
        if !self.limit {
            return None;
        }
        let on = self.on.as_deref()?;
        let mut cache = self.inside.lock().unwrap();
        if let Some((v, t, s, inside)) = &*cache
            && Arc::ptr_eq(v, &on.volume)
            && (*t, *s) == (on.style.threshold.to_bits(), on.style.sign)
        {
            return Some(inside.clone());
        }
        let [w, h, _] = self.volume.dims.0.map(|x| x as usize);
        let a = self.volume.affine;
        let inside: Vec<bool> = (0..self.volume.data.len())
            .map(|i| {
                let v = [i % w, (i / w) % h, i / (w * h)].map(|c| c as f64);
                on.sample_mm(a.apply(v)).is_some_and(|x| on.supra(x))
            })
            .collect();
        let inside = Arc::new(inside);
        *cache = Some((on.volume.clone(), on.style.threshold.to_bits(), on.style.sign, inside.clone()));
        Some(inside)
    }

    /// A number for the region the layer is limited to (cache keys): 0
    /// when it is not.
    fn inside_key(inside: &Option<Arc<Vec<bool>>>) -> usize {
        inside.as_ref().map_or(0, |v| Arc::as_ptr(v) as usize)
    }

    /// The voxels tested for q: finite and not 0, inside the region when
    /// limited (MaskFD 02 A).
    fn tests_now(&self, inside: &Option<Arc<Vec<bool>>>) -> usize {
        match inside {
            None => self.tests,
            Some(m) => self
                .volume
                .data
                .iter()
                .zip(m.iter())
                .filter(|(v, i)| **i && v.is_finite() && **v != 0.0)
                .count(),
        }
    }

    /// Step this layer's frame by `d`; a hanging layer that follows steps
    /// with it. Two frames of one file (an AFNI bucket's Coef and Tstat)
    /// step a pair at a time: past both.
    pub fn step_frame(&mut self, d: i32) -> Result<(), String> {
        let offset = self.on.as_ref().map_or(0, |on| on.frame as i64 - self.frame as i64);
        let same = self.on.as_ref().is_some_and(|on| on.path.is_some() && on.path == self.path);
        let follows = self.follows && self.on.is_some();
        let step = if follows && same { offset.abs() + 1 } else { 1 } * d as i64;
        let last = self.frames.len() as i64 - 1;
        let to = self.frame as i64 + step;
        if to < 0 || to > last {
            return Ok(());
        }
        if follows {
            let on = self.on.as_mut().unwrap();
            let t = on.frame as i64 + step;
            if t < 0 || t > on.frames.len() as i64 - 1 {
                return Ok(());
            }
            on.set_frame(t as usize)?;
        }
        self.set_frame(to as usize)
    }

    /// Value at world position `p`, trilinear, or nearest for a mask
    /// (R3: the hanging layer is read in mm at the other's voxels).
    pub fn sample_mm(&self, p: [f64; 3]) -> Option<f32> {
        let inv = self.volume.affine.inverse()?;
        let c = inv.apply(p);
        let d = self.volume.dims.0;
        if (0..3).any(|a| c[a] < -0.5 || c[a] > d[a] as f64 - 0.5) {
            return None;
        }
        if self.is_mask() {
            let v = c.map(|x| x.round().max(0.0));
            return Some(self.volume.value([0, 1, 2].map(|a| (v[a] as u32).min(d[a] - 1))));
        }
        let base = [0, 1, 2].map(|a| c[a].floor().clamp(0.0, (d[a] - 1) as f64));
        let w = [0, 1, 2].map(|a| (c[a] - base[a]).clamp(0.0, 1.0) as f32);
        let mut acc = 0.0;
        for k in 0..2u32 {
            for j in 0..2u32 {
                for i in 0..2u32 {
                    let f = [i, j, k];
                    let wt: f32 = (0..3)
                        .map(|a| if f[a] == 1 { w[a] } else { 1.0 - w[a] })
                        .product();
                    if wt > 0.0 {
                        let v = [0, 1, 2].map(|a| (base[a] as u32 + f[a]).min(d[a] - 1));
                        acc += wt * self.volume.value(v);
                    }
                }
            }
        }
        Some(acc)
    }

    /// Only 0 and 1 (or whole labels ≥ 0): read nearest, not blended.
    pub fn is_mask(&self) -> bool {
        self.stat == Stat::Count || (self.stat == Stat::Plain && self.range.0 >= 0.0 && self.range.1 <= 1.0)
    }

    /// Whether `v`, a value of this layer, passes its threshold and sign.
    pub fn passes(&self, v: f32) -> bool {
        self.supra(v)
    }

    /// At world `p`: the hanging layer's value and whether it lets this
    /// layer show there (R6).
    pub fn cut_at(&self, p: [f64; 3]) -> Option<(f32, bool)> {
        let on = self.on.as_deref()?;
        let v = on.sample_mm(p)?;
        Some((v, on.supra(v) && on.kept_at(p)))
    }

    /// Whether world `p` is in a cluster big enough to show (MIN); always
    /// with no smallest size.
    pub fn kept_at(&self, p: [f64; 3]) -> bool {
        if !self.min_on() {
            return true;
        }
        let kept = self.kept();
        let Some(inv) = kept.affine.inverse() else {
            return true;
        };
        let v = inv.apply(p).map(|x| x.round());
        let d = kept.dims.0;
        (0..3).all(|a| v[a] >= 0.0 && v[a] < d[a] as f64) && kept.value(v.map(|x| x as u32)) > 0.5
    }

    /// What is drawn: the volume and the look; a layer with one hanging
    /// under it shows its own values only where the hanging one passes, on
    /// its own colours from 0 to its MAX (R1).
    pub fn drawn(&self) -> Drawn {
        let mut style = self.style;
        if self.is_mask() {
            style.sampling = vb_render::Sampling::Nearest;
        }
        let decider = self.cutter();
        let limited = self.limited();
        // MIN: only the clusters big enough, of the layer that decides
        // (ThreshMore R4), as a mask; limited, only inside the region.
        let cut = if decider.min_on() {
            Some(DrawnCut {
                volume: decider.kept(),
                threshold: 0.5,
                sign: Sign::Positive,
                mask: true,
                own: self.on.is_none() || limited,
                inside: limited,
            })
        } else {
            self.on.as_deref().map(|on| DrawnCut {
                volume: on.volume.clone(),
                threshold: on.style.threshold,
                sign: on.style.sign,
                mask: on.is_mask(),
                own: limited,
                inside: limited,
            })
        };
        Drawn {
            volume: self.volume.clone(),
            style,
            cut,
        }
    }

    /// Every look to draw, the one before fading out while `mix` < 1.
    pub fn drawn_all(&self) -> Vec<Drawn> {
        let mut now = self.drawn();
        let mut out = Vec::new();
        if let Some(was) = &self.was
            && self.mix < 1.0
        {
            let mut was = was.clone();
            was.style.opacity *= 1.0 - self.mix;
            out.push(was);
            now.style.opacity *= self.mix;
        }
        out.push(now);
        out
    }

    /// The colour at world position `p` where the slices would show it,
    /// for the surfaces (ON SURFACE): this layer's value past its own
    /// threshold, inside the region when a hanging layer limits it; where
    /// one cuts, on its colours from 0 wherever the hanging one passes
    /// (issue #3). Only big enough clusters with MIN.
    pub fn surface_color(&self, p: [f64; 3]) -> Option<[u8; 3]> {
        self.surface_color_ribbon(&[p], crate::meshes::Combine::Mean)
    }

    /// `surface_color` across a ribbon (board SurfStats 03′ A): this
    /// layer's and the hanging layer's values, each read at every point
    /// and combined `how`, then thresholded as on the slices; MIN asks the
    /// middle point.
    pub fn surface_color_ribbon(
        &self,
        pts: &[[f64; 3]],
        how: crate::meshes::Combine,
    ) -> Option<[u8; 3]> {
        let mid = *pts.get(pts.len() / 2)?;
        let x = how
            .of(pts.iter().filter_map(|p| self.value_at(*p)).collect())
            .filter(|x| *x != 0.0)?;
        let hanging = |on: &Layer| how.of(pts.iter().filter_map(|p| on.sample_mm(*p)).collect());
        let colour = match self.on.as_deref() {
            Some(on) if !self.limit => {
                let c = hanging(on)?;
                if !(on.supra(c) && on.kept_at(mid)) {
                    return None;
                }
                let s = OverlayStyle {
                    threshold: 0.0,
                    floor: Some(self.style.floor.unwrap_or(0.0)),
                    ..self.style
                };
                return vb_render::supra_color(x, &s);
            }
            Some(on) => {
                if !hanging(on).is_some_and(|c| on.supra(c)) {
                    return None;
                }
                vb_render::supra_color(x, &self.style)
            }
            None => vb_render::supra_color(x, &self.style),
        }?;
        self.kept_at(mid).then_some(colour)
    }

    /// This layer read across the ribbon (board SurfStats 03 A) as
    /// `surface_color_ribbon` reads it: its own values (nearest), the
    /// hanging layer (blended unless a mask), MIN's clusters, its colours;
    /// no meshes yet. None when a grid has no inverse.
    pub fn ribbon(
        &self,
        key: u64,
        layers: (usize, usize),
        combine: crate::meshes::Combine,
    ) -> Option<vb_mesh::ribbon::Ribbon> {
        use vb_mesh::ribbon::{Grid, LUT_N, Ribbon, Test};
        let test = |s: &OverlayStyle, threshold: f32| Test {
            threshold,
            positive: s.sign.allows(1.0),
            negative: s.sign.allows(-1.0),
        };
        let cut = self.on.is_some() && !self.limit;
        // Cutting: any value of its sign shows, on colours from its floor
        // (or 0); else its own threshold.
        let (own, lo) = if cut {
            (test(&self.style, 0.0), self.style.floor.unwrap_or(0.0).max(0.0))
        } else {
            let t = self.style.threshold.max(0.0);
            (test(&self.style, t), self.style.floor.unwrap_or(t).max(0.0))
        };
        let lut_style = OverlayStyle {
            threshold: 0.0,
            floor: Some(lo),
            sign: vb_render::Sign::Both,
            ..self.style
        };
        let lut_max = self.style.max.abs().max(1e-6);
        let lut = (0..LUT_N)
            .map(|i| {
                let v = ((i as f32 / (LUT_N - 1) as f32) * 2.0 - 1.0) * lut_max;
                let v = if v == 0.0 { f32::MIN_POSITIVE } else { v };
                vb_render::supra_color(v, &lut_style).unwrap_or([0x9A, 0x9A, 0x9A])
            })
            .collect();
        let hang = match self.on.as_deref() {
            Some(on) => Some((
                Grid::new(on.volume.clone(), on.is_mask())?,
                test(&on.style, on.style.threshold.max(0.0)),
            )),
            None => None,
        };
        // MIN: the hanging layer's clusters when it cuts, else this one's.
        let decider = if cut { self.on.as_deref() } else { Some(self) };
        let kept = match decider.filter(|d| d.min_on()) {
            Some(d) => Some(Grid::new(d.kept(), true)?),
            None => None,
        };
        Some(Ribbon {
            key,
            meshes: Vec::new(),
            value: Grid::new(self.volume.clone(), true)?,
            own,
            hang,
            kept,
            layers,
            combine,
            lut,
            lut_max,
            cpu: Default::default(),
        })
    }

    /// What, besides its own volume and look, changes where it shows on
    /// the surfaces: the hanging layer, cutting or limiting, and MIN.
    pub fn surface_key(&self) -> String {
        let on = self
            .on
            .as_deref()
            .map(|o| format!("{:p}|{:?}|{}", Arc::as_ptr(&o.volume), o.style, o.min_key()));
        format!("{on:?}|{}|{}", self.limit, self.min_key())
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

    /// The threshold and ramp top a layer opens with, for its statistic
    /// and value range.
    pub(crate) fn automatic(stat: Stat, range: (f32, f32)) -> (f32, f32) {
        let peak = range.0.abs().max(range.1.abs()).max(1e-6);
        match stat {
            Stat::R => (0.3f32.min(peak * 0.5), 1.0f32.min(peak)),
            Stat::Plain => (peak * 0.25, peak),
            Stat::Count => (0.5, peak),
            // A statistic opens at a fixed significance (z / t 3.1, about
            // p .001; F 10), never lowered to its peak: a weak map shows
            // nothing rather than a blob at an uncorrected p .01.
            Stat::Z | Stat::T => (3.1, peak.max(3.2)),
            Stat::F => (10.0, peak.max(10.1)),
        }
    }

    /// The threshold the layer opened with (a double click on the
    /// threshold strip goes back to it).
    pub fn automatic_threshold(&self) -> f32 {
        Self::automatic(self.stat, self.range).0
    }

    /// Set the threshold, on the statistic's step; the ramp's top stays
    /// above it.
    pub fn set_threshold(&mut self, t: f32) {
        let step = self.stat.step();
        self.style.threshold = (t.max(0.0) / step).round() * step;
        if self.style.max <= self.style.threshold {
            self.style.max = self.style.threshold + step;
        }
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

    /// What frame `k` of the file says it is; where the file names the
    /// statistic of every frame (AFNI), one it says nothing of is plain
    /// values: no Z, no p guessed from the file's name.
    fn take_frame_stat(&mut self, path: &Path, k: usize) {
        let it = crate::volumes::frame_stat(path, k);
        if it.code == 0 && crate::volumes::frames_say(path) {
            self.stat = Stat::Plain;
            self.dof = None;
        } else {
            self.apply_intent(it);
        }
    }

    /// Take what the file says the values are (board ColorMaps T1): a t,
    /// an F or a z, with its degrees of freedom; nothing said, nothing
    /// changed.
    pub fn apply_intent(&mut self, it: vb_core::nifti::StatIntent) {
        use vb_core::nifti::StatIntent as I;
        let df = |p: f64| (p.is_finite() && p > 0.0).then_some(p);
        match it.code {
            I::T => {
                self.stat = Stat::T;
                self.dof = df(it.params[0]).map(|d| [d, 0.0]);
            }
            I::F => {
                self.stat = Stat::F;
                self.dof = df(it.params[0]).zip(df(it.params[1])).map(|(a, b)| [a, b]);
            }
            I::Z => {
                self.stat = Stat::Z;
                self.dof = None;
            }
            _ => {}
        }
    }

    /// Whether p is only estimated: a t without its degrees of freedom,
    /// taken as z (shown ≈, T1).
    pub fn p_estimated(&self) -> bool {
        self.stat == Stat::T && self.dof.is_none()
    }

    /// The degrees of freedom as BY's first segment writes them: `48`,
    /// `2,48`, `?` when a t or F file does not say (T1 A).
    pub fn dof_text(&self) -> Option<String> {
        let n = |d: f64| {
            if (d - d.round()).abs() < 1e-3 {
                format!("{}", d.round() as i64)
            } else {
                format!("{d:.1}")
            }
        };
        match (self.stat, self.dof) {
            (Stat::T, Some([d, _])) => Some(n(d)),
            (Stat::F, Some([a, b])) => Some(format!("{},{}", n(a), n(b))),
            (Stat::T | Stat::F, None) => Some("?".into()),
            _ => None,
        }
    }

    /// Two-sided (Sign::Both) or one-sided p of the threshold: z by the
    /// normal, t by its degrees of freedom (else as z), F by its two.
    pub fn p(&self) -> Option<f64> {
        self.p_at(self.style.threshold)
    }

    /// Benjamini–Hochberg q at the threshold: p × tests / voxels shown.
    pub fn q(&self) -> Option<f64> {
        self.q_at(self.style.threshold)
    }

    /// Whether p and q mean anything here: z, t, and an F whose degrees
    /// of freedom are known.
    pub fn has_p(&self) -> bool {
        match self.stat {
            Stat::Z | Stat::T => true,
            Stat::F => self.dof.is_some(),
            _ => false,
        }
    }

    /// The p of threshold `t` (as `p`, for another threshold).
    pub fn p_at(&self, t: f32) -> Option<f64> {
        if !self.has_p() {
            return None;
        }
        let t = t.max(0.0) as f64;
        let two = match (self.stat, self.dof) {
            (Stat::F, Some([a, b])) => return Some(beta_inc(b / 2.0, a / 2.0, b / (b + a * t))),
            (Stat::T, Some([d, _])) => beta_inc(d / 2.0, 0.5, d / (d + t * t)),
            _ => erfc(t / std::f64::consts::SQRT_2),
        };
        Some(match self.style.sign {
            Sign::Both => two,
            _ => 0.5 * two,
        })
    }

    /// The threshold whose p is `p`.
    pub fn threshold_for_p(&self, p: f64) -> Option<f32> {
        if !self.has_p() || !(p > 0.0 && p < 1.0) {
            return None;
        }
        let (mut lo, mut hi) = (0.0f32, if self.stat == Stat::F { 1.0e4 } else { 40.0 });
        for _ in 0..80 {
            let mid = 0.5 * (lo + hi);
            if self.p_at(mid)? > p {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Some(hi)
    }

    /// The q of threshold `t` (Benjamini–Hochberg, as `q`).
    pub fn q_at(&self, t: f32) -> Option<f64> {
        let p = self.p_at(t)?;
        let sign = self.style.sign;
        let inside = self.inside();
        let shown = self
            .volume
            .data
            .iter()
            .enumerate()
            .filter(|&(i, &v)| {
                v.is_finite() && sign.allows(v) && v.abs() >= t && inside.as_ref().is_none_or(|m| m[i])
            })
            .count();
        Some((p * self.tests_now(&inside) as f64 / shown.max(1) as f64).min(1.0))
    }

    /// The lowest threshold whose q is at most `q`.
    pub fn threshold_for_q(&self, q: f64) -> Option<f32> {
        if !self.has_p() || !(q > 0.0 && q < 1.0) {
            return None;
        }
        let peak = self.range.0.abs().max(self.range.1.abs()).max(1e-6);
        let (mut lo, mut hi) = (0.0f32, peak);
        if self.q_at(hi)? > q {
            return Some(hi);
        }
        for _ in 0..30 {
            let mid = 0.5 * (lo + hi);
            if self.q_at(mid)? > q {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Some(hi)
    }

    /// Set the threshold from what was typed (ThreshMore 04): a p or q
    /// sets BY to it. Returns whether it was taken.
    pub fn type_threshold(&mut self, typed: Typed) -> bool {
        let (t, by) = match typed {
            Typed::Value(v) => (Some(v), None),
            Typed::P(p) => (self.threshold_for_p(p), Some(By::P)),
            Typed::Q(q) => (self.threshold_for_q(q), Some(By::Q)),
        };
        let Some(t) = t else {
            return false;
        };
        // Typed values keep their digits: not rounded to the strip's step.
        self.style.threshold = t.max(0.0);
        if self.style.max <= self.style.threshold {
            self.style.max = self.style.threshold + self.stat.step();
        }
        if let Some(by) = by {
            self.by = by;
        }
        true
    }

    /// Apply RANGE to the style: where the ramp starts and ends.
    pub fn set_range(&mut self, r: Range) {
        self.range_mode = r;
        match r {
            Range::Auto => {
                self.style.floor = None;
                let (_, m) = Self::automatic(self.stat, self.range);
                self.style.max = m.max(self.style.threshold + self.stat.step());
            }
            Range::Zero => self.style.floor = Some(0.0),
            Range::Fixed(lo, hi) => {
                let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
                self.range_mode = Range::Fixed(lo, hi);
                self.style.floor = Some(lo.max(0.0));
                self.style.max = hi.max(lo + 1e-3);
            }
        }
    }

    /// The fixed range a FIXED press starts from: what is shown now.
    pub fn fixed_now(&self) -> Range {
        let lo = self.style.floor.unwrap_or(self.style.threshold);
        Range::Fixed(lo, self.style.max)
    }

    /// The look beyond threshold, sign and map, as a folder keeps it.
    pub fn look(&self) -> Look {
        Look {
            by: self.by,
            range: self.range_mode,
            edge: match self.style.edge {
                Edge::Hard => "hard",
                Edge::Linear => "linear",
                Edge::Fade => "quad",
            }
            .into(),
            outline: self.style.outline,
            min: self.min_cluster,
            grid: match self.style.sampling {
                vb_render::Sampling::Nearest => "block",
                vb_render::Sampling::Linear => "smooth",
                vb_render::Sampling::Auto => "auto",
            }
            .into(),
            map: if self.style.map == self.natural_map() {
                String::new()
            } else {
                self.style.map.key()
            },
            reverse: self.style.reverse,
            bands: self.style.bands,
            opacity: ((self.style.opacity - OverlayStyle::default().opacity).abs() > 1e-4)
                .then_some(self.style.opacity),
            edges: self.style.edges,
            join: if self.join == 26 { 0 } else { self.join },
        }
    }

    /// The map a layer of this kind opens with: R maps COOL, the rest HOT.
    pub fn natural_map(&self) -> OverlayMap {
        if self.stat == Stat::R {
            OverlayMap::Coolwarm
        } else {
            OverlayMap::Hot
        }
    }

    /// Take a kept look back.
    pub fn set_look(&mut self, look: &Look) {
        self.by = if self.has_p() { look.by } else { By::Stat };
        self.set_range(look.range);
        self.style.edge = match look.edge.as_str() {
            "linear" => Edge::Linear,
            "quad" => Edge::Fade,
            _ => Edge::Hard,
        };
        self.style.outline = look.outline;
        self.min_cluster = look.min;
        self.join = match look.join {
            6 | 18 => look.join,
            _ => 26,
        };
        self.style.sampling = match look.grid.as_str() {
            "smooth" => vb_render::Sampling::Linear,
            "auto" => vb_render::Sampling::Auto,
            _ => vb_render::Sampling::Nearest,
        };
        if let Some(m) = OverlayMap::from_key(&look.map) {
            self.style.map = m;
        }
        self.style.reverse = look.reverse;
        self.style.bands = look.bands;
        if let Some(o) = look.opacity {
            self.style.opacity = o.clamp(0.0, 1.0);
        }
        self.style.edges = look.edges;
    }

    /// Everything a share's colleague needs to see this layer as its
    /// owner does (ShareFiles 03): the look, threshold, MAX, sign and
    /// whether it is shown, as text.
    pub fn shared_look(&self) -> String {
        let sign = match self.style.sign {
            Sign::Both => "both",
            Sign::Positive => "positive",
            Sign::Negative => "negative",
        };
        serde_json::json!({
            "look": self.look(),
            "threshold": self.style.threshold,
            "max": self.style.max,
            "sign": sign,
            "visible": self.visible,
        })
        .to_string()
    }

    /// Take a look from [`Layer::shared_look`] (unknown parts: left as
    /// they are).
    pub fn set_shared_look(&mut self, text: &str) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
            return;
        };
        if let Some(look) = v.get("look").and_then(|l| serde_json::from_value::<Look>(l.clone()).ok()) {
            self.set_look(&look);
        }
        let num = |k: &str| v.get(k).and_then(|x| x.as_f64()).map(|x| x as f32);
        if let Some(t) = num("threshold") {
            self.style.threshold = t;
        }
        if let Some(m) = num("max") {
            self.style.max = m;
        }
        match v.get("sign").and_then(|x| x.as_str()) {
            Some("both") => self.style.sign = Sign::Both,
            Some("positive") => self.style.sign = Sign::Positive,
            Some("negative") => self.style.sign = Sign::Negative,
            _ => {}
        }
        if let Some(b) = v.get("visible").and_then(|x| x.as_bool()) {
            self.visible = b;
        }
        *self.clusters.lock().unwrap() = None;
        *self.kept.lock().unwrap() = None;
    }

    /// Whether the look is the one a layer opens with (no red dot,
    /// nothing to keep).
    pub fn look_is_default(&self) -> bool {
        let fresh = Look {
            edge: "hard".into(),
            grid: "block".into(),
            ..Look::default()
        };
        self.look() == fresh
    }

    /// Whether MIN is on: a smallest size, or (on a surface) an α.
    pub fn min_on(&self) -> bool {
        self.min_cluster > 0 || (self.min_alpha.is_some() && self.on_mesh.is_some())
    }

    /// MIN as one number, for the caches.
    fn min_key(&self) -> usize {
        (self.min_cluster ^ self.min_alpha.map_or(0, |a| (a.to_bits() as usize) | (1 << 63)))
            ^ ((self.join as usize) << 48)
    }

    /// The next way of joining, 6 → 18 → 26 → 6.
    pub fn next_join(&self) -> u8 {
        match self.join {
            6 => 18,
            18 => 26,
            _ => 6,
        }
    }

    fn supra(&self, v: f32) -> bool {
        v.is_finite() && self.style.sign.allows(v) && v.abs() >= self.style.threshold
    }

    /// Clusters at the current threshold and sign (joined by `join`
    /// neighbours, one sign each), largest first. Cached until the threshold or sign
    /// changes.
    pub fn clusters(&self) -> Arc<Vec<Cluster>> {
        let inside = self.inside();
        let key = (
            self.style.threshold.to_bits(),
            self.style.sign,
            self.min_key(),
            Self::inside_key(&inside),
        );
        let mut cache = self.clusters.lock().unwrap();
        if let Some((t, s, m, r, c)) = &*cache
            && (*t, *s, *m, *r) == key
        {
            return c.clone();
        }
        let (_, mut found) = self.find_clusters(inside.as_deref().map(Vec::as_slice));
        found.retain(|c| c.big_enough(self.min_cluster));
        // On a surface by area, as ffs; else by voxels.
        found.sort_by(|a, b| {
            b.area
                .unwrap_or(0.0)
                .total_cmp(&a.area.unwrap_or(0.0))
                .then(b.voxels.cmp(&a.voxels))
                .then(b.peak.abs().total_cmp(&a.peak.abs()))
        });
        let found = Arc::new(found);
        *cache = Some((key.0, key.1, key.2, key.3, found.clone()));
        found
    }

    /// The voxels in clusters of at least `min_cluster` voxels: 1, else 0;
    /// limited to a region, the rest of the region 0.25 (drawn faint,
    /// nothing outside it).
    pub fn kept(&self) -> Arc<Volume<f32>> {
        let inside = self.inside();
        let key = (
            self.style.threshold.to_bits(),
            self.style.sign,
            self.min_key(),
            Self::inside_key(&inside),
        );
        let mut cache = self.kept.lock().unwrap();
        if let Some((t, s, m, r, v)) = &*cache
            && (*t, *s, *m, *r) == key
        {
            return v.clone();
        }
        let (labels, found) = self.find_clusters(inside.as_deref().map(Vec::as_slice));
        let big: Vec<bool> = found.iter().map(|c| c.big_enough(self.min_cluster)).collect();
        let data = labels
            .iter()
            .enumerate()
            .map(|(i, &l)| {
                if l > 0 && big[l as usize - 1] {
                    1.0
                } else if inside.as_ref().is_some_and(|m| m[i]) {
                    0.25
                } else {
                    0.0
                }
            })
            .collect();
        let v = Arc::new(Volume {
            dims: self.volume.dims,
            affine: self.volume.affine,
            data,
        });
        *cache = Some((key.0, key.1, key.2, key.3, v.clone()));
        v
    }

    /// Every voxel's cluster (1-based index into the list, 0 for none)
    /// and the clusters in the order found; only inside `inside` when
    /// given.
    fn find_clusters(&self, inside: Option<&[bool]>) -> (Vec<u32>, Vec<Cluster>) {
        // A surface statistic: on its meshes, by area (SurfStats 05 A).
        if let Some(m) = &self.on_mesh {
            let s = self.style.sign;
            return m.clusters(
                self.volume.data.len(),
                self.style.threshold,
                (s.allows(1.0), s.allows(-1.0)),
                self.min_alpha,
            );
        }
        let [w, h, d] = self.volume.dims.0.map(|x| x as usize);
        let data = &self.volume.data;
        let ok = |i: usize| self.supra(data[i]) && inside.is_none_or(|m| m[i]);
        let steps = neighbours(self.join);
        let mut label = vec![0u32; data.len()];
        let mut out = Vec::new();
        let mut stack = Vec::new();
        for start in 0..data.len() {
            if label[start] > 0 || !ok(start) {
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
                for &(dx, dy, dz) in &steps {
                    let (Some(nx), Some(ny), Some(nz)) = (
                        x.checked_add_signed(dx).filter(|&v| v < w),
                        y.checked_add_signed(dy).filter(|&v| v < h),
                        z.checked_add_signed(dz).filter(|&v| v < d),
                    ) else {
                        continue;
                    };
                    let j = nx + ny * w + nz * w * h;
                    if label[j] == 0 && ok(j) && (data[j] > 0.0) == positive {
                        label[j] = id;
                        stack.push(j);
                    }
                }
            }
            let v = [at % w, (at / w) % h, at / (w * h)].map(|c| c as f64);
            out.push(Cluster {
                voxels: n,
                peak,
                at: self.volume.affine.apply(v),
                ..Default::default()
            });
        }
        (label, out)
    }
}

/// The neighbour offsets that join a cluster: 6 share a face, 18 a face
/// or an edge, 26 also a corner.
fn neighbours(join: u8) -> Vec<(isize, isize, isize)> {
    let mut out = Vec::new();
    for dz in -1isize..=1 {
        for dy in -1isize..=1 {
            for dx in -1isize..=1 {
                let n = dx.abs() + dy.abs() + dz.abs();
                let keep = match join {
                    6 => n == 1,
                    18 => n == 1 || n == 2,
                    _ => n >= 1,
                };
                if keep {
                    out.push((dx, dy, dz));
                }
            }
        }
    }
    out
}

/// Whether layer `from` can hang under layer `onto` (board ThreshOn 01):
/// a layer with one under it already cannot go under another, and a
/// layer goes under itself only as a copy.
pub fn can_hang(list: &[Layer], from: usize, onto: usize, copy: bool) -> bool {
    let (Some(f), Some(_)) = (list.get(from), list.get(onto)) else {
        return false;
    };
    (from != onto || copy) && (copy || f.on.is_none()) && !f.missing
}

/// Hang layer `from` (or a copy of it) under layer `onto`. A layer that
/// hung there before comes back into the list right under it. Returns the
/// index `onto` has now.
pub fn hang(list: &mut Vec<Layer>, from: usize, onto: usize, copy: bool) -> Option<usize> {
    if !can_hang(list, from, onto, copy) {
        return None;
    }
    let child = if copy {
        let mut c = list[from].copy();
        c.on = None;
        c
    } else {
        list.remove(from)
    };
    let onto = if !copy && from < onto { onto - 1 } else { onto };
    let parent = &mut list[onto];
    parent.was = Some(parent.drawn());
    parent.mix = 0.0;
    // A mask limits, anything else cuts (MaskFD 01′ A).
    parent.limit = child.is_mask();
    let old = parent.on.replace(Box::new(child));
    if let Some(old) = old {
        list.insert(onto + 1, *old);
    }
    Some(onto)
}

/// Take the layer hanging under layer `k` out: it goes back into the list
/// right under it, as it was (board ThreshOn 02, pulled out in place).
/// Returns its index. A copy of the same file (a layer cut by itself, or
/// by another frame of its file) is let go instead, unless `keep`: the
/// file is in the list already. Then it returns None, the cut gone all
/// the same.
pub fn unhang(list: &mut Vec<Layer>, k: usize, keep: bool) -> Option<usize> {
    let parent = list.get_mut(k)?;
    let before = parent.drawn();
    let child = parent.on.take()?;
    parent.limit = false;
    parent.was = Some(before);
    parent.mix = 0.0;
    if !keep && child.path.is_some() && child.path == list[k].path {
        return None;
    }
    list.insert(k + 1, *child);
    Some(k + 1)
}

/// ln Γ(x) (Lanczos, |error| < 2e-10).
fn ln_gamma(x: f64) -> f64 {
    const C: [f64; 6] = [
        76.180_091_729_471_46,
        -86.505_320_329_416_77,
        24.014_098_240_830_91,
        -1.231_739_572_450_155,
        0.120_865_097_386_617_9e-2,
        -0.539_523_938_495_3e-5,
    ];
    let mut y = x;
    let tmp = x + 5.5;
    let tmp = tmp - (x + 0.5) * tmp.ln();
    let mut ser = 1.000_000_000_190_015;
    for c in C {
        y += 1.0;
        ser += c / y;
    }
    -tmp + (2.506_628_274_631_000_5 * ser / x).ln()
}

/// The regularized incomplete beta I_x(a, b) (Numerical Recipes betai):
/// a t's two-sided p is I_{d/(d+t²)}(d/2, 1/2), an F's I_{d2/(d2+d1 F)}(d2/2, d1/2).
pub fn beta_inc(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let front = (ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * x.ln() + b * (1.0 - x).ln()).exp();
    // Lentz's continued fraction, on the side where it converges fast.
    let cf = |a: f64, b: f64, x: f64| {
        let tiny = 1e-300;
        let (qab, qap, qam) = (a + b, a + 1.0, a - 1.0);
        let mut c = 1.0;
        let mut d = 1.0 - qab * x / qap;
        if d.abs() < tiny {
            d = tiny;
        }
        d = 1.0 / d;
        let mut h = d;
        for m in 1..300 {
            let m = m as f64;
            let m2 = 2.0 * m;
            let aa = m * (b - m) * x / ((qam + m2) * (a + m2));
            d = 1.0 + aa * d;
            d = if d.abs() < tiny { tiny } else { d };
            c = 1.0 + aa / c;
            c = if c.abs() < tiny { tiny } else { c };
            d = 1.0 / d;
            h *= d * c;
            let aa = -(a + m) * (qab + m) * x / ((a + m2) * (qap + m2));
            d = 1.0 + aa * d;
            d = if d.abs() < tiny { tiny } else { d };
            c = 1.0 + aa / c;
            c = if c.abs() < tiny { tiny } else { c };
            d = 1.0 / d;
            let del = d * c;
            h *= del;
            if (del - 1.0).abs() < 1e-12 {
                break;
            }
        }
        h
    };
    if x < (a + 1.0) / (a + b + 2.0) {
        front * cf(a, b, x) / a
    } else {
        1.0 - front * cf(b, a, 1.0 - x) / b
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
    fn an_afni_nifti_names_its_frames_and_says_which_are_statistics() {
        let dir = std::env::temp_dir().join(format!("vb-afni-nii-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A name with "stat" in it and negative values: once guessed a z.
        let p = dir.join("stats.sub-01_REML.nii");
        let v = blobs();
        vb_core::nifti::write_series(&p, &[v.clone(), v.clone(), v], 1.0).unwrap();
        let xml = "<AFNI_attributes>\n\
            <AFNI_atr ni_type=\"String\" atr_name=\"BRICK_LABS\" >\n \
            \"face#0_Coef~face#0_Tstat~Full_Fstat\"\n</AFNI_atr>\n\
            <AFNI_atr ni_type=\"float\" atr_name=\"BRICK_STATAUX\" >\n \
            1 3 1 520 2 4 2 6 520\n</AFNI_atr>\n</AFNI_attributes>\n";
        vb_core::nifti::add_extension(&p, 4, xml.as_bytes()).unwrap();
        let mut l = Layer::open(&p).unwrap();
        assert_eq!(l.frames, ["face#0_Coef", "face#0_Tstat", "Full_Fstat"]);
        assert_eq!(l.frame, 1, "opens on the first statistic");
        assert_eq!((l.stat, l.dof), (Stat::T, Some([520.0, 0.0])));
        l.set_frame(2).unwrap();
        assert_eq!((l.stat, l.dof), (Stat::F, Some([6.0, 520.0])));
        l.set_frame(0).unwrap();
        assert_eq!(l.stat, Stat::Plain, "a coefficient: no Z, no p");
        assert!(!l.has_p());
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn the_surfaces_follow_a_limiting_mask() {
        // Issue #3: the negative blob (x 10–11) is outside the mask (x < 8).
        let dims = Dims([20, 20, 10]);
        let mut mask = Volume {
            dims,
            affine: Affine::IDENTITY,
            data: vec![0.0; dims.len()],
        };
        for z in 0..10 {
            for y in 0..20 {
                for x in 0..8 {
                    mask.set([x, y, z], 1.0);
                }
            }
        }
        let mut list = vec![
            Layer::new("zstat1".into(), None, blobs()),
            Layer::new("full_mask".into(), None, mask),
        ];
        list[0].style.threshold = 3.0;
        list[0].style.sign = Sign::Both;
        let (pos, neg) = ([3.0, 3.0, 3.0], [10.0, 10.0, 5.0]);
        assert!(list[0].surface_color(pos).is_some());
        assert!(list[0].surface_color(neg).is_some());
        let before = list[0].surface_key();
        assert_eq!(hang(&mut list, 1, 0, false), Some(0));
        assert!(list[0].limited());
        assert_ne!(list[0].surface_key(), before, "hanging it refreshes the surfaces");
        assert!(list[0].surface_color(pos).is_some(), "inside, past the threshold");
        assert_eq!(list[0].surface_color(neg), None, "outside the mask");
        // The stat's own threshold still holds inside.
        assert_eq!(list[0].surface_color([6.0, 15.0, 8.0]), None);
        // Cutting: the mask decides, on the stat's colours from 0.
        list[0].set_limit(false);
        assert!(list[0].surface_color([6.0, 15.0, 8.0]).is_some());
        assert_eq!(list[0].surface_color(neg), None);
    }

    /// Board SurfStats 03 A: the ribbon the card draws reads as the
    /// layer's own surface colouring does (alone, limited, cut, MIN; mean
    /// and max across the depths), to the lookup table's step.
    #[test]
    fn the_ribbon_reads_as_the_layer_does() {
        use crate::meshes::Combine;
        let mut mask = Volume::filled(Dims([20, 20, 10]), Affine::IDENTITY, 0.0);
        for z in 0..10 {
            for y in 0..20 {
                for x in 0..8 {
                    mask.set([x, y, z], 1.0);
                }
            }
        }
        let mut list = vec![
            Layer::new("zstat1".into(), None, blobs()),
            Layer::new("full_mask".into(), None, mask),
        ];
        list[0].style.threshold = 3.0;
        list[0].style.sign = Sign::Both;
        // Segments through the blobs, the mask's edge and nothing.
        let segments: Vec<Vec<[f64; 3]>> = (0..20)
            .flat_map(|y| (0..20).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                (0..3).map(move |z0| {
                    (0..5)
                        .map(|k| [x as f64 + 0.3 * k as f64, y as f64, (2 * z0 + k) as f64 * 0.9])
                        .collect()
                })
            })
            .collect();
        let near = |a: Option<[u8; 3]>, b: Option<[u8; 3]>| match (a, b) {
            (Some(a), Some(b)) => (0..3).all(|k| (a[k] as i32 - b[k] as i32).abs() <= 3),
            (a, b) => a == b,
        };
        let check = |l: &Layer, what: &str| {
            for how in [Combine::Mean, Combine::Max, Combine::Median] {
                let r = l.ribbon(1, (0, 4), how).unwrap();
                let mut shown = 0;
                for pts in &segments {
                    let (want, got) = (l.surface_color_ribbon(pts, how), r.colour(pts));
                    assert!(near(want, got), "{what} {how:?} at {:?}: {want:?} vs {got:?}", pts[0]);
                    shown += usize::from(got.is_some());
                }
                assert!(shown > 0, "{what} {how:?}: nothing shows");
            }
        };
        check(&list[0], "alone");
        list[0].min_cluster = 10;
        check(&list[0], "MIN");
        list[0].min_cluster = 0;
        assert_eq!(hang(&mut list, 1, 0, false), Some(0));
        assert!(list[0].limited());
        check(&list[0], "limited");
        list[0].set_limit(false);
        check(&list[0], "cut");
    }

    #[test]
    fn a_scan_laid_over_is_grey_and_half_through() {
        assert!(is_scan("sub-01_task-x_run-01_bold"));
        assert!(is_scan("sub-01_T1w.nii.gz"));
        assert!(!is_scan("sub-01_desc-run1TemporalSNR_statmap"));
        assert!(!is_scan("zstat1"));
        let v = blobs();
        let l = Layer::new("sub-01_task-x_bold".into(), None, v.clone());
        assert_eq!((l.style.map, l.style.opacity, l.kind_word()), (OverlayMap::Gray, 0.5, "image"));
        let s = Layer::new("beta_0001".into(), None, v);
        assert_eq!((s.style.map, s.kind_word()), (OverlayMap::Hot, "stat"));
    }

    #[test]
    fn a_name_with_stat_but_no_statistic_is_plain() {
        // Issue #4: tSNR saved as …_statmap, intent 0: no Z, no p or q.
        assert_eq!(Stat::guess("sub-01_desc-run1TemporalSNR_statmap", (0.0, 180.0)), Stat::Plain);
        assert_eq!(Stat::guess("beta_0001", (-4.0, 5.0)), Stat::Plain);
        assert_eq!(Stat::guess("zstat1", (-4.0, 5.0)), Stat::Z);
        assert_eq!(Stat::guess("spmT_0001", (-4.0, 5.0)), Stat::T);
        assert_eq!(Stat::guess("spmF_0002", (0.0, 20.0)), Stat::F);
    }

    #[test]
    fn a_hung_mask_limits_and_keeps_the_threshold() {
        // The stat: blobs (+ at x 2–4, − at x 10–11); the mask: x < 8.
        let dims = Dims([20, 20, 10]);
        let mut mask = Volume {
            dims,
            affine: Affine::IDENTITY,
            data: vec![0.0; dims.len()],
        };
        for z in 0..10 {
            for y in 0..20 {
                for x in 0..8 {
                    mask.set([x, y, z], 1.0);
                }
            }
        }
        let mut list = vec![
            Layer::new("zstat1".into(), None, blobs()),
            Layer::new("full_mask".into(), None, mask),
        ];
        list[0].style.threshold = 3.0;
        list[0].style.sign = Sign::Both;
        assert!(list[1].is_mask());
        let q_whole = list[0].q().unwrap();
        assert_eq!(list[0].clusters().len(), 2);
        assert_eq!(hang(&mut list, 1, 0, false), Some(0));
        assert!(list[0].limited(), "a mask limits (MaskFD 01′ A)");
        // The threshold stays the stat's, and so do its p and BY.
        assert_eq!(list[0].cutter().name, "zstat1");
        assert_eq!(list[0].cutter().style.threshold, 3.0);
        let cut = list[0].drawn().cut.unwrap();
        assert!(cut.own && cut.inside, "its own colours, nothing outside");
        // Only what is inside counts: the negative blob is outside.
        let c = list[0].clusters();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].peak, 6.0);
        let q_in = list[0].q().unwrap();
        assert!(q_in < q_whole, "fewer tests inside the mask: {q_in} vs {q_whole}");
        // MIN on the intersection: kept 1, the rest of the mask faint.
        list[0].min_cluster = 5;
        let kept = list[0].kept();
        assert_eq!(kept.value([3, 3, 3]), 1.0);
        assert_eq!(kept.value([6, 15, 8]), 0.25);
        assert_eq!(kept.value([10, 10, 5]), 0.0);
        list[0].min_cluster = 0;
        // Switched to cut: the mask's 0.5 decides again.
        list[0].set_limit(false);
        assert_eq!(list[0].cutter().name, "full_mask");
        assert!(!list[0].drawn().cut.unwrap().inside);
        // A statistic hung under a layer cuts it.
        assert_eq!(unhang(&mut list, 0, false), Some(1));
        assert!(!list[0].limit);
        let stat = Layer::new("zstat2".into(), None, blobs());
        list.push(stat);
        assert_eq!(hang(&mut list, 2, 1, false), Some(1));
        assert!(!list[1].limited(), "a statistic cuts");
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
        // A fixed significance, not half the peak (6 here).
        assert!(
            (l.style.threshold - 3.1).abs() < 1e-6,
            "{}",
            l.style.threshold
        );
        // A weak map is not lowered to show something.
        assert_eq!(Layer::automatic(Stat::T, (0.0, 4.59)).0, 3.1);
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
    fn clusters_join_by_faces_edges_or_corners() {
        let mut v = blobs();
        // One voxel on the blob's edge (4,4,3), one on its corner (4,4,4).
        v.set([5, 5, 3], 4.0);
        v.set([5, 5, 5], 4.0);
        let mut l = Layer::new("zstat1".into(), None, v);
        l.style.threshold = 3.1;
        assert_eq!(l.join, 26);
        assert_eq!(l.clusters().len(), 2);
        assert_eq!(l.clusters()[0].voxels, 29);
        l.join = 18;
        assert_eq!(l.clusters().len(), 3);
        l.join = 6;
        assert_eq!(l.clusters().len(), 4);
        assert_eq!(l.next_join(), 18);
        // Kept as 6, read back; an old look without it reads as 26.
        let look = l.look();
        let mut m = Layer::new("zstat1".into(), None, blobs());
        m.set_look(&look);
        assert_eq!(m.join, 6);
        m.set_look(&Look::default());
        assert_eq!(m.join, 26);
    }

    #[test]
    fn small_clusters_go_with_min() {
        let mut l = Layer::new("zstat1".into(), None, blobs());
        l.style.threshold = 3.1;
        l.min_cluster = 10;
        assert_eq!(l.clusters().len(), 1);
        assert!(l.kept_at([3.0, 3.0, 3.0]));
        assert!(!l.kept_at([10.0, 10.0, 5.0]));
        let d = l.drawn();
        let cut = d.cut.as_ref().unwrap();
        assert!(cut.own && cut.mask);
        assert_eq!(cut.volume.value([10, 10, 5]), 0.0);
        assert_eq!(cut.volume.value([2, 2, 2]), 1.0);
        l.min_cluster = 0;
        assert!(l.drawn().cut.is_none());
    }

    #[test]
    fn typed_thresholds_read_and_p_goes_both_ways() {
        assert_eq!(parse_threshold("3.1"), Some(Typed::Value(3.1)));
        assert_eq!(parse_threshold(" z 2.3 "), Some(Typed::Value(2.3)));
        assert_eq!(parse_threshold("p .001"), Some(Typed::P(0.001)));
        assert_eq!(parse_threshold("P<0.001"), Some(Typed::P(0.001)));
        assert_eq!(parse_threshold("p 1e-3"), Some(Typed::P(0.001)));
        assert_eq!(parse_threshold("q=.05"), Some(Typed::Q(0.05)));
        assert_eq!(parse_threshold("3..1"), None);
        assert_eq!(parse_threshold("p 2"), None);
        assert_eq!(parse_threshold("-1"), None);
        assert_eq!(show_p(0.001), ".0010");
        assert_eq!(show_p(0.05), ".0500");
        assert_eq!(show_p(0.00001), "1e-5");
        let mut l = Layer::new("zstat1".into(), None, blobs());
        l.style.sign = Sign::Positive;
        let t = l.threshold_for_p(0.001).unwrap();
        assert!((t - 3.09).abs() < 0.01, "{t}");
        assert!(l.type_threshold(Typed::P(0.001)));
        assert_eq!(l.by, By::P);
        assert!((l.p().unwrap() - 0.001).abs() < 1e-6);
        assert!(l.type_threshold(Typed::Q(0.05)));
        assert_eq!(l.by, By::Q);
        assert!(l.q().unwrap() <= 0.05 + 1e-9);
        // No p for a plain map.
        let mut abs = blobs();
        abs.data.iter_mut().for_each(|v| *v = v.abs());
        let mut plain = Layer::new("T1w".into(), None, abs);
        plain.stat = Stat::Plain;
        assert!(!plain.type_threshold(Typed::P(0.001)));
    }

    #[test]
    fn a_look_is_kept_and_given_back() {
        let mut l = Layer::new("zstat1".into(), None, blobs());
        assert!(l.look_is_default());
        l.set_range(Range::Fixed(5.0, 2.0));
        assert_eq!(l.range_mode, Range::Fixed(2.0, 5.0));
        assert_eq!((l.style.floor, l.style.max), (Some(2.0), 5.0));
        l.style.edge = Edge::Linear;
        l.style.outline = true;
        l.min_cluster = 20;
        l.by = By::P;
        let look = l.look();
        assert!(!l.look_is_default());
        let json = serde_json::to_string(&look).unwrap();
        let back: Look = serde_json::from_str(&json).unwrap();
        let mut m = Layer::new("zstat1".into(), None, blobs());
        m.set_look(&back);
        assert_eq!(m.look(), look);
        m.set_range(Range::Auto);
        assert_eq!(m.style.floor, None);
    }

    #[test]
    fn t_and_f_p_follow_their_degrees_of_freedom() {
        let mut l = Layer::new("tstat1".into(), None, blobs());
        l.style.sign = Sign::Both;
        l.apply_intent(vb_core::nifti::StatIntent { code: 3, params: [10.0, 0.0, 0.0] });
        assert_eq!(l.stat, Stat::T);
        // t(10) = 2.228 is p .05 two-sided; t(10) = 3.169 is p .01.
        assert!((l.p_at(2.228).unwrap() - 0.05).abs() < 5e-4);
        assert!((l.p_at(3.169).unwrap() - 0.01).abs() < 1e-4);
        assert_eq!(l.dof_text().as_deref(), Some("10"));
        assert!(!l.p_estimated());
        // F(2, 20) = 3.493 is p .05; F(1, d) = t(d)².
        l.apply_intent(vb_core::nifti::StatIntent { code: 4, params: [2.0, 20.0, 0.0] });
        assert_eq!(l.stat, Stat::F);
        assert!((l.p_at(3.493).unwrap() - 0.05).abs() < 5e-4);
        assert_eq!(l.dof_text().as_deref(), Some("2,20"));
        let t = l.threshold_for_p(0.05).unwrap();
        assert!((t - 3.493).abs() < 0.01, "{t}");
        // A t without degrees of freedom is taken as z, and says so.
        l.stat = Stat::T;
        l.dof = None;
        assert!(l.p_estimated());
        assert!((l.p_at(1.96).unwrap() - 0.05).abs() < 1e-3);
        assert_eq!(l.dof_text().as_deref(), Some("?"));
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

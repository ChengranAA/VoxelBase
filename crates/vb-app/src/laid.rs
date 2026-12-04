//! What is laid on the image (design board "Implicit").
//!
//! There are no modes. Opening shows the image only; everything else is
//! laid on by its own interaction, where it lives, and they combine: the
//! segmentation filled, outlined or hidden (its row, or L), a statistic map
//! or the runs' coverage as layers, the time drawer of a 4D run. Picking up
//! a brush fills the segmentation and putting it down gives the display
//! back. Each folder remembers what was laid on, in `laid.json` in the
//! settings directory ([`crate::config`]): an object from folder to
//! [`Laid`], fields left out where they are as they start.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// How the segmentation is drawn.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum SegShow {
    /// Not drawn (or none loaded).
    #[default]
    Off,
    Fill,
    /// 1px outlines over the anatomy.
    Outline,
}

impl SegShow {
    pub const ALL: [SegShow; 3] = [SegShow::Fill, SegShow::Outline, SegShow::Off];

    /// From the viewer's two switches.
    pub fn of(shown: bool, outline: bool) -> Self {
        match (shown, outline) {
            (false, _) => SegShow::Off,
            (true, false) => SegShow::Fill,
            (true, true) => SegShow::Outline,
        }
    }

    /// (shown, outline) for the viewer.
    pub fn switches(self) -> (bool, bool) {
        match self {
            SegShow::Off => (false, false),
            SegShow::Fill => (true, false),
            SegShow::Outline => (true, true),
        }
    }

    /// L: fill → outline → off → fill.
    pub fn next(self) -> Self {
        match self {
            SegShow::Fill => SegShow::Outline,
            SegShow::Outline => SegShow::Off,
            SegShow::Off => SegShow::Fill,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            SegShow::Off => "off",
            SegShow::Fill => "fill",
            SegShow::Outline => "outline",
        }
    }
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// What a folder had laid on.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Laid {
    #[serde(skip_serializing_if = "is_default")]
    pub seg: SegShow,
    /// A statistic map of the subject as a layer.
    #[serde(skip_serializing_if = "is_default")]
    pub stats: bool,
    /// The runs' coverage as a layer.
    #[serde(skip_serializing_if = "is_default")]
    pub coverage: bool,
    /// The time drawer (only ever restored on a 4D run).
    #[serde(skip_serializing_if = "is_default")]
    pub drawer: bool,
    /// InstaCorr's run and seed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corr: Option<CorrMemory>,
    /// The 3D view's cut, light and opacity (boards Solo3D, Look3D).
    #[serde(rename = "3d", skip_serializing_if = "Option::is_none")]
    pub view3d: Option<crate::solo3d::Memory3d>,
    /// The labels layered (board SegLayer 03 A).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cortex: Option<crate::cortex::CortexMemory>,
    /// The file last looked at: opening the folder again opens it (board
    /// Idle R1); without it a folder of several images opens idle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<PathBuf>,
    /// What was put in the workspace besides it (ON SCREEN's blocks).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub desk: Vec<PathBuf>,
    /// What each block holds besides its base, by the base (board
    /// FilesOnly R5): the files laid on it and whether each is shown.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub items: std::collections::BTreeMap<PathBuf, Vec<Item>>,
    /// How each layer looks beyond its threshold, by [`key`] (by file
    /// name before issue #25), when not as it opens (board ThreshMore R3).
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub looks: std::collections::BTreeMap<String, crate::overlays::Look>,
    /// Windows set by hand, by [`key`] (board WindowLevel 04 A); a 4D
    /// run's is its frames'.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub windows: std::collections::BTreeMap<String, (f32, f32)>,
    /// The file compared side by side with an image, by the image, while
    /// PAIR was left on it (issue #19).
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub pairs: std::collections::BTreeMap<PathBuf, PathBuf>,
    /// The threshold's details open on the LAYERS page (ThreshMore R3).
    #[serde(skip_serializing_if = "is_default")]
    pub more: bool,
    /// The workspace's blocks in order, each its base and what is laid on
    /// it (board BrowseKeep 03 A: one file may be the base of two). Read
    /// from `desk` and `items` when a folder has only those.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<Block>,
    /// WORKSPACE folded to its title line (BrowseKeep 06 A).
    #[serde(skip_serializing_if = "is_default")]
    pub folded: bool,
    /// Which block had the focus, by its place in `blocks`; None: the
    /// browse slot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<usize>,
}

/// A file's key in its folder's memory: its path inside the folder
/// (`derivatives/pipe-a/sub-01/anat/x.nii.gz`), so two files of one name
/// in different folders keep their own (issue #25); the whole path for
/// one outside it.
pub fn key(root: &Path, p: &Path) -> String {
    match p.strip_prefix(root) {
        Ok(rel) => rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => p.to_string_lossy().to_string(),
    }
}

impl Laid {
    /// The blocks, from `blocks` or, for a folder written before them,
    /// from `desk` and `items`.
    pub fn blocks(&self) -> Vec<Block> {
        if !self.blocks.is_empty() {
            return self.blocks.clone();
        }
        self.desk
            .iter()
            .map(|p| Block {
                base: p.clone(),
                items: self.items.get(p).cloned().unwrap_or_default(),
            })
            .collect()
    }
}

/// One block of the workspace (BrowseKeep 03 A).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Block {
    pub base: PathBuf,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Item>,
}

/// A file laid on a block's base (FilesOnly R5).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Item {
    pub path: PathBuf,
    /// Its eye is closed (an old base stays this way, 02 A).
    #[serde(default, skip_serializing_if = "is_default")]
    pub off: bool,
    /// How it looks in this block, when not as it opens (BrowseKeep 03 A:
    /// two blocks may show one file two ways). None: the folder's look
    /// for the file, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<crate::overlays::Look>,
}

impl Item {
    pub fn new(path: PathBuf, off: bool) -> Self {
        Item {
            path,
            off,
            look: None,
        }
    }
}

/// A folder not opened for this long forgets where it was: the last file,
/// the workspace, the 3D view, InstaCorr and the time drawer (board Idle
/// 04 B, the short clock).
pub const PASSING_DAYS: u64 = 30;
/// Not opened for this long, a folder is forgotten altogether, and leaves
/// the recent list (the long clock).
pub const KEPT_DAYS: u64 = 180;
pub const DAY: u64 = 86_400;

impl Laid {
    /// Drop what only says where the folder was left (the short clock).
    pub fn forget_passing(&mut self) {
        self.last = None;
        self.desk.clear();
        self.items.clear();
        self.blocks.clear();
        self.focus = None;
        self.view3d = None;
        self.corr = None;
        self.drawer = false;
    }
}

/// A folder's memory with the time it was last opened.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct Kept {
    #[serde(flatten)]
    laid: Laid,
    /// Unix seconds; 0 (written before the clocks) counts from the first
    /// load after.
    #[serde(default, skip_serializing_if = "is_default")]
    when: u64,
}

/// InstaCorr as a folder remembers it.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct CorrMemory {
    /// The run's file name.
    pub run: String,
    /// Seed, world mm.
    pub seed: [f64; 3],
    pub radius_mm: f64,
    /// Cleaning: `gs`, `band`, `motion`.
    pub clean: Vec<String>,
}

impl CorrMemory {
    /// Before JSON: `run file|x,y,z|radius|cleaning`.
    fn legacy(words: &str) -> Option<Self> {
        let mut parts = words.split('|');
        let run = parts.next()?.to_string();
        let seed: Vec<f64> = parts
            .next()?
            .split(',')
            .filter_map(|x| x.parse().ok())
            .collect();
        let [x, y, z] = seed[..] else { return None };
        Some(Self {
            run,
            seed: [x, y, z],
            radius_mm: parts.next().and_then(|r| r.parse().ok()).unwrap_or(0.0),
            clean: parts
                .next()
                .unwrap_or("")
                .split(',')
                .filter(|w| !w.is_empty())
                .map(str::to_string)
                .collect(),
        })
    }
}

impl Laid {
    /// Before JSON: the words after a folder in `laid.txt`. The 3D word of
    /// the days before is not carried over.
    fn legacy<'a>(words: impl Iterator<Item = &'a str>) -> Self {
        let mut l = Laid::default();
        for w in words {
            match w.trim() {
                "fill" => l.seg = SegShow::Fill,
                "outline" => l.seg = SegShow::Outline,
                "stats" => l.stats = true,
                "coverage" => l.coverage = true,
                "drawer" => l.drawer = true,
                w if w.starts_with("corr=") => l.corr = CorrMemory::legacy(&w["corr=".len()..]),
                _ => {}
            }
        }
        l
    }
}

/// Whether a file name reads as a statistic map (`zstat1`, `tstat`,
/// `spmT_0001`, `_z.nii`).
pub fn is_statistic(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [
        "zstat", "tstat", "fstat", "zscore", "spmt_", "spmf_", "_z.", "_t.",
    ]
    .iter()
    .any(|k| n.contains(k))
}

/// What each folder had laid on last.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Memory {
    map: BTreeMap<PathBuf, Kept>,
}

impl Memory {
    pub fn default_path() -> PathBuf {
        crate::config::path("laid.json")
    }

    /// Missing or unreadable: empty. What the clocks have run out on is
    /// forgotten (and written back).
    pub fn load(file: &Path) -> Self {
        Self::load_at(file, crate::now_secs())
    }

    /// [`Self::load`] at `now` (unix seconds).
    pub fn load_at(file: &Path, now: u64) -> Self {
        let legacy = |text: &str| -> BTreeMap<PathBuf, Kept> {
            text.lines()
                .filter_map(|l| {
                    let mut parts = l.split('\t');
                    let p = parts.next().filter(|p| !p.is_empty())?;
                    Some((PathBuf::from(p), Laid::legacy(parts)))
                })
                .filter(|(_, l)| *l != Laid::default())
                .map(|(p, laid)| (p, Kept { laid, when: 0 }))
                .collect()
        };
        let mut m = Self {
            map: crate::config::load(file, legacy).unwrap_or_default(),
        };
        if m.decay(now) {
            let _ = crate::config::save(file, &m.map);
        }
        m
    }

    /// Run the clocks (board Idle 04 B); whether anything changed.
    fn decay(&mut self, now: u64) -> bool {
        let before = self.map.clone();
        self.map.retain(|_, k| {
            if k.when == 0 {
                k.when = now;
            }
            let idle = now.saturating_sub(k.when);
            if idle > PASSING_DAYS * DAY {
                k.laid.forget_passing();
            }
            idle <= KEPT_DAYS * DAY && k.laid != Laid::default()
        });
        self.map != before
    }

    pub fn get(&self, folder: &Path) -> Laid {
        self.map
            .get(folder)
            .map(|k| k.laid.clone())
            .unwrap_or_default()
    }

    /// Remember `laid` for `folder`; nothing laid on is forgotten.
    pub fn set(&mut self, file: &Path, folder: &Path, laid: &Laid) -> std::io::Result<()> {
        if &self.get(folder) == laid {
            return Ok(());
        }
        if *laid == Laid::default() {
            self.map.remove(folder);
        } else {
            let k = self.map.entry(folder.to_path_buf()).or_default();
            k.laid = laid.clone();
            if k.when == 0 {
                k.when = crate::now_secs();
            }
        }
        crate::config::save(file, &self.map)
    }

    /// The folder was opened: both clocks start again.
    pub fn touch(&mut self, file: &Path, folder: &Path, now: u64) -> std::io::Result<()> {
        match self.map.get_mut(folder) {
            Some(k) if k.when != now => {
                k.when = now;
                crate::config::save(file, &self.map)
            }
            _ => Ok(()),
        }
    }

    /// Forget everything about `folder` (board Idle 02 B, “forget”).
    pub fn forget(&mut self, file: &Path, folder: &Path) -> std::io::Result<()> {
        if self.map.remove(folder).is_some() {
            crate::config::save(file, &self.map)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_cycles_fill_outline_off() {
        let mut s = SegShow::Fill;
        let mut seen = Vec::new();
        for _ in 0..3 {
            seen.push(s);
            s = s.next();
        }
        assert_eq!(seen, SegShow::ALL);
        for s in SegShow::ALL {
            let (on, line) = s.switches();
            assert_eq!(SegShow::of(on, line), s);
        }
        assert_eq!(SegShow::of(false, true), SegShow::Off);
    }

    #[test]
    fn statistic_names() {
        for n in [
            "sub-01_task-motor_zstat1.nii.gz",
            "spmT_0001.nii",
            "tstat3.nii.gz",
            "x_z.nii",
        ] {
            assert!(is_statistic(n), "{n}");
        }
        for n in [
            "sub-01_T1w.nii.gz",
            "sub-01_bold.nii.gz",
            "desc-aseg_dseg.nii.gz",
        ] {
            assert!(!is_statistic(n), "{n}");
        }
    }

    #[test]
    fn each_folder_remembers_what_was_laid_on() {
        let dir = std::env::temp_dir().join(format!("vb-laid-{}", std::process::id()));
        let file = dir.join("laid.json");
        let (a, b) = (Path::new("/data/a"), Path::new("/data/b"));
        let mut m = Memory::load(&file);
        assert_eq!(m.get(a), Laid::default());
        let both = Laid {
            seg: SegShow::Outline,
            stats: true,
            coverage: true,
            drawer: false,
            corr: Some(CorrMemory {
                run: "sub-01_task-rest_bold.nii.gz".into(),
                seed: [1.0, -2.5, 30.0],
                radius_mm: 3.0,
                clean: vec!["gs".into(), "band".into()],
            }),
            view3d: Some(crate::solo3d::Memory3d {
                cut: Some("plane".into()),
                knife: Some([0.1, 0.2, 0.97]),
                opacity: Some(0.4),
                ..Default::default()
            }),
            cortex: Some(crate::cortex::CortexMemory {
                seg: "sub-01_desc-aseg_dseg.nii.gz".into(),
                labels: vec![3, 42],
            }),
            last: Some("/data/a/sub-01_T1w.nii.gz".into()),
            desk: vec!["/data/a/sub-02_T1w.nii.gz".into()],
            // A window set by hand comes back (board WindowLevel 04 A).
            windows: [("sub-01_FLAIR.nii.gz".to_string(), (310.0, 730.0))].into(),
            pairs: [(PathBuf::from("/data/sub-01_T1w_mni.nii.gz"), PathBuf::from("/data/sub-01_T1w.nii.gz"))].into(),
            looks: [(
                "zstat1.nii.gz".to_string(),
                crate::overlays::Look {
                    by: crate::overlays::By::P,
                    range: crate::overlays::Range::Fixed(2.0, 8.0),
                    edge: "linear".into(),
                    outline: true,
                    min: 20,
                    grid: "smooth".into(),
                    map: "rdbu".into(),
                    reverse: true,
                    bands: 8,
                    ..Default::default()
                },
            )]
            .into(),
            items: [(
                PathBuf::from("/data/a/sub-01_T1w.nii.gz"),
                vec![Item::new("/data/a/zstat1.nii.gz".into(), false)],
            )]
            .into(),
            more: true,
            blocks: vec![Block {
                base: "/data/a/sub-01_T1w.nii.gz".into(),
                items: vec![Item {
                    look: Some(crate::overlays::Look::default()),
                    ..Item::new("/data/a/zstat1.nii.gz".into(), true)
                }],
            }],
            folded: true,
            focus: Some(0),
        };
        let time = Laid {
            drawer: true,
            ..Laid::default()
        };
        m.set(&file, a, &both).unwrap();
        m.set(&file, b, &time).unwrap();
        let back = Memory::load(&file);
        assert_eq!((back.get(a), back.get(b)), (both, time.clone()));
        m.set(&file, a, &Laid::default()).unwrap();
        assert_eq!(Memory::load(&file).get(a), Laid::default());
        assert_eq!(Memory::load(&file).get(b), time);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_old_text_is_read_once() {
        let dir = std::env::temp_dir().join(format!("vb-laid-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("laid.txt"),
            "/data/a\toutline\tcorr=r.nii.gz|1.0,2.0,3.0|3|gs\td3=C:plane\n/data/b\n",
        )
        .unwrap();
        let m = Memory::load(&dir.join("laid.json"));
        let a = m.get(Path::new("/data/a"));
        assert_eq!(a.seg, SegShow::Outline);
        assert_eq!(a.corr.unwrap().seed, [1.0, 2.0, 3.0]);
        assert_eq!(a.view3d, None);
        assert!(dir.join("laid.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_clocks_forget_where_a_folder_was_then_the_folder() {
        let dir = std::env::temp_dir().join(format!("vb-laid-decay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("laid.json");
        let a = Path::new("/data/a");
        let laid = Laid {
            seg: SegShow::Fill,
            drawer: true,
            last: Some("/data/a/x.nii".into()),
            desk: vec!["/data/a/y.nii".into()],
            ..Laid::default()
        };
        let mut m = Memory::load_at(&file, 0);
        m.set(&file, a, &laid).unwrap();
        let t0 = crate::now_secs();
        m.touch(&file, a, t0).unwrap();
        // Within the short clock: all of it.
        assert_eq!(Memory::load_at(&file, t0 + PASSING_DAYS * DAY).get(a), laid);
        // Past it: only the preferences stay (and that is written back).
        let kept = Memory::load_at(&file, t0 + (PASSING_DAYS + 1) * DAY).get(a);
        assert_eq!((kept.seg, kept.drawer, kept.last, kept.desk.len()), (SegShow::Fill, false, None, 0));
        // Opening again starts the clocks again.
        let mut m = Memory::load_at(&file, t0 + 40 * DAY);
        m.touch(&file, a, t0 + 170 * DAY).unwrap();
        assert_eq!(Memory::load_at(&file, t0 + 300 * DAY).get(a).seg, SegShow::Fill);
        // Past the long clock: gone.
        assert_eq!(Memory::load_at(&file, t0 + 351 * DAY).get(a), Laid::default());
        // Forgetting by hand.
        let mut m = Memory::load_at(&file, 0);
        m.set(&file, a, &laid).unwrap();
        m.forget(&file, a).unwrap();
        assert_eq!(Memory::load_at(&file, 0).get(a), Laid::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blocks_are_read_from_a_folder_written_before_them() {
        let (a, b) = (PathBuf::from("/d/a.nii"), PathBuf::from("/d/b.nii"));
        let item = Item::new(PathBuf::from("/d/z.nii"), false);
        let old = Laid {
            desk: vec![a.clone(), b.clone()],
            items: [(b.clone(), vec![item.clone()])].into_iter().collect(),
            ..Laid::default()
        };
        assert_eq!(
            old.blocks(),
            vec![
                Block {
                    base: a.clone(),
                    items: Vec::new()
                },
                Block {
                    base: b,
                    items: vec![item]
                }
            ]
        );
        // Written as blocks, the same file may be two of them.
        let new = Laid {
            blocks: vec![
                Block {
                    base: a.clone(),
                    items: Vec::new()
                };
                2
            ],
            ..Laid::default()
        };
        assert_eq!(new.blocks().len(), 2);
    }

    #[test]
    fn two_files_of_one_name_keep_their_own_keys() {
        // Issue #25.
        let root = Path::new("/data/ds");
        let a = key(root, Path::new("/data/ds/derivatives/pipe-a/sub-01/anat/sub-01_desc-preproc_T1w.nii.gz"));
        let b = key(root, Path::new("/data/ds/derivatives/pipe-b/sub-01/anat/sub-01_desc-preproc_T1w.nii.gz"));
        assert_ne!(a, b);
        assert_eq!(a, "derivatives/pipe-a/sub-01/anat/sub-01_desc-preproc_T1w.nii.gz");
        assert_eq!(key(root, Path::new("/elsewhere/x.nii")), "/elsewhere/x.nii");
    }
}

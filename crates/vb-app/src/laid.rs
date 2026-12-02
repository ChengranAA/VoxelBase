//! What is laid on the image (design board "Implicit").
//!
//! There are no modes. Opening shows the image only; everything else is
//! laid on by its own interaction, where it lives, and they combine: the
//! segmentation filled, outlined or hidden (its row, or L), a statistic map
//! or the runs' coverage as layers, the time drawer of a 4D run. Picking up
//! a brush fills the segmentation and putting it down gives the display
//! back. Each folder remembers what was laid on, in
//! `$VOXELBASE_CONFIG/laid.txt` (`<folder>\t<word>\t<word>…` per line).
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// How the segmentation is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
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

/// What a folder had laid on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Laid {
    pub seg: SegShow,
    /// A statistic map of the subject as a layer.
    pub stats: bool,
    /// The runs' coverage as a layer.
    pub coverage: bool,
    /// The time drawer (only ever restored on a 4D run).
    pub drawer: bool,
    /// InstaCorr: `run file|x,y,z|radius|cleaning` (shell-encoded).
    pub corr: Option<String>,
    /// The 3D view's cut, light and opacity (board Solo3D;
    /// [`crate::solo3d`] encodes it).
    pub view3d: Option<String>,
}

impl Laid {
    fn words(&self) -> Vec<String> {
        let mut w: Vec<String> = Vec::new();
        if self.seg != SegShow::Off {
            w.push(self.seg.code().into());
        }
        if self.stats {
            w.push("stats".into());
        }
        if self.coverage {
            w.push("coverage".into());
        }
        if self.drawer {
            w.push("drawer".into());
        }
        if let Some(c) = &self.corr {
            w.push(format!("corr={c}"));
        }
        if let Some(c) = &self.view3d {
            w.push(format!("d3={c}"));
        }
        w
    }

    fn parse<'a>(words: impl Iterator<Item = &'a str>) -> Self {
        let mut l = Laid::default();
        for w in words {
            match w.trim() {
                "fill" => l.seg = SegShow::Fill,
                "outline" => l.seg = SegShow::Outline,
                "stats" => l.stats = true,
                "coverage" => l.coverage = true,
                "drawer" => l.drawer = true,
                w if w.starts_with("corr=") => l.corr = Some(w["corr=".len()..].to_string()),
                w if w.starts_with("d3=") => l.view3d = Some(w["d3=".len()..].to_string()),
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Memory {
    map: BTreeMap<PathBuf, Laid>,
}

impl Memory {
    pub fn default_path() -> PathBuf {
        crate::recent::default_path().with_file_name("laid.txt")
    }

    /// Missing or unreadable: empty.
    pub fn load(file: &Path) -> Self {
        let map = std::fs::read_to_string(file)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let mut parts = l.split('\t');
                let p = parts.next().filter(|p| !p.is_empty())?;
                Some((PathBuf::from(p), Laid::parse(parts)))
            })
            .collect();
        Self { map }
    }

    pub fn get(&self, folder: &Path) -> Laid {
        self.map.get(folder).cloned().unwrap_or_default()
    }

    /// Remember `laid` for `folder`; nothing laid on is forgotten.
    pub fn set(&mut self, file: &Path, folder: &Path, laid: &Laid) -> std::io::Result<()> {
        if &self.get(folder) == laid {
            return Ok(());
        }
        if *laid == Laid::default() {
            self.map.remove(folder);
        } else {
            self.map.insert(folder.to_path_buf(), laid.clone());
        }
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text: String = self
            .map
            .iter()
            .map(|(p, l)| {
                let mut line = p.display().to_string();
                for w in l.words() {
                    line.push('\t');
                    line.push_str(&w);
                }
                line + "\n"
            })
            .collect();
        std::fs::write(file, text)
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
        let file = dir.join("laid.txt");
        let (a, b) = (Path::new("/data/a"), Path::new("/data/b"));
        let mut m = Memory::load(&file);
        assert_eq!(m.get(a), Laid::default());
        let both = Laid {
            seg: SegShow::Outline,
            stats: true,
            coverage: true,
            drawer: false,
            corr: Some("sub-01_task-rest_bold.nii.gz|1.0,-2.5,30.0|3|gs,band".into()),
            view3d: Some("C:plane;K:0.10,0.20,0.97;O:0.40".into()),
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
}

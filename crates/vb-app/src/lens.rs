//! Lenses: what someone came to do with an image (design board "Flows").
//!
//! Opening always shows the image only (LOOK). A lens is a preset, not a
//! mode: it sets what is shown, the tool and the layout, and everything
//! stays adjustable by hand. Only lenses the files allow are offered, and
//! each folder remembers the last one, in `$VOXELBASE_CONFIG/lenses.txt`
//! (`<folder>\t<lens code>` per line).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::i18n::tr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum Lens {
    /// The image only: quality, artefacts, orientation.
    #[default]
    Look,
    /// The segmentation as 1px outlines over the anatomy.
    Align,
    /// Where the functional runs' fields of view reach on the anatomy.
    Coverage,
    /// A statistic map as a layer: threshold, clusters, peaks.
    Stats,
    /// A 4D run: the mean as the image, the time drawer open.
    Time,
    /// The segmentation filled, a brush in hand.
    Edit,
}

/// What the files around the open image allow.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Offer {
    /// A segmentation pairs with the image (or one is loaded).
    pub segmentation: bool,
    /// The subject has a statistic map on any grid.
    pub statistic: bool,
    /// The open image is a 4D run, or the subject has one.
    pub run: bool,
    /// The open image is 3D (anatomy), so runs can be laid on it.
    pub anatomy: bool,
}

impl Lens {
    pub const ALL: [Lens; 6] = [
        Lens::Look,
        Lens::Align,
        Lens::Coverage,
        Lens::Stats,
        Lens::Time,
        Lens::Edit,
    ];

    /// Dot-matrix name, the same in both languages.
    pub fn name(self) -> &'static str {
        match self {
            Lens::Look => "LOOK",
            Lens::Align => "ALIGN",
            Lens::Coverage => "COVERAGE",
            Lens::Stats => "STATS",
            Lens::Time => "TIME",
            Lens::Edit => "EDIT",
        }
    }

    /// What it is for, one line.
    pub fn goal(self) -> &'static str {
        match self {
            Lens::Look => tr(
                "只看影像：质量、伪影、方向",
                "The image only: quality, artefacts, orientation",
            ),
            Lens::Align => tr(
                "分割画成轮廓，检查和解剖对不对得上",
                "The segmentation as outlines, to check it against the anatomy",
            ),
            Lens::Coverage => tr(
                "功能像的视野落在解剖像的哪里、漏了哪里",
                "Where the functional runs reach on the anatomy, and what they miss",
            ),
            Lens::Stats => tr(
                "统计图作图层：阈值、聚类、峰值",
                "A statistic map as a layer: threshold, clusters, peaks",
            ),
            Lens::Time => tr("时间序列与数据质量", "The time series and data quality"),
            Lens::Edit => tr("修改分割", "Edit the segmentation"),
        }
    }

    /// What is missing when it is not offered.
    pub fn needs(self) -> &'static str {
        match self {
            Lens::Align => tr("需要分割", "Needs a segmentation"),
            Lens::Coverage => tr(
                "需要功能像和一张解剖像",
                "Needs a functional run and an anatomical image",
            ),
            Lens::Stats => tr("需要统计图", "Needs a statistic map"),
            Lens::Time => tr("需要功能像", "Needs a functional run"),
            Lens::Look | Lens::Edit => "",
        }
    }

    /// LOOK and EDIT always; the rest only when the files allow them.
    pub fn offered(self, o: &Offer) -> bool {
        match self {
            Lens::Look | Lens::Edit => true,
            Lens::Align => o.segmentation,
            Lens::Coverage => o.run && o.anatomy,
            Lens::Stats => o.statistic,
            Lens::Time => o.run,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lens::Look => "look",
            Lens::Align => "align",
            Lens::Coverage => "coverage",
            Lens::Stats => "stats",
            Lens::Time => "time",
            Lens::Edit => "edit",
        }
    }

    pub fn parse(code: &str) -> Option<Lens> {
        Lens::ALL.into_iter().find(|l| l.code() == code.trim())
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

/// The last lens of each folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Memory {
    map: BTreeMap<PathBuf, Lens>,
}

impl Memory {
    pub fn default_path() -> PathBuf {
        crate::recent::default_path().with_file_name("lenses.txt")
    }

    /// Missing or unreadable: empty.
    pub fn load(file: &Path) -> Self {
        let map = std::fs::read_to_string(file)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let (p, c) = l.split_once('\t')?;
                Some((PathBuf::from(p), Lens::parse(c)?))
            })
            .collect();
        Self { map }
    }

    pub fn get(&self, folder: &Path) -> Lens {
        self.map.get(folder).copied().unwrap_or_default()
    }

    /// Remember `lens` for `folder` (LOOK is the default, so it is forgotten).
    pub fn set(&mut self, file: &Path, folder: &Path, lens: Lens) -> std::io::Result<()> {
        if self.get(folder) == lens {
            return Ok(());
        }
        if lens == Lens::Look {
            self.map.remove(folder);
        } else {
            self.map.insert(folder.to_path_buf(), lens);
        }
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text: String = self
            .map
            .iter()
            .map(|(p, l)| format!("{}\t{}\n", p.display(), l.code()))
            .collect();
        std::fs::write(file, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_files_allow_is_offered() {
        let none = Offer::default();
        let offered: Vec<_> = Lens::ALL.into_iter().filter(|l| l.offered(&none)).collect();
        assert_eq!(offered, [Lens::Look, Lens::Edit]);
        let all = Offer {
            segmentation: true,
            statistic: true,
            run: true,
            anatomy: true,
        };
        assert!(Lens::ALL.iter().all(|l| l.offered(&all)));
        for l in Lens::ALL {
            assert_eq!(Lens::parse(l.code()), Some(l));
            assert_eq!(l.needs().is_empty(), l.offered(&none));
        }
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
    fn each_folder_remembers_its_lens() {
        let dir = std::env::temp_dir().join(format!("vb-lens-{}", std::process::id()));
        let file = dir.join("lenses.txt");
        let (a, b) = (Path::new("/data/a"), Path::new("/data/b"));
        let mut m = Memory::load(&file);
        assert_eq!(m.get(a), Lens::Look);
        m.set(&file, a, Lens::Align).unwrap();
        m.set(&file, b, Lens::Stats).unwrap();
        let back = Memory::load(&file);
        assert_eq!((back.get(a), back.get(b)), (Lens::Align, Lens::Stats));
        m.set(&file, a, Lens::Look).unwrap();
        assert_eq!(Memory::load(&file).get(a), Lens::Look);
        assert_eq!(Memory::load(&file).get(b), Lens::Stats);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

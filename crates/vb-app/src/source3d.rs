//! What the 3D view draws (board Source3D): first the source — the
//! segmentation (SEG), FreeSurfer surfaces (FS), other meshes (MESH) or the
//! image itself (IMAGE) — then how. Only the sources that are open are
//! offered; ⌘ puts a second one beside the first (SEG + FS), the image is
//! drawn alone.

use std::path::{Path, PathBuf};

use crate::Viewer;
use crate::meshes::MeshLayer;
use crate::volume3d::Draw;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    Seg,
    Fs,
    Mesh,
    Image,
}

impl Source {
    pub const ALL: [Source; 4] = [Source::Seg, Source::Fs, Source::Mesh, Source::Image];

    pub fn word(self) -> &'static str {
        match self {
            Source::Seg => "SEG",
            Source::Fs => "FS",
            Source::Mesh => "MESH",
            Source::Image => "IMAGE",
        }
    }

    fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// A set of sources.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sources(u8);

impl Sources {
    pub fn one(s: Source) -> Self {
        Self(s.bit())
    }

    pub fn has(self, s: Source) -> bool {
        self.0 & s.bit() != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn len(self) -> usize {
        self.0.count_ones() as usize
    }

    pub fn iter(self) -> impl Iterator<Item = Source> {
        Source::ALL.into_iter().filter(move |s| self.has(*s))
    }

    fn and(self, o: Sources) -> Sources {
        Sources(self.0 & o.0)
    }

    /// `s` added, or taken away (never the last one). The image is drawn
    /// alone: adding it, or adding to it, starts over.
    pub fn toggled(self, s: Source) -> Sources {
        if self.has(s) {
            let rest = Sources(self.0 & !s.bit());
            return if rest.is_empty() { self } else { rest };
        }
        if s == Source::Image || self.has(Source::Image) {
            return Sources::one(s);
        }
        Sources(self.0 | s.bit())
    }

    /// `seg+fs`, for laid.json.
    pub fn code(self) -> String {
        self.iter()
            .map(|s| s.word().to_lowercase())
            .collect::<Vec<_>>()
            .join("+")
    }

    pub fn from_code(code: &str) -> Sources {
        let mut out = Sources::default();
        for w in code.split('+') {
            if let Some(s) = Source::ALL.into_iter().find(|s| s.word().eq_ignore_ascii_case(w)) {
                out.0 |= s.bit();
            }
        }
        out
    }
}

/// A FreeSurfer surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FsSurface {
    White,
    Pial,
    Inflated,
    Sphere,
}

impl FsSurface {
    pub const ALL: [FsSurface; 4] = [
        FsSurface::White,
        FsSurface::Pial,
        FsSurface::Inflated,
        FsSurface::Sphere,
    ];

    pub fn word(self) -> &'static str {
        match self {
            FsSurface::White => "WHITE",
            FsSurface::Pial => "PIAL",
            FsSurface::Inflated => "INFL",
            FsSurface::Sphere => "SPHERE",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Hemi {
    Lh,
    Rh,
    #[default]
    Both,
}

impl Hemi {
    pub const ALL: [Hemi; 3] = [Hemi::Lh, Hemi::Rh, Hemi::Both];

    pub fn word(self) -> &'static str {
        match self {
            Hemi::Lh => "LH",
            Hemi::Rh => "RH",
            Hemi::Both => "BOTH",
        }
    }

    fn holds(self, h: Hemi) -> bool {
        self == Hemi::Both || self == h
    }
}

/// What colours a FreeSurfer surface underneath: statistics are layers
/// with their own eyes, so COLOR is the base only (board I3DConflicts 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FsColor {
    Curv,
    Thick,
    Annot,
}

impl FsColor {
    pub const ALL: [FsColor; 3] = [FsColor::Curv, FsColor::Thick, FsColor::Annot];

    pub fn word(self) -> &'static str {
        match self {
            FsColor::Curv => "CURV",
            FsColor::Thick => "THICK",
            FsColor::Annot => "ANNOT",
        }
    }
}

/// A FreeSurfer surface by its file name: `lh.pial`, `rh.white`,
/// `lh.inflated`, `lh.sphere` (and their `.gii` / `.surf.gii` forms,
/// `hemi-L_pial.surf.gii`).
pub fn fs_kind(name: &str) -> Option<(Hemi, FsSurface)> {
    let n = name.to_ascii_lowercase();
    let hemi = if n.starts_with("lh.") || n.contains("hemi-l_") || n.contains(".l.") {
        Hemi::Lh
    } else if n.starts_with("rh.") || n.contains("hemi-r_") || n.contains(".r.") {
        Hemi::Rh
    } else {
        return None;
    };
    let rest = n
        .trim_start_matches("lh.")
        .trim_start_matches("rh.")
        .trim_end_matches(".gii")
        .trim_end_matches(".surf");
    let kind = if rest.contains("inflated") {
        FsSurface::Inflated
    } else if rest.contains("sphere") {
        FsSurface::Sphere
    } else if rest.contains("pial") {
        FsSurface::Pial
    } else if rest.contains("white") || rest.contains("smoothwm") || rest.contains("orig") {
        FsSurface::White
    } else {
        return None;
    };
    Some((hemi, kind))
}

fn hemi_word(h: Hemi) -> &'static str {
    if h == Hemi::Rh { "rh" } else { "lh" }
}

/// A sibling of a FreeSurfer surface: `lh.curv` next to `lh.pial`, or
/// `../label/lh.aparc.annot`.
fn sibling(m: &MeshLayer, h: Hemi, c: FsColor) -> Option<PathBuf> {
    let dir = m.path.parent()?;
    let hw = hemi_word(h);
    let p = match c {
        FsColor::Curv => dir.join(format!("{hw}.curv")),
        FsColor::Thick => dir.join(format!("{hw}.thickness")),
        FsColor::Annot => dir.parent()?.join("label").join(format!("{hw}.aparc.annot")),
    };
    p.is_file().then_some(p)
}

/// The annotation beside a FreeSurfer surface (`../label/lh.aparc.annot`).
pub fn annot_beside(m: &MeshLayer) -> Option<PathBuf> {
    let h = fs_kind(&m.file_name()).map_or(Hemi::Lh, |x| x.0);
    sibling(m, h, FsColor::Annot)
}

/// Whether a per-vertex map is FreeSurfer's own geometry (curv, sulc,
/// thickness, area) rather than a statistic laid on.
pub fn is_geometry_map(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["curv", "sulc", "thickness", "area", "volume", "jacobian"]
        .iter()
        .any(|k| n.ends_with(k) || n.contains(&format!(".{k}")))
}

impl Viewer {
    /// The sources there are to draw.
    pub fn sources_open(&self) -> Sources {
        let mut s = Sources::default();
        if self.seg.labels.allocated_bricks() > 0 {
            s.0 |= Source::Seg.bit();
        }
        for m in &self.meshes {
            if !m.placed() || m.missing {
                continue;
            }
            s.0 |= if fs_kind(&m.file_name()).is_some() {
                Source::Fs.bit()
            } else {
                Source::Mesh.bit()
            };
        }
        if !self.mesh_only {
            s.0 |= Source::Image.bit();
        }
        s
    }

    /// What is drawn: the choice, among the open sources; else the
    /// default (board Source3D 04): FreeSurfer surfaces, else the
    /// segmentation, else other meshes, else the image.
    pub fn sources_3d(&self) -> Sources {
        let open = self.sources_open();
        if let Some(c) = self.surface.solo.sources {
            let c = c.and(open);
            if !c.is_empty() {
                return c;
            }
        }
        for s in [Source::Fs, Source::Seg, Source::Mesh, Source::Image] {
            if open.has(s) {
                return Sources::one(s);
            }
        }
        Sources::one(Source::Mesh)
    }

    /// Draw `s` alone, or (⌘) beside what is drawn.
    pub fn pick_source_3d(&mut self, s: Source, beside: bool) {
        let now = self.sources_3d();
        let next = if beside { now.toggled(s) } else { Sources::one(s) };
        self.surface.solo.sources = Some(next);
        if next.has(Source::Image) && self.surface.vol.draw.is_none_or(|d| d == Draw::Seg) {
            self.surface.vol.draw = Some(Draw::Surface);
        }
        self.meshes_generation += 1;
        if next.has(Source::Fs) {
            self.apply_fs_color();
        }
    }

    /// The FreeSurfer surfaces there are, in their order.
    pub fn fs_surfaces(&self) -> Vec<FsSurface> {
        let mut out: Vec<FsSurface> = FsSurface::ALL
            .into_iter()
            .filter(|k| {
                self.meshes
                    .iter()
                    .any(|m| fs_kind(&m.file_name()).is_some_and(|(_, x)| x == *k))
            })
            .collect();
        out.dedup();
        out
    }

    /// The FreeSurfer surface drawn: the choice, else PIAL, else the first.
    pub fn fs_surface(&self) -> Option<FsSurface> {
        let have = self.fs_surfaces();
        self.surface
            .solo
            .fs_surface
            .filter(|k| have.contains(k))
            .or_else(|| have.contains(&FsSurface::Pial).then_some(FsSurface::Pial))
            .or_else(|| have.first().copied())
    }

    pub fn set_fs_surface(&mut self, k: FsSurface) {
        self.surface.solo.fs_surface = Some(k);
        self.surface.solo.surface_at = None;
        self.surface.solo.surface_glide = None;
        self.meshes_generation += 1;
        self.apply_fs_color();
    }

    /// Whether both hemispheres are there.
    pub fn fs_hemis(&self) -> bool {
        let has = |h: Hemi| {
            self.meshes
                .iter()
                .any(|m| fs_kind(&m.file_name()).is_some_and(|(x, _)| x == h))
        };
        has(Hemi::Lh) && has(Hemi::Rh)
    }

    pub fn hemi(&self) -> Hemi {
        self.surface.solo.hemi
    }

    pub fn set_hemi(&mut self, h: Hemi) {
        self.surface.solo.hemi = h;
        self.meshes_generation += 1;
    }

    /// Whether mesh `m` is drawn in 3D under the sources chosen (its eye
    /// and IN 3D still apply).
    pub fn mesh_in_source(&self, m: &MeshLayer) -> bool {
        let s = self.sources_3d();
        match fs_kind(&m.file_name()) {
            Some((h, k)) => {
                !self.morphing()
                    && s.has(Source::Fs)
                    && self.fs_surface() == Some(k)
                    && self.surface.solo.hemi.holds(h)
            }
            None => s.has(Source::Mesh),
        }
    }

    /// Whether the segmentation's surface is drawn.
    pub fn seg_in_source(&self) -> bool {
        self.sources_3d().has(Source::Seg)
    }

    /// The colourings the drawn FreeSurfer surfaces have.
    pub fn fs_colors(&self) -> Vec<FsColor> {
        let fs: Vec<&MeshLayer> = self
            .meshes
            .iter()
            .filter(|m| fs_kind(&m.file_name()).is_some())
            .collect();
        FsColor::ALL
            .into_iter()
            .filter(|&c| {
                fs.iter().any(|m| {
                    let h = fs_kind(&m.file_name()).map_or(Hemi::Lh, |x| x.0);
                    match c {
                        FsColor::Annot => m.annotation.is_some() || sibling(m, h, c).is_some(),
                        _ => sibling(m, h, c).is_some(),
                    }
                })
            })
            .collect()
    }

    /// The colouring: the choice, else CURV (board Source3D 04,
    /// I3DConflicts 2).
    pub fn fs_color(&self) -> Option<FsColor> {
        let have = self.fs_colors();
        self.surface
            .solo
            .fs_color
            .filter(|c| have.contains(c))
            .or_else(|| have.contains(&FsColor::Curv).then_some(FsColor::Curv))
    }

    pub fn set_fs_color(&mut self, c: FsColor) {
        self.surface.solo.fs_color = Some(c);
        self.apply_fs_color();
    }

    /// Colour every FreeSurfer surface as [`fs_color`](Self::fs_color)
    /// says, reading `lh.curv`, `lh.thickness` or the annotation beside it;
    /// statistics lie over it as their rows' eyes say.
    pub fn apply_fs_color(&mut self) {
        let Some(c) = self.fs_color() else {
            return;
        };
        let mut changed = false;
        for m in &mut self.meshes {
            let Some((h, _)) = fs_kind(&m.file_name()) else {
                continue;
            };
            if !m.stats_shown {
                m.stats_shown = true;
                changed = true;
            }
            if c == FsColor::Annot {
                if m.annotation.is_none()
                    && let Some(p) = sibling(m, h, c)
                {
                    changed |= m.load_annotation(&p).is_ok();
                }
                continue;
            }
            if m.annotation.take().is_some() {
                changed = true;
            }
            let geometry = if c == FsColor::Thick { FsColor::Thick } else { FsColor::Curv };
            if let Some(p) = sibling(m, h, geometry) {
                let name = p.file_name().map(|n| n.to_string_lossy().to_string());
                if m.map.as_ref().map(|x| &x.name) != name.as_ref() {
                    changed |= m.load_map(&p).is_ok();
                }
            }
        }
        if changed {
            self.meshes_generation += 1;
        }
    }
}

/// A path's file name.
pub fn file_name(p: &Path) -> String {
    p.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freesurfer_surfaces_are_known_by_name() {
        assert_eq!(fs_kind("lh.pial"), Some((Hemi::Lh, FsSurface::Pial)));
        assert_eq!(fs_kind("rh.white"), Some((Hemi::Rh, FsSurface::White)));
        assert_eq!(fs_kind("lh.inflated"), Some((Hemi::Lh, FsSurface::Inflated)));
        assert_eq!(
            fs_kind("sub-01_hemi-R_pial.surf.gii"),
            Some((Hemi::Rh, FsSurface::Pial))
        );
        assert_eq!(fs_kind("tumor.stl"), None);
        assert!(is_geometry_map("lh.thickness") && !is_geometry_map("lh.sig.mgh"));
    }

    #[test]
    fn the_image_is_drawn_alone() {
        let s = Sources::one(Source::Seg).toggled(Source::Fs);
        assert!(s.has(Source::Seg) && s.has(Source::Fs));
        assert_eq!(s.toggled(Source::Image), Sources::one(Source::Image));
        assert_eq!(s.toggled(Source::Fs), Sources::one(Source::Seg));
        assert_eq!(Sources::one(Source::Seg).toggled(Source::Seg), Sources::one(Source::Seg));
        assert_eq!(Sources::from_code(&s.code()), s);
    }
}

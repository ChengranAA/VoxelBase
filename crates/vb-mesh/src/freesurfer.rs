//! Discover and read files in a single FreeSurfer subject directory.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use vb_core::{Volume, mgh};

use crate::import::{FreeSurferSurface, read_freesurfer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hemisphere {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceKind {
    White,
    Pial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeKind {
    Orig,
    T1,
    Brain,
    BrainMask,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceFile {
    pub hemisphere: Hemisphere,
    pub kind: SurfaceKind,
    path: PathBuf,
}

impl SurfaceFile {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Read the mesh and any embedded reconstruction geometry.
    pub fn read(&self) -> io::Result<FreeSurferSurface> {
        read_freesurfer(&self.path)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeFile {
    pub kind: VolumeKind,
    path: PathBuf,
}

impl VolumeFile {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn read_header(&self) -> io::Result<mgh::Header> {
        mgh::read_header(&self.path)
    }

    pub fn read_frame(&self, index: u32) -> io::Result<Volume<f32>> {
        mgh::read_frame(&self.path, index)
    }
}

/// A catalog of the supported files found in one FreeSurfer subject directory.
#[derive(Debug, Clone)]
pub struct FreeSurferSubject {
    root: PathBuf,
    surfaces: Vec<SurfaceFile>,
    volumes: Vec<VolumeFile>,
}

impl FreeSurferSubject {
    /// Open a subject such as `$SUBJECTS_DIR/sub-01`. Partial reconstructions
    /// are accepted when at least one supported file exists. Discovery reads
    /// directory metadata; asset contents are loaded by their read methods.
    ///
    /// For each volume name, prefer the `.mgz` file when both encodings exist.
    /// The caller selects which volume to use as a surface reference.
    pub fn open(root: impl AsRef<Path>) -> io::Result<Self> {
        let root = fs::canonicalize(root)?;
        if !fs::metadata(&root)?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("{} is not a directory", root.display()),
            ));
        }

        let mut surfaces = Vec::new();
        let surf = root.join("surf");
        for (hemisphere, prefix) in [(Hemisphere::Left, "lh"), (Hemisphere::Right, "rh")] {
            for (kind, name) in [(SurfaceKind::White, "white"), (SurfaceKind::Pial, "pial")] {
                let path = surf.join(format!("{prefix}.{name}"));
                if is_asset(&path)? {
                    surfaces.push(SurfaceFile {
                        hemisphere,
                        kind,
                        path,
                    });
                }
            }
        }

        let mut volumes = Vec::new();
        let mri = root.join("mri");
        for (kind, name) in [
            (VolumeKind::Orig, "orig"),
            (VolumeKind::T1, "T1"),
            (VolumeKind::Brain, "brain"),
            (VolumeKind::BrainMask, "brainmask"),
        ] {
            for extension in ["mgz", "mgh"] {
                let path = mri.join(format!("{name}.{extension}"));
                if is_asset(&path)? {
                    volumes.push(VolumeFile { kind, path });
                    break;
                }
            }
        }

        if surfaces.is_empty() && volumes.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "{} contains no supported FreeSurfer subject files",
                    root.display()
                ),
            ));
        }
        Ok(Self {
            root,
            surfaces,
            volumes,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn surfaces(&self) -> &[SurfaceFile] {
        &self.surfaces
    }

    pub fn volumes(&self) -> &[VolumeFile] {
        &self.volumes
    }

    pub fn surface(&self, hemisphere: Hemisphere, kind: SurfaceKind) -> Option<&SurfaceFile> {
        self.surfaces
            .iter()
            .find(|f| f.hemisphere == hemisphere && f.kind == kind)
    }

    pub fn volume(&self, kind: VolumeKind) -> Option<&VolumeFile> {
        self.volumes.iter().find(|f| f.kind == kind)
    }
}

fn is_asset(path: &Path) -> io::Result<bool> {
    match fs::metadata(path) {
        Ok(metadata) => Ok(metadata.is_file()),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(io::Error::new(
            error.kind(),
            format!("{}: {error}", path.display()),
        )),
    }
}

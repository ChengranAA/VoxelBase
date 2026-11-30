//! Optional real fixtures documented in the README.

use std::{env, path::PathBuf};

use sha2::{Digest, Sha256};
use vb_core::{Dims, mgh};
use vb_mesh::freesurfer::{FreeSurferSubject, Hemisphere, SurfaceKind, VolumeKind};
use vb_mesh::import::{self, TriangleMesh};

fn fixtures() -> PathBuf {
    env::var_os("VOXELBASE_SURFACE_QA").unwrap().into()
}

#[test]
#[ignore = "requires the public MNE sample and installed FreeSurfer fsaverage"]
fn real_freesurfer() {
    let root = fixtures();
    assert!(FreeSurferSubject::open(&root).is_err());
    let subject = FreeSurferSubject::open(root.join("sample")).unwrap();
    assert_eq!(subject.surfaces().len(), 1);
    assert_eq!(subject.volumes().len(), 1);
    assert!(
        subject
            .surface(Hemisphere::Right, SurfaceKind::Pial)
            .is_none()
    );
    assert!(subject.volume(VolumeKind::Orig).is_none());
    let surface = subject
        .surface(Hemisphere::Left, SurfaceKind::White)
        .unwrap()
        .read()
        .unwrap();
    // NiBabel 5.3.3, little-endian float32 vertices and uint32 triangles.
    check_mesh(
        &surface.mesh,
        [155407, 310810],
        [
            "f04ab49143ce48de756c16e14b4578a1b7822867159c5f97ea8419ef558e0681",
            "b6fe0ecab3785aa6280817cd4b78853de9a7a3ccc45bcddb1b446caea46c7695",
        ],
    );
    let reference = surface.reference.unwrap();
    assert_eq!(reference.dims, Dims([256; 3]));
    close(
        reference.tkr_to_scanner().unwrap().apply([0.0; 3]),
        [-5.273612976, 9.039085388, -27.287963867],
        1e-6,
    );

    let image = subject.volume(VolumeKind::T1).unwrap();
    assert!(image.path().ends_with("mri/T1.mgz"));
    let header = image.read_header().unwrap();
    assert_eq!(header.geometry.dims, Dims([86; 3]));
    assert_eq!(header.frames, 1);
    let affine = header.geometry.vox_to_scanner;
    close(
        affine.apply([0.0; 3]),
        [123.72639465, -119.96092987, 101.71203613],
        1e-5,
    );
    close(
        header.geometry.vox_to_tkr.apply([0.0; 3]),
        [129.0, -129.0, 129.0],
        1e-7,
    );
    let vertex = surface.mesh.positions[0].map(f64::from);
    close(
        reference.tkr_to_scanner().unwrap().apply(vertex),
        header.geometry.tkr_to_scanner().unwrap().apply(vertex),
        2e-5,
    );
    let volume = image.read_frame(0).unwrap();
    assert_eq!(volume.dims, header.geometry.dims);
    assert_eq!(volume.affine, affine);
    assert_eq!(
        hash(volume.data.iter().map(|v| v.to_le_bytes())),
        "5ed1921951dc5b3284c7ce32d96c9a88ab1e81857ad5292fbbd92d61d775e45a"
    );
    assert_eq!(
        mgh::read_frame(image.path().with_extension("mgh"), 0)
            .unwrap()
            .data,
        volume.data
    );
    assert!(image.read_frame(1).is_err());

    let average = PathBuf::from(env::var_os("VOXELBASE_FSAVERAGE").unwrap());
    let average = FreeSurferSubject::open(average).unwrap();
    assert_eq!(average.surfaces().len(), 4);
    let origin = average.volume(VolumeKind::Orig).unwrap();
    assert_eq!(origin.read_header().unwrap().geometry.dims, Dims([256; 3]));
    let pial = average
        .surface(Hemisphere::Right, SurfaceKind::Pial)
        .unwrap()
        .read()
        .unwrap();
    check_mesh(
        &pial.mesh,
        [163842, 327680],
        [
            "e0f79c102fb3ce54aef21a88740cda4cdd6ca9d6d687d2bec20d58ebc7ec64af",
            "e4d1c5eff37285c6ca1e220f48b0346285d74259b8aa0d629e81463e762394aa",
        ],
    );
}

#[test]
#[ignore = "requires the public trimesh model fixtures"]
fn real_obj_and_stl() {
    let root = fixtures().join("meshes");
    // Triangles across multiple groups, and a separate quad-only model.
    let obj = import::read_obj(root.join("groups.obj")).unwrap();
    assert_eq!(obj.triangles.len(), 2308);
    assert_eq!(
        triangle_positions_hash(&obj),
        "70290da71e42ea6eb833113e18c209e4b1d866ecf30d95f5d1ae14de493aff59",
    );
    let quads = import::read_obj(root.join("quadknot.obj")).unwrap();
    assert_eq!(quads.triangles.len(), 2880);
    assert_eq!(
        triangle_positions_hash(&quads),
        "29e272c296f1a962e8c13649e1e32577c4f7c068542e17cc536a01bd7b531e93",
    );
    let stl = import::read_stl(root.join("teapot.stl")).unwrap();
    assert_eq!(stl.triangles.len(), 894);
    assert_eq!(stl.positions.len(), 480);
    assert_eq!(
        triangle_positions_hash(&stl),
        "5705be3d5f7f1a6ebf7746e242e5269c9bee7701695ba3b727bffd7dcdee4b2e",
    );
    let (min, max) = stl.positions.iter().fold(
        ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]),
        |(lo, hi), pos| {
            (
                std::array::from_fn(|i| lo[i].min(pos[i])),
                std::array::from_fn(|i| hi[i].max(pos[i])),
            )
        },
    );
    close(
        min.map(f64::from),
        [-28.85918045, -19.65417671, 0.87010741],
        1e-6,
    );
    close(
        max.map(f64::from),
        [34.31052399, 19.65417671, 30.35141182],
        1e-6,
    );
    let ascii = root.join("teapot-ascii.stl");
    if ascii.is_file() {
        assert_eq!(import::read_stl(ascii).unwrap(), stl);
    }
}

fn triangle_positions_hash(mesh: &TriangleMesh) -> String {
    hash(
        mesh.triangles
            .iter()
            .flatten()
            .flat_map(|&i| mesh.positions[i as usize].map(f32::to_le_bytes)),
    )
}

fn check_mesh(mesh: &TriangleMesh, counts: [usize; 2], digests: [&str; 2]) {
    assert_eq!([mesh.positions.len(), mesh.triangles.len()], counts);
    assert_eq!(
        hash(mesh.positions.iter().flatten().map(|v| v.to_le_bytes())),
        digests[0]
    );
    assert_eq!(
        hash(mesh.triangles.iter().flatten().map(|v| v.to_le_bytes())),
        digests[1]
    );
}

fn hash(bytes: impl Iterator<Item = [u8; 4]>) -> String {
    let mut digest = Sha256::new();
    for b in bytes {
        digest.update(b);
    }
    format!("{:x}", digest.finalize())
}

fn close(a: [f64; 3], b: [f64; 3], epsilon: f64) {
    for (a, b) in a.into_iter().zip(b) {
        assert!((a - b).abs() < epsilon, "{a} differs from {b}");
    }
}

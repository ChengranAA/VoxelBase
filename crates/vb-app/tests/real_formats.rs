//! Real fixtures stay outside the repository. See the README for how to
//! prepare them and run these opt-in tests.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use vb_app::{dicom, files::Workspace, open};
use vb_core::{Dims, nifti};

fn fixtures() -> PathBuf {
    std::env::var_os("VOXELBASE_FORMAT_QA")
        .expect("set VOXELBASE_FORMAT_QA to the fixture directory")
        .into()
}

#[test]
#[ignore = "requires the public 3D Slicer DICOM fixture"]
fn real_dicom_head() {
    let root = fixtures().join("slicer-mr");
    let (workspace, target) = Workspace::for_input(&root).unwrap();
    assert_eq!(workspace.images.len(), 1);
    let entry = &workspace.images[0];
    let series = entry.dicom.as_ref().unwrap();
    assert_eq!(series.files.len(), 130);
    // Opening a non-representative slice selects its whole series.
    let (_, selected) = Workspace::for_input(series.files.last().unwrap()).unwrap();
    assert_eq!(selected, target);

    let volume = dicom::read(series, |_| {}).unwrap();
    assert_eq!(volume.dims, Dims([256, 256, 130]));
    let expected = [
        [0.0, 0.0, 1.3, -86.6449],
        [-1.0, 0.0, 0.0, 133.9286],
        [0.0, -1.0, 0.0, 116.7857],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for (actual, expected) in volume
        .affine
        .0
        .iter()
        .flatten()
        .zip(expected.iter().flatten())
    {
        assert!((actual - expected).abs() < 1e-6);
    }
    // Decoded independently with pydicom 3.0.1, sorted by patient position,
    // with the modality LUT applied, then stored as little-endian f32.
    assert_eq!(
        voxel_digest(&volume.data),
        "f6016c16a5ddad3bcb151637954185eea9b5bad620eefebafd3ee529a0d7cebf"
    );
    let doc = open::open_entry(&target, Some(entry), None, false, None, |_| {}).unwrap();
    assert_eq!(doc.viewer.image.dims(), volume.dims);
    assert_eq!(doc.viewer.image.affine(), volume.affine);
}

#[test]
#[ignore = "requires the public pydicom enhanced CT fixture"]
fn real_dicom_enhanced_ct() {
    let (workspace, _) = Workspace::for_input(&fixtures().join("enhanced-ct")).unwrap();
    let volume = dicom::read(workspace.images[0].dicom.as_ref().unwrap(), |_| {}).unwrap();
    assert_eq!(volume.dims, Dims([512, 512, 2]));
    assert_eq!(
        volume.affine.0,
        [
            [0.388672, 0.0, 0.0, -99.5],
            [0.0, -0.388672, 0.0, 301.5],
            [0.0, 0.0, -10.0, -149.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    );
    // Reference applies the Enhanced CT pixel value transform to obtain HU.
    assert_eq!(
        voxel_digest(&volume.data),
        "94b43b51a08d555481d9377c030b6b9a6999aa6298b098e01b0d4b1a7be2b200"
    );
}

#[test]
#[ignore = "requires the format QA folder (Philips enhanced, pydicom emri, compressed copies)"]
fn real_dicom_enhanced_files_with_several_volumes() {
    // One row per volume in a file (magnitude / phase, echoes), one per
    // folder for copies of the same series, and nothing that cannot open.
    let (workspace, _) = Workspace::for_input(&fixtures()).unwrap();
    let rows = |dir: &str| {
        workspace
            .images
            .iter()
            .filter(|e| e.rel.starts_with(dir))
            .collect::<Vec<_>>()
    };
    let t1 = rows("philips-t1");
    let parts: Vec<_> = t1.iter().map(|e| e.dicom.as_ref().unwrap().part).collect();
    assert_eq!(parts, [Some("MAG"), Some("PHASE")]);
    assert_eq!(rows("compression/raw").len(), 4);
    assert_eq!(rows("enhanced-ct-rle").len(), 1);
    assert!(rows("emri/raw")[0].dicom.as_ref().unwrap().unplaced);
    for e in &workspace.images {
        let doc = open::open_entry(&e.path, Some(e), None, false, None, |_| {});
        assert!(doc.is_ok(), "{}: {:?}", e.rel.display(), doc.err());
    }
    let volume = dicom::read(t1[0].dicom.as_ref().unwrap(), |_| {}).unwrap();
    assert_eq!(volume.dims, Dims([256, 256, 32]));
}

fn voxel_digest(voxels: &[f32]) -> String {
    let mut sum = Sha256::new();
    for voxel in voxels {
        sum.update(voxel.to_le_bytes());
    }
    format!("{:x}", sum.finalize())
}

#[test]
#[ignore = "requires the public ds001168 NIfTI images and their Zstandard copies"]
fn real_nifti_zstd() {
    let root = fixtures();
    let bids: PathBuf = std::env::var_os("VOXELBASE_FORMAT_BIDS")
        .expect("set VOXELBASE_FORMAT_BIDS to the ds001168 dataset")
        .into();
    let session = bids.join("sub-01/ses-1");
    compare_nifti(
        &session.join("anat/sub-01_ses-1_T1w.nii.gz"),
        &root.join("sub-01_ses-1_T1w.nii.zst"),
        1,
    );
    compare_nifti(
        &session.join("func/sub-01_ses-1_task-rest_acq-prefrontal_bold.nii.gz"),
        &root.join("sub-01_ses-1_task-rest_acq-prefrontal_bold.nii.zst"),
        150,
    );
}

fn compare_nifti(gzip: &Path, zstd: &Path, frames: u64) {
    let head = nifti::read_header(zstd).unwrap();
    assert_eq!(head.frames, frames);
    for frame in if frames == 1 {
        vec![0]
    } else {
        vec![0, frames / 2, frames - 1]
    } {
        let (a_head, a) = nifti::read_frame(gzip, frame).unwrap();
        let (b_head, b) = nifti::read_frame(zstd, frame).unwrap();
        assert_eq!(a_head.datatype, b_head.datatype);
        assert_eq!(a_head.pixdim, b_head.pixdim);
        assert_eq!(a.dims, b.dims);
        assert_eq!(a.affine, b.affine);
        assert!(
            a.data
                .iter()
                .zip(b.data)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
    }
}

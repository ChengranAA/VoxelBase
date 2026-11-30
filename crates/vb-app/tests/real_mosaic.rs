//! Run with the pinned dcm_qa_mosaic fixtures described in the README.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use vb_app::dicom::mosaic::MosaicSeries;
use vb_core::Dims;

#[test]
#[ignore = "requires the public Siemens Prisma EPI fixtures"]
fn real_siemens_mosaics() {
    let root = PathBuf::from(std::env::var_os("VOXELBASE_MOSAIC_QA").unwrap());
    let ascending = files(&root.join("ep2d_Asc_2"));
    let head_to_foot = files(&root.join("ep2d_Int_HF_5"));

    check(
        &ascending,
        [
            [-3.203125, 0.0, 0.0, 102.5],
            [0.0, -3.178563238, -0.444965325, 128.871376060],
            [0.0, -0.395910985, 3.572394996, -48.637107626],
            [0.0, 0.0, 0.0, 1.0],
        ],
        "bd309f4be3f56ac74d17d3d43ced9f56e196a873915bebec4242ed2eb456b484",
    );
    check(
        &head_to_foot,
        [
            [-3.203125, 0.0, 0.0, 102.5],
            [0.0, -3.161920847, 0.575572271, 106.242124137],
            [0.0, -0.512119440, -3.553690447, 75.550770699],
            [0.0, 0.0, 0.0, 1.0],
        ],
        "c79da0cf09b90548c67dcd170635ae4a6c68e22c544dbdf09b93cb6685018bcf",
    );

    let mixed = MosaicSeries::open([&ascending[0], &head_to_foot[0]]).unwrap_err();
    assert!(mixed.contains("acquisition or voxel grid differs"));
    let duplicate = MosaicSeries::open([&ascending[0], &ascending[0]]).unwrap_err();
    assert!(duplicate.contains("duplicate Siemens mosaic frame order keys"));
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "dcm"))
        .collect();
    // The fixture names have ascending instance numbers. Supply them in
    // reverse order and compare in acquisition order.
    paths.sort_unstable_by(|a, b| b.cmp(a));
    paths
}

fn check(files: &[PathBuf], affine: [[f64; 4]; 4], expected: &str) {
    let series = MosaicSeries::open(files).unwrap();
    assert_eq!(series.dims(), Dims([64, 64, 36]));
    assert_eq!(series.frame_count(), 6);
    assert_eq!(series.tr_seconds(), Some(3.2));
    for (a, b) in series
        .affine()
        .0
        .iter()
        .flatten()
        .zip(affine.iter().flatten())
    {
        assert!((a - b).abs() < 1e-6);
    }
    assert!(series.frame(series.frame_count()).is_err());

    // NiBabel 5.3.3 MosaicWrapper, sorted by InstanceNumber, transposed
    // from (row, column, slice) to x-fastest voxels and cast to <f32.
    let mut digest = Sha256::new();
    for i in 0..series.frame_count() {
        let volume = series.frame(i).unwrap();
        assert_eq!(volume.dims, series.dims());
        assert_eq!(volume.affine, series.affine());
        for voxel in volume.data {
            digest.update(voxel.to_le_bytes());
        }
    }
    assert_eq!(format!("{:x}", digest.finalize()), expected);
}

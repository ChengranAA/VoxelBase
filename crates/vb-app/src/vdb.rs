//! The volume as OpenVDB, for Blender (board I3DOutIn 07 B): one float
//! grid, `density`, in the standard 5-4-3 tree, uncompressed. Only what
//! a reader needs is written: the header, the grid's descriptor with its
//! offsets, a `class` of `fog volume`, an affine transform (grid voxel →
//! scanner mm), the topology and the leaf values. Voxels of 0 are left
//! out (inactive background).

use std::collections::BTreeMap;
use std::path::Path;

use vb_core::Affine;

/// OpenVDB's magic number and the file format it writes (OpenVDB 10).
const MAGIC: i64 = 0x5644_4220;
const FILE_VERSION: u32 = 224;
const LIBRARY: (u32, u32) = (10, 0);
/// All of a node's values follow, no mask (io::NO_MASK_AND_ALL_VALS).
const ALL_VALUES: u8 = 6;

/// A leaf: 8³ values and which are on.
struct Leaf {
    values: [f32; 512],
    mask: [u64; 8],
}

/// A node of 128³ under the top one: its leaves (indices) and origin.
type Mid = (Vec<usize>, [i32; 3]);

fn put_str(b: &mut Vec<u8>, s: &str) {
    b.extend_from_slice(&(s.len() as u32).to_le_bytes());
    b.extend_from_slice(s.as_bytes());
}

fn put_mask(b: &mut Vec<u8>, words: &[u64]) {
    for w in words {
        b.extend_from_slice(&w.to_le_bytes());
    }
}

fn put_values(b: &mut Vec<u8>, values: &[f32]) {
    b.push(ALL_VALUES);
    for v in values {
        b.extend_from_slice(&v.to_le_bytes());
    }
}

fn set(mask: &mut [u64], i: usize) {
    mask[i >> 6] |= 1 << (i & 63);
}

/// The child slot of `c` in a node of `log2` children of `child_total`
/// bits each (x slowest, as OpenVDB's coordToOffset).
fn slot(c: [i32; 3], log2: u32, child_total: u32) -> usize {
    let dim = 1i32 << (log2 + child_total);
    let p = c.map(|v| ((v & (dim - 1)) >> child_total) as usize);
    (p[0] << (2 * log2)) + (p[1] << log2) + p[2]
}

/// The file of grid `name`: `dims` voxels of `data` (x fastest), placed
/// by `affine` (voxel index → world mm). Values of 0 are inactive.
pub fn bytes(name: &str, dims: [u32; 3], affine: &Affine, data: &[f32]) -> Vec<u8> {
    // Leaves by origin; the sort of a BTreeMap of (x, y, z) is the root's.
    let mut leaves: BTreeMap<[i32; 3], Leaf> = BTreeMap::new();
    let [nx, ny, nz] = dims.map(|n| n as usize);
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                let v = data[x + nx * (y + ny * z)];
                if v == 0.0 || !v.is_finite() {
                    continue;
                }
                let c = [x as i32, y as i32, z as i32];
                let leaf = leaves.entry(c.map(|v| v & !7)).or_insert_with(|| Leaf { values: [0.0; 512], mask: [0; 8] });
                let i = slot(c, 3, 0);
                leaf.values[i] = v;
                set(&mut leaf.mask, i);
            }
        }
    }
    // Internal nodes: 4 (128³ voxels) under 5 (4096³) under the root.
    let mut tree: BTreeMap<[i32; 3], BTreeMap<usize, Mid>> = BTreeMap::new();
    let origins: Vec<[i32; 3]> = leaves.keys().copied().collect();
    for (li, &o) in origins.iter().enumerate() {
        let top = o.map(|v| v & !4095);
        let mid = o.map(|v| v & !127);
        tree.entry(top)
            .or_default()
            .entry(slot(mid, 5, 7))
            .or_insert_with(|| (Vec::new(), mid))
            .0
            .push(li);
    }
    let mut b = Vec::new();
    // Header.
    b.extend_from_slice(&MAGIC.to_le_bytes());
    b.extend_from_slice(&FILE_VERSION.to_le_bytes());
    b.extend_from_slice(&LIBRARY.0.to_le_bytes());
    b.extend_from_slice(&LIBRARY.1.to_le_bytes());
    b.push(1); // grid offsets follow
    b.extend_from_slice(uuid().as_bytes());
    b.extend_from_slice(&0u32.to_le_bytes()); // file metadata
    b.extend_from_slice(&1i32.to_le_bytes()); // grids
    // The grid's descriptor, its offsets filled in at the end.
    put_str(&mut b, name);
    put_str(&mut b, "Tree_float_5_4_3");
    put_str(&mut b, "");
    let offsets = b.len();
    b.extend_from_slice(&[0; 24]);
    let grid_pos = b.len() as i64;
    b.extend_from_slice(&0u32.to_le_bytes()); // compression: none
    // Metadata: what kind of grid it is, its name.
    b.extend_from_slice(&2u32.to_le_bytes());
    put_str(&mut b, "class");
    put_str(&mut b, "string");
    put_str(&mut b, "fog volume");
    put_str(&mut b, "name");
    put_str(&mut b, "string");
    put_str(&mut b, name);
    // Transform: OpenVDB's matrix takes row vectors (translation in the
    // last row).
    put_str(&mut b, "AffineMap");
    let m = &affine.0;
    for r in 0..4 {
        for c in 0..4 {
            let v = match (r, c) {
                (3, 3) => 1.0,
                (3, c) => m[c][3],
                (_, 3) => 0.0,
                (r, c) => m[c][r],
            };
            b.extend_from_slice(&v.to_le_bytes());
        }
    }
    // Topology.
    b.extend_from_slice(&1i32.to_le_bytes()); // buffers per leaf
    b.extend_from_slice(&0f32.to_le_bytes()); // background
    b.extend_from_slice(&0u32.to_le_bytes()); // tiles
    b.extend_from_slice(&(tree.len() as u32).to_le_bytes());
    let mut order = Vec::with_capacity(leaves.len());
    for (top, mids) in &tree {
        for v in top {
            b.extend_from_slice(&v.to_le_bytes());
        }
        let mut child = vec![0u64; 512];
        for &n in mids.keys() {
            set(&mut child, n);
        }
        put_mask(&mut b, &child);
        put_mask(&mut b, &[0u64; 512]);
        put_values(&mut b, &vec![0f32; 32768]);
        for (ls, _) in mids.values() {
            let mut by_slot: Vec<(usize, usize)> = ls.iter().map(|&li| (slot(origins[li], 4, 3), li)).collect();
            by_slot.sort_unstable();
            let mut child = vec![0u64; 64];
            for &(n, _) in &by_slot {
                set(&mut child, n);
            }
            put_mask(&mut b, &child);
            put_mask(&mut b, &[0u64; 64]);
            put_values(&mut b, &vec![0f32; 4096]);
            for &(_, li) in &by_slot {
                put_mask(&mut b, &leaves[&origins[li]].mask);
                order.push(li);
            }
        }
    }
    // The leaves' values, in the same order.
    let block_pos = b.len() as i64;
    for li in order {
        let leaf = &leaves[&origins[li]];
        put_mask(&mut b, &leaf.mask);
        put_values(&mut b, &leaf.values);
    }
    let end_pos = b.len() as i64;
    for (k, p) in [grid_pos, block_pos, end_pos].into_iter().enumerate() {
        b[offsets + 8 * k..offsets + 8 * k + 8].copy_from_slice(&p.to_le_bytes());
    }
    b
}

/// A random-looking v4 UUID (the file's; nothing depends on it).
fn uuid() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    let a = h.finish();
    h.write_u64(a);
    let b = h.finish();
    let x = (u128::from(a) << 64 | u128::from(b)) & !(0xF000u128 << 64) | (0x4000u128 << 64);
    let s = format!("{x:032x}");
    format!("{}-{}-{}-{}-{}", &s[0..8], &s[8..12], &s[12..16], &s[16..20], &s[20..32])
}

/// Write [`bytes`] to `path`.
pub fn write(path: &Path, name: &str, dims: [u32; 3], affine: &Affine, data: &[f32]) -> Result<(), String> {
    std::fs::write(path, bytes(name, dims, affine, data)).map_err(|e| format!("{}: {e}", path.display()))
}

impl crate::Viewer {
    /// The volume 3D draws from the image, as GLASS sees it: the 3D grid,
    /// 0 below FROM rising to 1 at TO, what the knife cuts away left out
    /// (board I3DOutIn 07 B). None without an image grid.
    pub fn volume_for_vdb(&self) -> Option<([u32; 3], Affine, Vec<f32>)> {
        let g = self.surface.vol.grid()?;
        let (from, to) = self.glass_ramp_3d().unwrap_or_else(|| crate::volume3d::glass_ramp(g.auto_level));
        let span = (to - from).max(1e-6);
        let clip = self.clip_3d(&self.surface.camera);
        let [nx, ny, _] = g.dims.0.map(|n| n as usize);
        let data = g
            .data
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let c = [i % nx, (i / nx) % ny, i / (nx * ny)].map(|k| k as f64);
                if clip.as_ref().is_some_and(|cl| cl.removed(g.affine.apply(c))) {
                    return 0.0;
                }
                ((v - from) / span).clamp(0.0, 1.0)
            })
            .collect();
        Some((g.dims.0, g.affine, data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_run_x_slowest() {
        assert_eq!(slot([1, 0, 0], 3, 0), 64);
        assert_eq!(slot([0, 1, 0], 3, 0), 8);
        assert_eq!(slot([0, 0, 1], 3, 0), 1);
        assert_eq!(slot([8, 0, 0], 4, 3), 256);
        assert_eq!(slot([128, 0, 0], 5, 7), 1024);
    }

    #[test]
    fn a_file_holds_its_offsets_and_its_leaves() {
        let dims = [20u32, 10, 9];
        let mut data = vec![0f32; 20 * 10 * 9];
        data[3 + 20 * (4 + 10 * 5)] = 0.5;
        data[19 + 20 * (9 + 10 * 8)] = 1.0;
        let b = bytes("density", dims, &Affine::IDENTITY, &data);
        assert_eq!(i64::from_le_bytes(b[0..8].try_into().unwrap()), MAGIC);
        // Two leaves: (0,0,0) and (16,8,8); each leaf's buffer is its mask,
        // one byte and 512 values at the end.
        let leaf = 64 + 1 + 4 * 512;
        let end = b.len();
        // The end offset is the file's length.
        let at = b.windows(16).position(|w| w == b"Tree_float_5_4_3").unwrap() + 16 + 4;
        let end_pos = i64::from_le_bytes(b[at + 16..at + 24].try_into().unwrap());
        assert_eq!(end_pos as usize, end);
        let block = i64::from_le_bytes(b[at + 8..at + 16].try_into().unwrap()) as usize;
        assert_eq!(end - block, 2 * leaf);
    }

    #[test]
    fn the_volume_follows_glass_and_the_knife() {
        let mut v = crate::viewer::tests::viewer();
        v.update_surface();
        v.set_draw_3d(crate::volume3d::Draw::Glass);
        v.wait_volume3d();
        let (dims, _, whole) = v.volume_for_vdb().expect("an image grid");
        assert_eq!(whole.len(), dims.iter().map(|&n| n as usize).product::<usize>());
        assert!(whole.iter().all(|d| (0.0..=1.0).contains(d)));
        let lit = |d: &[f32]| d.iter().filter(|&&x| x > 0.0).count();
        assert!(lit(&whole) > 0);
        v.set_cut_3d(crate::volume3d::Cut::Half);
        let (_, _, half) = v.volume_for_vdb().unwrap();
        assert!(lit(&half) < lit(&whole), "the knife's side left out");
        let b = bytes("density", dims, &v.volume_for_vdb().unwrap().1, &half);
        assert!(b.len() > 1000);
    }

    /// With VB_VDB_OUT set: a sample file there, for a check with
    /// OpenVDB itself (`pyopenvdb.read`).
    #[test]
    fn a_sample_for_openvdb() {
        let Some(out) = std::env::var_os("VB_VDB_OUT") else { return };
        let dims = [40u32, 30, 20];
        let mut data = vec![0f32; 40 * 30 * 20];
        for z in 0..20 {
            for y in 0..30 {
                for x in 0..40 {
                    let d = ((x as f32 - 20.0).powi(2) + (y as f32 - 15.0).powi(2) + (z as f32 - 10.0).powi(2)).sqrt();
                    if d < 9.0 {
                        data[x + 40 * (y + 30 * z)] = (x as f32) / 40.0 + 0.01;
                    }
                }
            }
        }
        let mut a = Affine::IDENTITY;
        a.0[0][0] = 2.0;
        a.0[1][1] = 1.5;
        a.0[0][3] = -10.0;
        a.0[2][3] = 5.0;
        write(Path::new(&out), "density", dims, &a, &data).unwrap();
    }
}

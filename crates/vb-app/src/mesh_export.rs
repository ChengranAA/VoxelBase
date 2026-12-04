//! What 3D shows, taken out as meshes (board I3DOutIn 07 A): GLB (one
//! file, an object and a material per structure), OBJ (with its .mtl) and
//! STL (no colour: one file per structure). Each label of the
//! segmentation, each LEVEL of the image and each mesh is one object,
//! named after it, in scanner mm; what the cut takes away and the islands
//! CLEAN leaves out stay out.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::Viewer;

/// One object.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub color: [u8; 3],
    pub opacity: f32,
}

/// The formats offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeshFormat {
    Glb,
    Obj,
    Stl,
}

impl MeshFormat {
    pub const ALL: [MeshFormat; 3] = [MeshFormat::Glb, MeshFormat::Obj, MeshFormat::Stl];

    pub fn word(self) -> &'static str {
        match self {
            MeshFormat::Glb => "GLB",
            MeshFormat::Obj => "OBJ",
            MeshFormat::Stl => "STL",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            MeshFormat::Glb => "glb",
            MeshFormat::Obj => "obj",
            MeshFormat::Stl => "stl",
        }
    }
}

/// Keep the triangles of `chunk` for which `keep(triangle's first
/// vertex)` holds and whose middle `removed` does not take away, with only
/// the vertices they use.
fn part_of(
    chunk: &vb_mesh::Chunk,
    keep: impl Fn(usize) -> bool,
    removed: &dyn Fn([f64; 3]) -> bool,
) -> (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<u32>) {
    let mut map = vec![u32::MAX; chunk.positions.len()];
    let (mut pos, mut nor, mut idx) = (Vec::new(), Vec::new(), Vec::new());
    for t in chunk.indices.as_chunks::<3>().0 {
        let t = t.map(|i| i as usize);
        if !keep(t[0]) {
            continue;
        }
        let mid = [0, 1, 2].map(|k| t.iter().map(|&i| f64::from(chunk.positions[i][k])).sum::<f64>() / 3.0);
        if removed(mid) {
            continue;
        }
        for i in t {
            if map[i] == u32::MAX {
                map[i] = pos.len() as u32;
                pos.push(chunk.positions[i]);
                nor.push(chunk.normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0]));
            }
            idx.push(map[i]);
        }
    }
    (pos, nor, idx)
}

impl Viewer {
    /// What 3D shows now, as objects (board I3DOutIn 07).
    pub fn parts_3d(&self) -> Vec<Part> {
        use crate::source3d::Source;
        let camera = self.surface.camera;
        let clip = self.clip_3d(&camera);
        let removed = |p: [f64; 3]| clip.as_ref().is_some_and(|c| c.removed(p));
        let mut out = Vec::new();
        let sources = self.sources_3d();
        let draw = self.draw_3d();
        // The segmentation: one object per label drawn.
        if sources.has(Source::Seg) && draw == crate::volume3d::Draw::Seg && !self.mesh_only {
            let w = self.surface.welded();
            let mut labels: Vec<u16> = w.labels.clone();
            labels.sort_unstable();
            labels.dedup();
            let hidden: Vec<u16> = self.surface.hidden().iter().chain(self.surface.hidden_3d()).copied().collect();
            for l in labels.into_iter().filter(|&l| l != 0 && !hidden.contains(&l)) {
                let (positions, normals, indices) = part_of(&w, |i| w.labels[i] == l, &removed);
                if indices.is_empty() {
                    continue;
                }
                out.push(Part {
                    name: self.label_name(l),
                    positions,
                    normals,
                    indices,
                    color: self.palette.get(l).0,
                    opacity: self.surface.solo.opacity_of(l),
                });
            }
        }
        // The image: each LEVEL shown.
        for (k, (mesher, color, opacity, level)) in self.image_surfaces().into_iter().enumerate() {
            let w = mesher.welded();
            let (positions, normals, indices) = part_of(&w, |_| true, &removed);
            if !indices.is_empty() {
                out.push(Part {
                    name: format!("level{} {level:.0}", k + 1),
                    positions,
                    normals,
                    indices,
                    color,
                    opacity,
                });
            }
        }
        // Meshes and surfaces.
        for m in self.meshes.iter().filter(|m| m.visible && m.placed() && self.mesh_in_source(m)) {
            let (positions, normals, indices) = part_of(&m.chunk, |_| true, &removed);
            if !indices.is_empty() {
                out.push(Part {
                    name: m.file_name(),
                    positions,
                    normals,
                    indices,
                    color: m.color,
                    opacity: self.surface.solo.mesh_opacity_of(&m.file_name()),
                });
            }
        }
        out
    }
}

/// A name fit for a file or an object.
fn safe(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '_' })
        .collect();
    if s.is_empty() { "part".into() } else { s }
}

/// Write `parts` as `format` at `path` (STL: one file per part, named
/// `path`'s stem + the part's name). Returns the files written.
pub fn write(parts: &[Part], format: MeshFormat, path: &Path) -> Result<Vec<PathBuf>, String> {
    if parts.is_empty() {
        return Err(crate::i18n::tr("3D 里没有可以导出的表面。", "Nothing in 3D to export.").to_owned());
    }
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    match format {
        MeshFormat::Glb => {
            std::fs::write(path, glb(parts)).map_err(err)?;
            Ok(vec![path.to_path_buf()])
        }
        MeshFormat::Obj => {
            let mtl = path.with_extension("mtl");
            let (obj, mtl_text) = obj(parts, &mtl.file_name().unwrap_or_default().to_string_lossy());
            std::fs::write(path, obj).map_err(err)?;
            std::fs::write(&mtl, mtl_text).map_err(err)?;
            Ok(vec![path.to_path_buf(), mtl])
        }
        MeshFormat::Stl => {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let dir = path.parent().unwrap_or(Path::new("."));
            let mut files = Vec::new();
            for p in parts {
                let f = if parts.len() == 1 {
                    path.to_path_buf()
                } else {
                    dir.join(format!("{stem}_{}.stl", safe(&p.name)))
                };
                std::fs::write(&f, stl(p)).map_err(err)?;
                files.push(f);
            }
            Ok(files)
        }
    }
}

/// Binary STL.
pub fn stl(p: &Part) -> Vec<u8> {
    let mut b = vec![0u8; 80];
    let head = format!("voxelbase {}", p.name);
    let n = head.len().min(80);
    b[..n].copy_from_slice(&head.as_bytes()[..n]);
    b.extend_from_slice(&((p.indices.len() / 3) as u32).to_le_bytes());
    for t in p.indices.as_chunks::<3>().0 {
        let [a, c, d] = t.map(|i| p.positions[i as usize]);
        let u = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let v = [d[0] - a[0], d[1] - a[1], d[2] - a[2]];
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
        for x in n.map(|x| x / l).into_iter().chain(a).chain(c).chain(d) {
            b.extend_from_slice(&x.to_le_bytes());
        }
        b.extend_from_slice(&[0, 0]);
    }
    b
}

/// OBJ and its MTL.
pub fn obj(parts: &[Part], mtl_name: &str) -> (String, String) {
    use std::fmt::Write as _;
    let mut o = format!("# VoxelBase 3D export, scanner mm\nmtllib {mtl_name}\n");
    let mut m = String::from("# VoxelBase materials\n");
    let mut base = 1usize;
    for (k, p) in parts.iter().enumerate() {
        let mat = format!("m{k}_{}", safe(&p.name));
        let c = p.color.map(|x| f32::from(x) / 255.0);
        let _ = writeln!(m, "newmtl {mat}\nKd {:.4} {:.4} {:.4}\nd {:.3}\n", c[0], c[1], c[2], p.opacity);
        let _ = writeln!(o, "o {}\nusemtl {mat}", safe(&p.name));
        for v in &p.positions {
            let _ = writeln!(o, "v {} {} {}", v[0], v[1], v[2]);
        }
        for n in &p.normals {
            let _ = writeln!(o, "vn {} {} {}", n[0], n[1], n[2]);
        }
        for t in p.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| i as usize + base);
            let _ = writeln!(o, "f {a}//{a} {b}//{b} {c}//{c}");
        }
        base += p.positions.len();
    }
    (o, m)
}

/// glTF 2.0 binary: one mesh node and one material per part.
pub fn glb(parts: &[Part]) -> Vec<u8> {
    let mut bin: Vec<u8> = Vec::new();
    let (mut views, mut accessors, mut meshes, mut nodes, mut materials) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut push_view = |bin: &mut Vec<u8>, bytes: &[u8], target: u32| -> usize {
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let off = bin.len();
        bin.extend_from_slice(bytes);
        views.push(serde_json::json!({"buffer": 0, "byteOffset": off, "byteLength": bytes.len(), "target": target}));
        views.len() - 1
    };
    for (k, p) in parts.iter().enumerate() {
        let f32s = |a: &[[f32; 3]]| a.iter().flatten().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for v in &p.positions {
            for a in 0..3 {
                lo[a] = lo[a].min(v[a]);
                hi[a] = hi[a].max(v[a]);
            }
        }
        let pv = push_view(&mut bin, &f32s(&p.positions), 34962);
        let nv = push_view(&mut bin, &f32s(&p.normals), 34962);
        let iv = push_view(&mut bin, &p.indices.iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<u8>>(), 34963);
        let a0 = accessors.len();
        accessors.push(serde_json::json!({"bufferView": pv, "componentType": 5126, "count": p.positions.len(), "type": "VEC3", "min": lo, "max": hi}));
        accessors.push(serde_json::json!({"bufferView": nv, "componentType": 5126, "count": p.normals.len(), "type": "VEC3"}));
        accessors.push(serde_json::json!({"bufferView": iv, "componentType": 5125, "count": p.indices.len(), "type": "SCALAR"}));
        let c = p.color.map(|x| (f32::from(x) / 255.0).powf(2.2));
        let mut mat = serde_json::json!({
            "name": p.name,
            "pbrMetallicRoughness": {"baseColorFactor": [c[0], c[1], c[2], p.opacity], "metallicFactor": 0.0, "roughnessFactor": 0.6},
            "doubleSided": true,
        });
        if p.opacity < 1.0 {
            mat["alphaMode"] = "BLEND".into();
        }
        materials.push(mat);
        meshes.push(serde_json::json!({"name": p.name, "primitives": [{"attributes": {"POSITION": a0, "NORMAL": a0 + 1}, "indices": a0 + 2, "material": k}]}));
        nodes.push(serde_json::json!({"name": p.name, "mesh": k}));
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let json = serde_json::json!({
        "asset": {"version": "2.0", "generator": "VoxelBase"},
        "scene": 0,
        "scenes": [{"nodes": (0..nodes.len()).collect::<Vec<_>>()}],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials,
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"byteLength": bin.len()}],
    });
    let mut j = serde_json::to_vec(&json).unwrap_or_default();
    while !j.len().is_multiple_of(4) {
        j.push(b' ');
    }
    let total = 12 + 8 + j.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    let _ = out.write_all(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(j.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&j);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tri() -> Part {
        Part {
            name: "Left hippocampus".into(),
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            indices: vec![0, 1, 2],
            color: [220, 180, 40],
            opacity: 0.5,
        }
    }

    #[test]
    fn the_formats_hold_what_was_given() {
        let s = stl(&tri());
        assert_eq!(s.len(), 84 + 50);
        assert_eq!(u32::from_le_bytes(s[80..84].try_into().unwrap()), 1);
        let (o, m) = obj(&[tri(), tri()], "x.mtl");
        assert!(o.contains("f 4//4 5//5 6//6"), "the second object's faces count on");
        assert!(m.contains("d 0.500"));
        let g = glb(&[tri()]);
        assert_eq!(&g[0..4], b"glTF");
        assert_eq!(u32::from_le_bytes(g[8..12].try_into().unwrap()) as usize, g.len());
        let jl = u32::from_le_bytes(g[12..16].try_into().unwrap()) as usize;
        let j: serde_json::Value = serde_json::from_slice(&g[20..20 + jl]).unwrap();
        assert_eq!(j["materials"][0]["alphaMode"], "BLEND");
        assert_eq!(j["accessors"][2]["count"], 3);
    }

    #[test]
    fn the_segmentation_goes_out_one_object_a_label_and_the_cut_stays_cut() {
        let mut v = crate::viewer::tests::viewer();
        v.update_surface();
        let whole = v.parts_3d();
        assert!(whole.len() >= 2, "{}", whole.len());
        v.set_cut_3d(crate::volume3d::Cut::Corner);
        v.wait_volume3d();
        let cut = v.parts_3d();
        let tris = |p: &[Part]| p.iter().map(|p| p.indices.len()).sum::<usize>();
        assert!(tris(&cut) < tris(&whole));
        let dir = std::env::temp_dir().join(format!("vb-mesh-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = write(&cut, MeshFormat::Stl, &dir.join("head.stl")).unwrap();
        assert_eq!(files.len(), cut.len());
        let _ = std::fs::remove_dir_all(dir);
    }
}

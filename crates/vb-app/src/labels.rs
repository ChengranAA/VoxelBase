//! The label table in the viewer: add, rename, recolour, hide, lock and
//! remove labels; import / export ITK-SNAP and FreeSurfer tables. Changes
//! are shared with collaborators like strokes (see `vb_seg::table`).

use std::path::{Path, PathBuf};

use vb_seg::{LabelDef, LabelInfo, LabelTable};

use crate::viewer::Viewer;

/// The space codes a saved segmentation keeps (issue #14): those of the
/// segmentation it was loaded from, else of the image it is drawn on;
/// scanner when neither says.
pub fn forms_for(labels: Option<&Path>, image: Option<&Path>) -> vb_core::nifti::Forms {
    labels
        .and_then(vb_core::nifti::Forms::of)
        .or_else(|| image.and_then(vb_core::nifti::Forms::of))
        .unwrap_or_default()
}

/// Sidecar table next to a label image: `rim.nii.gz` → `rim.labels.txt`.
pub fn label_table_path(labels: &Path) -> PathBuf {
    let name = labels
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let stem = vb_core::nifti::file_stem(&name).unwrap_or(&name);
    labels.with_file_name(format!("{stem}.labels.txt"))
}

impl Viewer {
    pub fn label_table(&self) -> &LabelTable {
        &self.seg.table
    }

    /// Recompute the render palette from the table (colour, opacity, visibility).
    pub(crate) fn rebuild_palette(&mut self) {
        let mut p = vb_render::Palette::default();
        for (id, info) in self.seg.table.iter() {
            p.set(id, info.color, if info.visible { info.opacity } else { 0 });
        }
        if p != self.palette {
            self.palette = p;
            self.palette_generation += 1;
        }
        let hidden = self
            .seg
            .table
            .iter()
            .filter(|(_, i)| !i.visible)
            .map(|(id, _)| id)
            .collect();
        self.surface.set_hidden(hidden);
    }

    fn define(&mut self, id: u16, info: Option<LabelInfo>) {
        let def = self.seg.define_label(id, info);
        // Without EDIT the change stays here (hiding a label, a colour to
        // see better); the share's table wins again when it next changes.
        if !self.read_only {
            self.label_outbox.push(def);
        }
        self.rebuild_palette();
    }

    /// A new label with the next free id and a distinct colour; it becomes
    /// the active label. Returns its id.
    pub fn add_label(&mut self, name: Option<&str>) -> Option<u16> {
        let id = self.seg.table.next_free_id()?;
        // Stored names stay Chinese; `i18n::label_name` shows them in English.
        let name = name.map_or_else(|| format!("标签 {id}"), str::to_string); // i18n: data
        self.define(
            id,
            Some(LabelInfo::new(name, vb_seg::table::auto_color(id))),
        );
        self.edit.label = id;
        self.edit.erase = false;
        Some(id)
    }

    /// Change label `id` (creating a default entry first if it has none).
    pub fn edit_label(&mut self, id: u16, f: impl FnOnce(&mut LabelInfo)) -> bool {
        if id == 0 || id > vb_seg::MAX_LABEL {
            return false;
        }
        let mut info = self.seg.table.get(id).cloned().unwrap_or_else(|| {
            LabelInfo::new(format!("标签 {id}"), vb_seg::table::auto_color(id)) // i18n: data
        });
        let before = info.clone();
        f(&mut info);
        if info == before && self.seg.table.get(id).is_some() {
            return false;
        }
        self.define(id, Some(info));
        true
    }

    /// Remove label `id` from the table (its voxels keep the id).
    pub fn remove_label(&mut self, id: u16) -> bool {
        if self.seg.table.get(id).is_none() {
            return false;
        }
        self.define(id, None);
        true
    }

    /// Next colour from a fixed set of distinct swatches.
    pub fn cycle_label_color(&mut self, id: u16) -> bool {
        const SWATCHES: [[u8; 3]; 12] = [
            [76, 154, 255],
            [255, 107, 74],
            [57, 192, 138],
            [245, 183, 0],
            [181, 123, 255],
            [255, 99, 171],
            [0, 200, 220],
            [160, 210, 60],
            [255, 150, 40],
            [120, 120, 255],
            [230, 230, 230],
            [140, 90, 60],
        ];
        self.edit_label(id, |i| {
            let k = SWATCHES
                .iter()
                .position(|c| *c == i.color)
                .map_or(0, |k| (k + 1) % SWATCHES.len());
            i.color = SWATCHES[k];
        })
    }

    /// A collaborator's (or a restored) table change.
    pub fn apply_label_def(&mut self, def: &LabelDef) -> bool {
        let changed = self.seg.receive_label(def);
        if changed {
            self.rebuild_palette();
        }
        changed
    }

    /// In a session (board ShareFiles, decision 5 A): the segmentation
    /// becomes `labels` as one op that everyone receives and that undoes
    /// like a stroke; the room stays. Table entries come from `table`
    /// (ITK-SNAP or FreeSurfer text), and every label present gets one,
    /// shared like any table change. Returns how many voxels changed.
    pub fn swap_labels_shared(
        &mut self,
        labels: &vb_core::Volume<u16>,
        table: Option<&str>,
    ) -> Result<usize, String> {
        let dims = self.image.dims();
        if labels.dims != dims {
            return Err(format!("{:?} ≠ {:?}", labels.dims.0, dims.0)); // i18n: data
        }
        self.cancel_stroke();
        let [nx, ny, nz] = dims.0;
        let mut writes = Vec::new();
        let mut seen = vec![false; vb_seg::MAX_LABEL as usize + 1];
        for z in 0..nz {
            for y in 0..ny {
                for x in 0..nx {
                    let v = [x, y, z];
                    let new = labels.get(v);
                    if let Some(s) = seen.get_mut(new as usize) {
                        *s = true;
                    }
                    if self.seg.labels.get(v) != new {
                        writes.push((v, new));
                    }
                }
            }
        }
        let n = writes.len();
        if n > 0 {
            self.mark_dirty(writes.iter().map(|&(v, _)| vb_core::BrickCoord::of(v)));
            let op = self.seg.commit(writes);
            self.surface_rois.seg_painted = Some(std::time::Instant::now());
            self.outbox.push(op);
        }
        let entries = table
            .and_then(|t| {
                LabelTable::parse_itksnap(t)
                    .or_else(|_| LabelTable::parse_freesurfer(t))
                    .ok()
            })
            .unwrap_or_default();
        for (id, info) in entries {
            self.edit_label(id, |i| *i = info);
        }
        for id in 1..=vb_seg::MAX_LABEL {
            if seen[id as usize] && self.seg.table.get(id).is_none() {
                self.edit_label(id, |_| {});
            }
        }
        self.surface.rebuild();
        self.display_generation += 1;
        Ok(n)
    }

    /// Table changes not yet sent to collaborators.
    pub fn take_label_outbox(&mut self) -> Vec<LabelDef> {
        std::mem::take(&mut self.label_outbox)
    }

    /// Whether voxels of `label` may be changed by tools.
    pub fn label_locked(&self, label: u16) -> bool {
        self.seg.table.is_locked(label)
    }

    /// Merge an ITK-SNAP label description or FreeSurfer LUT into the
    /// table (as own, shared changes). Returns how many entries changed.
    pub fn import_label_table(&mut self, text: &str) -> Result<usize, vb_seg::TableError> {
        let entries = LabelTable::parse_itksnap(text)
            .or_else(|e| LabelTable::parse_freesurfer(text).map_err(|_| e))?;
        let mut n = 0;
        for (id, info) in entries {
            if self.seg.table.get(id) != Some(&info) {
                self.define(id, Some(info));
                n += 1;
            }
        }
        Ok(n)
    }

    pub fn export_label_table(&self) -> String {
        self.seg.table.to_itksnap()
    }

    /// Write the table as an ITK-SNAP label description at `path`.
    pub fn save_label_table(&self, path: &Path) -> std::io::Result<()> {
        std::fs::write(path, self.export_label_table())
    }

    /// Read a table file (ITK-SNAP or FreeSurfer) and merge it in.
    pub fn load_label_table(&mut self, path: &Path) -> Result<usize, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        self.import_label_table(&text)
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Load a table file as the initial state (not an edit: nothing is
    /// sent, and any shared change wins over it).
    pub fn load_initial_label_table(&mut self, path: &Path) -> Result<usize, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        self.load_initial_label_text(&text)
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The same from a table's text (ITK-SNAP or FreeSurfer).
    pub fn load_initial_label_text(&mut self, text: &str) -> Result<usize, String> {
        let entries = LabelTable::parse_itksnap(text)
            .or_else(|e| LabelTable::parse_freesurfer(text).map_err(|_| e))
            .map_err(|e| e.to_string())?;
        let n = entries.len();
        for (id, info) in entries {
            self.seg.table.set_initial(id, info);
        }
        self.rebuild_palette();
        Ok(n)
    }

    /// Label name for display (default names in the interface language).
    pub fn label_name(&self, id: u16) -> String {
        let stored = match self.seg.table.get(id) {
            Some(i) => i.name.clone(),
            None if id == 0 => "背景".into(), // i18n: data
            None => format!("标签 {id}"),     // i18n: data
        };
        crate::i18n::label_name(&stored).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BrushKind, Button, Layout, Tool};

    fn viewer() -> Viewer {
        crate::viewer::tests::viewer()
    }

    #[test]
    fn the_phantom_starts_with_the_rim_table() {
        let v = viewer();
        let names: Vec<String> = v
            .label_table()
            .iter()
            .map(|(_, i)| i.name.clone())
            .collect();
        assert_eq!(names, ["CSF 边界", "WM 边界", "灰质 GM"]);
        assert_eq!(
            v.palette,
            vb_render::Palette::default(),
            "rim colours are the defaults"
        );
    }

    #[test]
    fn adding_labels_picks_free_ids_distinct_colours_and_selects_them() {
        let mut v = viewer();
        let a = v.add_label(Some("血管")).unwrap();
        let b = v.add_label(None).unwrap();
        assert_eq!((a, b), (4, 5));
        assert_eq!(v.edit.label, 5);
        assert_eq!(v.label_name(4), "血管");
        assert_ne!(
            v.label_table().get(4).unwrap().color,
            v.label_table().get(5).unwrap().color
        );
        assert_eq!(v.take_label_outbox().len(), 2, "shared with collaborators");
        // Removing frees the id.
        assert!(v.remove_label(4));
        assert_eq!(v.add_label(None), Some(4));
    }

    #[test]
    fn colour_and_visibility_reach_the_rendered_image() {
        let mut v = viewer();
        let before = v.compose_cpu(1200, 900);
        let g = v.palette_generation;
        assert!(v.cycle_label_color(3));
        assert!(v.palette_generation > g);
        let recoloured = v.compose_cpu(1200, 900);
        assert_ne!(before.rgba, recoloured.rgba);
        // Hiding every label looks like no labels at all.
        for id in [1, 2, 3] {
            v.edit_label(id, |i| i.visible = false);
        }
        v.show_labels = true;
        let hidden = v.compose_cpu(1200, 900);
        v.show_labels = false;
        assert_eq!(hidden.rgba, v.compose_cpu(1200, 900).rgba);
        assert!(
            !v.edit_label(1, |i| i.visible = false),
            "no-op edits are not shared"
        );
    }

    #[test]
    fn locked_labels_are_never_painted_over() {
        let mut v = viewer();
        v.edit_label(3, |i| i.locked = true);
        assert!(v.label_locked(3));
        let l = Layout::new(1200, 900);
        let (_, ax) = l.panes[0];
        let y = (ax.y + ax.h / 2) as f64;
        let x = (ax.x + ax.w / 2..ax.x + ax.w)
            .map(|x| x as f64)
            .find(|&x| {
                v.world_at_pixel(&l, x, y)
                    .is_some_and(|c| v.seg.labels.get(c) == 3)
            })
            .unwrap();
        let before = v.seg.labels.to_dense().data;
        for tool in [Tool::Paint(BrushKind::Sphere), Tool::Fill] {
            v.edit.tool = tool;
            v.edit.label = 7;
            v.edit.radius_mm = 4.0;
            v.pointer_down(&l, x, y, Button::Primary);
            v.pointer_up();
        }
        let after = v.seg.labels.to_dense().data;
        for i in 0..before.len() {
            if before[i] == 3 {
                assert_eq!(after[i], 3, "locked GM changed");
            }
        }
        assert!(after.contains(&7), "unlocked voxels were painted");
        // Erasing a locked label does nothing either.
        v.edit.tool = Tool::Paint(BrushKind::Sphere);
        v.edit.erase = true;
        v.edit.label = 3;
        v.pointer_down(&l, x, y, Button::Primary);
        assert!(v.pointer_up().is_none_or(|op| {
            op.writes
                .iter()
                .all(|(w, _)| before[(w[0] + 96 * (w[1] + 96 * w[2])) as usize] != 3)
        }));
    }

    #[test]
    fn import_export_roundtrip_and_remote_changes() {
        let mut v = viewer();
        let n = v
            .import_label_table("12 0 128 255 1 1 1 \"CA1\"\n13 255 0 0 0.5 0 1 \"CA3\"\n")
            .unwrap();
        assert_eq!(n, 2);
        assert_eq!(v.label_name(12), "CA1");
        assert_eq!(v.palette.get(13).1, 0, "invisible");
        let text = v.export_label_table();
        let mut w = viewer();
        assert_eq!(
            w.import_label_table(&text).unwrap(),
            2,
            "rim entries already equal"
        );
        let entries = |v: &Viewer| {
            v.label_table()
                .iter()
                .map(|(id, i)| (id, i.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(entries(&w), entries(&v), "same table after export → import");
        // FreeSurfer LUTs are accepted too.
        assert_eq!(
            w.import_label_table("17 Left-Hippocampus 220 216 20 0\n")
                .unwrap(),
            1
        );
        assert!(w.import_label_table("not a table").is_err());
        // A collaborator's change.
        let def = vb_seg::LabelDef {
            id: 20,
            stamp: vb_seg::OpId {
                lamport: 99,
                author: 7,
            },
            info: Some(LabelInfo::new("remote", [1, 2, 3])),
        };
        assert!(w.apply_label_def(&def));
        assert_eq!(w.palette.get(20), ([1, 2, 3], 255));
        assert!(!w.apply_label_def(&def), "idempotent");
    }

    #[test]
    fn an_initial_table_is_not_an_edit_and_loses_to_shared_changes() {
        let dir = std::env::temp_dir().join(format!("vb-initial-table-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.labels.txt");
        std::fs::write(&p, "3 10 20 30 1 1 1 \"cortex\"\n").unwrap();
        let mut v = viewer();
        assert_eq!(v.load_initial_label_table(&p).unwrap(), 1);
        assert_eq!(v.label_name(3), "cortex");
        assert_eq!(v.palette.get(3).0, [10, 20, 30]);
        assert!(v.take_label_outbox().is_empty());
        let def = vb_seg::LabelDef {
            id: 3,
            stamp: vb_seg::OpId {
                lamport: 1,
                author: 2,
            },
            info: Some(LabelInfo::new("GM", [1, 1, 1])),
        };
        assert!(v.apply_label_def(&def));
        assert_eq!(v.label_name(3), "GM");
    }

    #[test]
    fn sidecar_names() {
        assert_eq!(
            label_table_path(Path::new("/d/rim.nii.gz")),
            Path::new("/d/rim.labels.txt")
        );
        assert_eq!(
            label_table_path(Path::new("seg.nii")),
            Path::new("seg.labels.txt")
        );
    }
}

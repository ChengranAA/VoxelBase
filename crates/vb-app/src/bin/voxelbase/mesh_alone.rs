//! Meshes opened on their own (board MeshAlone): 01 A the 3D page with
//! slices on demand (only where the meshes cut them); 02 A an image dropped
//! or opened goes under them, and the LAYERS page's underlay row puts
//! another one there or takes it away; 03 A several meshes in one document.
//! An empty grid around the meshes stands in for the image
//! (`vb_app::open::mesh_document`).

use super::*;

/// 163842 → "163 842".
pub(crate) fn grouped(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

/// The vertex under the crosshair: within this many mm of it.
const NEAR_MM: f64 = 2.0;

impl VoxelBase {
    /// Several meshes dropped at once open as one document (03 A).
    pub(crate) fn open_meshes(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let Some((first, rest)) = paths.split_first() else {
            return;
        };
        self.nav.pending_meshes = rest.to_vec();
        self.open_path(first, cx);
    }

    /// A mesh joined a document of meshes alone: it is taken as
    /// millimetres, and the grid grows when it reaches beyond it.
    pub(crate) fn mesh_joined(&mut self, cx: &mut Context<Self>) {
        if !self.viewer.mesh_only {
            return;
        }
        for m in &mut self.viewer.meshes {
            if !m.placed() {
                m.set_align(vb_app::meshes::Align::File, &vb_core::Affine::IDENTITY);
            }
        }
        if !vb_app::open::meshes_fit(&self.viewer) {
            self.rebuild_mesh_document(cx);
        }
    }

    /// A mesh was taken off: with none left, back to the start page.
    pub(crate) fn mesh_removed(&mut self, cx: &mut Context<Self>) {
        if self.viewer.mesh_only && self.viewer.meshes.is_empty() {
            self.request_start(cx);
        }
    }

    /// The underlay row's ×: the image leaves, the meshes stay alone
    /// (02 A, "switchable in LAYERS").
    pub(crate) fn take_image_away(&mut self, cx: &mut Context<Self>) {
        if self.viewer.mesh_only || self.viewer.meshes.is_empty() {
            return;
        }
        if self.unsaved() {
            let t = self.tr(
                "先保存或撤销分割的修改，再拿走影像。",
                "Save or undo the segmentation edits before taking the image away.",
            );
            self.show_toast(t.into(), false, cx);
            return;
        }
        self.rebuild_mesh_document(cx);
    }

    /// The meshes again over a fresh grid around them; the camera stays.
    fn rebuild_mesh_document(&mut self, cx: &mut Context<Self>) {
        let meshes = std::mem::take(&mut self.viewer.meshes);
        let Some(first) = meshes.first().map(|m| m.path.clone()) else {
            return;
        };
        let name = self
            .image_path
            .clone()
            .filter(|_| self.viewer.mesh_only)
            .unwrap_or(first);
        let camera = self.viewer.surface.camera;
        let cursor = self.viewer.cursor;
        let opened = vb_app::open::mesh_document(meshes, name);
        self.install_document(opened, None, false, cx);
        self.viewer.surface.camera = camera;
        self.viewer.cursor = cursor;
        self.surface_dirty = true;
    }

    /// The inspector's card for meshes alone, in the image card's place:
    /// what is open, and an image to put under it.
    pub(crate) fn mesh_card(&self, cx: &mut Context<Self>) -> Div {
        let v = &self.viewer;
        let vertices: usize = v.meshes.iter().map(|m| m.vertices()).sum();
        let name = self
            .image_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let count = if v.meshes.len() == 1 {
            "mesh".to_string()
        } else {
            format!("{} meshes", v.meshes.len())
        };
        let under = ui::hit("mesh-under")
            .h(px(26.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .rounded(px(4.0))
            .border_1()
            .border_color(line(0.16))
            .cursor_pointer()
            .hover(|s| s.bg(line(0.06)))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(c(TEXT))
                    .child(self.tr("在下面垫一张影像…", "Put an image under it…")),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_file_prompt(cx)));
        ui::probe(div(), ui::Probe::Region, "mesh-card")
            .flex_none()
            .p(px(16.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_color(c(TEXT_4))
                    .child(ui::mono(count, 10.0))
                    .child(ui::mono("·", 10.0))
                    .child(ui::mono(format!("{} vertices", grouped(vertices)), 10.0)),
            )
            .child(
                div().flex().child(
                    ui::long_name(
                        "mesh-card-name",
                        vb_app::names::short(&name),
                        name.clone(),
                        14.0,
                        c(INK),
                    )
                    .text_color(c(TEXT)),
                ),
            )
            .child(div().flex().child(under))
    }

    /// The vertex nearest the crosshair over the shown meshes: mesh,
    /// vertex, distance (mm).
    pub(crate) fn vertex_at_cursor(&self) -> Option<(usize, usize, f64)> {
        let v = &self.viewer;
        v.meshes
            .iter()
            .enumerate()
            .filter(|(_, m)| m.visible && m.placed())
            .filter_map(|(k, m)| m.nearest_vertex(v.cursor).map(|(i, d)| (k, i, d)))
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .filter(|&(_, _, d)| d <= NEAR_MM)
    }

    /// The readout's cells for meshes alone: the vertex and its mesh, then
    /// the value of a map on it.
    pub(crate) fn vertex_cells(&self) -> (AnyElement, AnyElement, Option<String>) {
        let none = || {
            div()
                .h(px(18.0))
                .flex()
                .items_center()
                .text_color(c(TEXT_4))
                .child("—")
                .into_any_element()
        };
        let Some((k, i, _)) = self.vertex_at_cursor() else {
            return (none(), none(), None);
        };
        let m = &self.viewer.meshes[k];
        let index = ui::dots(i.to_string(), 18.0)
            .text_color(c(TEXT))
            .into_any_element();
        let mesh = ui::probe(div(), ui::Probe::Clip, "cursor-mesh")
            .h(px(18.0))
            .flex()
            .items_center()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(px(12.0))
            .child(m.name.clone())
            .into_any_element();
        let map = m
            .map
            .as_ref()
            .and_then(|map| map.values.get(i).map(|x| format!("{} · {x:.3}", map.name)));
        (index, mesh, map)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn counts_are_grouped_in_threes() {
        assert_eq!(super::grouped(7), "7");
        assert_eq!(super::grouped(1234), "1 234");
        assert_eq!(super::grouped(163842), "163 842");
    }
}

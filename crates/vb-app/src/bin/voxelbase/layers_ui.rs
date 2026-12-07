//! Image layers in the shell (HANDOFF §7.21 P1 part 2, board Layers): the
//! layer card that stands in for the pen card while browsing, the 01
//! LAYERS page (table, threshold dots, SIGN, EDGE, MAP), the 02 CLUSTER
//! page, the crosshair readout rows and the layer keys.
//!
//! Browsing and segmenting are two postures: the layer keys `[ ] { } U O T
//! ⇧T S A C` act on layers only with the Navigate tool and at least one
//! layer; otherwise those keys keep their tool meanings.

use super::*;
use vb_app::laid::SegShow;
use vb_app::overlays::{Layer, Stat};
use vb_render::{Edge, Sign};

/// Dots of the threshold scale.
const THRESHOLD_DOTS: usize = 28;

fn rgb(c3: [u8; 3]) -> u32 {
    ((c3[0] as u32) << 16) | ((c3[1] as u32) << 8) | c3[2] as u32
}

/// `0.0019`, or `1.2e-5` when small.
fn fmt_p(p: f64) -> String {
    if p < 1e-4 {
        format!("{p:.1e}")
    } else {
        format!("{p:.4}")
    }
}

/// Layers for the next subject, installed with its underlay.
/// What a file is when laid on the open image, as a drop sorts it: a
/// surface, a per-vertex map, an annotation, else a volume (BUG-31).
pub(crate) fn layer_class(path: &std::path::Path) -> vb_app::files::Class {
    vb_app::watch::sort_dropped(&[path.to_path_buf()])
        .layers
        .first()
        .map_or(vb_app::files::Class::Volume, |(_, c)| *c)
}

pub(crate) struct PendingLayers {
    pub overlays: Vec<Layer>,
    pub meshes: Vec<vb_app::meshes::MeshLayer>,
    /// The crosshair stays where it was, in millimetres.
    pub cursor: [f64; 3],
    pub pan: [f64; 3],
}

/// The `×` that takes a layer or mesh off: quiet until hovered, on the
/// lit row in ink.
fn remove_button(id: String, on: bool) -> gpui::Stateful<Div> {
    ui::hit(SharedId(id))
        .size(px(20.0))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(3.0))
        .cursor_pointer()
        .text_color(if on { c(INK) } else { c(TEXT_4) })
        .hover(|s| s.bg(line(0.10)))
        .child(ui::mono("×", 12.0))
}

impl VoxelBase {
    /// The subject of the open image (BIDS).
    pub(crate) fn current_subject(&self) -> Option<String> {
        let ws = self.nav.ws.as_ref()?;
        let e = &ws.images[self.current_entry()?];
        (!e.subject.is_empty()).then(|| e.subject.clone())
    }

    /// Switch to the subject `delta` steps away. With `recipe`, the view
    /// is rebuilt there (same underlay and layers, MISSING where the
    /// subject lacks a file, the crosshair in place); without, only the
    /// underlay changes (to the subject's default).
    pub(crate) fn switch_subject(&mut self, delta: i32, recipe: bool, cx: &mut Context<Self>) {
        let Some(ws) = self.nav.ws.as_ref() else {
            return;
        };
        let Some(subject) = self.current_subject() else {
            let t = self.tr(
                "当前影像不属于任何被试",
                "The open image belongs to no subject",
            );
            self.show_toast(t.into(), false, cx);
            return;
        };
        let Some(next) = ws.subject_step(&subject, delta).filter(|n| *n != subject) else {
            return;
        };
        self.go_to_subject(next, recipe, cx);
    }

    /// Show subject `next` (its key, as in FILES: `07` for sub-07), the
    /// same way as ⌘⇧↑↓: with `recipe` the view is rebuilt there, else
    /// its default underlay opens.
    pub(crate) fn go_to_subject(&mut self, next: String, recipe: bool, cx: &mut Context<Self>) {
        let Some(ws) = self.nav.ws.as_ref() else {
            return;
        };
        if self.current_subject().as_deref() == Some(next.as_str()) {
            return;
        }
        let under_key = self.image_path.as_deref().and_then(|p| ws.key_of(p));
        let target = recipe
            .then(|| under_key.as_ref().and_then(|k| ws.resolve(k, &next)))
            .flatten()
            .or_else(|| ws.suggest_underlay(&next))
            .map(|i| ws.images[i].path.clone());
        let Some(target) = target else {
            return;
        };
        if recipe {
            let mut overlays = Vec::new();
            for mut l in std::mem::take(&mut self.viewer.overlays) {
                let found = l
                    .path
                    .as_deref()
                    .and_then(|p| ws.key_of(p))
                    .and_then(|k| ws.resolve(&k, &next))
                    .map(|i| ws.images[i].path.clone());
                match found.and_then(|p| Layer::open(&p).ok()) {
                    Some(mut fresh) => {
                        fresh.style = l.style;
                        fresh.set_look(&l.look());
                        fresh.visible = l.visible;
                        let _ = fresh.set_frame(l.frame);
                        fresh.follows = l.follows;
                        // The layer hanging under it comes along (board
                        // ThreshOn), if this subject has it too.
                        if let Some(on) = l.on.take() {
                            let found = on
                                .path
                                .as_deref()
                                .and_then(|p| ws.key_of(p))
                                .and_then(|k| ws.resolve(&k, &next))
                                .map(|i| ws.images[i].path.clone());
                            if let Some(mut h) = found.and_then(|p| Layer::open(&p).ok()) {
                                h.style = on.style;
                                h.set_look(&on.look());
                                let _ = h.set_frame(on.frame);
                                fresh.on = Some(Box::new(h));
                            }
                        }
                        overlays.push(fresh);
                    }
                    None => {
                        l.missing = true;
                        overlays.push(l);
                    }
                }
            }
            let mut meshes = Vec::new();
            for mut m in std::mem::take(&mut self.viewer.meshes) {
                let found = ws
                    .key_of(&m.path)
                    .and_then(|k| ws.resolve(&k, &next))
                    .map(|i| ws.images[i].path.clone());
                match found.and_then(|p| vb_app::meshes::MeshLayer::open(&p).ok()) {
                    Some(mut fresh) => {
                        fresh.color = m.color;
                        fresh.visible = m.visible;
                        meshes.push(fresh);
                    }
                    None => {
                        m.missing = true;
                        meshes.push(m);
                    }
                }
            }
            self.nav.pending_layers = Some(PendingLayers {
                overlays,
                meshes,
                cursor: self.viewer.cursor,
                pan: self.viewer.pan,
            });
        }
        self.request_open(target, nav::SegChoice::Default, cx);
    }

    /// Browsing posture with layers: the layer card and keys apply.
    pub(crate) fn browsing_layers(&self) -> bool {
        self.viewer.edit.tool == Tool::Navigate && !self.viewer.overlays.is_empty()
    }

    /// Take layer `k` off (the file is untouched).
    pub(crate) fn remove_layer(&mut self, k: usize, cx: &mut Context<Self>) {
        let v = &mut self.viewer;
        if k >= v.overlays.len() {
            return;
        }
        let gone = v.overlays.remove(k);
        // What hung under it becomes a layer of its own, in its place (R4).
        if let Some(on) = gone.on {
            v.overlays.insert(k, *on);
            self.changed(cx);
            return;
        }
        if v.current_overlay > k || v.current_overlay >= v.overlays.len() {
            v.current_overlay = v.current_overlay.saturating_sub(1);
        }
        self.changed(cx);
    }

    pub(crate) fn current_layer(&self) -> Option<&Layer> {
        self.viewer.overlays.get(self.viewer.current_overlay)
    }

    /// Add workspace entry `i` as a layer over the open image: a volume
    /// (NIfTI, MGZ, a DICOM series) as an image layer, a surface or mesh as
    /// a MESH layer, a per-vertex map or annotation onto its surface.
    pub(crate) fn add_layer(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(e) = self
            .nav
            .ws
            .as_ref()
            .and_then(|ws| ws.images.get(i))
            .cloned()
        else {
            return;
        };
        match &e.dicom {
            Some(series) => {
                let layer = vb_app::dicom::read(series, |_| {})
                    .map(|v| Layer::new(series.title.clone(), None, v));
                let result = layer.map(|layer| {
                    let name = layer.name.clone();
                    self.viewer.overlays.push(layer);
                    self.viewer.current_overlay = self.viewer.overlays.len() - 1;
                    name
                });
                self.layer_added(result, cx);
            }
            None => {
                self.add_layer_file(&e.path, e.class, cx);
            }
        }
    }

    /// Add a file as a layer by its class; returns whether it was added.
    pub(crate) fn add_layer_file(
        &mut self,
        path: &std::path::Path,
        class: vb_app::files::Class,
        cx: &mut Context<Self>,
    ) -> bool {
        use vb_app::files::Class;
        let lower = path.to_string_lossy().to_ascii_lowercase();
        let annot = lower.ends_with(".annot")
            || lower.ends_with(".label")
            || lower.ends_with(".label.gii")
            || lower.ends_with(".dlabel.nii");
        // A flat map hangs under its surface (board SurfLayers 01 A).
        if vb_app::meshes::is_patch(&vb_app::source3d::file_name(path)) {
            let r = self.viewer.add_flat(path);
            return self.layer_added(r, cx);
        }
        let result: Result<String, String> = match class {
            Class::Surface | Class::Mesh => self.add_mesh(path).inspect(|_| self.mesh_joined(cx)),
            Class::SurfaceMap => self.attach_to_surface(path, false),
            Class::Label if annot => self.attach_to_surface(path, true),
            _ => {
                let mgh = lower.ends_with(".mgz") || lower.ends_with(".mgh");
                let layer = if mgh {
                    let name = path
                        .file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().to_string());
                    vb_core::mgh::read_frame(path, 0)
                        .map_err(|err| err.to_string())
                        .map(|v| Layer::new(name, Some(path.to_path_buf()), v))
                } else {
                    Layer::open(path)
                };
                layer.map(|layer| {
                    let name = layer.name.clone();
                    self.viewer.overlays.push(layer);
                    self.viewer.current_overlay = self.viewer.overlays.len() - 1;
                    name
                })
            }
        };
        self.layer_added(result, cx)
    }

    pub(crate) fn layer_added(&mut self, result: Result<String, String>, cx: &mut Context<Self>) -> bool {
        match result {
            Ok(name) => {
                self.restore_look();
                let prefix = self.tr("已加为图层", "Added as a layer");
                self.show_toast(format!("{prefix} · {name}"), true, cx);
                self.changed(cx);
                true
            }
            Err(err) => {
                let prefix = self.tr("无法加为图层：", "Could not add the layer: ");
                self.show_toast(format!("{prefix}{err}"), false, cx);
                false
            }
        }
    }

    /// A surface or mesh as a MESH layer.
    pub(crate) fn add_mesh(&mut self, path: &std::path::Path) -> Result<String, String> {
        let mut m = vb_app::meshes::MeshLayer::open(path)?;
        let colors = [
            [0xF4, 0xF4, 0xF4],
            [0xB1, 0xB3, 0xB3],
            [0xE5, 0xD3, 0x3A],
            [0x7F, 0xB2, 0xFF],
        ];
        m.color = colors[self.viewer.meshes.len() % colors.len()];
        let name = m.name.clone();
        // Meshes alone take a new mesh as millimetres (no image to align to).
        let ask = m.needs_align && !self.viewer.mesh_only;
        self.viewer.meshes.push(m);
        self.viewer.meshes_generation += 1;
        // A mesh without geometry asks ALIGN TO on the layers page.
        if ask {
            self.open_section = 11;
        }
        // Maps that waited for their mesh hang onto it now (SurfStats 02 A).
        for (p, _) in std::mem::take(&mut self.viewer.surface_waiting) {
            let _ = self.attach_map(&p, false);
        }
        Ok(name)
    }

    /// What a surface map file says about where it belongs.
    fn map_head(path: &std::path::Path) -> vb_app::surfstats::MapHead {
        use vb_app::surfstats::{MapHead, hemi_of_name};
        let file = vb_app::source3d::file_name(path);
        let lower = file.to_ascii_lowercase();
        if lower.ends_with(".gii") {
            return vb_mesh::gifti::read_gifti(path)
                .map(|g| MapHead::of_gifti(&file, &g))
                .unwrap_or_default();
        }
        let (vertices, frames) = if lower.ends_with(".mgh") || lower.ends_with(".mgz") {
            vb_core::mgh::read_vertex_values(path)
                .ok()
                .flatten()
                .map_or((None, 0), |(n, f)| (Some(n), f.len()))
        } else if lower.ends_with(".smp") {
            (
                vb_core::bv::read_smp(path)
                    .ok()
                    .and_then(|m| m.first().map(|(_, v)| v.len())),
                1,
            )
        } else {
            (vb_app::meshes::read_curv(path).ok().map(|v| v.len()), 1)
        };
        MapHead {
            vertices,
            frames,
            hemi: hemi_of_name(&file),
            ..Default::default()
        }
    }

    /// Hang a surface map on the loaded mesh it belongs to (SurfStats
    /// 02 A): by fingerprint, else vertex count, the hemisphere by name
    /// between equals; made on a template, carried here through the two
    /// sphere.reg. None fits: it waits, a dimmed row saying why. The other
    /// hemisphere's file of the same name joins it (`sibling`: this is
    /// that one).
    fn attach_map(&mut self, path: &std::path::Path, sibling: bool) -> Result<String, String> {
        use vb_app::surfstats::{Pick, pick_mesh};
        let file = vb_app::source3d::file_name(path);
        let head = Self::map_head(path);
        let pick = match pick_mesh(&self.viewer.meshes, &head) {
            Ok(p) => p,
            Err(why) => {
                if !sibling {
                    self.viewer.surface_waiting.retain(|(p, _)| p != path);
                    self.viewer.surface_waiting.push((path.to_path_buf(), why.clone()));
                }
                return Ok(format!("{file} · {why}"));
            }
        };
        let k = pick.mesh();
        let m = &mut self.viewer.meshes[k];
        match &pick {
            Pick::Mesh(_) => m.load_map(path)?,
            Pick::Template { map, template, .. } => m.load_map_via(path, Some((map, template)))?,
        }
        let to = m.name.clone();
        self.viewer.surface_waiting.retain(|(p, _)| p != path);
        // The other hemisphere joins, as one row, when its frames agree.
        if !sibling
            && let Some(other) = vb_app::surfstats::sibling(path)
            && !self.viewer.meshes.iter().any(|m| {
                m.stats.iter().chain(m.map.iter()).any(|s| s.path.as_deref() == Some(other.as_path()))
            })
            && Self::map_head(&other).frames == head.frames
        {
            let _ = self.attach_map(&other, true);
        }
        self.viewer.surface.shown = true;
        self.viewer.meshes_generation += 1;
        Ok(format!("{file} → {to}"))
    }

    /// A per-vertex map or annotation onto the loaded surface of its
    /// hemisphere (loading `<hemi>.white` first if none is), when the vertex
    /// counts agree.
    fn attach_to_surface(&mut self, path: &std::path::Path, annot: bool) -> Result<String, String> {
        let file = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().to_string());
        if !annot && !file.ends_with(".label") && vb_app::cifti::kind(path).is_none() {
            return self.attach_map(path, false);
        }
        let gifti = file.to_ascii_lowercase().ends_with(".gii");
        let right = file.starts_with("rh.") || file.contains("hemi-R");
        let hemi = if right { "rh." } else { "lh." };
        // The loaded surface with as many vertices as the map has values,
        // else one of the same hemisphere.
        // CIFTI: any of its surface structures' vertex counts.
        let cifti_counts: Vec<usize> = vb_app::cifti::kind(path)
            .and_then(|_| vb_app::cifti::read(path).ok())
            .map(|c| c.surfaces.iter().map(|s| s.values.len()).collect())
            .unwrap_or_default();
        let smp = lower_name(path).ends_with(".smp");
        let count = if !cifti_counts.is_empty() {
            None
        } else if smp {
            vb_core::bv::read_smp(path)
                .ok()
                .and_then(|m| m.first().map(|(_, v)| v.len()))
        } else if gifti {
            vb_mesh::gifti::read_gifti(path)
                .ok()
                .and_then(|g| g.arrays.first().map(Vec::len))
        } else if annot {
            None
        } else if file.to_ascii_lowercase().ends_with(".mgh")
            || file.to_ascii_lowercase().ends_with(".mgz")
        {
            vb_core::mgh::read_vertex_values(path)
                .ok()
                .flatten()
                .map(|(n, _)| n)
        } else {
            vb_app::meshes::read_curv(path).ok().map(|v| v.len())
        };
        let find = |v: &Viewer| {
            count
                .and_then(|n| v.meshes.iter().position(|m| m.vertices() == n))
                .or_else(|| {
                    v.meshes
                        .iter()
                        .position(|m| cifti_counts.contains(&m.vertices()))
                })
                .or_else(|| {
                    v.meshes.iter().position(|m| {
                        m.name.starts_with(hemi)
                            || m.name.contains(if right { "hemi-R" } else { "hemi-L" })
                    })
                })
        };
        let k = match find(&self.viewer) {
            Some(k) => k,
            None => {
                let dir = path
                    .parent()
                    .and_then(|p| {
                        if annot {
                            p.parent().map(|q| q.join("surf"))
                        } else {
                            Some(p.to_path_buf())
                        }
                    })
                    .unwrap_or_default();
                self.add_mesh(&dir.join(format!("{hemi}white")))?;
                self.viewer.meshes.len() - 1
            }
        };
        let m = &mut self.viewer.meshes[k];
        if file.ends_with(".label") {
            m.load_roi(path)?;
        } else if annot {
            m.load_annotation(path)?;
        } else {
            m.load_map(path)?;
        }
        // Maps colour the 3D view: show it.
        self.viewer.surface.shown = true;
        self.viewer.meshes_generation += 1;
        Ok(format!("{} → {}", file, m.name))
    }

    /// The layer keys while browsing. Returns whether the key was used.
    pub(crate) fn layer_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if !self.browsing_layers() {
            return false;
        }
        let m = &e.keystroke.modifiers;
        if m.control || m.platform || m.alt {
            return false;
        }
        let key = e.keystroke.key.as_str();
        // `{` / `}` arrive as shift + [ / ] on some keyboards, `T` as
        // shift + t.
        let (shift, key) = match key {
            "{" => (true, "["),
            "}" => (true, "]"),
            "T" => (true, "t"),
            k => (m.shift, k),
        };
        let v = &mut self.viewer;
        let n = v.overlays.len();
        let i = v.current_overlay.min(n - 1);
        match (shift, key) {
            // { } move the current layer down / up the stack.
            (true, "[") => {
                if i > 0 {
                    v.overlays.swap(i, i - 1);
                    v.current_overlay = i - 1;
                }
            }
            (true, "]") => {
                if i + 1 < n {
                    v.overlays.swap(i, i + 1);
                    v.current_overlay = i + 1;
                }
            }
            (false, "[") => v.current_overlay = (i + n - 1) % n,
            (false, "]") => v.current_overlay = (i + 1) % n,
            (_, "o") => {
                let all = v.overlays.iter().all(|l| l.visible);
                for l in &mut v.overlays {
                    l.visible = !all;
                }
            }
            (false, "t") => v.overlays[i].cutter_mut().nudge_threshold(1),
            (true, "t") => v.overlays[i].cutter_mut().nudge_threshold(-1),
            (_, "s") => {
                let l = v.overlays[i].cutter_mut();
                l.style.sign = l.style.sign.next();
            }
            // , . step the layer's frames (a hanging layer that follows
            // steps with it, board ThreshOn 03 A).
            (false, k @ ("," | ".")) if v.overlays[i].frames.len() > 1 => {
                self.step_layer_frame(if k == "," { -1 } else { 1 });
            }
            (_, "a") => {
                let s = &mut v.overlays[i].style;
                s.edge = match s.edge {
                    Edge::Hard => Edge::Linear,
                    Edge::Linear => Edge::Fade,
                    Edge::Fade => Edge::Hard,
                };
            }
            (_, "c") => v.overlays[i].style.map = v.overlays[i].style.map.next(),
            (_, "backspace" | "delete") => {
                self.remove_layer(i, cx);
                return true;
            }
            (_, "u") => {
                // The layer becomes the underlay: its file opens; the other
                // layers stay over it.
                if let Some(path) = v.overlays[i].path.clone() {
                    v.overlays.remove(i);
                    v.current_overlay = 0;
                    self.request_open(path, nav::SegChoice::Default, cx);
                }
            }
            _ => return false,
        }
        self.dirty = true;
        cx.notify();
        true
    }

    /// LAYER n / N · KIND, the name, the colour strip and the threshold:
    /// the pen card's place while browsing.
    pub(crate) fn layer_card(&self, cx: &mut Context<Self>) -> Div {
        let v = &self.viewer;
        let n = v.overlays.len();
        let i = v.current_overlay.min(n.saturating_sub(1));
        let Some(l) = v.overlays.get(i) else {
            return div();
        };
        let strip = (0..14).map(|k| {
            let t = 0.3 + 0.7 * k as f32 / 13.0;
            let positive = l.style.sign != Sign::Negative;
            ui::dot(c(rgb(l.style.paint().ramp(positive, t))), 8.0)
        });
        let by = l
            .on
            .as_ref()
            .map(|h| {
                let by = if l.limited() { self.tr("限", "in") } else { self.tr("由", "on") };
                format!("· {} {}", by, vb_app::names::short(&h.name))
            });
        let cut = l.cutter();
        let threshold = cut.stat.show_threshold(cut.style.threshold);
        let pq = match (cut.p(), cut.q()) {
            (Some(p), Some(q)) => format!("p {} · q {}", fmt_p(p), fmt_p(q)),
            _ => String::new(),
        };
        let body = div()
            .id("layer-card")
            .map(|d| ui::probe_button(d, "layer-card"))
            .rounded(px(6.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .cursor_pointer()
            .hover(|s| s.bg(line(0.035)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_color(c(TEXT_4))
                    .child(ui::mono(format!("layer {} / {}", i + 1, n), 10.0))
                    .child(ui::mono("·", 10.0))
                    .child(ui::mono(l.kind_word(), 10.0))
                    .children(by.map(|b| ui::mono(b, 10.0)))
                    .child(div().flex_1())
                    .child(ui::mono(if l.visible { "file" } else { "hidden" }, 10.0)),
            )
            .child(
                div().flex().child(
                    ui::long_name(
                        "layer-card-name",
                        vb_app::names::short(&l.name),
                        l.name.clone(),
                        14.0,
                        c(INK),
                    )
                    .text_color(c(TEXT)),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(3.0))
                    .children(strip)
                    .child(div().flex_1())
                    .child(ui::mono(l.style.map.name(), 10.0).text_color(c(TEXT_2))),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.0))
                    .child(
                        ui::mono(format!("{} ≥", cut.stat.symbol()), 10.0)
                            .pb(px(4.0))
                            .text_color(c(TEXT_4)),
                    )
                    .child(ui::dots(threshold, 28.0).text_color(c(TEXT)))
                    .child(div().flex_1())
                    .child(ui::mono(pq, 10.0).pb(px(4.0)).text_color(c(TEXT_2))),
            )
            .children(self.surface_row(cx))
            .children(self.corr_seed_row())
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.open_section = if this.open_section == 11 { 0 } else { 11 };
                cx.notify();
            }));
        ui::probe(div(), ui::Probe::Region, "layer-readout")
            .flex_none()
            .p(px(16.0))
            .pb(px(10.0))
            .child(body)
    }

    /// One row per layer under the crosshair's value and label.
    pub(crate) fn layer_readout_rows(&self) -> Vec<Div> {
        let v = &self.viewer;
        v.overlays
            .iter()
            .enumerate()
            .filter(|(_, l)| !l.missing)
            .map(|(k, l)| {
                // Held in another space (issue #42): the crosshair is not
                // a place in its map, so it gives no value.
                let value = if l.held { None } else { l.value_at(v.cursor) };
                // Cut by a hanging layer: its value is written too, and the
                // row dims where it does not pass (board ThreshOn R6).
                let cut = if l.held { None } else { l.cut_at(v.cursor) };
                let own = value.is_some_and(|x| {
                    x.is_finite() && l.style.sign.allows(x) && x.abs() >= l.style.threshold
                });
                // Limited (MaskFD 01): its own threshold, and inside.
                let supra = match cut {
                    Some((_, pass)) if l.limited() => pass && own,
                    Some((_, pass)) => pass && value.is_some_and(|x| x.is_finite() && x != 0.0),
                    None => own,
                };
                let unit = l.on.as_ref().map_or("", |h| match h.stat {
                    Stat::Z => "z",
                    Stat::T => "t",
                    Stat::F => "f",
                    Stat::R => "r",
                    _ => "v",
                });
                let dot = match value {
                    Some(x) if supra => c(rgb(l.style.paint().ramp(x > 0.0, 0.8))),
                    _ => ca(TEXT, 0.2),
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .text_color(if supra { c(TEXT) } else { c(TEXT_3) })
                    .child(ui::dot(dot, 6.0))
                    .child(ui::long_name(
                        "layer-readout-name",
                        vb_app::names::short(&l.name),
                        l.name.clone(),
                        12.0,
                        c(INK),
                    ))
                    .child(ui::mono(
                        match value {
                            Some(x) if l.stat == Stat::R => format!("{x:+.2}"),
                            Some(x) => format!("{x:+.2}"),
                            None if l.held => self.tr("不同空间", "other space").to_string(),
                            None => "—".into(),
                        },
                        11.0,
                    ))
                    .children(cut.map(|(x, _)| {
                        ui::mono(format!("· {unit} {x:.2}"), 11.0).text_color(c(TEXT_3))
                    }))
                    .when(k == v.current_overlay, |d| {
                        d.font_weight(gpui::FontWeight::MEDIUM)
                    })
            })
            .collect()
    }

    /// 01 LAYERS: the table, then the current layer's threshold, SIGN,
    /// EDGE and MAP.
    pub(crate) fn layers_page(&self, cx: &mut Context<Self>) -> Div {
        let v = &self.viewer;
        let mut table = div().px(px(10.0)).flex().flex_col().gap(px(2.0));
        let row = |id: String, name: String, kind: &'static str, ramp: Div, on: bool, by: Option<String>| {
            ui::hit(SharedId(id))
                .h(px(28.0))
                .px(px(6.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(5.0))
                .when(on, |d| d.bg(c(TEXT)).text_color(c(INK)))
                .when(!on, |d| d.text_color(c(TEXT)).hover(|s| s.bg(line(0.06))))
                .child(ramp.w(px(22.0)).h(px(6.0)).rounded(px(3.0)).flex_none())
                .child(
                    ui::long_name(
                        "layer-row-name",
                        vb_app::names::short(&name),
                        name.clone(),
                        12.0,
                        c(if on { TEXT } else { ui::FROSTED }),
                    ),
                )
                // What it hangs on: shrinks and fades before it would leave
                // the panel (LayersTidy R4), the whole on hover.
                .children(by.map(|b| {
                    let need = ui::need_mono(b.clone(), 9.0);
                    ui::faded_tip(
                        "layer-row-by",
                        ui::mono(b.clone(), 9.0).whitespace_nowrap(),
                        need,
                        b,
                        c(if on { TEXT } else { ui::FROSTED }),
                        true,
                    )
                    .min_w(px(24.0))
                    .max_w(px(120.0))
                    .flex_shrink(1.0)
                    .opacity(0.7)
                }))
                .child(ui::mono(kind, 9.0).flex_none().opacity(0.7))
        };
        let under = if v.mesh_only || self.no_image() {
            self.tr("没有影像", "No image").to_string()
        } else {
            self.image_path
                .as_ref()
                .and_then(|p| p.file_name())
                .map_or_else(
                    || self.tr("体模", "Phantom").to_string(),
                    |n| n.to_string_lossy().to_string(),
                )
        };
        // Under meshes the image can be put there, another put in its
        // place, or taken away (board MeshAlone 02 A).
        let swap = !v.meshes.is_empty();
        table = table.child(
            row(
                "layer-under".into(),
                under,
                "under",
                div().bg(gpui::linear_gradient(
                    90.0,
                    gpui::linear_color_stop(c(0x111111), 0.0),
                    gpui::linear_color_stop(c(0xEEEEEE), 1.0),
                )),
                false,
                None,
            )
            // A click opens its WINDOW strip (board WindowLevel 01 A).
            .when(!v.mesh_only, |d| {
                d.cursor_pointer().on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.window_open = !this.window_open;
                    this.changed(cx);
                }))
            })
            // A layer dropped here becomes the base (FilesOnly 03 B).
            .border_1()
            .border_color(ca(TEXT, if self.under_targeted() { 0.6 } else { 0.0 }))
            .on_drag_move(cx.listener(
                move |this, e: &gpui::DragMoveEvent<thresh_ui::DragLayer>, _, cx| {
                    let inside = e.bounds.contains(&e.event.position);
                    let d = e.drag(cx).clone();
                    if this.layer_over_under(&d, inside) {
                        cx.notify();
                    }
                },
            ))
            .when(swap, |d| {
                let label = if v.mesh_only {
                    self.tr("垫一张影像", "Put an image under")
                } else {
                    self.tr("换一张影像", "Another image")
                };
                d.child(
                    ui::hit("layer-under-swap")
                        .h(px(20.0))
                        .px(px(6.0))
                        .flex()
                        .flex_none()
                        .items_center()
                        .rounded(px(3.0))
                        .cursor_pointer()
                        .text_color(c(TEXT_3))
                        .hover(|s| s.bg(line(0.10)).text_color(c(TEXT)))
                        .child(ui::mono(if v.mesh_only { "+" } else { "⇄" }, 11.0))
                        .tooltip(move |_, cx| cx.new(|_| ui::Tip(label.into(), "".into())).into())
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_file_prompt(cx);
                        })),
                )
            })
            .when(swap && !v.mesh_only, |d| {
                d.child(
                    remove_button("layer-under-remove".into(), false).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.take_image_away(cx);
                        },
                    )),
                )
            }),
        );
        table = table.children(self.window_row(cx));
        // The segmentation, a row like the others (board SegLayer 01 A):
        // the eye hides it (L's OFF: kept in memory, a brush shows it
        // again); FILL / LINE at the row's end switches the look.
        if self.has_labels() {
            let show = self.seg_show();
            let visible = show != SegShow::Off;
            let name = self
                .labels_path
                .as_ref()
                .and_then(|p| p.file_name())
                .map_or_else(
                    || self.tr("分割", "Segmentation").to_string(),
                    |n| n.to_string_lossy().to_string(),
                );
            let word = match show {
                SegShow::Fill => "fill",
                SegShow::Outline => "line",
                SegShow::Off => "off",
            };
            let look = ui::hit("layer-seg-look")
                .w(px(36.0))
                .h(px(20.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(3.0))
                .cursor_pointer()
                .text_color(c(if visible { TEXT_2 } else { TEXT_4 }))
                .hover(|s| s.bg(line(0.10)).text_color(c(TEXT)))
                .child(ui::mono(word, 9.0))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    let next = match show {
                        SegShow::Fill => SegShow::Outline,
                        _ => SegShow::Fill,
                    };
                    this.set_seg_show(next, cx);
                }));
            let eye = ui::hit("layer-seg-eye")
                .size(px(20.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(
                    div()
                        .size(px(7.0))
                        .rounded(px(3.5))
                        .border_1()
                        .border_color(c(TEXT))
                        .when(visible, |d| d.bg(c(TEXT))),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    let next = match (visible, this.viewer.label_outline) {
                        (true, _) => SegShow::Off,
                        (false, true) => SegShow::Outline,
                        (false, false) => SegShow::Fill,
                    };
                    this.set_seg_show(next, cx);
                }));
            table = table.child(
                row(
                    "layer-seg".into(),
                    name,
                    "seg",
                    div().bg(gpui::linear_gradient(
                        90.0,
                        gpui::linear_color_stop(c(0x4D8DFF), 0.0),
                        gpui::linear_color_stop(c(0xE5D33A), 1.0),
                    )),
                    false,
                    None,
                )
                .when(!visible, |d| d.text_color(c(TEXT_3)))
                .child(look)
                .child(eye),
            );
        }
        for (k, l) in v.overlays.iter().enumerate() {
            let on = k == v.current_overlay;
            let lo = rgb(l.style.paint().ramp(true, 0.3));
            let hi = rgb(l.style.paint().ramp(true, 1.0));
            let visible = l.visible;
            let eye = ui::hit(SharedId(format!("layer-eye-{k}")))
                .size(px(20.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(
                    div()
                        .size(px(7.0))
                        .rounded(px(3.5))
                        .border_1()
                        .border_color(if on { c(INK) } else { c(TEXT) })
                        .when(visible, |d| d.bg(if on { c(INK) } else { c(TEXT) })),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(l) = this.viewer.overlays.get_mut(k) {
                        l.visible = !l.visible;
                    }
                    this.changed(cx);
                }));
            let by = l
                .on
                .as_ref()
                .map(|h| {
                    let by = if l.limited() { self.tr("限", "in") } else { self.tr("由", "on") };
                    format!("{} {}", by, vb_app::names::short(&h.name))
                });
            // Pulled out in place: it unindents and grows to a layer row.
            let out = if k > 0 { self.nest_progress(k - 1, false) } else { 1.0 };
            let lit = self.hang_target(k);
            let name: SharedString = l.name.clone().into();
            table = table.child(
                row(
                    format!("layer-{k}"),
                    l.name.clone(),
                    if l.missing {
                        "missing"
                    } else {
                        self.space_tag(l.path.as_deref()).unwrap_or(l.kind_word())
                    },
                    div().bg(gpui::linear_gradient(
                        90.0,
                        gpui::linear_color_stop(c(lo), 0.0),
                        gpui::linear_color_stop(c(hi), 1.0),
                    )),
                    on,
                    by,
                )
                .when(out < 1.0, |d| {
                    d.ml(px(thresh_ui::INDENT * (1.0 - out)))
                        .h(px(thresh_ui::HUNG_H + (thresh_ui::ROW_H - thresh_ui::HUNG_H) * out))
                })
                .when(self.layer_carried(k), |d| d.opacity(0.3))
                .when(l.held, |d| d.opacity(0.5))
                .border_1()
                .border_color(ca(TEXT, 0.6 * lit))
                .on_drag(
                    thresh_ui::DragLayer {
                        k,
                        hung: false,
                        name: name.clone(),
                    },
                    |d, _, _, cx| {
                        let n = d.name.clone();
                        cx.new(|_| thresh_ui::LayerGhost(n))
                    },
                )
                .on_drag_move(cx.listener(
                    move |this, e: &gpui::DragMoveEvent<thresh_ui::DragLayer>, _, cx| {
                        let inside = e.bounds.contains(&e.event.position);
                        let d = e.drag(cx).clone();
                        if this.layer_drag_over(&d, k, inside) {
                            cx.notify();
                        }
                    },
                ))
                .cursor_pointer()
                .child(eye)
                .child(
                    remove_button(format!("layer-remove-{k}"), on).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.remove_layer(k, cx);
                        },
                    )),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.viewer.current_overlay = k;
                    this.changed(cx);
                })),
            );
            table = table
                .children(self.space_note(format!("layer-space-{k}"), l.path.clone(), cx))
                .children(self.hang_slot(k))
                .children(self.hung_rows(k, cx));
        }
        let image_dims = v.image.dims();
        let image_affine = v.image.affine();
        for (k, m) in v.meshes.iter().enumerate() {
            let tag = if m.missing {
                "missing"
            } else if let Some(t) = self.space_tag(Some(&m.path)) {
                t
            } else if !m.placed() {
                "align to"
            } else if !m.in_slices {
                "3d only"
            } else if m.outside(image_dims, &image_affine) {
                "outside image"
            } else {
                "mesh"
            };
            let visible = m.visible;
            let [r, g, b] = m.color;
            let eye = ui::hit(SharedId(format!("mesh-eye-{k}")))
                .size(px(20.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(
                    div()
                        .size(px(7.0))
                        .rounded(px(3.5))
                        .border_1()
                        .border_color(c(TEXT))
                        .when(visible, |d| d.bg(c(TEXT))),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(m) = this.viewer.meshes.get_mut(k) {
                        m.visible = !m.visible;
                    }
                    this.viewer.meshes_generation += 1;
                    this.changed(cx);
                }));
            let name = match (&m.map, &m.annotation) {
                (_, Some(a)) => format!("{} · {}", m.name, a.name),
                (Some(map), None) => format!("{} · {}", m.name, map.name),
                _ => m.name.clone(),
            };
            table = table.child(
                row(
                    format!("mesh-{k}"),
                    name,
                    tag,
                    div().bg(c(rgb([r, g, b]))),
                    false,
                    None,
                )
                .when(m.held, |d| d.opacity(0.5))
                .child(eye)
                .child(
                    remove_button(format!("mesh-remove-{k}"), false).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            if k < this.viewer.meshes.len() {
                                this.viewer.meshes.remove(k);
                                this.viewer.meshes_generation += 1;
                            }
                            this.changed(cx);
                            this.mesh_removed(cx);
                        },
                    )),
                ),
            );
            table = table.children(self.space_note(format!("mesh-space-{k}"), Some(m.path.clone()), cx));
            table = table.children(self.flat_map_rows(k, cx));
            if !m.placed() {
                // ALIGN TO, asked once, in place (no dialog).
                let mut align = ui::segmented();
                for (j, (a, t)) in [
                    (vb_app::meshes::Align::Image, "CURRENT IMAGE"),
                    (vb_app::meshes::Align::File, "FILE COORDS"),
                ]
                .into_iter()
                .enumerate()
                {
                    align = align.child(
                        ui::segment(SharedString::from(format!("align-{k}-{j}")), t, false)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                let affine = this.viewer.image.affine();
                                if let Some(m) = this.viewer.meshes.get_mut(k) {
                                    m.set_align(a, &affine);
                                }
                                this.viewer.meshes_generation += 1;
                                this.changed(cx);
                            })),
                    );
                }
                table = table.child(
                    div()
                        .pl(px(34.0))
                        .pr(px(4.0))
                        .pb(px(4.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(ui::mono("align to", 9.0).text_color(c(TEXT_4)))
                        .child(align),
                );
            }
        }
        table = table.children(self.shapes_beside_rows(cx));
        table = table.children(self.surface_map_rows(cx));
        // Atlases: their own read-only group (board Pointer 05 A, 05′).
        table = table.children(self.atlas_layer_rows(cx));
        let mut body = div()
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(table)
            .children(self.surface_threshold(cx));
        let Some(l) = self.current_layer() else {
            if !v.meshes.is_empty() {
                return ui::card()
                    .child(ui::section_head("layers", None))
                    .child(body)
                    .children(self.can_go_on(cx));
            }
            return ui::card().child(ui::section_head("layers", None)).child(
                body.child(
                    ui::prose(self.tr(
                        "还没有叠加层。在文件导航的 ⋯ 里选“加为图层”。",
                        "No layers yet. Choose “Add as layer” in a file's ⋯ menu.",
                    ))
                    .px(px(14.0))
                    .text_size(px(12.0))
                    .text_color(c(TEXT_3)),
                ),
            )
            .children(self.can_go_on(cx));
        };
        // Threshold: a strip (board DotSliders 02 A). The red dot is the
        // threshold, lit to its right: what stays. A press or a drag sets
        // it, a double click goes back to the automatic one; [ ] still step.
        // With a layer hanging under it, the threshold, its scale and SIGN
        // are the hanging layer's (board ThreshOn R1, R2).
        let l = l.cutter();
        let peak = l.range.0.abs().max(l.range.1.abs()).max(l.style.threshold).max(1e-6);
        let at_dot = move |k: usize| peak * (k as f32 + 0.5) / THRESHOLD_DOTS as f32;
        // BY P / Q (board ThreshMore 02): the strip runs in p, 10^-1 to
        // 10^-6, and the number is a p or a q.
        use vb_app::overlays::{By, Typed, show_p};
        use super::thresh_more::{NumField, P_DOTS, dot_of_p, p_of_dot};
        let by = if l.has_p() { l.by } else { By::Stat };
        let shown_p = match by {
            By::P => l.p(),
            By::Q => l.q(),
            By::Stat => None,
        };
        let knob = match shown_p {
            Some(p) => dot_of_p(p),
            None => ((l.style.threshold / peak) * THRESHOLD_DOTS as f32 - 0.5)
                .round()
                .clamp(0.0, (THRESHOLD_DOTS - 1) as f32) as usize,
        };
        let unit = match (by, l.stat) {
            (By::P, _) => Some("p"),
            (By::Q, _) => Some("q"),
            (_, Stat::Z) => Some("z"),
            (_, Stat::T) => Some("t"),
            (_, Stat::F) => Some("f"),
            (_, Stat::R) => Some("r"),
            _ => None,
        };
        // A p taken as z writes ≈ before it (T1 A).
        let near = if l.p_estimated() { "≈" } else { "" };
        let now = match shown_p {
            Some(p) => format!("{near}{}", show_p(p)),
            None => format!("{:.2}", l.style.threshold),
        };
        let dots = if by == By::Stat { THRESHOLD_DOTS } else { P_DOTS };
        let strip = self.scrub(
            view3d_ui::Strip {
                id: "thr".into(),
                n: dots,
                at: Some(knob),
                mark: None,
                follows: false,
                red: true,
                after: true,
                dot: 3.5,
                w: view3d_ui::STRIP_W,
                figure_w: view3d_ui::FIGURE_W,
                edit: Some(NumField::Threshold),
            },
            now,
            move |k| match by {
                By::Stat => format!("{:.2}", at_dot(k)),
                _ => format!("{near}{}", show_p(p_of_dot(k))),
            },
            unit,
            move |v, k, twice| {
                let i = v.current_overlay;
                if let Some(l) = v.overlays.get_mut(i) {
                    let l = l.cutter_mut();
                    if twice {
                        let t = l.automatic_threshold();
                        l.set_threshold(t);
                        return;
                    }
                    match by {
                        By::Stat => l.set_threshold(at_dot(k)),
                        By::P => {
                            l.type_threshold(Typed::P(p_of_dot(k)));
                        }
                        By::Q => {
                            l.type_threshold(Typed::Q(p_of_dot(k)));
                        }
                    }
                }
            },
            cx,
        );
        let label = |t: &'static str| {
            ui::mono(t, 10.0)
                .w(px(64.0))
                .flex_none()
                .text_color(c(TEXT_4))
        };
        let threshold = div()
            .px(px(14.0))
            .h(px(24.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(self.thresh_word(cx))
            .child(strip);
        let cut_sign = l.style.sign;
        let seg_row = |name: &'static str, seg: Div| {
            div()
                .px(px(14.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(name))
                .child(seg.flex_1())
        };
        let signs = [
            (Sign::Both, "±"),
            (Sign::Positive, "+"),
            (Sign::Negative, "−"),
        ];
        let mut sign = ui::segmented();
        for (k, (s, t)) in signs.into_iter().enumerate() {
            sign = sign.child(
                ui::segment(SharedString::from(format!("sign-{k}")), t, cut_sign == s).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let i = this.viewer.current_overlay;
                        if let Some(l) = this.viewer.overlays.get_mut(i) {
                            l.cutter_mut().style.sign =
                                [Sign::Both, Sign::Positive, Sign::Negative][k];
                        }
                        this.changed(cx);
                    }),
                ),
            );
        }
        body = body
            .child(div().mx(px(14.0)).h(px(1.0)).bg(line(0.08)))
            .children(self.frame_pairs(cx))
            .child(threshold)
            .children(self.num_hint(&[NumField::Threshold]))
            .children(self.thresh_more(cx))
            .child(seg_row("sign", sign))
            .child(self.map_row(cx))
            .children(self.map_more(cx))
            .children(self.corr_settings(cx))
            .children(self.can_go_on(cx));
        ui::card()
            .child(ui::section_head("layers", None))
            .child(body)
    }

    /// "Can go on" at the foot of LAYERS (board FilesOnly 05): what the
    /// base has beside it — its segmentations, the runs' coverage,
    /// InstaCorr — the rows that hung under the open file in FILES. The
    /// head folds them; none found, no section.
    pub(crate) fn can_go_on(&self, cx: &mut Context<Self>) -> Option<Div> {
        let e = self
            .nav
            .ws
            .as_ref()
            .and_then(|ws| ws.images.iter().find(|e| Some(&e.path) == self.image_path.as_ref()))?
            .clone();
        let n = 1 + usize::from(self.coverage_offered() || self.coverage_laid());
        let folded = self.nav.stack_folded;
        let head = ui::hit("stack-head")
            .mx(px(10.0))
            .px(px(4.0))
            .mt(px(8.0))
            .h(px(24.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .cursor_pointer()
            .text_color(c(TEXT_4))
            .hover(|s| s.text_color(c(TEXT)))
            .child(ui::mono(format!("{} · {n}", self.tr("可叠上", "can go on")), 10.0))
            .when(self.unsaved(), |d| d.child(div().size(px(4.0)).rounded(px(2.0)).bg(c(LIVE))))
            .child(ui::mono(if folded { "▸" } else { "▾" }, 9.0))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.nav.stack_folded = !this.nav.stack_folded;
                cx.notify();
            }));
        Some(
            div()
                .flex()
                .flex_col()
                .child(div().mx(px(14.0)).mt(px(6.0)).h(px(1.0)).bg(line(0.08)))
                .child(head)
                .when(!folded, |d| d.child(div().px(px(8.0)).child(self.seg_choices(&e, cx)))),
        )
    }

    /// 02 CLUSTER: clusters of the current layer at its threshold; a row
    /// moves the crosshair to the peak.
    pub(crate) fn cluster_page(&self, cx: &mut Context<Self>) -> Div {
        let Some(l) = self.current_layer() else {
            return ui::card().child(ui::section_head("cluster", None));
        };
        // Cut by a hanging layer: its clusters at its threshold (R5).
        let clusters = l.cutter().clusters();
        fn grid<E: Styled>(d: E) -> E {
            d.grid()
                .grid_cols(12)
                .gap(px(8.0))
                .items_center()
                .font_family(ui::MONO)
        }
        let cell = |t: String, span: u16| div().col_span(span).min_w_0().overflow_hidden().child(t);
        // On a surface (SurfStats 05 A): hemisphere, area, peak, α.
        let surf = l.cutter().on_mesh.is_some();
        let head = if surf {
            grid(div().px(px(6.0)).pb(px(4.0)))
                .text_size(px(9.0))
                .text_color(c(TEXT_4))
                .child(cell("#".into(), 1))
                .child(cell("HEMI".into(), 2))
                .child(cell("AREA mm²".into(), 3))
                .child(cell("PEAK".into(), 3))
                .child(cell("α".into(), 3))
        } else {
            grid(div().px(px(6.0)).pb(px(4.0)))
                .text_size(px(9.0))
                .text_color(c(TEXT_4))
                .child(cell("#".into(), 1))
                .child(cell("VOX".into(), 3))
                .child(cell("PEAK".into(), 3))
                .child(cell("XYZ".into(), 5))
        };
        let mut list = div().px(px(8.0)).flex().flex_col().gap(px(2.0)).child(head);
        let cursor = self.viewer.cursor;
        // Held in another space (issue #42): its peaks are in its own
        // space, not places on this image; the rows do not move the
        // crosshair.
        let held = l.held;
        for (k, cl) in clusters.iter().take(12).enumerate() {
            let at = cl.at;
            let here = !held && (0..3).all(|a| (cursor[a] - at[a]).abs() < 0.5);
            list = list.child(
                grid(ui::hit(SharedId(format!("cluster-{k}"))))
                    .h(px(28.0))
                    .px(px(6.0))
                    .rounded(px(5.0))
                    .text_size(px(11.0))
                    .when(!held, |d| d.cursor_pointer())
                    .when(here, |d| d.bg(c(TEXT)).text_color(c(INK)))
                    .when(!here && !held, |d| d.text_color(c(TEXT)).hover(|s| s.bg(line(0.06))))
                    .when(held, |d| d.text_color(c(TEXT_3)))
                    .child(cell(format!("{}", k + 1), 1))
                    .when(surf, |d| {
                        let alpha = cl.alpha.map_or_else(|| "—".to_string(), |a| format!("{a:.3}"));
                        d.child(cell(cl.hemi.clone().unwrap_or_default(), 2))
                            .child(cell(format!("{:.0}", cl.area.unwrap_or(0.0)), 3))
                            .child(cell(format!("{:+.2}", cl.peak), 3))
                            .child(cell(alpha, 3))
                    })
                    .when(!surf, |d| {
                        d.child(cell(format!("{}", cl.voxels), 3))
                            .child(cell(format!("{:+.1}", cl.peak), 3))
                            .child(cell(format!("{:.0} {:.0} {:.0}", at[0], at[1], at[2]), 5))
                    })
                    .when(!held, |d| {
                        let vertex = cl.vertex;
                        d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.viewer.cursor = at;
                            this.viewer.pan = at;
                            // A surface cluster: 3D turns to its peak (W4).
                            if let Some((m, v)) = vertex {
                                this.viewer.face_vertex(m, v);
                            }
                            this.changed(cx);
                        }))
                    }),
            );
        }
        let note: String = if held && !clusters.is_empty() {
            self.tr(
                "这张图在另一个空间，坐标是它自己空间里的；没有配准，不能跳到这张影像上。",
                "This map is in another space: the coordinates are in its own space. With no registration, rows do not move this image's crosshair.",
            )
            .into()
        } else if clusters.is_empty() {
            self.tr("阈上没有体素。", "Nothing above the threshold.").into()
        } else if surf {
            self.tr(
                "在网格上沿边相连，正负分开，面积量在中厚面上。点一行跳到峰值顶点。",
                "Joined along the mesh's edges, positive and negative apart, area on the mid-thickness. Click a row to go to its peak vertex.",
            )
            .into()
        } else {
            // What a table elsewhere needs to match this one: the
            // neighbours that join (the line above, a click away: board
            // ClusterJoin 02 A) and what a voxel is.
            let s = l.volume.spacing();
            let cc = s[0] * s[1] * s[2];
            let cc = if (cc - cc.round()).abs() < 0.05 { format!("{cc:.0}") } else { format!("{cc:.2}") };
            let more = clusters.len().saturating_sub(12);
            let mut t = self
                .tr(
                    "一个体素 {cc} mm³。随阈值重算，点一行跳到峰值。",
                    "A voxel is {cc} mm³. Follows the threshold. Click a row to go to its peak.",
                )
                .replace("{cc}", &cc);
            if more > 0 {
                t.push_str(
                    &self
                        .tr(
                            "另有 {more} 个更小的团没列出，clusters 命令可列全部。",
                            " {more} smaller ones are not listed; the clusters command lists all.",
                        )
                        .replace("{more}", &more.to_string()),
                );
            }
            t
        };
        // MIN by α: what each hemisphere's table asks for (05 A).
        let rule = l.cutter().min_alpha.zip(l.cutter().on_mesh.as_ref()).map(|(a, m)| {
            let d = l.cutter();
            let s = d.style.sign;
            let both = s.allows(1.0) && s.allows(-1.0);
            let each: Vec<String> = m
                .need(d.style.threshold, both, a)
                .into_iter()
                .map(|(h, n)| match n {
                    Some(n) => format!("{h} ≥ {n:.0} mm²"),
                    None => format!("{h} {}", self.tr("无表，按体素", "no table, by voxels")),
                })
                .collect();
            format!("MIN α {a} → {}", each.join(" · "))
        });
        // EXPORT beside the map, under a free name (as the depth
        // profile): the table for a paper, its threshold and rule in a
        // JSON next to it.
        let export = (!clusters.is_empty()).then(|| {
            div()
                .id("cluster-export")
                .cursor_pointer()
                .text_color(c(TEXT_3))
                .hover(|s| s.text_color(c(TEXT)))
                .child(ui::mono(self.tr("导出", "export"), 10.0))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    let Some(path) = this.cluster_export_path() else { return };
                    let words = ["clusters".to_string(), "export".into(), path.display().to_string()];
                    let Ok(a) = vb_app::ctl::Action::parse(&words) else { return };
                    match this.perform(a, cx) {
                        Ok(_) => {
                            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                            let prefix = this.tr("已导出团表", "Cluster table exported");
                            this.show_toast(format!("{prefix} · {name}"), true, cx);
                        }
                        Err(e) => {
                            let zh = this.lang_zh();
                            this.show_toast(e.text(zh), false, cx);
                        }
                    }
                }))
                .into_any_element()
        });
        // How the clusters join, the count a click away (board
        // ClusterJoin 02 A): part of the note, underlined like WhiteBg's ≥.
        let join = (!held && !surf && !clusters.is_empty()).then(|| {
            let n = l.cutter().join;
            let next = l.cutter().next_join();
            let layer = self.viewer.current_overlay + 1;
            let tip = self.tr(
                "共面 6 · 共边 18 · 共角 26（FSL 26，SPM 18）· 点一下换",
                "Faces 6 · edges 18 · corners 26 (FSL 26, SPM 18) · click to change",
            );
            let word = ui::hit("cluster-join")
                .flex_none()
                .ml(px(4.0))
                .when(self.lang_zh(), |d| d.mr(px(4.0)))
                .cursor_pointer()
                .border_b_1()
                .border_color(line(0.5))
                .text_color(c(TEXT))
                .hover(|s| s.border_color(c(TEXT)))
                .child(format!("{n} {}", self.tr("邻接", "neighbours")))
                .tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.into(), "".into())).into())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let words = ["layer".to_string(), "set".into(), layer.to_string(), "join".into(), next.to_string()];
                    if let Ok(a) = vb_app::ctl::Action::parse(&words) {
                        this.perform_ui(a, cx);
                    }
                }));
            div()
                .px(px(14.0))
                .flex()
                .flex_wrap()
                .text_size(px(11.0))
                .text_color(c(TEXT_4))
                .child(self.tr("按", "Joined by"))
                .child(word)
                .child(self.tr("相连，正负分开。", ", positive and negative apart."))
                .into_any_element()
        });
        self.cluster_card(list, rule, join, note, export)
    }

    /// Where EXPORT writes: beside the map, `<map>_clusters.tsv`, a free name.
    fn cluster_export_path(&self) -> Option<std::path::PathBuf> {
        let l = self.viewer.overlays.get(self.viewer.current_overlay)?;
        let p = l.path.as_ref()?;
        let dir = p.parent()?.to_path_buf();
        let name = p.file_name()?.to_string_lossy().to_string();
        let stem = vb_core::nifti::file_stem(&name).unwrap_or(&name).to_string();
        let mut path = dir.join(format!("{stem}_clusters.tsv"));
        let mut k = 2;
        while path.exists() || path.with_extension("json").exists() {
            path = dir.join(format!("{stem}_clusters-{k}.tsv"));
            k += 1;
        }
        Some(path)
    }

    fn cluster_card(
        &self,
        list: Div,
        rule: Option<String>,
        join: Option<AnyElement>,
        note: String,
        export: Option<AnyElement>,
    ) -> Div {
        ui::card().child(ui::section_head("cluster", export)).child(
            div()
                .pb(px(12.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(list)
                .children(rule.map(|r| {
                    ui::mono(r, 10.0).px(px(14.0)).text_color(c(TEXT_2))
                }))
                .children(join)
                .child(
                    ui::prose(note)
                        .px(px(14.0))
                        .text_size(px(11.0))
                        .text_color(c(TEXT_4)),
                ),
        )
    }
}

fn lower_name(path: &std::path::Path) -> String {
    path.to_string_lossy().to_ascii_lowercase()
}

impl VoxelBase {
    /// A layer row's last word for its space (board SpaceCheck 03 A):
    /// only when it is not the base's, or says none; nothing when all is
    /// well.
    fn space_tag(&self, path: Option<&std::path::Path>) -> Option<&'static str> {
        use vb_app::space::{Agree, Space};
        let (agree, layer, _) = self.space_against(path)?;
        match agree {
            Agree::Differ if path.is_some_and(|p| self.space_shown_anyway(p)) => {
                Some(self.tr("仍然叠上", "shown anyway"))
            }
            Agree::Differ => Some(self.tr("不同空间", "other space")),
            Agree::Unknown if *layer == Space::Unknown => Some(self.tr("空间?", "space?")),
            _ => None,
        }
    }

    /// Under a layer whose space is not the base's: both spaces, and
    /// "show anyway" (or "hold back" once shown) for this pair (board
    /// SpaceCheck 02 A).
    fn space_note(
        &self,
        id: String,
        path: Option<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let path = path?;
        let (agree, layer, base) = self.space_against(Some(&path))?;
        if agree != vb_app::space::Agree::Differ {
            return None;
        }
        let anyway = self.space_shown_anyway(&path);
        let words = format!("{} ≠ {}", layer.words(), base.words());
        let act = if anyway {
            self.tr("不叠", "hold back")
        } else {
            self.tr("仍然叠上", "show anyway")
        };
        Some(
            div()
                .flex()
                .items_baseline()
                .gap(px(8.0))
                .pl(px(36.0))
                .pr(px(6.0))
                .pb(px(4.0))
                .child(
                    ui::mono(words, 9.0)
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(c(TEXT_3)),
                )
                .child(
                    ui::hit(SharedId(id))
                        .flex_none()
                        .cursor_pointer()
                        .text_color(c(TEXT_2))
                        .hover(|h| h.text_color(c(TEXT)))
                        .child(ui::mono(act, 9.0))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.toggle_space_anyway(path.clone(), cx);
                        })),
                ),
        )
    }
}

impl VoxelBase {
    /// A surface's flat maps, hung under it (board SurfLayers 01 A); with
    /// two or more in its hemisphere, a dot chooses the one FLAT draws
    /// (03 A).
    fn flat_map_rows(&self, k: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use super::thresh_ui::{HUNG_H, INDENT};
        let v = &self.viewer;
        let Some(m) = v.meshes.get(k) else {
            return Vec::new();
        };
        let hemi = vb_app::source3d::fs_kind(&m.file_name()).map(|x| x.0);
        let two = hemi.is_some_and(|h| v.hemi_flats(h).len() > 1);
        m.flats
            .iter()
            .enumerate()
            .map(|(j, f)| {
                let name = f.name.clone();
                let shown = if name == vb_app::morph::PROJECTED {
                    self.tr("sphere 投影", "sphere projected").to_string()
                } else {
                    name.clone()
                };
                let (n1, n2) = (name.clone(), name.clone());
                let chosen = f.chosen;
                let tip = match &f.path {
                    Some(p) => p.display().to_string(),
                    None => self
                        .tr("从 sphere 投影：内侧被拉开，面积不变", "Projected from the sphere: the medial side is stretched, areas are kept")
                        .to_string(),
                };
                ui::hit(SharedId(format!("mesh-{k}-flat-{j}")))
                    .ml(px(INDENT))
                    .h(px(HUNG_H))
                    .pl(px(4.0))
                    .pr(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(4.0))
                    .text_color(c(if chosen || !two { TEXT_2 } else { TEXT_4 }))
                    .hover(|s| s.bg(line(0.06)))
                    .when(two, |d| {
                        d.child(
                            div()
                                .size(px(7.0))
                                .rounded(px(3.5))
                                .border_1()
                                .border_color(c(TEXT))
                                .when(chosen, |d| d.bg(c(TEXT))),
                        )
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Ok(a) = vb_app::ctl::Action::parse(&["layer", "flat", &n1]) {
                                this.perform_ui(a, cx);
                            }
                        }))
                    })
                    .child(div().flex_1().min_w_0().text_size(px(11.0)).truncate().child(shown))
                    .child(ui::mono(self.tr("展平", "flat"), 9.0).text_color(c(TEXT_4)))
                    .tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.clone().into(), "".into())).into())
                    .child(remove_button(format!("mesh-{k}-flat-remove-{j}"), false).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            if let Ok(a) = vb_app::ctl::Action::parse(&["layer", "flat", "remove", &n2]) {
                                this.perform_ui(a, cx);
                            }
                        },
                    )))
                    .into_any_element()
            })
            .collect()
    }

    /// The shapes and flat maps beside the laid surfaces, not laid on:
    /// listed by their headers, a click lays one on; ALL SHAPES lays on
    /// the shapes (board SurfLayers 05).
    fn shapes_beside_rows(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = self.viewer.surface_candidates();
        if list.is_empty() {
            return None;
        }
        let shapes = list.iter().any(|p| !vb_app::meshes::is_patch(&vb_app::source3d::file_name(p)));
        let mut col = div().pt(px(4.0)).flex().flex_col().gap(px(2.0)).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .pl(px(4.0))
                .child(div().flex_1().child(ui::mono(self.tr("旁边", "beside"), 9.0).text_color(c(TEXT_4))))
                .when(shapes, |d| {
                    d.child(
                        ui::probe_button(div(), "layers-shapes-all")
                            .id("layers-shapes-all")
                            .px(px(5.0))
                            .rounded(px(3.0))
                            .cursor_pointer()
                            .text_color(c(TEXT_4))
                            .hover(|s| s.text_color(c(TEXT)).bg(line(0.08)))
                            .child(ui::mono(self.tr("全部形态", "all shapes"), 9.0))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Ok(a) = vb_app::ctl::Action::parse(&["layer", "shape", "all"]) {
                                    this.perform_ui(a, cx);
                                }
                            })),
                    )
                }),
        );
        for (i, p) in list.iter().enumerate() {
            let file = vb_app::source3d::file_name(p);
            let f2 = file.clone();
            col = col.child(
                ui::hit(SharedId(format!("layers-beside-{i}")))
                    .h(px(22.0))
                    .pl(px(4.0))
                    .pr(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .text_color(c(TEXT_4))
                    .hover(|s| s.bg(line(0.06)).text_color(c(TEXT_2)))
                    .child(div().text_size(px(11.0)).flex_1().min_w_0().truncate().child(file))
                    .child(ui::mono("+", 10.0))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Ok(a) = vb_app::ctl::Action::parse(&["layer", "lay", &f2]) {
                            this.perform_ui(a, cx);
                        }
                    })),
            );
        }
        Some(col.into_any_element())
    }
}

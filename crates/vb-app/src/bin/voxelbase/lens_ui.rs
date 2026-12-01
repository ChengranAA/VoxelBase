//! Lenses in the shell (design board "Flows"): presets for what someone
//! came to do, offered only when the files allow them, remembered per
//! folder.

use super::*;
use vb_app::files::Class;
use vb_app::lens::{Lens, Offer, is_statistic};

impl VoxelBase {
    /// Images of the open image's subject (the whole folder outside BIDS).
    fn subject_images(&self) -> Vec<usize> {
        let Some(ws) = &self.nav.ws else {
            return Vec::new();
        };
        let subject = self
            .current_entry()
            .map(|i| ws.images[i].subject.clone())
            .unwrap_or_default();
        (0..ws.images.len())
            .filter(|&i| subject.is_empty() || ws.images[i].subject == subject)
            .collect()
    }

    fn statistic_image(&self) -> Option<usize> {
        let ws = self.nav.ws.as_ref()?;
        self.subject_images().into_iter().find(|&i| {
            let e = &ws.images[i];
            e.class == Class::Volume && is_statistic(&e.path.to_string_lossy())
        })
    }

    fn run_image(&self) -> Option<usize> {
        let ws = self.nav.ws.as_ref()?;
        self.subject_images()
            .into_iter()
            .find(|&i| ws.images[i].class == Class::Series4d)
    }

    /// What the files around the open image allow.
    pub(crate) fn lens_offer(&self) -> Offer {
        let segmentation = self.labels_path.is_some()
            || self
                .current_entry()
                .zip(self.nav.ws.as_ref())
                .is_some_and(|(i, ws)| !ws.images[i].segmentations.is_empty());
        Offer {
            segmentation,
            statistic: self.statistic_image().is_some()
                || self.viewer.overlays.iter().any(|l| is_statistic(&l.name)),
            run: self.fourd.is_some() || self.run_image().is_some(),
            anatomy: self.fourd.is_none(),
        }
    }

    /// The lenses offered now, in order.
    pub(crate) fn lenses(&self) -> Vec<Lens> {
        let o = self.lens_offer();
        Lens::ALL.into_iter().filter(|l| l.offered(&o)).collect()
    }

    /// Put on a lens: what is shown, the tool and the layout. Everything
    /// stays adjustable afterwards; leaving a lens loses nothing.
    pub(crate) fn set_lens(&mut self, lens: Lens, cx: &mut Context<Self>) {
        if !lens.offered(&self.lens_offer()) {
            self.show_toast(lens.needs().into(), false, cx);
            return;
        }
        match lens {
            Lens::Look => {
                self.viewer.show_labels = false;
                self.viewer.label_outline = false;
                self.viewer.edit.tool = vb_app::Tool::Navigate;
            }
            Lens::Align => {
                self.load_default_labels();
                self.viewer.show_labels = true;
                self.viewer.label_outline = true;
                self.viewer.edit.tool = vb_app::Tool::Navigate;
                self.set_arrangement(vb_app::Arrangement::Quad, cx);
            }
            Lens::Coverage => {
                self.viewer.show_labels = false;
                self.viewer.label_outline = false;
                self.viewer.edit.tool = vb_app::Tool::Navigate;
                self.show_coverage(cx);
                self.set_arrangement(vb_app::Arrangement::Main, cx);
            }
            Lens::Stats => {
                self.viewer.show_labels = false;
                self.viewer.label_outline = false;
                self.viewer.edit.tool = vb_app::Tool::Navigate;
                let shown = self.viewer.overlays.iter().any(|l| is_statistic(&l.name));
                if !shown && let Some(i) = self.statistic_image() {
                    self.add_layer(i, cx);
                }
            }
            Lens::Time => {
                if self.fourd.is_some() {
                    self.set_drawer(Some(super::drawer::Page::Trace), cx);
                } else if let Some(path) = self
                    .run_image()
                    .and_then(|i| self.nav.ws.as_ref().map(|ws| ws.images[i].path.clone()))
                {
                    // The run opens; the lens follows once it is in.
                    self.pending_lens = Some(Lens::Time);
                    self.request_open(path, nav::SegChoice::Default, cx);
                    return;
                }
            }
            Lens::Edit => {
                self.load_default_labels();
                self.viewer.show_labels = true;
                self.viewer.label_outline = false;
                self.viewer.edit.tool = vb_app::Tool::Paint(vb_app::BrushKind::Sphere);
            }
        }
        self.lens = lens;
        self.remember_lens();
        self.dirty = true;
        cx.notify();
    }

    /// Every run of the subject laid on the anatomy: a layer counting the
    /// runs that reach each voxel (its faint edge is each field of view),
    /// and a line saying how much of the head none of them reaches.
    fn show_coverage(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = &self.nav.ws else {
            return;
        };
        // Runs of the same session only: another session put the head
        // somewhere else in the scanner.
        let session = self
            .current_entry()
            .map(|i| ws.images[i].session.clone())
            .unwrap_or_default();
        let runs: Vec<vb_app::coverage::Fov> = self
            .subject_images()
            .into_iter()
            .filter(|&i| ws.images[i].class == Class::Series4d)
            .filter(|&i| session.is_empty() || ws.images[i].session == session)
            .filter_map(|i| vb_core::nifti::read_header(&ws.images[i].path).ok())
            .map(|h| vb_app::coverage::Fov {
                dims: h.dims,
                affine: h.affine,
            })
            .collect();
        if runs.is_empty() {
            let t = self.tr(
                "没有读得到视野的功能像",
                "No functional run with a readable field of view",
            );
            self.show_toast(t.into(), false, cx);
            return;
        }
        let image = self.viewer.image.clone();
        let count = vb_app::coverage::count(image.dims(), image.affine(), &runs);
        // The head: brighter than a tenth of the display window's top.
        let floor = self.viewer.window.1 * 0.1;
        let [nx, ny, _] = image.dims().0;
        // The crosshair goes to the middle of what the runs reach, so the
        // slices show it at once.
        let centre = {
            let (mut n, mut acc) = (0.0f64, [0.0f64; 3]);
            for (i, &v) in count.data.iter().enumerate() {
                if v > 0.0 {
                    let (x, y, z) = (i as u32 % nx, (i as u32 / nx) % ny, i as u32 / (nx * ny));
                    let p = count.affine.apply([x as f64, y as f64, z as f64]);
                    (0..3).for_each(|k| acc[k] += p[k]);
                    n += 1.0;
                }
            }
            (n > 0.0).then(|| acc.map(|a| a / n))
        };
        let missed = vb_app::coverage::missed(&count, |i| {
            let (x, y, z) = (i as u32 % nx, (i as u32 / nx) % ny, i as u32 / (nx * ny));
            image.value([x, y, z]) > floor
        });
        let n = runs.len();
        let name = format!("coverage · {n} run{}", if n == 1 { "" } else { "s" }); // i18n: data
        let mut layer = vb_app::overlays::Layer::new(name, None, count);
        layer.stat = vb_app::overlays::Stat::Count;
        layer.style.threshold = 0.5;
        layer.style.max = n as f32;
        layer.style.map = vb_render::OverlayMap::Viridis;
        layer.style.edge = vb_render::Edge::Fade;
        if let Some(at) = centre {
            self.viewer.cursor = at;
            self.viewer.pan = at;
        }
        self.viewer
            .overlays
            .retain(|l| !l.name.starts_with("coverage · "));
        self.viewer.overlays.push(layer);
        self.viewer.current_overlay = self.viewer.overlays.len() - 1;
        let pct = (missed * 100.0).round();
        let text = if vb_app::i18n::english() {
            format!("{n} runs · {pct}% of the head not covered")
        } else {
            format!("{n} 个功能像 · 头部 {pct}% 没有覆盖")
        };
        self.show_toast(text, true, cx);
    }

    /// Our edits, else the first segmentation, under the image in place.
    fn load_default_labels(&mut self) {
        if self.labels_path.is_some() || self.session.is_some() {
            return;
        }
        let path = self
            .current_entry()
            .zip(self.nav.ws.as_ref())
            .and_then(|(i, ws)| ws.images[i].default_segmentation())
            .map(|s| s.path.clone());
        if let Some(p) = path {
            self.use_labels(nav::SegChoice::File(p));
        }
    }

    fn remember_lens(&mut self) {
        let Some(root) = self.nav.ws.as_ref().map(|ws| ws.root.clone()) else {
            return;
        };
        let file = vb_app::lens::Memory::default_path();
        if let Err(e) = self.lens_memory.set(&file, &root, self.lens) {
            log::warn!("lenses: {e}");
        }
    }

    /// After an image is in: a lens asked for before it opened, else the
    /// folder's last one (never one that would open another file).
    pub(crate) fn restore_lens(&mut self, cx: &mut Context<Self>) {
        self.lens = Lens::Look;
        // Asked for by name (the start screen): put it on, even if that
        // opens the run.
        if let Some(lens) = self.pending_lens.take() {
            if lens != Lens::Look && lens.offered(&self.lens_offer()) {
                self.set_lens(lens, cx);
            }
            return;
        }
        let want = self
            .nav
            .ws
            .as_ref()
            .map(|ws| ws.root.clone())
            .map(|root| self.lens_memory.get(&root));
        let Some(lens) = want.filter(|&l| l != Lens::Look) else {
            return;
        };
        let fits = lens.offered(&self.lens_offer()) && (lens != Lens::Time || self.fourd.is_some());
        if fits {
            self.set_lens(lens, cx);
        }
    }

    /// Picking up a painting tool is entering EDIT ("拿起笔刷就进来").
    pub(crate) fn follow_tool_into_edit(&mut self) {
        if self.viewer.edit.tool != vb_app::Tool::Navigate && self.lens != Lens::Edit {
            self.lens = Lens::Edit;
            self.viewer.show_labels = true;
            self.viewer.label_outline = false;
            self.remember_lens();
        }
    }

    /// The lenses in the title strip: the current one bright, the others
    /// a click away. Only when the files offer more than LOOK and EDIT.
    pub(crate) fn lens_strip(&self, cx: &mut Context<Self>) -> Option<Div> {
        let lenses = self.lenses();
        if lenses.len() <= 2 {
            return None;
        }
        let mut row = div().flex().items_center().gap(px(2.0));
        for lens in lenses {
            let on = lens == self.lens;
            row = row.child(
                ui::hit(SharedId(format!("lens-{}", lens.code())))
                    .h(px(24.0))
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .child(ui::mono(lens.name(), 9.0).text_color(c(if on { TEXT } else { TEXT_4 })))
                    .hover(|s| s.bg(line(0.06)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_lens(lens, cx);
                    })),
            );
        }
        Some(row)
    }
}

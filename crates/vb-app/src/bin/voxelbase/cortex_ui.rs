//! CORTEX: which labels are layered (board SegLayer 03 A, 03′ A2). FROM
//! names the segmentation; LABEL the labels layered, opening a list of
//! the segmentation's labels in the card on a curve with a little give;
//! a line under it says what the inside and the outside are.

use super::*;
use vb_app::cortex::{self, CortexMemory};

/// A list row's height, and how many rows show before it scrolls.
const LIST_ROW: f32 = 24.0;
const LIST_ROWS: usize = 6;
/// The list's foot: ⌘ for several, ◎ to pick on a slice.
const LIST_FOOT: f32 = 24.0;

fn rgb3(c3: [u8; 3]) -> u32 {
    ((c3[0] as u32) << 16) | ((c3[1] as u32) << 8) | c3[2] as u32
}

/// 214k, 4.1k, 61k, 812.
fn voxels(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..10_000 => format!("{:.1}k", n as f64 / 1e3),
        10_000..1_000_000 => format!("{}k", n / 1_000),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

impl VoxelBase {
    /// The segmentation's non-zero labels and their voxel counts, most
    /// first (kept by [`VoxelBase::update_cortex_counts`]).
    pub(crate) fn cortex_present(&self) -> Arc<Vec<(u16, u64)>> {
        let key = self.cortex_counts_key();
        if let Some((k, c)) = self.cortex_present.borrow().as_ref()
            && *k == key
        {
            return c.sorted.clone();
        }
        let c = cortex::Counts::full(&self.viewer.labels());
        let v = c.sorted.clone();
        *self.cortex_present.borrow_mut() = Some((key, c));
        v
    }

    /// What, changed, means another segmentation: count it all again.
    fn cortex_counts_key(&self) -> (Option<PathBuf>, u64, usize) {
        (
            self.labels_path.clone(),
            self.viewer.display_generation,
            Arc::as_ptr(&self.viewer.image) as *const () as usize,
        )
    }

    /// Every frame: the bricks edited since are counted again, only them.
    pub(crate) fn update_cortex_counts(&mut self) {
        let dirty = std::mem::take(&mut self.viewer.stats_dirty);
        if dirty.is_empty() {
            return;
        }
        let key = self.cortex_counts_key();
        if let Some((k, c)) = self.cortex_present.borrow_mut().as_mut()
            && *k == key
        {
            c.recount(&self.viewer.labels(), dirty);
        }
    }

    /// Every frame: a new segmentation layers what the folder chose for
    /// it, else what it guesses (the rim's 3, the labels named cortex).
    pub(crate) fn follow_cortex(&mut self) {
        let key = self.labels_path.clone();
        if self.cortex_for.as_ref() == Some(&key) {
            return;
        }
        self.cortex_for = Some(key);
        self.cortex_list.set(false);
        if !self.has_labels() {
            return;
        }
        let present = self.cortex_present();
        let seg = self.cortex_seg_name();
        let remembered = self
            .nav
            .ws
            .as_ref()
            .and_then(|ws| self.laid_memory.get(&ws.root).cortex)
            .filter(|m| m.seg == seg && !m.labels.is_empty())
            .map(|m| m.labels);
        let labels = remembered.unwrap_or_else(|| self.viewer.guess_cortex(&present));
        // Nothing named cortex and nothing remembered: the layering keeps
        // what it had until a label is picked.
        if !labels.is_empty() {
            self.viewer.layer_labels(&labels, &present);
        }
    }

    fn cortex_seg_name(&self) -> String {
        self.labels_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    /// What the folder remembers about the layered labels.
    pub(crate) fn cortex_memory(&self) -> Option<CortexMemory> {
        let p = self.viewer.layer_params;
        (self.has_labels() && p.gm != 0).then(|| CortexMemory {
            seg: self.cortex_seg_name(),
            labels: p.gm_labels(),
        })
    }

    /// Layer `label` alone, or (⌘) add it to the labels layered or take
    /// it away.
    pub(crate) fn pick_cortex_label(&mut self, label: u16, several: bool) {
        let present = self.cortex_present();
        let mut labels = if several {
            self.viewer.layer_params.gm_labels()
        } else {
            Vec::new()
        };
        labels.retain(|&l| l != 0);
        if let Some(k) = labels.iter().position(|&l| l == label) {
            if labels.len() > 1 {
                labels.remove(k);
            }
        } else {
            labels.push(label);
        }
        self.viewer.layer_labels(&labels, &present);
        self.dirty = true;
    }

    /// The eyedropper: a click on a slice at `label` layers it.
    pub(crate) fn cortex_drop(&mut self, label: u16, cx: &mut Context<Self>) {
        self.cortex_dropper = false;
        if label == 0 {
            let t = self.tr("这里没有标签", "No label here");
            self.show_toast(t.into(), false, cx);
            return;
        }
        self.pick_cortex_label(label, false);
        self.cortex_list.set(false);
        cx.notify();
    }

    /// A label as the list shows it: its colour, name and number.
    fn cortex_label(&self, l: u16) -> (u32, String) {
        let colour = self
            .viewer
            .label_table()
            .get(l)
            .map_or_else(|| rgb3(vb_seg::table::auto_color(l)), |i| rgb3(i.color));
        (colour, self.viewer.label_name(l))
    }

    /// FROM, LABEL, the list when open and the boundary line.
    pub(crate) fn cortex_rows(&self, cx: &mut Context<Self>) -> Div {
        let p = self.viewer.layer_params;
        let present = self.cortex_present();
        let reduced = self.motion.reduced;
        let open = self.cortex_list.value(reduced);
        let mut out = div().flex().flex_col().gap(px(2.0));
        out = out.child(
            view3d_ui::row("FROM").child(ui::long_name(
                "cortex-from",
                vb_app::names::short(&self.cortex_seg_name()),
                self.cortex_seg_name(),
                12.0,
                c(ui::FROSTED),
            )),
        );
        // LABEL: the labels layered, ▾ turning to ▴ as the list opens.
        let gm = p.gm_labels();
        let gm: Vec<u16> = gm.into_iter().filter(|&l| l != 0).collect();
        let mut chosen = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.0));
        if gm.is_empty() {
            chosen = chosen.child(
                ui::mono(self.tr("选一个标签", "choose a label"), 10.0).text_color(c(TEXT_3)),
            );
        } else {
            for &l in gm.iter().take(2) {
                chosen = chosen.child(ui::swatch(self.cortex_label(l).0, false));
            }
            let names: Vec<String> = gm.iter().map(|&l| self.cortex_label(l).1).collect();
            let shown = names.join(" + ");
            let numbers: Vec<String> = gm.iter().map(|l| l.to_string()).collect();
            chosen = chosen
                .child(ui::long_name(
                    "cortex-label-name",
                    shown.clone(),
                    shown,
                    12.0,
                    c(ui::FROSTED),
                ))
                .child(
                    ui::mono(numbers.join(" "), 10.0)
                        .flex_none()
                        .text_color(c(TEXT_3)),
                );
        }
        let turn = std::f32::consts::PI * open.clamp(0.0, 1.0);
        let label = ui::hit("cortex-label")
            .flex_1()
            .min_w_0()
            .h(px(24.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .hover(|s| s.bg(line(0.06)))
            .child(chosen)
            .child(ui::icon_rotated(
                "chev",
                9.0,
                c(TEXT_3),
                std::f32::consts::FRAC_PI_2 + turn,
            ))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                let open = !this.cortex_list.is_open();
                this.cortex_list.set(open);
                this.motion.input();
                if !open {
                    this.cortex_dropper = false;
                }
                cx.notify();
            }));
        out = out.child(view3d_ui::row("LABEL").child(label));
        if open > 0.001 {
            out = out.child(self.cortex_list(&present, &gm, open, cx));
        }
        // What is inside and outside, automatic.
        let inner: Vec<String> = std::iter::once(p.inner)
            .chain(p.inner_more)
            .filter(|&l| l != 0)
            .map(|l| format!("{} {l}", self.cortex_label(l).1))
            .collect();
        let line_text = if !p.outer_rest && p.gm != 0 {
            format!(
                "{} {} · {} {} · rim",
                self.tr("内边界", "inside"),
                p.inner,
                self.tr("外边界", "outside"),
                p.outer
            )
        } else if inner.is_empty() {
            self.tr("没有可作内边界的标签", "nothing inside it to start from")
                .to_string()
        } else {
            format!(
                "{} {} · {} {} · {}",
                self.tr("内边界", "inside"),
                inner.join(", "),
                self.tr("外边界", "outside"),
                self.tr("其余", "the rest"),
                self.tr("自动", "auto"),
            )
        };
        if !gm.is_empty() {
            out = out.child(
                div()
                    .pl(px(view3d_ui::NAME_W + 8.0 + 6.0))
                    .pb(px(4.0))
                    .child(ui::prose(line_text).text_size(px(10.0)).text_color(c(TEXT_4))),
            );
        }
        out
    }

    /// The segmentation's labels, most voxels first, in the card: its
    /// height grows on SPRING_OUT and pushes what is below down; the rows
    /// come in one after another and leave first.
    fn cortex_list(
        &self,
        present: &[(u16, u64)],
        gm: &[u16],
        open: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let reduced = self.motion.reduced;
        let shown = present.len().min(LIST_ROWS);
        let full = shown as f32 * LIST_ROW + LIST_FOOT + 6.0;
        let h = (full * open).max(0.0);
        let opening = self.cortex_list.is_open();
        let t = self.cortex_list.elapsed();
        let fade = |i: usize| -> f32 {
            if reduced {
                return if opening { 1.0 } else { 0.0 };
            }
            if opening {
                let delay = vb_app::ease::SPRING_OUT.secs() * 0.4 + vb_app::ease::STAGGER * i as f64;
                vb_app::ease::SETTLE.after(t, delay) as f32
            } else {
                // The labels go in the first half of the close.
                (open * 2.0 - 1.0).clamp(0.0, 1.0)
            }
        };
        let mut rows = div()
            .id("cortex-list-rows")
            .h(px(shown as f32 * LIST_ROW))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        for (i, &(l, n)) in present.iter().enumerate() {
            let on = gm.contains(&l);
            let (colour, name) = self.cortex_label(l);
            let a = fade(i.min(LIST_ROWS));
            rows = rows.child(
                ui::hit(SharedId(format!("cortex-list-{l}")))
                    .flex_none()
                    .relative()
                    .top(px(4.0 * (1.0 - a)))
                    .opacity(a)
                    .h(px(LIST_ROW))
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .when(on, |d| d.bg(c(TEXT)).text_color(c(INK)))
                    .when(!on, |d| d.text_color(c(TEXT_2)).hover(|s| s.bg(line(0.06))))
                    .child(ui::swatch(colour, false))
                    .child(ui::long_name(
                        format!("cortex-list-name-{l}"),
                        name.clone(),
                        name,
                        11.0,
                        c(if on { TEXT } else { ui::FROSTED }),
                    ))
                    .child(
                        ui::mono(l.to_string(), 9.0)
                            .w(px(28.0))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .opacity(0.7),
                    )
                    .child(
                        ui::mono(voxels(n), 9.0)
                            .w(px(40.0))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .opacity(0.7),
                    )
                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                        let several = ui::cmd_held(&e.modifiers());
                        this.pick_cortex_label(l, several);
                        if !several {
                            this.cortex_list.set(false);
                        }
                        this.changed(cx);
                    })),
            );
        }
        let dropping = self.cortex_dropper;
        let foot = div()
            .h(px(LIST_FOOT))
            .px(px(6.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .opacity(fade(LIST_ROWS))
            .child(ui::mono(self.tr("⌘ 点多选", "⌘ click for several"), 9.0).text_color(c(TEXT_4)))
            .child(div().flex_1())
            .child(
                ui::hit("cortex-dropper")
                    .h(px(18.0))
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .when(dropping, |d| d.bg(c(TEXT)).text_color(c(INK)))
                    .when(!dropping, |d| {
                        d.text_color(c(TEXT_2)).hover(|s| s.bg(line(0.08)))
                    })
                    .child(ui::mono(self.tr("◎ 在切片上点", "◎ pick on a slice"), 9.0))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cortex_dropper = !this.cortex_dropper;
                        cx.notify();
                    })),
            );
        div()
            .h(px(h))
            .overflow_hidden()
            .pl(px(view3d_ui::NAME_W + 8.0))
            .child(
                div()
                    .pt(px(2.0))
                    .flex()
                    .flex_col()
                    .child(rows)
                    .child(foot),
            )
    }
}

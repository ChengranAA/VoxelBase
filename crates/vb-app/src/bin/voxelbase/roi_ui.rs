//! The ROI page (board RoiTable 01 A): one row per label, its size and the
//! mean of one source (the image or a layer) in it; EXPORT writes every
//! source with SD, median and the voxels that had a value (02 A).

use super::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use vb_app::ctl::{CtlError, Reply};
use vb_app::roi_table::{self, Row};

type Rows = Arc<BTreeMap<u16, Row>>;
type Sampler<'a> = Box<dyn Fn([u32; 3], [f64; 3]) -> Option<f32> + 'a>;
/// (display generation, label edits, source, layer uid, image identity).
type Key = (u64, u64, usize, u64, usize);

#[derive(Default)]
pub(crate) struct RoiPage {
    /// 0: the image; k: layer k.
    pub of: usize,
    /// The page's filter (over 40 labels), and whether it is typed in.
    pub query: String,
    pub filtering: bool,
    cache: RefCell<Option<(Key, Rows)>>,
}

/// A mean as the page shows it: as many decimals as its size needs.
fn num(x: f64) -> String {
    let a = x.abs();
    if a >= 100.0 {
        format!("{x:.0}")
    } else if a >= 10.0 {
        format!("{x:.1}")
    } else {
        format!("{x:.3}")
    }
}

/// Over this many labels the page offers a filter (01 detail).
const FILTER_FROM: usize = 40;

/// A source on the OF line: as `compute_ui::word`, but a name too long
/// for the line breaks after its `_` `-` `.` (FilesPicks P1 A), never
/// "…" and never past the card.
fn of_word(id: String, text: &str, on: bool) -> Stateful<Div> {
    ui::hit(SharedId(id))
        .min_w_0()
        .mx(px(-4.0))
        .px(px(4.0))
        .cursor_pointer()
        .text_color(if on { c(TEXT) } else { c(TEXT_4) })
        .hover(|s| s.text_color(c(TEXT)))
        .child(
            ui::breakable(text)
                .pb(px(1.0))
                .border_b_1()
                .border_color(if on { c(TEXT) } else { gpui::transparent_black().into() })
                .font_family(ui::MONO)
                .text_size(px(10.0)),
        )
}

impl VoxelBase {
    /// Which of a 4D image the image source is: what the views show of
    /// the run (01 detail); None for a 3D image.
    pub(crate) fn roi_frame(&self) -> Option<String> {
        use super::fourd::Show;
        let f = self.fourd.as_ref()?;
        Some(match f.show {
            Show::Frame => format!("FRAME {}", f.frame + 1),
            Show::Mean => "MEAN".into(),
            Show::Tsnr => "TSNR".into(),
            Show::SampleMean => "SAMPLE MEAN".into(),
            Show::Sbref => "SBREF".into(),
        })
    }

    /// Keys while the filter is typed in: ↵ keeps it, Esc clears it.
    pub(crate) fn roi_key(&mut self, e: &KeyDownEvent) -> bool {
        if !self.roi.filtering {
            return false;
        }
        match e.keystroke.key.as_str() {
            "enter" => {
                self.roi.filtering = false;
                self.preedit.clear();
            }
            "escape" => {
                self.roi.query.clear();
                self.roi.filtering = false;
                self.preedit.clear();
            }
            "backspace" => {
                if self.preedit.is_empty() {
                    self.roi.query.pop();
                }
            }
            _ if e.keystroke.modifiers.control || e.keystroke.modifiers.platform => return false,
            _ => {}
        }
        true
    }

    /// Whether a label shows under the filter: its name, short or full,
    /// or its number.
    fn roi_matches(&self, id: u16, full: &str, short: &str) -> bool {
        let q = self.roi.query.trim().to_lowercase();
        q.is_empty()
            || full.to_lowercase().contains(&q)
            || short.to_lowercase().contains(&q)
            || id.to_string() == q
    }

    /// The sources' names: the image, then each layer.
    pub(crate) fn roi_sources(&self) -> Vec<String> {
        let image = self
            .image_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "image".into());
        // As the screen names files: no extension, no sub-/ses- (H1).
        let image = vb_app::names::short(&image);
        std::iter::once(image)
            .chain(self.viewer.overlays.iter().map(|l| l.name.clone()))
            .collect()
    }

    /// Why a source has no values here: a layer in another space, with
    /// no registration, is not read on this image's labels (03 A).
    fn roi_held(&self, of: usize) -> bool {
        of > 0 && self.viewer.overlays.get(of - 1).is_some_and(|l| l.held)
    }

    /// The table for `of` (sources by number), computed now.
    pub(crate) fn roi_rows(&self, of: &[usize]) -> BTreeMap<u16, Row> {
        let v = &self.viewer;
        let labels = v.labels();
        let affine = v.image.affine();
        let same = v.image.dims() == vb_core::LabelSource::dims(&labels);
        let image = v.image.clone();
        let base = move |x: [u32; 3], _: [f64; 3]| same.then(|| image.value(x));
        let none = |_: [u32; 3], _: [f64; 3]| None;
        let layers: Vec<Sampler> = of
            .iter()
            .map(|&k| -> Sampler {
                if k == 0 {
                    Box::new(base.clone())
                } else if self.roi_held(k) {
                    Box::new(none)
                } else {
                    match v.overlays.get(k - 1) {
                        Some(l) => Box::new(move |_, w| l.value_at(w)),
                        None => Box::new(none),
                    }
                }
            })
            .collect();
        let refs: Vec<roi_table::Sample> = layers.iter().map(|b| b.as_ref() as roi_table::Sample).collect();
        roi_table::table(&labels, &affine, &refs)
    }

    /// The page's table, cached until the labels, the source or the
    /// image change.
    fn roi_page_rows(&self) -> Rows {
        let v = &self.viewer;
        let of = self.roi.of.min(v.overlays.len());
        let uid = of.checked_sub(1).and_then(|k| v.overlays.get(k)).map_or(0, |l| l.uid);
        let key = (
            v.display_generation,
            v.labels_generation,
            of,
            uid,
            Arc::as_ptr(&v.image) as *const () as usize,
        );
        if let Some((k, rows)) = &*self.roi.cache.borrow()
            && *k == key
        {
            return rows.clone();
        }
        let rows = Arc::new(self.roi_rows(&[of]));
        *self.roi.cache.borrow_mut() = Some((key, rows.clone()));
        rows
    }

    /// Every label: the table's and any in the image the table lacks.
    fn roi_ids(&self, rows: &BTreeMap<u16, Row>) -> Vec<u16> {
        let mut ids: Vec<u16> = self.viewer.label_table().iter().map(|(id, _)| id).filter(|&id| id != 0).collect();
        ids.extend(rows.keys().filter(|id| !ids.contains(id)).copied().collect::<Vec<_>>());
        ids.sort_unstable();
        ids
    }

    fn voxel_mm3(&self) -> f64 {
        let s = self.viewer.image.spacing();
        s[0] * s[1] * s[2]
    }

    /// `roi table [--of N]`: the page's table as text and JSON.
    pub(crate) fn ctl_roi_table(&self, of: Option<usize>) -> Result<Reply, CtlError> {
        if !self.has_labels() {
            return Err(CtlError::failed("没有分割或图谱", "No segmentation or atlas"));
        }
        let of = of.unwrap_or(self.roi.of);
        let names = self.roi_sources();
        if of >= names.len() {
            return Err(CtlError::failed(format!("没有来源 {of}（0 是影像）"), format!("No source {of} (0 is the image)")));
        }
        let rows = if of == self.roi.of { self.roi_page_rows() } else { Arc::new(self.roi_rows(&[of])) };
        let cc = self.voxel_mm3();
        let mut text = vec![format!("{:>5}  {:>9}  {:>11}  {:>10}  name", "id", "voxels", "mm3", "mean")];
        let mut list = Vec::new();
        for id in self.roi_ids(&rows) {
            let name = self.viewer.label_name(id);
            let r = rows.get(&id);
            let n = r.map_or(0, |r| r.voxels);
            let s = r.and_then(|r| r.stats[0]);
            text.push(format!(
                "{id:>5}  {n:>9}  {:>11.1}  {:>10}  {name}",
                n as f64 * cc,
                s.map_or_else(|| "—".to_string(), |s| num(s.mean))
            ));
            list.push(serde_json::json!({
                "id": id, "name": name, "voxels": n, "mm3": n as f64 * cc,
                "mean": s.map(|s| s.mean), "sd": s.map(|s| s.sd), "median": s.map(|s| s.median), "n_valid": s.map(|s| s.n),
            }));
        }
        if self.roi_held(of) {
            text.push(self.tr("这张图在另一个空间，没有配准，不在这些标签上取值。", "This map is in another space with no registration: not read on these labels.").into());
        }
        text.push(format!("source {of}: {}", names[of]));
        Ok(Reply {
            text: text.join("\n"),
            json: Some(serde_json::json!({
                "source": of, "source_name": names[of], "frame": (of == 0).then(|| self.roi_frame()).flatten(),
                "held": self.roi_held(of), "sampling": "nearest", "voxel_mm3": cc,
                "filter": self.roi.query, "rows": list,
            })),
        })
    }

    /// `roi table goto ID`: the crosshair to the label's voxel nearest
    /// its centre.
    pub(crate) fn ctl_roi_goto(&mut self, id: u16, cx: &mut Context<Self>) -> Result<Reply, CtlError> {
        let rows = self.roi_page_rows();
        let Some(r) = rows.get(&id) else {
            return Err(CtlError::failed(format!("图里没有标签 {id}"), format!("No label {id} in the image")));
        };
        let at = self.viewer.image.affine().apply(r.centre.map(|x| x as f64));
        self.viewer.cursor = at;
        self.viewer.pan = at;
        self.changed(cx);
        Ok(Reply::none())
    }

    /// `roi table export FILE`: every source, long (label × source), with
    /// a JSON beside it (04).
    pub(crate) fn ctl_roi_export(&self, path: std::path::PathBuf) -> Result<Reply, CtlError> {
        if !self.has_labels() {
            return Err(CtlError::failed("没有分割或图谱", "No segmentation or atlas"));
        }
        let names = self.roi_sources();
        let of: Vec<usize> = (0..names.len()).collect();
        let rows = self.roi_rows(&of);
        let cc = self.voxel_mm3();
        let na = |x: Option<String>| x.unwrap_or_else(|| "n/a".into());
        let mut out = vec!["label\tname\tvoxels\tmm3\tsource\tmean\tsd\tmedian\tn_valid".to_string()];
        for id in self.roi_ids(&rows) {
            let name = self.viewer.label_name(id);
            let r = rows.get(&id);
            let n = r.map_or(0, |r| r.voxels);
            for (k, src) in names.iter().enumerate() {
                let s = r.and_then(|r| r.stats[k]);
                out.push(format!(
                    "{id}\t{name}\t{n}\t{:.3}\t{src}\t{}\t{}\t{}\t{}",
                    n as f64 * cc,
                    na(s.map(|s| format!("{}", s.mean))),
                    na(s.map(|s| format!("{}", s.sd))),
                    na(s.map(|s| format!("{}", s.median))),
                    s.map_or(0, |s| s.n),
                ));
            }
        }
        let fail = |e: std::io::Error| CtlError::failed(format!("写不了：{e}"), format!("Could not write: {e}"));
        std::fs::write(&path, out.join("\n") + "\n").map_err(fail)?;
        let file = |p: Option<&std::path::PathBuf>| p.and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string());
        let mut sources = serde_json::Map::new();
        sources.insert(names[0].clone(), file(self.image_path.as_ref()).into());
        for (l, name) in self.viewer.overlays.iter().zip(&names[1..]) {
            sources.insert(name.clone(), file(l.path.as_ref()).into());
        }
        let held: Vec<&String> = (1..names.len()).filter(|&k| self.roi_held(k)).map(|k| &names[k]).collect();
        let side = serde_json::json!({
            "Labels": file(self.labels_path.as_ref()),
            "Sources": sources,
            "Sampling": "nearest",
            "SamplingRule": "each label voxel's world position, read at the source's nearest voxel",
            "NotRead": held,
            "NValid": "voxels with a finite value; fewer than voxels when the source does not cover the label",
            "VoxelVolumeMm3": cc,
            "Frame": self.roi_frame(),
        });
        let json = path.with_extension("json");
        std::fs::write(&json, serde_json::to_string_pretty(&side).unwrap_or_default() + "\n").map_err(fail)?;
        Ok(Reply {
            text: path.display().to_string(),
            json: Some(serde_json::json!({ "path": path, "sidecar": json, "labels": rows.len(), "sources": names.len() })),
        })
    }

    /// Where EXPORT writes: beside the segmentation (else the image),
    /// `<name>_roi.tsv`, a free name.
    fn roi_export_path(&self) -> Option<std::path::PathBuf> {
        let p = self.labels_path.as_ref().or(self.image_path.as_ref())?;
        let dir = p.parent()?.to_path_buf();
        let name = p.file_name()?.to_string_lossy().to_string();
        let stem = vb_core::nifti::file_stem(&name).unwrap_or(&name).to_string();
        let stem = stem.strip_suffix(".labels").unwrap_or(&stem).to_string();
        let mut path = dir.join(format!("{stem}_roi.tsv"));
        let mut k = 2;
        while path.exists() || path.with_extension("json").exists() {
            path = dir.join(format!("{stem}_roi-{k}.tsv"));
            k += 1;
        }
        Some(path)
    }

    fn roi_perform(&mut self, words: Vec<String>, cx: &mut Context<Self>) {
        if let Ok(a) = vb_app::ctl::Action::parse(&words) {
            self.perform_ui(a, cx);
        }
    }

    /// The page: OF (with layers), LABEL · mm³ · MEAN, a note.
    pub(crate) fn roi_page(&self, cx: &mut Context<Self>) -> Div {
        let names = self.roi_sources();
        let of = self.roi.of.min(names.len() - 1);
        let rows = self.roi_page_rows();
        let ids = self.roi_ids(&rows);
        let cc = self.voxel_mm3();
        let export = (!ids.is_empty()).then(|| {
            div()
                .id("roi-export")
                .cursor_pointer()
                .text_color(c(TEXT_3))
                .hover(|s| s.text_color(c(TEXT)))
                .child(ui::mono(self.tr("导出", "export"), 10.0))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    let Some(path) = this.roi_export_path() else { return };
                    let words = ["roi".to_string(), "table".into(), "export".into(), path.display().to_string()];
                    let Ok(a) = vb_app::ctl::Action::parse(&words) else { return };
                    match this.perform(a, cx) {
                        Ok(_) => {
                            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                            let prefix = this.tr("已导出 ROI 表", "ROI table exported");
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
        // OF: which source's mean, when there is a choice or the image is
        // a run (which of it: FRAME 12, MEAN…).
        let frame = self.roi_frame();
        let of_row = (names.len() > 1 || frame.is_some()).then(|| {
            let mut row = div()
                .px(px(14.0))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(12.0))
                .gap_y(px(4.0))
                .child(ui::mono("OF", 9.0).text_color(c(TEXT_4)));
            for (k, name) in names.iter().enumerate() {
                row = row.child(of_word(format!("roi-of-{k}"), name, k == of && names.len() > 1).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.roi_perform(vec!["roi".into(), "table".into(), "of".into(), k.to_string()], cx);
                    }),
                ));
                if k == 0
                    && let Some(f) = &frame
                {
                    row = row.child(ui::mono(f.clone(), 9.0).text_color(c(TEXT_4)));
                }
            }
            row
        });
        // Over 40 labels, a filter above the table (01 detail).
        let filter = (ids.len() > FILTER_FROM).then(|| {
            let typing = self.roi.filtering;
            let field = ui::probe_button(div(), "roi-filter")
                .id("roi-filter")
                .flex_1()
                .min_w_0()
                .h(px(26.0))
                .px(px(8.0))
                .flex()
                .items_center()
                .rounded(px(4.0))
                .border_1()
                .border_color(if typing { ca(TEXT, 0.55) } else { line(0.14) })
                .bg(c(SURFACE))
                .font_family(ui::MONO)
                .text_size(px(11.0))
                .cursor_text()
                .child(if self.roi.query.is_empty() && (!typing || self.preedit.is_empty()) {
                    div()
                        .flex()
                        .when(typing, |d| d.child(div().text_color(c(TEXT)).child("▏")))
                        .child(div().text_color(c(TEXT_4)).child(self.tr("名字或编号", "name or number")))
                } else {
                    div()
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_color(c(TEXT))
                        .child(if typing { self.with_caret(&self.roi.query) } else { self.roi.query.clone() })
                })
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    // ctl: ui-only (focus; the filter itself is `roi table filter`)
                    this.roi.filtering = true;
                    this.composing = None;
                    this.renaming = None;
                    this.leave_file_filter();
                    this.preedit.clear();
                    this.focus.focus(window, cx);
                    cx.notify();
                }))
                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    // ctl: ui-only (leaving the field)
                    if this.roi.filtering {
                        this.roi.filtering = false;
                        this.preedit.clear();
                        cx.notify();
                    }
                }));
            let clear = (!self.roi.query.is_empty()).then(|| {
                ui::probe_button(div(), "roi-filter-clear")
                    .id("roi-filter-clear")
                    .size(px(26.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(line(0.08)))
                    .child(ui::mono("×", 13.0).text_color(c(TEXT_3)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.roi_perform(vec!["roi".into(), "table".into(), "filter".into()], cx);
                    }))
            });
            div().px(px(14.0)).flex().items_center().gap(px(6.0)).child(field).children(clear)
        });
        fn grid<E: Styled>(d: E) -> E {
            d.grid().grid_cols(12).gap(px(8.0)).items_center().font_family(ui::MONO)
        }
        let cell = |t: String, span: u16| div().col_span(span).min_w_0().overflow_hidden().child(t);
        let head = grid(div().px(px(6.0)).pb(px(4.0)))
            .text_size(px(9.0))
            .text_color(c(TEXT_4))
            .child(cell("LABEL".into(), 6))
            .child(cell("mm³".into(), 3))
            .child(cell("MEAN".into(), 3));
        let here = self
            .viewer
            .cursor_voxel()
            .map(|x| vb_core::LabelSource::label(&self.viewer.labels(), x))
            .unwrap_or(0);
        let held = self.roi_held(of);
        let mut list = div().px(px(8.0)).flex().flex_col().gap(px(2.0)).child(head);
        let mut shown = 0;
        for &id in &ids {
            let full = self.viewer.label_name(id);
            let r = vb_app::names::region(&full);
            let short = match r.side {
                Some(s) => format!("{s} {}", r.core),
                None => r.core.clone(),
            };
            if !self.roi_matches(id, &full, &short) {
                continue;
            }
            shown += 1;
            let row = rows.get(&id);
            let n = row.map_or(0, |r| r.voxels);
            let mean = if held { None } else { row.and_then(|r| r.stats[0]) };
            let on = id == here && n > 0;
            let tip = format!("{id} · {full}");
            list = list.child(
                grid(ui::hit(SharedId(format!("roi-{id}"))))
                    // A long name breaks after its - (FilesPicks P1 A):
                    // the row grows, never "…".
                    .min_h(px(26.0))
                    .py(px(4.0))
                    .px(px(6.0))
                    .rounded(px(5.0))
                    .text_size(px(11.0))
                    .when(n == 0, |d| d.text_color(c(TEXT_4)))
                    .when(n > 0 && !on, |d| d.cursor_pointer().text_color(c(TEXT)).hover(|s| s.bg(line(0.06))))
                    .when(on, |d| d.cursor_pointer().bg(c(TEXT)).text_color(c(INK)))
                    .child(cell(short, 6))
                    .child(cell(format!("{:.0}", n as f64 * cc), 3))
                    .child(cell(mean.map_or_else(|| "—".to_string(), |s| num(s.mean)), 3))
                    .tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.clone().into(), "".into())).into())
                    .when(n > 0, |d| {
                        d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.roi_perform(vec!["roi".into(), "table".into(), "goto".into(), id.to_string()], cx);
                        }))
                    }),
            );
        }
        let mut note = if shown < ids.len() {
            self.tr("{k} / {n} 个标签，按编号。", "{k} of {n} labels, by number. ")
                .replace("{k}", &shown.to_string())
        } else {
            self.tr("{n} 个标签，按编号。", "{n} labels, by number. ").into()
        }
        .replace("{n}", &ids.len().to_string());
        if held {
            note.push_str(self.tr(
                "这张图在另一个空间，没有配准，不在这些标签上取值。",
                "This map is in another space with no registration: not read on these labels. ",
            ));
        } else if of > 0
            && let Some(l) = self.viewer.overlays.get(of - 1)
            && (l.volume.dims != self.viewer.image.dims() || l.volume.affine != self.viewer.image.affine())
        {
            note.push_str(
                &self
                    .tr(
                        "{src} 在自己的网格上，按每个体素的位置取最近的值。",
                        "{src} is on its own grid: each voxel reads its nearest value. ",
                    )
                    .replace("{src}", &names[of]),
            );
        }
        note.push_str(self.tr(
            "点一行跳到区的中心；导出写所有来源的均值、标准差、中位数。",
            "Click a row to go to its centre; EXPORT writes every source's mean, SD and median.",
        ));
        ui::card().child(ui::section_head("roi", export)).child(
            div()
                .pb(px(12.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .children(of_row)
                .children(filter)
                .child(list)
                .child(ui::prose(note).px(px(14.0)).text_size(px(11.0)).text_color(c(TEXT_4))),
        )
    }
}

//! Two PROC runs of one subject, compared (board ProcCompare, issue
//! #11): "compare…" under a subject's run picks the other run's folder;
//! the check, the stages and where each came from show under the run;
//! a statistic opens as A over the image, B beside it (PAIR, linked) and
//! B − A a layer; the difference and its JSON can be saved.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::*;
use super::compute_ui::link;
use vb_app::compare::{self, Crossing, CrossingCount, Pairing, Prov, Stage};
use vb_core::Volume;

/// A comparison of `subject`'s run (A) with another folder (B).
pub(crate) struct CompareRun {
    pub subject: String,
    pub a: PathBuf,
    pub b: PathBuf,
    pub found: Option<Arc<Found>>,
    /// The statistic shown, once opened.
    pub shown: Option<Shown>,
}

/// What reading both folders gave (01, 04, 05).
pub(crate) struct Found {
    pub a: Prov,
    pub b: Prov,
    pub stages: Vec<Stage>,
    /// The statistics file both runs have, relative to their folders.
    pub stats: Option<PathBuf>,
    pub pairing: Pairing,
    /// Per matched sub-brick at a new layer's threshold (03).
    pub rows: Vec<CrossingCount>,
    /// Why they are not compared (C2), when so.
    pub refused: Option<String>,
}

/// The sub-brick laid out: A, B − A, and the voxels each side passes.
pub(crate) struct Shown {
    pub brick: usize,
    pub a: Arc<Volume<f32>>,
    pub diff: Arc<Volume<f32>>,
    pub crossing: Crossing,
    /// The next crossing voxel a click goes to.
    pub next: usize,
}

const A_PREFIX: &str = "A · ";
const DIFF_PREFIX: &str = "B − A · ";

/// Read both folders (off the interface thread).
fn find(a: &Path, b: &Path) -> Found {
    let (pa, pb) = (Prov::read(a), Prov::read(b));
    let stages = compare::stages(a, b);
    let in_b = compare::stats_files(b);
    let stats = compare::stats_files(a).into_iter().find(|r| in_b.contains(r));
    let mut found = Found {
        a: pa,
        b: pb,
        stages,
        stats: stats.clone(),
        pairing: Pairing::default(),
        rows: Vec::new(),
        refused: None,
    };
    let Some(rel) = stats else { return found };
    let (fa, fb) = (a.join(&rel), b.join(&rel));
    let (sa, sb) = (vb_app::space::of_path(&fa), vb_app::space::of_path(&fb));
    if vb_app::space::agree(&sa, &sb) == vb_app::space::Agree::Differ {
        found.refused = Some(format!("{} ≠ {}", sa.words(), sb.words()));
        return found;
    }
    found.pairing = compare::match_bricks(&vb_app::volumes::frame_names(&fa), &vb_app::volumes::frame_names(&fb));
    for (name, i, j) in &found.pairing.matched {
        let (Ok(va), Ok(vb)) = (vb_app::volumes::read_frame(&fa, *i), vb_app::volumes::read_frame(&fb, *j)) else {
            continue;
        };
        let diff = compare::difference(&va, &vb);
        let layer = vb_app::overlays::Layer::new(name.clone(), None, va.clone());
        let threshold = layer.style.threshold;
        found.rows.push((&compare::crossings(name, &va, &diff, threshold)).into());
    }
    found
}

impl VoxelBase {
    /// "compare…" under `subject`'s run: choose the other run's folder.
    pub(crate) fn compare_pick(&mut self, subject: String, a: PathBuf, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(self.tr("选另一次运行的文件夹", "Choose the other run's folder").into()),
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(b) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |this: &mut VoxelBase, cx| this.compare_start(subject, a, b, cx));
        })
        .detach();
    }

    pub(crate) fn compare_start(&mut self, subject: String, a: PathBuf, b: PathBuf, cx: &mut Context<Self>) {
        if a == b {
            self.show_toast(self.tr("选的是同一次运行", "That is the same run").into(), false, cx);
            return;
        }
        self.compare = Some(CompareRun {
            subject,
            a: a.clone(),
            b: b.clone(),
            found: None,
            shown: None,
        });
        cx.notify();
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let (a2, b2) = (a.clone(), b.clone());
            let found = cx.background_executor().spawn(async move { find(&a2, &b2) }).await;
            let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                if let Some(c) = this.compare.as_mut().filter(|c| c.a == a && c.b == b) {
                    c.found = Some(Arc::new(found));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Lay out matched sub-brick `k`: A as a layer, B beside it (PAIR),
    /// B − A a layer (board ProcCompare 02 A).
    pub(crate) fn compare_show(&mut self, k: usize, cx: &mut Context<Self>) {
        let Some(c) = &self.compare else { return };
        let Some(found) = c.found.clone() else { return };
        let (Some(rel), Some((name, i, j))) = (&found.stats, found.pairing.matched.get(k)) else {
            return;
        };
        let (fa, fb) = (c.a.join(rel), c.b.join(rel));
        let read = |p: &Path, f: usize| vb_app::volumes::read_frame(p, f);
        let (va, vb) = match (read(&fa, *i), read(&fb, *j)) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(e), _) | (_, Err(e)) => {
                self.show_toast(e, false, cx);
                return;
            }
        };
        let diff = compare::difference(&va, &vb);
        let mut a_layer = vb_app::overlays::Layer::new(format!("{A_PREFIX}{name}"), Some(fa.clone()), va.clone());
        let threshold = a_layer.style.threshold;
        let crossing = compare::crossings(name, &va, &diff, threshold);
        let mut d_layer = vb_app::overlays::Layer::new(format!("{DIFF_PREFIX}{name}"), None, diff.clone());
        // Signed, 0 clear (C4).
        d_layer.stat = vb_app::overlays::Stat::guess("diff", d_layer.range);
        d_layer.style.map = vb_render::OverlayMap::RdBu;
        d_layer.style.sign = vb_render::Sign::Both;
        d_layer.style.threshold = (crossing.max_abs * 1e-3).max(f32::MIN_POSITIVE);
        d_layer.style.max = crossing.max_abs.max(f32::MIN_POSITIVE);
        a_layer.visible = true;
        let overlays = &mut self.viewer.overlays;
        overlays.retain(|l| !l.name.starts_with(A_PREFIX) && !l.name.starts_with(DIFF_PREFIX));
        overlays.push(a_layer);
        overlays.push(d_layer);
        self.viewer.current_overlay = overlays.len() - 1;
        // Two runs of one analysis: one space, linked.
        self.show_pair(format!("B · {name}"), Arc::new(vb), None);
        self.pair_file = None;
        if let Some(c) = &mut self.compare {
            c.shown = Some(Shown { brick: k, a: Arc::new(va), diff: Arc::new(diff), crossing, next: 0 });
        }
        self.set_arrangement(vb_app::Arrangement::Pair, cx);
        self.changed(cx);
    }

    /// The A layer's threshold changed: count again (C5).
    pub(crate) fn compare_follow_threshold(&mut self) {
        let Some(c) = &mut self.compare else { return };
        let Some(s) = &mut c.shown else { return };
        let Some(t) = self
            .viewer
            .overlays
            .iter()
            .find(|l| l.name.starts_with(A_PREFIX))
            .map(|l| l.style.threshold)
        else {
            return;
        };
        if (t - s.crossing.threshold).abs() > f32::EPSILON {
            let name = s.crossing.name.clone();
            s.crossing = compare::crossings(&name, &s.a, &s.diff, t);
            s.next = 0;
        }
    }

    /// The next voxel that crosses the threshold, under the crosshair.
    fn compare_step(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.compare.as_mut().and_then(|c| c.shown.as_mut()) else { return };
        let all: Vec<usize> = s.crossing.only_a.iter().chain(&s.crossing.only_b).copied().collect();
        if all.is_empty() {
            return;
        }
        let i = all[s.next % all.len()];
        s.next += 1;
        let [nx, ny, _] = s.a.dims.0;
        let (x, y, z) = (i % nx as usize, (i / nx as usize) % ny as usize, i / (nx as usize * ny as usize));
        let w = s.a.affine.apply([x as f64, y as f64, z as f64]);
        self.viewer.cursor = w;
        self.changed(cx);
    }

    /// Save B − A and its JSON (board ProcCompare 05 · 4 A).
    fn compare_export(&mut self, cx: &mut Context<Self>) {
        let Some(c) = &self.compare else { return };
        let Some(s) = c.shown.as_ref() else { return };
        let name = s.crossing.name.replace(['#', '/', ' '], "_");
        let file = format!("{}_B-A_{name}.nii.gz", c.subject);
        let dir = c.b.parent().map(Path::to_path_buf).unwrap_or_else(|| c.b.clone());
        let rx = cx.prompt_for_new_path(&dir, Some(&file));
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let _ = this.update(cx, |this: &mut VoxelBase, cx| match this.compare_write(&path) {
                Ok(json) => {
                    let saved = this.tr("已存差图和", "Saved the difference and");
                    let name = json.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    this.show_toast(format!("{saved} {name}"), true, cx);
                }
                Err(e) => this.show_toast(e, false, cx),
            });
        })
        .detach();
    }

    /// B − A of the statistic shown at `path`, its JSON beside it;
    /// returns the JSON's path.
    pub(crate) fn compare_write(&self, path: &Path) -> Result<PathBuf, String> {
        let c = self.compare.as_ref().ok_or("no comparison")?;
        let (Some(found), Some(s)) = (c.found.clone(), c.shown.as_ref()) else {
            return Err("no statistic shown yet".into());
        };
        let forms = found
            .stats
            .as_ref()
            .map(|r| vb_app::forms_for(None, Some(&c.a.join(r))))
            .unwrap_or_default();
        let report = compare::Report {
            a: found.a.clone(),
            b: found.b.clone(),
            file: found.stats.as_ref().map(|r| r.to_string_lossy().to_string()).unwrap_or_default(),
            pairing: found.pairing.clone(),
            crossings: vec![(&s.crossing).into()],
            stages: found.stages.clone(),
            first_differing_stage: compare::first_differing(&found.stages).map(|k| found.stages[k].name.clone()),
            first_bytes_differing_stage: compare::first_bytes_differing(&found.stages).map(|k| found.stages[k].name.clone()),
        };
        compare::export(path, &s.diff, forms, &report)
    }

    /// Under `subject`'s run: the comparison, when there is one for it.
    pub(crate) fn compare_rows(&self, subject: &str, cx: &mut Context<Self>) -> Option<Div> {
        let run = self.compare.as_ref().filter(|r| r.subject == subject)?;
        let mono = |t: String, col: u32| ui::mono(t, 9.0).text_color(c(col));
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let mut out = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .pt(px(6.0))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.0))
                    .child(mono("COMPARE".into(), TEXT_4).w(px(64.0)).flex_none())
                    .child(
                        mono(format!("A {} · B {}", name(&run.a), name(&run.b)), TEXT_2)
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap(),
                    )
                    .child(link("compare-close".into(), "×").on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.compare = None;
                            cx.notify();
                        },
                    ))),
            );
        let Some(f) = &run.found else {
            return Some(out.child(ui::waiting_dots(5, 3.0, 2.0, !self.motion.reduced)));
        };
        // 05: only what differs, the rest folded into one line.
        let rows = Prov::rows(&f.a, &f.b);
        let differ: Vec<_> = rows.iter().filter(|(k, a, b)| a != b && *k != "FOLDER").collect();
        if differ.is_empty() {
            out = out.child(mono(self.tr("来历相同", "Same provenance").into(), TEXT_3).pl(px(72.0)));
        }
        for (k, a, b) in differ {
            out = out.child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.0))
                    .pl(px(72.0))
                    .child(mono((*k).into(), TEXT_4).w(px(64.0)).flex_none())
                    .child(mono(format!("A {a} · B {b}"), TEXT).flex_1().min_w_0().overflow_hidden().whitespace_nowrap()),
            );
        }
        // 04: the stages; the first whose results differ lit. Bytes that
        // differ only in metadata are said, not lit (issue #11).
        let first = compare::first_differing(&f.stages);
        for (k, s) in f.stages.iter().enumerate() {
            let word = if s.same {
                self.tr("相同", "same").to_string()
            } else if !s.result_differs() && s.unread > 0 {
                self.tr("无法比较", "can't compare").to_string()
            } else if !s.result_differs() {
                self.tr("仅元数据", "metadata only").to_string()
            } else if Some(k) == first {
                self.tr("第一个不同", "first to differ").to_string()
            } else {
                self.tr("不同", "differs").to_string()
            };
            let mut parts: Vec<String> = Vec::new();
            if s.spatial > 0 {
                parts.push(format!("{} {} · max Δaffine {:.3e}", s.spatial, self.tr("个网格不同", "grid moved"), s.max_affine));
            }
            if s.voxels > 0 {
                parts.push(format!("max |B−A| {:.3e} · {} vx", s.max_abs, s.voxels));
            } else if s.numeric > 0 {
                parts.push(format!("{} {}", s.numeric, self.tr("个数值不同", "values differ")));
            }
            if s.only_one > 0 {
                parts.push(format!("{} {}", s.only_one, self.tr("个只在一边", "on one side only")));
            }
            if s.unread > 0 {
                parts.push(format!("{} {}", s.unread, self.tr("个读不出数值", "not readable as numbers")));
            }
            if s.metadata_only > 0 {
                parts.push(format!("{} {}", s.metadata_only, self.tr("个只差元数据", "metadata only")));
            }
            let detail = parts.join(" · ");
            let lit = Some(k) == first;
            out = out.child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.0))
                    .pl(px(72.0))
                    .when(first.is_some_and(|f| k > f), |d| d.opacity(0.5))
                    .child(mono(s.name.clone(), TEXT_2).w(px(160.0)).flex_none().overflow_hidden().whitespace_nowrap())
                    .child(mono(word, if lit { TEXT } else { TEXT_4 }).w(px(80.0)).flex_none())
                    .child(mono(detail, TEXT_4).flex_1().min_w_0().overflow_hidden().whitespace_nowrap()),
            );
        }
        // 01: why not, or the sub-bricks.
        if let Some(why) = &f.refused {
            let not = self.tr("空间不同，不比：", "Other spaces, not compared: ");
            return Some(out.child(mono(format!("{not}{why}"), TEXT_2).pl(px(72.0))));
        }
        let Some(rel) = &f.stats else {
            return Some(out.child(
                mono(self.tr("两次运行没有同名的 stats 文件", "No stats file both runs have").into(), TEXT_3).pl(px(72.0)),
            ));
        };
        out = out.child(
            div()
                .flex()
                .items_baseline()
                .gap(px(8.0))
                .pt(px(4.0))
                .pl(px(72.0))
                .child(mono(rel.to_string_lossy().to_string(), TEXT_2).flex_1().min_w_0().overflow_hidden().whitespace_nowrap())
                .child(mono(
                    format!(
                        "{} {} / {}",
                        self.tr("按名字配上", "matched by name"),
                        f.pairing.matched.len(),
                        f.pairing.matched.len() + f.pairing.only_a.len().max(f.pairing.only_b.len())
                    ),
                    TEXT_4,
                )),
        );
        for n in f.pairing.only_a.iter().map(|n| ("A", n)).chain(f.pairing.only_b.iter().map(|n| ("B", n))) {
            out = out.child(mono(format!("{} {} · {}", self.tr("只在", "only in"), n.0, n.1), TEXT_4).pl(px(72.0)));
        }
        // 03: per sub-brick, the voxels only one side passes; the shown
        // one at the A layer's own threshold, a click on the count steps.
        let shown = run.shown.as_ref();
        for (k, r) in f.rows.iter().enumerate() {
            let here = shown.is_some_and(|s| s.brick == k);
            let (t, a, b, m) = match shown.filter(|_| here) {
                Some(s) => (s.crossing.threshold, s.crossing.only_a.len(), s.crossing.only_b.len(), s.crossing.max_abs),
                None => (r.threshold, r.only_a, r.only_b, r.max_abs),
            };
            let row_el = ui::hit(SharedId(format!("compare-brick-{k}")))
                .flex()
                .items_baseline()
                .gap(px(8.0))
                .pl(px(72.0))
                .rounded(px(3.0))
                .cursor_pointer()
                .hover(|h| h.bg(line(0.06)))
                .child(mono(r.name.clone(), if here { TEXT } else { TEXT_2 }).flex_1().min_w_0().overflow_hidden().whitespace_nowrap())
                .child(mono(format!("≥ {t:.2}"), TEXT_4).w(px(60.0)).flex_none())
                .child(mono(format!("A {a} · B {b}"), if a + b > 0 { TEXT } else { TEXT_4 }).w(px(96.0)).flex_none())
                .child(mono(format!("{m:.3}"), TEXT_4).w(px(56.0)).flex_none())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if here {
                        this.compare_step(cx);
                    } else {
                        this.compare_show(k, cx);
                    }
                }));
            out = out.child(row_el);
        }
        if run.shown.is_some() {
            out = out.child(
                div().pl(px(72.0)).pt(px(4.0)).child(
                    link("compare-export".into(), self.tr("存差图…", "save the difference…"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.compare_export(cx))),
                ),
            );
        }
        Some(out)
    }
}

//! ffs's QC in COMPUTE (board ComputeQC, decided 2026-12-07: 01 A, 02 A):
//! under a subject's run, ffs's flags first in red, then one number per
//! stage, the rest folded; its figures as tiles that fill the views on a
//! click (← → turn, Esc goes back).

use super::*;
use vb_app::compute::qc::{Metric, Review};
use vb_app::ctl::{CtlError, Reply};

/// Mono text that breaks after `_` `-` `.` inside its box (titles and
/// names are ffs's).
fn wrap(text: String, size: f32, colour: u32) -> Div {
    ui::breakable(&text)
        .font_family(ui::MONO)
        .text_size(px(size))
        .line_height(px(size + 3.0))
        .text_color(c(colour))
}

impl VoxelBase {
    fn qc_stage(&self, tool: &str) -> String {
        match tool {
            "moco" => "MOCO".into(),
            "allineate" => "EPI → T1".into(),
            "stack" => self.tr("叠合", "STACK").into(),
            "reml" => "GLM".into(),
            t => t.to_uppercase(),
        }
    }

    fn qc_key_name(&self, key: &str) -> String {
        match key {
            "outlier_vol0" => self.tr("第 1 帧离群", "frame-1 outliers").into(),
            "coverage" => self.tr("覆盖", "coverage").into(),
            "corr_min" => self.tr("最小相关", "min corr").into(),
            "mask_dice" => "Dice".into(),
            k => k.into(),
        }
    }

    /// One number per stage (02 A): FD mean / max per run, Dice, the final
    /// stack's correlation, the GLM's dof and condition number.
    fn qc_key_rows(&self, q: &Review) -> Vec<(String, String, String)> {
        let mut out = Vec::new();
        let num = |m: Option<&Metric>| m.and_then(Metric::number);
        let runs = q.labels("moco");
        for l in &runs {
            if let (Some(a), Some(b)) = (num(q.get("moco", l, "fd_mean")), num(q.get("moco", l, "fd_max"))) {
                let hint = if runs.len() > 1 { (*l).to_string() } else { self.tr("均 / 最大", "mean / max").into() };
                out.push(("MOCO".into(), format!("FD {a:.2} / {b:.2} mm"), hint));
            }
        }
        for l in q.labels("allineate") {
            if let Some(d) = num(q.get("allineate", l, "mask_dice")) {
                out.push((self.qc_stage("allineate"), format!("Dice {d:.3}"), q.info("allineate", l, "cost").unwrap_or("").into()));
            }
        }
        for l in q.labels("stack").into_iter().filter(|l| l.contains("final")) {
            if let Some(r) = num(q.get("stack", l, "corr_min")) {
                out.push((self.tr("最终空间", "FINAL").into(), format!("{} {r:.3}", self.qc_key_name("corr_min")), String::new()));
            }
        }
        for l in q.labels("reml") {
            if let (Some(d), Some(k)) = (num(q.get("reml", l, "dof")), num(q.get("reml", l, "cond"))) {
                out.push(("GLM".into(), format!("dof {d:.0} · cond {k:.2}"), String::new()));
            }
        }
        out
    }

    fn qc_row(&self, dot: Option<u32>, stage: String, text: String, under: Option<String>, hint: String) -> Div {
        div()
            .flex()
            .items_start()
            .gap(px(8.0))
            .py(px(2.0))
            .border_t_1()
            .border_color(line(0.05))
            .child(
                div()
                    .w(px(6.0))
                    .h(px(13.0))
                    .flex()
                    .flex_none()
                    .items_center()
                    .children(dot.map(|d| ui::dot(c(d), 5.0))),
            )
            .child(ui::mono(stage, 8.0).w(px(56.0)).flex_none().pt(px(1.0)).text_color(c(TEXT_4)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(ui::mono(text, 9.0).text_color(c(TEXT)))
                    .children(under.map(|u| ui::mono(u, 8.0).text_color(c(TEXT_4)))),
            )
            .when(!hint.is_empty(), |d| {
                d.child(ui::mono(hint, 9.0).flex_shrink_0().max_w(px(120.0)).text_color(c(TEXT_3)))
            })
    }

    /// The subject's QC: flags, key numbers, every metric folded, the
    /// figures. None when ffs wrote none.
    pub(crate) fn compute_qc_rows(&self, name: &str, cx: &mut Context<Self>) -> Option<Div> {
        let q = self.compute.qc.get(name)?;
        let mut out = div().flex().flex_col().pt(px(2.0)).child(
            ui::probe(div(), ui::Probe::Region, "proc-qc")
                .flex()
                .items_baseline()
                .gap(px(6.0))
                .pb(px(2.0))
                .child(ui::mono("QC", 8.0).text_color(c(TEXT_4)))
                .child(ui::mono(format!("{} {}", q.figures.len(), self.tr("张图", "FIGURES")), 8.0).text_color(c(TEXT_4))),
        );
        for m in q.warns() {
            let under = (q.labels(&m.tool).len() > 1).then(|| m.label.clone());
            out = out.child(self.qc_row(
                Some(LIVE),
                self.qc_stage(&m.tool),
                format!("{} {}", self.qc_key_name(&m.key), m.value),
                under,
                m.warn.clone().unwrap_or_default(),
            ));
        }
        for (stage, text, hint) in self.qc_key_rows(q) {
            out = out.child(self.qc_row(Some(TEXT), stage, text, None, hint));
        }
        let all = self.compute.qc_all.contains(name);
        let sub = name.to_string();
        out = out.child(
            ui::hit(SharedId(format!("proc-qc-all-{name}")))
                .cursor_pointer()
                .rounded(px(3.0))
                .hover(|h| h.bg(line(0.06)))
                .child(self.qc_row(
                    None,
                    self.tr("全部指标", "ALL").into(),
                    format!("{} {}", q.metrics.len(), if all { "▴" } else { "▾" }),
                    None,
                    String::new(),
                ))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    // ctl: ui-only (unfolds the list `proc qc` prints)
                    if !this.compute.qc_all.remove(&sub) {
                        this.compute.qc_all.insert(sub.clone());
                    }
                    cx.notify();
                })),
        );
        if all {
            for m in &q.metrics {
                let under = (q.labels(&m.tool).len() > 1).then(|| m.label.clone());
                out = out.child(self.qc_row(None, self.qc_stage(&m.tool), format!("{} {}", m.key, m.value), under, String::new()));
            }
        }
        let tiles = q.figures.iter().enumerate().map(|(i, f)| {
            let sub = name.to_string();
            let open = self.compute.figure.as_ref().is_some_and(|(s, k)| s == name && *k == i);
            ui::hit(SharedId(format!("proc-qc-fig-{name}-{i}")))
                .w(px(82.0))
                .min_h(px(34.0))
                .p(px(4.0))
                .flex()
                .flex_col()
                .justify_end()
                .rounded(px(4.0))
                .border_1()
                .border_color(line(if open { 0.5 } else { 0.08 }))
                .bg(line(0.03))
                .cursor_pointer()
                .hover(|h| h.bg(line(0.08)))
                .child(ui::mono(self.qc_stage(&f.tool), 7.0).text_color(c(TEXT_4)))
                .child(wrap(f.title.clone(), 8.0, TEXT_2))
                .children(
                    (q.figures.iter().filter(|g| g.title == f.title).count() > 1 && !f.label.is_empty())
                        .then(|| wrap(f.label.clone(), 7.0, TEXT_4)),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.qc_perform(vec!["proc".into(), "qc".into(), "show".into(), sub.clone(), (i + 1).to_string()], cx);
                }))
        });
        Some(out.child(div().pt(px(6.0)).flex().flex_wrap().gap(px(4.0)).children(tiles)))
    }

    pub(crate) fn qc_perform(&mut self, words: Vec<String>, cx: &mut Context<Self>) {
        if let Ok(a) = vb_app::ctl::Action::parse(&words) {
            self.perform_ui(a, cx);
        }
    }

    /// Turn to the next (+1) or previous (−1) figure.
    pub(crate) fn qc_turn(&mut self, by: i64, cx: &mut Context<Self>) {
        let Some((sub, i)) = self.compute.figure.clone() else { return };
        let n = self.compute.qc.get(&sub).map_or(0, |q| q.figures.len()) as i64;
        if n == 0 {
            return;
        }
        let k = (i as i64 + by).rem_euclid(n) + 1;
        self.qc_perform(vec!["proc".into(), "qc".into(), "show".into(), sub, k.to_string()], cx);
    }

    /// The figure over the views (01 A): ffs's title above it, the keys
    /// below; a click beside it goes back.
    pub(crate) fn qc_figure_layer(&self, layout: &Layout, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (sub, i) = self.compute.figure.as_ref()?;
        let q = self.compute.qc.get(sub)?;
        let f = q.figures.get(*i)?;
        let s = self.scale as f32;
        // Where the views are: their frames, else left of the column.
        let fr: Vec<_> = layout.frames.iter().filter(|r| r.w > 0 && r.h > 0).collect();
        let (x0, y0, x1, y1) = if fr.is_empty() {
            let top = layout.header.y + layout.header.h;
            (0, top, layout.inspector.x, layout.footer.y)
        } else {
            (
                fr.iter().map(|r| r.x).min().unwrap_or(0),
                fr.iter().map(|r| r.y).min().unwrap_or(0),
                fr.iter().map(|r| r.x + r.w).max().unwrap_or(0),
                fr.iter().map(|r| r.y + r.h).max().unwrap_or(0),
            )
        };
        // Clear of the compute window while it is open (it floats over
        // the views' right side).
        let (mut left, top) = (x0 as f32 / s, y0 as f32 / s);
        let mut right = x1 as f32 / s;
        if self.compute.open {
            let gap = vb_app::chrome::COLUMN_GAP as f32;
            right = right.min(layout.inspector.x as f32 / s - gap - super::compute_ui::PANEL_W - gap);
        }
        left = left.min(right);
        let label = f.label.clone();
        let n = q.figures.len();
        Some(
            ui::probe(div(), ui::Probe::Overlay, "qc-figure")
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(right - left))
                .h(px(y1.saturating_sub(y0) as f32 / s))
                .bg(c(INK))
                .rounded(px(6.0))
                .border_1()
                .border_color(line(0.10))
                .occlude()
                .p(px(12.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        this.qc_perform(vec!["proc".into(), "qc".into(), "close".into()], cx);
                    }),
                )
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(8.0))
                        .child(ui::mono(format!("{} · {}", sub.to_uppercase(), self.qc_stage(&f.tool)), 9.0).flex_none().text_color(c(TEXT_3)))
                        .child(div().font_family(ui::SANS).text_size(px(13.0)).child(f.title.clone()).flex_none().text_color(c(TEXT)))
                        .child(ui::mono(label, 9.0).flex_1().min_w_0().text_color(c(TEXT_3)))
                        .child(ui::mono(format!("{} / {n}", i + 1), 9.0).flex_none().text_color(c(TEXT_4))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            // ctl: ui-only (a click on the figure keeps it)
                            cx.stop_propagation()
                        })
                        .child(img(f.path.clone()).size_full()),
                )
                .child(ui::mono(self.tr("← → 翻页 · 点旁边或 Esc 回去", "← → turn · click beside or Esc to go back"), 8.0).text_color(c(TEXT_4)))
                .into_any_element(),
        )
    }

    /// `proc qc [SUB]`: every subject's flags and key numbers, or one
    /// subject's every metric and its figures, numbered for `show`.
    pub(crate) fn ctl_proc_qc(&self, sub: Option<&str>) -> Result<Reply, CtlError> {
        if self.compute.qc.is_empty() {
            return Err(CtlError::failed("还没有 QC：PROC 跑完后 ffs 才写 qc/", "No QC yet: ffs writes qc/ when PROC has run"));
        }
        let one = |name: &str, q: &Review, full: bool| {
            let mut text = vec![format!("{name}  {} WARN · {} {}", q.warns().count(), q.figures.len(), self.tr("张图", "figures"))];
            for m in q.warns() {
                text.push(format!("  ! {:<10} {:<26} {} {}  ({})", m.tool, m.label, m.key, m.value, m.warn.as_deref().unwrap_or("")));
            }
            for (stage, t, hint) in self.qc_key_rows(q) {
                text.push(format!("    {stage:<10} {t}  {hint}"));
            }
            if full {
                for m in &q.metrics {
                    text.push(format!("    {:<10} {:<26} {} {}", m.tool, m.label, m.key, m.value));
                }
                for (i, f) in q.figures.iter().enumerate() {
                    text.push(format!("  {:>2}. {:<10} {}  {}", i + 1, f.tool, f.title, f.label));
                }
            }
            let json = serde_json::json!({
                "subject": name,
                "warns": q.warns().count(),
                "metrics": q.metrics.iter().map(|m| serde_json::json!({
                    "tool": m.tool, "label": m.label, "key": m.key, "value": m.value, "number": m.number(), "warn": m.warn,
                })).collect::<Vec<_>>(),
                "figures": q.figures.iter().map(|f| serde_json::json!({
                    "tool": f.tool, "title": f.title, "label": f.label, "path": f.path,
                })).collect::<Vec<_>>(),
            });
            (text.join("\n"), json)
        };
        match sub {
            Some(s) => {
                let name = self.qc_subject(s)?;
                let (text, json) = one(&name, &self.compute.qc[&name], true);
                Ok(Reply { text, json: Some(json) })
            }
            None => {
                let (texts, list): (Vec<_>, Vec<_>) = self.compute.qc.iter().map(|(n, q)| one(n, q, false)).unzip();
                Ok(Reply { text: texts.join("\n"), json: Some(serde_json::json!({ "subjects": list })) })
            }
        }
    }

    /// `sub-01` or `01`, as a subject with QC.
    pub(crate) fn qc_subject(&self, s: &str) -> Result<String, CtlError> {
        let name = if s.starts_with("sub-") { s.to_string() } else { format!("sub-{s}") };
        if self.compute.qc.contains_key(&name) {
            Ok(name)
        } else {
            Err(CtlError::failed(format!("{name} 没有 QC（proc qc 列出有的）"), format!("{name} has no QC (proc qc lists those that do)")))
        }
    }
}

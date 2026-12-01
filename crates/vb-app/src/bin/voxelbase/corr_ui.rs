//! InstaCorr as a layer (board InstaCorr, HANDOFF §7.31). Two situations,
//! decided by what is open: a run alone (the time drawer's INSTA, over the
//! run's own mean) or an anatomical image with the session's runs (the
//! navigator's CORR row; the map is computed on the run's grid and laid on
//! the anatomy by world coordinates). ⌘-click (or ⌘-drag) puts the seed;
//! a plain click only moves the crosshair. Taking the layer off unloads it.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Receiver;

use super::*;
use vb_app::corr::{self, Clean, Prepared};
use vb_app::series::Series;
use vb_core::Volume;

/// Name prefix of the InstaCorr layer.
pub(crate) const CORR_PREFIX: &str = "instacorr · ";

/// Seed radii offered, mm.
pub(crate) const SEED_RADII: [f64; 3] = [0.0, 3.0, 6.0];

type Key = ([f64; 3], f64, Clean);

pub(crate) struct Corr {
    pub path: PathBuf,
    pub label: String,
    series: Option<Arc<Series>>,
    opening: Option<Receiver<Result<Series, String>>>,
    motion: Vec<Vec<f32>>,
    pub clean: Clean,
    pub radius_mm: f64,
    prep: Option<Arc<Prepared>>,
    prep_job: Option<(Clean, Receiver<std::io::Result<Prepared>>)>,
    /// Open or prepare progress, 0..1 as f32 bits.
    progress: Arc<AtomicU32>,
    pub seed: [f64; 3],
    done: Option<Key>,
    job: Option<(Key, Receiver<std::io::Result<Volume<f32>>>)>,
    polling: bool,
    /// The layer has been laid on at least once.
    laid: bool,
    pub error: Option<String>,
}

impl Corr {
    fn key(&self) -> Key {
        (self.seed, self.radius_mm, self.clean)
    }

    fn busy(&self) -> bool {
        self.opening.is_some() || self.prep_job.is_some() || self.job.is_some()
    }

    /// What the CORR row says while it works.
    pub(crate) fn status(&self) -> Option<String> {
        let pct = (f32::from_bits(self.progress.load(Ordering::Relaxed)) * 100.0).round();
        if self.opening.is_some() {
            Some(format!("{} {pct}%", vb_app::i18n::tr("读入", "reading")))
        } else if self.prep_job.is_some() {
            Some(format!("{} {pct}%", vb_app::i18n::tr("准备", "preparing")))
        } else {
            None
        }
    }

    /// The words saved per folder: run file, seed, radius, cleaning.
    pub(crate) fn memory(&self) -> String {
        let name = self
            .path
            .file_name()
            .map_or(String::new(), |n| n.to_string_lossy().to_string());
        let s = self.seed;
        format!(
            "{name}|{:.1},{:.1},{:.1}|{}|{}",
            s[0],
            s[1],
            s[2],
            self.radius_mm,
            self.clean.words().join(",")
        )
    }
}

/// A run's short name: task, acquisition, run and space.
fn run_label(path: &std::path::Path) -> String {
    let file = path
        .file_name()
        .map_or(String::new(), |n| n.to_string_lossy().to_string());
    let stem = file.split('.').next().unwrap_or("");
    let parts: Vec<&str> = stem
        .split('_')
        .filter(|p| {
            ["task-", "acq-", "run-", "echo-", "space-"]
                .iter()
                .any(|k| p.starts_with(k))
        })
        .collect();
    if parts.is_empty() {
        stem.to_string()
    } else {
        parts.join(" ")
    }
}

/// The `space-` entity of a file name.
fn space_of(path: &std::path::Path) -> Option<String> {
    let file = path.file_name()?.to_string_lossy().to_string();
    file.split(['_', '.'])
        .find_map(|p| p.strip_prefix("space-"))
        .map(str::to_string)
}

impl VoxelBase {
    /// Runs InstaCorr can use here: the open run itself, or the session's
    /// runs for an anatomical image — the ones in the image's space first
    /// (a preprocessed `space-T1w` run before the raw one).
    pub(crate) fn corr_runs(&self) -> Vec<PathBuf> {
        if self.fourd.is_some() {
            return self.image_path.clone().into_iter().collect();
        }
        let Some(ws) = &self.nav.ws else {
            return Vec::new();
        };
        let here = self
            .image_path
            .as_deref()
            .and_then(space_of)
            .unwrap_or_else(|| "T1w".into());
        let mut runs: Vec<PathBuf> = self
            .session_runs()
            .into_iter()
            .map(|i| ws.images[i].path.clone())
            .collect();
        runs.sort_by_key(|p| {
            (
                space_of(p).as_deref() != Some(here.as_str()),
                space_of(p).is_none(),
                p.clone(),
            )
        });
        runs
    }

    pub(crate) fn corr_offered(&self) -> bool {
        self.fourd.is_none() && !self.corr_runs().is_empty()
    }

    /// InstaCorr runs on the open run itself.
    pub(crate) fn corr_on_self(&self) -> bool {
        self.corr
            .as_ref()
            .is_some_and(|c| Some(&c.path) == self.image_path.as_ref() && self.fourd.is_some())
    }

    /// How the map lines up with the image underneath.
    pub(crate) fn corr_align(&self) -> &'static str {
        let Some(c) = &self.corr else { return "" };
        if self.corr_on_self() {
            return self.tr("就是这个功能像", "the run itself");
        }
        let here = self.image_path.as_deref().and_then(space_of);
        match (space_of(&c.path), here) {
            (Some(a), Some(b)) if a == b => self.tr("同一空间", "same space"),
            (Some(a), None) if a == "T1w" => "space-T1w",
            _ => self.tr(
                "按扫描仪坐标对齐，未配准",
                "by scanner coordinates, not registered",
            ),
        }
    }

    /// Lay InstaCorr on with run `path`, seeded at `seed`.
    pub(crate) fn start_corr(
        &mut self,
        path: PathBuf,
        seed: [f64; 3],
        clean: Clean,
        radius_mm: f64,
        cx: &mut Context<Self>,
    ) {
        self.take_corr_layer();
        let label = run_label(&path);
        let mut c = Corr {
            path: path.clone(),
            label,
            series: None,
            opening: None,
            motion: Vec::new(),
            clean,
            radius_mm,
            prep: None,
            prep_job: None,
            progress: Arc::new(AtomicU32::new(0)),
            seed,
            done: None,
            job: None,
            polling: false,
            laid: false,
            error: None,
        };
        let own = self
            .fourd
            .as_ref()
            .filter(|_| self.image_path.as_ref() == Some(&path));
        if let Some(f) = own {
            c.series = Some(f.series.clone());
            c.motion = f.tables.motion.clone();
        } else {
            let (tx, rx) = std::sync::mpsc::channel();
            let progress = c.progress.clone();
            std::thread::spawn(move || {
                let r = Series::open(&path, None, |p| {
                    progress.store((p as f32).to_bits(), Ordering::Relaxed)
                });
                let _ = tx.send(r);
            });
            c.opening = Some(rx);
        }
        self.viewer.seed = Some(seed);
        self.corr = Some(c);
        self.corr_kick(cx);
    }

    /// Take the layer off and unload the run.
    pub(crate) fn stop_corr(&mut self) {
        self.corr = None;
        self.corr_drag = false;
        self.viewer.seed = None;
        self.take_corr_layer();
        self.dirty = true;
    }

    fn take_corr_layer(&mut self) {
        let v = &mut self.viewer;
        v.overlays.retain(|l| !l.name.starts_with(CORR_PREFIX));
        v.current_overlay = v.current_overlay.min(v.overlays.len().saturating_sub(1));
    }

    /// The navigator's CORR row and ⌘K: lay on with the first run at the
    /// crosshair, or take it off.
    pub(crate) fn toggle_corr(&mut self, cx: &mut Context<Self>) {
        if self.corr.is_some() {
            self.stop_corr();
        } else if let Some(run) = self.corr_runs().into_iter().next() {
            let seed = self.viewer.cursor;
            self.start_corr(run, seed, Clean::default(), 0.0, cx);
        }
        cx.notify();
    }

    /// Next run of the session (▾).
    pub(crate) fn next_corr_run(&mut self, cx: &mut Context<Self>) {
        let Some(c) = &self.corr else { return };
        let runs = self.corr_runs();
        if runs.len() < 2 {
            return;
        }
        let k = runs
            .iter()
            .position(|p| *p == c.path)
            .map_or(0, |k| (k + 1) % runs.len());
        let (seed, clean, r) = (c.seed, c.clean, c.radius_mm);
        self.start_corr(runs[k].clone(), seed, clean, r, cx);
        cx.notify();
    }

    /// ⌘-click: the seed goes here.
    pub(crate) fn set_corr_seed(&mut self, world: [f64; 3], cx: &mut Context<Self>) {
        let Some(c) = &mut self.corr else { return };
        c.seed = world;
        self.viewer.seed = Some(world);
        self.dirty = true;
        self.corr_kick(cx);
        cx.notify();
    }

    pub(crate) fn set_corr_clean(&mut self, clean: Clean, cx: &mut Context<Self>) {
        if let Some(c) = &mut self.corr {
            c.clean = clean;
        }
        self.corr_kick(cx);
        cx.notify();
    }

    pub(crate) fn set_corr_radius(&mut self, r: f64, cx: &mut Context<Self>) {
        if let Some(c) = &mut self.corr {
            c.radius_mm = r;
        }
        self.corr_kick(cx);
        cx.notify();
    }

    /// Start whatever is next: preparing the cleaning, then the map for
    /// the current seed. One job at a time; a newer seed waits for the
    /// running one and then goes (so ⌘-drag stays live without a queue).
    fn corr_kick(&mut self, cx: &mut Context<Self>) {
        let Some(c) = &mut self.corr else { return };
        if let Some(series) = c.series.clone() {
            if c.prep.as_ref().is_none_or(|p| p.clean != c.clean) && c.prep_job.is_none() {
                c.prep = None;
                let (tx, rx) = std::sync::mpsc::channel();
                let (clean, motion, progress) = (c.clean, c.motion.clone(), c.progress.clone());
                let series = series.clone();
                progress.store(0f32.to_bits(), Ordering::Relaxed);
                std::thread::spawn(move || {
                    let r = corr::prepare(&series, clean, &motion, |p| {
                        progress.store((p as f32).to_bits(), Ordering::Relaxed)
                    });
                    let _ = tx.send(r);
                });
                c.prep_job = Some((clean, rx));
            }
            if let Some(prep) = c.prep.clone()
                && c.job.is_none()
                && c.done != Some(c.key())
            {
                let key = c.key();
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let seed = corr::seed_voxels(&series, key.0, key.1);
                    let _ = tx.send(corr::correlate(&series, &prep, &seed));
                });
                c.job = Some((key, rx));
            }
        }
        if c.busy() && !c.polling {
            c.polling = true;
            self.corr_poll(cx);
        }
    }

    fn corr_poll(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                let more = this.update(cx, |this: &mut VoxelBase, cx| {
                    let mut map = None;
                    {
                        let Some(c) = &mut this.corr else {
                            return false;
                        };
                        if let Some(rx) = &c.opening
                            && let Ok(r) = rx.try_recv()
                        {
                            c.opening = None;
                            match r {
                                Ok(s) => {
                                    c.motion =
                                        vb_app::tables::for_run(&c.path, s.frames, s.tr).motion;
                                    c.series = Some(Arc::new(s));
                                }
                                Err(e) => c.error = Some(e),
                            }
                        }
                        if let Some((_, rx)) = &c.prep_job
                            && let Ok(r) = rx.try_recv()
                        {
                            c.prep_job = None;
                            match r {
                                Ok(p) if p.clean == c.clean => c.prep = Some(Arc::new(p)),
                                Ok(_) => {}
                                Err(e) => c.error = Some(e.to_string()),
                            }
                        }
                        if let Some((key, rx)) = &c.job
                            && let Ok(r) = rx.try_recv()
                        {
                            let key = *key;
                            c.job = None;
                            match r {
                                Ok(v) => {
                                    c.done = Some(key);
                                    map = Some(v);
                                }
                                Err(e) => c.error = Some(e.to_string()),
                            }
                        }
                    }
                    if let Some(v) = map {
                        this.set_corr_layer(v);
                    }
                    if this.corr.as_ref().is_some_and(|c| c.error.is_none()) {
                        if let Some(c) = &mut this.corr {
                            c.polling = false;
                        }
                        this.corr_kick(cx);
                    }
                    this.dirty = true;
                    cx.notify();
                    this.corr.as_ref().is_some_and(|c| c.polling)
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// The map as a layer, replacing the previous one (its style kept).
    fn set_corr_layer(&mut self, v: Volume<f32>) {
        let Some(c) = &mut self.corr else { return };
        c.laid = true;
        let name = format!("{CORR_PREFIX}{}", c.label);
        let mut layer = vb_app::overlays::Layer::new(name, None, v);
        layer.stat = vb_app::overlays::Stat::R;
        layer.style.map = vb_render::OverlayMap::Coolwarm;
        layer.style.threshold = 0.3;
        layer.style.max = 1.0;
        layer.style.sign = vb_render::Sign::Both;
        let overlays = &mut self.viewer.overlays;
        match overlays
            .iter()
            .position(|l| l.name.starts_with(CORR_PREFIX))
        {
            Some(i) => {
                layer.style = overlays[i].style;
                overlays[i] = layer;
            }
            None => {
                overlays.push(layer);
                self.viewer.current_overlay = overlays.len() - 1;
            }
        }
    }

    /// Every frame: the layer taken off by hand (⌫, ×) unloads the run.
    pub(crate) fn corr_follow_layers(&mut self) {
        let gone = self.corr.as_ref().is_some_and(|c| {
            c.laid
                && c.job.is_none()
                && !self
                    .viewer
                    .overlays
                    .iter()
                    .any(|l| l.name.starts_with(CORR_PREFIX))
        });
        if gone {
            self.stop_corr();
        }
    }

    /// Lay InstaCorr on again from the folder's memory.
    pub(crate) fn restore_corr(&mut self, words: &str, cx: &mut Context<Self>) {
        let mut parts = words.split('|');
        let (Some(name), Some(seed)) = (parts.next(), parts.next()) else {
            return;
        };
        let seed: Vec<f64> = seed.split(',').filter_map(|x| x.parse().ok()).collect();
        let r: f64 = parts.next().and_then(|x| x.parse().ok()).unwrap_or(0.0);
        let clean = parts.next().unwrap_or("");
        let clean = Clean {
            global: clean.split(',').any(|w| w == "gs"),
            bandpass: clean.split(',').any(|w| w == "band"),
            motion: clean.split(',').any(|w| w == "motion"),
        };
        let Some(run) = self
            .corr_runs()
            .into_iter()
            .find(|p| p.file_name().is_some_and(|n| n.to_string_lossy() == name))
        else {
            return;
        };
        let seed = if seed.len() == 3 {
            [seed[0], seed[1], seed[2]]
        } else {
            self.viewer.cursor
        };
        self.start_corr(run, seed, clean, r, cx);
    }

    /// The layer card's SEED row, when the current layer is InstaCorr.
    pub(crate) fn corr_seed_row(&self) -> Option<Div> {
        let c = self.corr.as_ref()?;
        let l = self.viewer.overlays.get(self.viewer.current_overlay)?;
        if !l.name.starts_with(CORR_PREFIX) {
            return None;
        }
        let at = match c
            .series
            .as_ref()
            .and_then(|s| corr::seed_voxels(s, c.seed, 0.0).first().copied())
        {
            Some(v) => format!("{} {} {}", v[0], v[1], v[2]),
            None => self.tr("在功能像外", "outside the run").to_string(),
        };
        let hint = if c.job.is_some() {
            self.tr("计算中", "computing")
        } else {
            self.tr("⌘ 点击换", "⌘-click to move")
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(ui::mono("seed", 10.0).text_color(c_(TEXT_4)))
                .child(ui::mono(at, 11.0).text_color(c_(TEXT)))
                .child(div().flex_1())
                .child(ui::mono(hint, 10.0).text_color(c_(TEXT_4))),
        )
    }

    /// LAYERS page, under the current InstaCorr layer: RUN, SEED R, CLEAN,
    /// ALIGN.
    pub(crate) fn corr_settings(&self, cx: &mut Context<Self>) -> Option<Div> {
        let c = self.corr.as_ref()?;
        let l = self.viewer.overlays.get(self.viewer.current_overlay)?;
        if !l.name.starts_with(CORR_PREFIX) {
            return None;
        }
        let label = |t: &'static str| {
            ui::mono(t, 10.0)
                .w(px(64.0))
                .flex_none()
                .text_color(c_(TEXT_4))
        };
        let row = |name: &'static str| {
            div()
                .px(px(14.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(name))
        };
        let runs = self.corr_runs().len();
        let frames = c
            .series
            .as_ref()
            .map_or(String::new(), |s| format!(" · {} frames", s.frames)); // i18n: data
        let run = row("run")
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.0))
                    .child(format!("{}{frames}", c.label)),
            )
            .when(runs > 1, |d| {
                d.child(
                    ui::hit("corr-run-next")
                        .size(px(22.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(line(0.08)))
                        .child(ui::mono("▾", 10.0))
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.next_corr_run(cx)),
                        ),
                )
            });
        let mut radius = ui::segmented();
        for (k, r) in SEED_RADII.into_iter().enumerate() {
            let t = if k == SEED_RADII.len() - 1 {
                format!("{r:.0} MM")
            } else {
                format!("{r:.0}")
            };
            radius = radius.child(
                ui::segment(
                    SharedString::from(format!("corr-radius-{k}")),
                    &t,
                    c.radius_mm == r,
                )
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.set_corr_radius(r, cx)),
                ),
            );
        }
        let mut clean = ui::segmented();
        let now = c.clean;
        let has_motion = !c.motion.is_empty();
        let mut options = vec![
            (
                "corr-clean-gs",
                self.tr("全脑信号", "GLOBAL"),
                now.global,
                Clean {
                    global: !now.global,
                    ..now
                },
            ),
            (
                "corr-clean-band",
                self.tr("带通", "BAND"),
                now.bandpass,
                Clean {
                    bandpass: !now.bandpass,
                    ..now
                },
            ),
        ];
        if has_motion {
            options.push((
                "corr-clean-motion",
                self.tr("运动", "MOTION"),
                now.motion,
                Clean {
                    motion: !now.motion,
                    ..now
                },
            ));
        }
        for (id, t, on, next) in options {
            clean = clean.child(ui::segment(id, t, on).on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| this.set_corr_clean(next, cx)),
            ));
        }
        let status = c.status().or_else(|| c.error.clone());
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(div().mx(px(14.0)).h(px(1.0)).bg(line(0.08)))
                .child(run)
                .child(row("seed r").child(radius.flex_1()))
                .child(row("clean").child(clean.flex_1()))
                .child(
                    row("align").child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.0))
                            .text_color(c_(TEXT_3))
                            .child(self.corr_align()),
                    ),
                )
                .when_some(status, |d, s| {
                    d.child(row("").child(ui::mono(s, 10.0).text_color(c_(TEXT_3))))
                }),
        )
    }

    /// The navigator's CORR row (anatomical images with runs).
    pub(crate) fn corr_nav_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.corr_offered() && !(self.corr.is_some() && !self.corr_on_self()) {
            return None;
        }
        let on = self.corr.is_some();
        let runs = self.corr_runs();
        let label = self
            .corr
            .as_ref()
            .map(|c| c.label.clone())
            .or_else(|| runs.first().map(|p| run_label(p)))
            .unwrap_or_default();
        let status = self
            .corr
            .as_ref()
            .and_then(|c| c.status().or_else(|| c.error.clone()));
        let name = format!("instacorr · {}", status.unwrap_or(label)); // i18n: data
        Some(
            div().child(
                div()
                    .h(px(30.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(line(if on { 0.24 } else { 0.08 }))
                    .child(
                        ui::mono("corr", 9.0)
                            .w(px(30.0))
                            .flex_none()
                            .text_color(c_(TEXT_4)),
                    )
                    .child(
                        ui::hit("laid-corr")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .cursor_pointer()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.0))
                                    .text_color(c_(if on { TEXT } else { TEXT_4 }))
                                    .child(name),
                            )
                            .child(
                                ui::mono(if on { "×" } else { "+" }, 10.0)
                                    .flex_none()
                                    .text_color(c_(TEXT_3)),
                            )
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_corr(cx)),
                            ),
                    )
                    .when(on && runs.len() > 1, |d| {
                        d.child(
                            ui::hit("laid-corr-run")
                                .size(px(20.0))
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(line(0.08)))
                                .child(ui::mono("▾", 9.0).text_color(c_(TEXT_3)))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.next_corr_run(cx)
                                })),
                        )
                    }),
            ),
        )
    }
}

fn c_(v: u32) -> gpui::Rgba {
    gpui::rgb(v)
}

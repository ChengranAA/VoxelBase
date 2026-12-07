//! 4D sample mode: timeline, frame / mean / tSNR / sample-mean display,
//! the voxel time course and the laminar profile of sampled frames.

use std::sync::mpsc::Receiver;

use super::*;
use vb_app::series::{self, Series};
use vb_core::{Volume, Voxel};
use vb_store::MemoryPyramid;

/// Sample mean and baseline mean.
pub(crate) type MeanPair = (Volume<f32>, Volume<f32>);
/// (sample generation, sample mean, baseline mean).
pub(crate) type Means = (u64, Arc<Volume<f32>>, Arc<Volume<f32>>);

/// What the views show of the series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Show {
    Frame,
    Mean,
    Tsnr,
    SampleMean,
    /// The run's single-band reference (`_sbref`), when there is one.
    Sbref,
}

/// The run's `_sbref` image beside it, on the run's grid.
fn find_sbref(series: &Series) -> Option<Arc<Volume<f32>>> {
    let dir = series.source.parent()?;
    let file = series.source.file_name()?.to_string_lossy().to_string();
    let stem = file.split('.').next()?;
    let (base, _) = stem.rsplit_once('_')?;
    // The reference has no desc-/space- of its own in raw BIDS.
    let want = format!("{base}_sbref");
    let path = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().split('.').next() == Some(want.as_str()))
        })?;
    let v = vb_app::volumes::read_frame(&path, 0).ok()?;
    (v.dims == series.dims).then(|| Arc::new(v))
}

pub(crate) struct FourD {
    pub series: Arc<Series>,
    /// SAMPLE (timeline, profiles) or SEGMENT (the usual tools).
    pub sample_mode: bool,
    pub show: Show,
    pub frame: usize,
    pub sample: Vec<bool>,
    pub playing: bool,
    pub fps: f64,
    /// Time course at a voxel.
    pub course: Option<(Voxel, Vec<f32>)>,
    pub radius_mm: f64,
    /// Bumped when the sample changes.
    pub sample_gen: u64,
    /// (sample gen, sample mean, baseline mean).
    pub means: Option<Means>,
    pub means_job: Option<(u64, Receiver<MeanPair>)>,
    /// Timeline drag: first frame and whether it adds or removes.
    pub drag: Option<(usize, bool)>,
    pub hover: ui::DotHover,
    /// The FRAME / MEAN / TSNR / SAMPLE MEAN menu is open.
    pub show_menu: bool,
    /// The run's events and confounds, per frame (F12).
    pub tables: vb_app::tables::RunTables,
    /// The time drawer (GRID / TRACE / CARPET), when open.
    pub drawer: super::drawer::Drawer,
    /// The single-band reference, a choice of underlay.
    pub sbref: Option<Arc<Volume<f32>>>,
    /// The FD's card (where it came from) is open (board FDSource 03).
    pub fd_card: bool,
    /// The PROC run the FD came from, when opened from PROC's QC.
    pub fd_prov: Option<FdProv>,
    /// Windows set by hand (board WindowLevel 05 A): [0] for the frames
    /// (kept from frame to frame), [1] for the mean, tSNR and the like.
    pub windows: [Option<(f32, f32)>; 2],
}

/// The PROC run a QC result came from (board FDSource 03): its folder,
/// the ffs commit and the recipe, as the run's record has them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct FdProv {
    pub folder: String,
    pub commit: Option<String>,
    pub recipe: Option<String>,
}

/// The folded timeline of a 4D image while segmenting.
pub(crate) const TIMELINE_FOLDED_H: f64 = 40.0;
/// Timeline padding and its first row: the dots start below them.
const PAD_X: f32 = 14.0;
const PAD_Y: f32 = 12.0;
const ROW_H: f32 = 24.0;
const ROW_GAP: f32 = 10.0;
const CONTROLS_GAP: f32 = 6.0;
const STACK_CONTROLS_BELOW: f32 = 400.0;

fn controls_height(width: f32) -> f32 {
    if width < STACK_CONTROLS_BELOW {
        2.0 * ROW_H + CONTROLS_GAP
    } else {
        ROW_H
    }
}

/// Height of the sample-mode timeline `width` logical px wide: padding,
/// the first row, and as many rows of dots as `frames` need.
pub(crate) fn timeline_height(width: f64, frames: usize, tables: usize) -> f64 {
    let per_row = ((width - 2.0 * PAD_X as f64) / PITCH as f64)
        .floor()
        .max(1.0) as usize;
    let rows = frames.div_ceil(per_row).max(1);
    // Each table row repeats the frames' rows, a row gap apart.
    let extra = tables as f64 * (rows as f64 * PITCH as f64 + ROW_GAP as f64);
    (2.0 * PAD_Y + controls_height(width as f32) + ROW_GAP) as f64
        + rows as f64 * PITCH as f64
        + extra
}

const DOT: f32 = 5.0;
const PITCH: f32 = 7.0;

impl FourD {
    pub fn new(series: Arc<Series>) -> Self {
        let n = series.frames;
        let sbref = find_sbref(&series);
        Self {
            sbref,
            series,
            sample_mode: true,
            show: Show::Mean,
            frame: 0,
            sample: vec![false; n],
            playing: false,
            fps: 8.0,
            course: None,
            radius_mm: 6.0,
            sample_gen: 0,
            means: None,
            means_job: None,
            drag: None,
            hover: ui::DotHover::default(),
            show_menu: false,
            tables: Default::default(),
            drawer: Default::default(),
            fd_card: false,
            fd_prov: None,
            windows: [None, None],
        }
    }

    /// Dot rows the run's tables add under the frames (events, FD).
    pub fn table_rows(&self) -> usize {
        self.tables.events.is_some() as usize + self.tables.fd.is_some() as usize
    }

    fn sampled(&self) -> Vec<usize> {
        (0..self.sample.len()).filter(|&t| self.sample[t]).collect()
    }

    pub(super) fn suspend_input(&mut self) {
        self.playing = false;
        self.drag = None;
        self.hover.set(None);
        self.show_menu = false;
    }
}

impl VoxelBase {
    /// A window set (or back to automatic) on a 4D run: kept for the
    /// frames or for the mean, by what is shown (WindowLevel 05 A).
    pub(crate) fn fourd_keep_window(&mut self) {
        let (w, set) = self.viewer.window_of(false);
        if let Some(f) = &mut self.fourd {
            f.windows[usize::from(f.show != Show::Frame)] = set.then_some(w);
        }
    }

    /// Put the chosen image (frame, mean, tSNR, sample mean) into the views.
    pub(crate) fn fourd_apply(&mut self, rewindow: bool) {
        let Some(f) = &self.fourd else { return };
        let vol = match f.show {
            Show::Frame => match f.series.frame(f.frame) {
                Ok(v) => v,
                Err(_) => return,
            },
            Show::Mean => f.series.mean.clone(),
            Show::Tsnr => f.series.tsnr.clone(),
            Show::Sbref => match &f.sbref {
                Some(v) => (**v).clone(),
                None => f.series.mean.clone(),
            },
            Show::SampleMean => match &f.means {
                Some((g, s, _)) if *g == f.sample_gen => (**s).clone(),
                _ => f.series.mean.clone(),
            },
        };
        if rewindow {
            let keep = f.windows[usize::from(f.show != Show::Frame)];
            self.viewer.new_auto_window(vb_app::auto_window(&vol), keep);
        }
        let pyr = Arc::new(MemoryPyramid::from_volume(vol));
        self.viewer.set_intensity(pyr);
        self.dirty = true;
    }

    pub(crate) fn fourd_set_frame(&mut self, t: usize) {
        let Some(f) = &mut self.fourd else { return };
        f.frame = t.min(f.series.frames - 1);
        let switch = f.show != Show::Frame;
        f.show = Show::Frame;
        self.fourd_apply(switch);
    }

    /// FD in the legend: its source, then the frame that moved most, lit
    /// above 0.5 mm, a click goes there (boards MaskFD 04 A, FDSource 01
    /// A). The source switches with a click when the run has both; `fd`
    /// opens where it came from (FDSource 03).
    fn fd_peak_chip(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(f) = &self.fourd else {
            return div().into_any_element();
        };
        let word = vb_app::tables::RunTables::fd_source_word(&f.tables.fd_from);
        let both = f.tables.fd_alt.is_some();
        let head = ui::probe_button(div(), "timeline-fd-card")
            .id("timeline-fd-card")
            .px(px(3.0))
            .cursor_pointer()
            .text_color(if f.fd_card { c(TEXT) } else { c(TEXT_3) })
            .hover(|s| s.text_color(c(TEXT)))
            .child(ui::mono("fd", 10.0))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(f) = &mut this.fourd {
                    f.fd_card = !f.fd_card;
                }
                cx.notify();
            }));
        let source = ui::probe_button(div(), "timeline-fd-source")
            .id("timeline-fd-source")
            .px(px(3.0))
            .text_color(c(TEXT_3))
            .child(ui::mono(format!("· {word}"), 10.0))
            .when(both, |d| {
                let other = f.tables.fd_alt.as_ref().map_or("", |a| {
                    vb_app::tables::RunTables::fd_source_word(&a.from)
                });
                let tip = format!(
                    "{} {other}",
                    self.tr("点一下换成", "Click to switch to")
                );
                d.cursor_pointer()
                    .hover(|s| s.text_color(c(TEXT)))
                    .tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.clone().into(), "".into())).into())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(f) = &mut this.fourd
                            && f.tables.switch_fd()
                        {
                            this.dirty = true;
                        }
                        cx.notify();
                    }))
            });
        let peak = f.tables.fd.as_deref().and_then(vb_app::tables::fd_peak);
        let peak = peak.map(|(k, v)| {
            let lit = v > 0.5;
            let tip = format!(
                "{} · {} {:.3} mm",
                self.tr("FD 最大的一帧，点一下跳过去", "The frame with the largest FD: click to go there"),
                k + 1,
                v,
            );
            ui::probe_button(div(), "timeline-fd-peak")
                .id("timeline-fd-peak")
                .px(px(3.0))
                .cursor_pointer()
                .text_color(if lit { c(TEXT) } else { c(TEXT_3) })
                .hover(|s| s.text_color(c(TEXT)))
                .child(ui::mono(format!("↑ {} · {v:.2}", k + 1), 10.0))
                .tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.clone().into(), "".into())).into())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.fourd_set_frame(k);
                    cx.notify();
                }))
        });
        // Each word keeps 3 px either side (the lint's room for text in
        // a button), so they need no gap between them.
        div()
            .flex()
            .flex_none()
            .items_center()
            .child(head)
            .child(source)
            .children(peak)
            .into_any_element()
    }

    /// Where the FD came from (board FDSource 03): source and file, the
    /// PROC run when opened from its QC, how it was computed, its rows.
    fn fd_card(&self) -> Option<Vec<(&'static str, String)>> {
        let f = self.fourd.as_ref().filter(|f| f.fd_card)?;
        let t = &f.tables;
        let fd = t.fd.as_ref()?;
        let proc = t.fd_from == "proc";
        let file = t
            .fd_file
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let word = vb_app::tables::RunTables::fd_source_word(&t.fd_from);
        let mut rows = vec![("SOURCE", format!("{} · {file}", word.to_uppercase()))];
        if let Some(p) = f.fd_prov.as_ref().filter(|_| proc) {
            rows.push(("RUN", p.folder.clone()));
            if let Some(cm) = &p.commit {
                rows.push(("FFS", cm.clone()));
            }
            if let Some(r) = &p.recipe {
                rows.push(("RECIPE", r.clone()));
            }
        }
        rows.push((
            "FD",
            if proc {
                self.tr(
                    "Power FD · 半径 50 mm · 3dvolreg 6 参数",
                    "Power FD · 50 mm radius · 3dvolreg's 6 parameters",
                )
                .to_string()
            } else {
                self.tr(
                    "fMRIPrep 的 framewise_displacement 列",
                    "fMRIPrep's framewise_displacement column",
                )
                .to_string()
            },
        ));
        let n = fd.len();
        rows.push((
            "ROWS",
            if vb_app::i18n::english() {
                format!("{n} = {n} volumes")
            } else {
                format!("{n} = {n} 帧")
            },
        ));
        Some(rows)
    }

    pub(crate) fn fourd_show(&mut self, show: Show) {
        if let Some(f) = &mut self.fourd {
            f.show = show;
        }
        self.fourd_apply(true);
    }

    pub(crate) fn fourd_toggle_sample(&mut self, t: usize, on: Option<bool>) {
        let Some(f) = &mut self.fourd else { return };
        if let Some(s) = f.sample.get_mut(t) {
            *s = on.unwrap_or(!*s);
            f.sample_gen += 1;
        }
    }

    pub(crate) fn fourd_play(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &mut self.fourd else { return };
        f.playing = !f.playing;
        if !f.playing {
            return;
        }
        let ms = (1000.0 / f.fps) as u64;
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await;
                let go = this.update(cx, |this: &mut VoxelBase, cx| {
                    let Some(f) = &this.fourd else { return false };
                    if !f.playing {
                        return false;
                    }
                    let next = (f.frame + 1) % f.series.frames;
                    this.fourd_set_frame(next);
                    cx.notify();
                    true
                });
                if !matches!(go, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Per frame: the time course at the crosshair; the sample / baseline
    /// means (worker) when the sample changed.
    pub(crate) fn fourd_update(&mut self, cx: &mut Context<Self>) {
        let voxel = self.viewer.cursor_voxel();
        let Some(f) = &mut self.fourd else { return };
        if let Some(v) = voxel
            && f.course.as_ref().is_none_or(|(c, _)| *c != v)
            && let Ok(tc) = f.series.time_course(v)
        {
            f.course = Some((v, tc));
        }
        // Finished means?
        if let Some((g, rx)) = &f.means_job
            && let Ok((s, b)) = rx.try_recv()
        {
            f.means = Some((*g, Arc::new(s), Arc::new(b)));
            f.means_job = None;
            if f.show == Show::SampleMean {
                self.fourd_apply(false);
            }
            return;
        }
        let f = self.fourd.as_mut().unwrap();
        let fresh = f.means.as_ref().is_some_and(|(g, ..)| *g == f.sample_gen);
        let running = f
            .means_job
            .as_ref()
            .is_some_and(|(g, _)| *g == f.sample_gen);
        if !fresh && !running && f.sample.iter().any(|&s| s) {
            let (series, sampled, generation) = (f.series.clone(), f.sampled(), f.sample_gen);
            let base = series.baseline_frames(&f.sample);
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                if let (Ok(s), Ok(b)) = (series.mean_of(&sampled), series.mean_of(&base)) {
                    let _ = tx.send((s, b));
                }
            });
            f.means_job = Some((generation, rx));
            // Poll until done.
            cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(60))
                        .await;
                    let more = this.update(cx, |this: &mut VoxelBase, cx| {
                        cx.notify();
                        this.fourd.as_ref().is_some_and(|f| f.means_job.is_some())
                    });
                    if !matches!(more, Ok(true)) {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    /// Keys in a 4D document. Returns true if used.
    pub(crate) fn fourd_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(f) = &self.fourd else { return false };
        if !f.sample_mode
            || e.keystroke.modifiers.alt
            || e.keystroke.modifiers.control
            || e.keystroke.modifiers.platform
        {
            return false;
        }
        let t = f.frame;
        match e.keystroke.key.as_str() {
            "left" => self.fourd_set_frame(t.saturating_sub(1)),
            "right" => self.fourd_set_frame(t + 1),
            "enter" => self.fourd_play(cx),
            // Board TimeDrawer: , . step frames, ⇧C opens CARPET.
            "," => self.fourd_set_frame(t.saturating_sub(1)),
            "." => self.fourd_set_frame(t + 1),
            "c" if e.keystroke.modifiers.shift => {
                self.set_drawer(Some(super::drawer::Page::Carpet), cx)
            }
            "C" => self.set_drawer(Some(super::drawer::Page::Carpet), cx),
            "s" => self.fourd_toggle_sample(t, None),
            _ => return false,
        }
        true
    }

    fn timeline_index(&self, layout: &Layout, pos: gpui::Point<gpui::Pixels>) -> Option<usize> {
        let f = self.fourd.as_ref()?;
        let s = self.scale as f32;
        let r = layout.timeline;
        let x0 = r.x as f32 / s + PAD_X;
        let y0 = r.y as f32 / s + PAD_Y + controls_height(r.w as f32 / s) + ROW_GAP;
        let per_row = (((r.w as f32 / s) - 2.0 * PAD_X) / PITCH).floor().max(1.0) as usize;
        let cx = ((f32::from(pos.x) - x0) / PITCH).floor();
        let cy = ((f32::from(pos.y) - y0) / PITCH).floor();
        if cx < 0.0 || cy < 0.0 || cx as usize >= per_row {
            return None;
        }
        let i = cy as usize * per_row + cx as usize;
        (i < f.series.frames).then_some(i)
    }

    /// The timeline strip under the views. At rest: play, the frame and
    /// the dots. Time, legend and keys appear on hover; the display
    /// (frame / mean / tSNR / sample mean) is a menu by the frame number.
    /// SEGMENT folds it into one line; SAMPLE › unfolds it.
    pub(crate) fn timeline(&self, layout: &Layout, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.fourd.as_ref()?;
        if f.drawer.page.is_some() {
            return self.drawer_view(layout, cx);
        }
        let s = self.scale as f32;
        let r = layout.timeline;
        let n = f.series.frames;
        let width = r.w as f32 / s;
        let place = |d: Stateful<Div>| {
            d.absolute()
                .left(px(r.x as f32 / s))
                .top(px(r.y as f32 / s))
                .w(px(r.w as f32 / s))
                .h(px(r.h as f32 / s))
                .map(|timeline| ui::probe(timeline, ui::Probe::Panel, "timeline"))
        };
        let chip = |id: &'static str, t: &'static str| {
            ui::probe_button(div(), id)
                .id(id)
                .flex_none()
                .h(px(24.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(line(0.14))
                .cursor_pointer()
                .hover(|s| s.bg(line(0.06)).border_color(line(0.28)))
                .text_color(c(TEXT_2))
                .child(ui::mono(t, 10.0))
        };
        if !f.sample_mode {
            return Some(
                place(ui::glass(8.0).id("timeline"))
                    .px(px(PAD_X))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .occlude()
                    .child(ui::mono("4d", 10.0).text_color(c(TEXT_3)))
                    .child(ui::dots(format!("{}", f.frame + 1), 16.0).text_color(c(TEXT)))
                    .child(ui::mono(format!("/ {n}"), 10.0).text_color(c(TEXT_4)))
                    .child(div().flex_1())
                    .child(chip("to-sample", "sample ›").on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            if let Some(f) = &mut this.fourd {
                                f.sample_mode = true;
                            }
                            this.dirty = true;
                            cx.notify();
                        },
                    )))
                    .into_any_element(),
            );
        }
        let per_row = (((r.w as f32 / s) - 2.0 * PAD_X) / PITCH).floor().max(1.0) as usize;
        let secs = f.frame as f64 * f.series.tr;
        let (frame, sample, spikes) = (f.frame, f.sample.clone(), f.series.spikes.clone());
        let n_sample = sample.iter().filter(|&&x| x).count();
        let track = vb_app::dots::DotField::cells(
            sample.iter().take(n).enumerate().map(|(t, &in_sample)| {
                if spikes.contains(&t) {
                    vb_app::dots::Ink::Live
                } else if in_sample {
                    vb_app::dots::ON
                } else {
                    vb_app::dots::OFF
                }
            }),
            per_row,
        )
        .with_ring(Some(frame));
        let dots = f
            .hover
            .draw(track, 1.55, self.motion.reduced)
            .dot(DOT)
            .pitch(PITCH)
            .size(per_row as f32 * PITCH, n.div_ceil(per_row) as f32 * PITCH);
        // The run's tables, one dot row each under the frames: task
        // conditions in the chart colours, framewise displacement as
        // brightness (red above 0.5 mm).
        let rows_n = n.div_ceil(per_row) as f32;
        let table_field = |ink: Vec<vb_app::dots::Ink>, id: &'static str| {
            ui::probe(div(), ui::Probe::Region, id).flex_none().child(
                ui::field(vb_app::dots::DotField::cells(ink, per_row))
                    .dot(DOT)
                    .pitch(PITCH)
                    .size(per_row as f32 * PITCH, rows_n * PITCH),
            )
        };
        let events_row = f.tables.events.as_ref().map(|ev| {
            table_field(
                ev.iter()
                    .take(n)
                    .map(|&c| match c {
                        0 => vb_app::dots::OFF,
                        c => vb_app::dots::Ink::Data(
                            vb_app::tables::CONDITION_COLORS[(c as usize - 1).min(3)],
                        ),
                    })
                    .collect(),
                "timeline-events",
            )
        });
        let fd_row = f.tables.fd.as_ref().map(|fd| {
            table_field(
                fd.iter()
                    .take(n)
                    .map(|&v| {
                        if v > 0.5 {
                            vb_app::dots::Ink::Live
                        } else {
                            vb_app::dots::Ink::Paper(0.2 + 0.8 * (v / 0.5).clamp(0.0, 1.0))
                        }
                    })
                    .collect(),
                "timeline-fd",
            )
        });
        let show_name = |sh: Show| match sh {
            Show::Frame => "frame",
            Show::Mean => "mean",
            Show::Tsnr => "tsnr",
            Show::SampleMean => "sample mean",
            Show::Sbref => "sbref",
        };
        let hover = |d: Div| d.opacity(0.0).group_hover("timeline", |s| s.opacity(1.0));
        let lay = *layout;
        let menu = f.show_menu.then(|| {
            // Opens upwards from the display chip, over the views' margin.
            ui::probe(div(), ui::Probe::Panel, "display-menu")
                .absolute()
                .bottom(px(r.h as f32 / s - PAD_Y + 4.0))
                .left(px(if width < STACK_CONTROLS_BELOW {
                    PAD_X
                } else {
                    PAD_X + 120.0
                }))
                .p(px(4.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .rounded(px(6.0))
                .bg(c(ui::FROSTED))
                .border_1()
                .border_color(line(0.14))
                .children(
                    [
                        Show::Frame,
                        Show::Mean,
                        Show::Tsnr,
                        Show::SampleMean,
                        Show::Sbref,
                    ]
                    .into_iter()
                    .filter(|sh| *sh != Show::Sbref || f.sbref.is_some())
                    .map(|sh| {
                        let on = f.show == sh;
                        ui::hit(SharedId(format!("show-{}", show_name(sh))))
                            .h(px(26.0))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .when(on, |d| d.bg(c(TEXT)).text_color(c(INK)))
                            .when(!on, |d| d.text_color(c(TEXT_2)).hover(|s| s.bg(line(0.08))))
                            .child(ui::mono(show_name(sh), 10.0))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.fourd_show(sh);
                                if let Some(f) = &mut this.fourd {
                                    f.show_menu = false;
                                }
                                cx.notify();
                            }))
                    }),
                )
        });
        let fd_card = self.fd_card().map(|rows| {
            // Opens upwards from the legend, at the timeline's right.
            ui::probe(div(), ui::Probe::Panel, "fd-card")
                .absolute()
                .bottom(px(r.h as f32 / s - PAD_Y + 4.0))
                .right(px(PAD_X))
                .max_w(px((r.w as f32 / s - 2.0 * PAD_X).max(120.0)))
                .p(px(10.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .rounded(px(6.0))
                .bg(c(ui::FROSTED))
                .border_1()
                .border_color(line(0.14))
                .children(rows.into_iter().enumerate().map(|(k, (key, v))| {
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(12.0))
                        .child(ui::mono(key, 9.0).w(px(54.0)).flex_none().text_color(c(TEXT_4)))
                        .child(
                            ui::mono(v, 10.0)
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_color(if k == 0 { c(TEXT) } else { c(TEXT_2) }),
                        )
                }))
        });
        let row = || {
            div()
                .h(px(ROW_H))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(10.0))
        };
        let playback = row()
            .child(
                ui::hit("play")
                    .flex_none()
                    .size(px(24.0))
                    .rounded(px(12.0))
                    .bg(c(TEXT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_color(c(INK))
                    .child(
                        div()
                            .text_size(px(9.0))
                            .child(if f.playing { "❚❚" } else { "▶" }),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.fourd_play(cx))),
            )
            .child(ui::dots(format!("{}", f.frame + 1), 18.0).text_color(c(TEXT)))
            .child(ui::mono(format!("/ {n}"), 10.0).text_color(c(TEXT_4)))
            .when(width >= 765.0, |row| {
                row.child(hover(
                    ui::mono(
                        format!(
                            "{}:{:02} · tr {:.1} s · {:.0} fps",
                            (secs / 60.0) as u32,
                            secs as u32 % 60,
                            f.series.tr,
                            f.fps
                        ),
                        10.0,
                    )
                    .text_color(c(TEXT_4)),
                ))
            });
        let fd_chip = f.tables.fd.is_some().then(|| self.fd_peak_chip(cx));
        let controls = |row: Div, fd_chip: Option<AnyElement>| {
            row.child(
                chip("show-menu", show_name(f.show))
                    .child(div().text_size(px(8.0)).child("▾"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(f) = &mut this.fourd {
                            f.show_menu = !f.show_menu;
                        }
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .when(width >= 545.0, |row| {
                row.child(
                    // The legend gives way, never the chips after it
                    // (issue #26): it shrinks, condition names fading in
                    // what is left, and what still does not fit is cut
                    // (a Clip: cut on purpose).
                    ui::probe(div(), ui::Probe::Region, "timeline-legend")
                        .flex()
                        .flex_shrink(1.0)
                        .min_w_0()
                        .child(
                    ui::probe(div(), ui::Probe::Clip, "timeline-legend-cut")
                        .flex()
                        .min_w_0()
                        .overflow_hidden()
                        .items_center()
                        .gap(px(14.0))
                        .text_color(c(TEXT_3))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(ui::dot(c(TEXT), 5.0))
                                .child(ui::mono(format!("in sample {n_sample}"), 10.0)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(ui::dot(c(LIVE), 5.0))
                                .child(ui::mono(format!("spike {}", f.series.spikes.len()), 10.0)),
                        )
                        .children(
                            f.tables
                                .conditions
                                .iter()
                                .zip(vb_app::tables::short_names(&f.tables.conditions))
                                .take(if width >= 1000.0 { 4 } else { 0 })
                                .enumerate()
                                .map(|(k, (full, name))| {
                                    // A long condition name fades in its
                                    // own room (names.md F3).
                                    div()
                                        .flex()
                                        .flex_shrink(1.0)
                                        .min_w(px(24.0))
                                        .items_center()
                                        .gap(px(6.0))
                                        .max_w(px(112.0))
                                        .child(ui::dot(c(vb_app::tables::CONDITION_COLORS[k]), 5.0))
                                        .child(ui::faded(
                                            format!("track-condition-{k}"),
                                            ui::mono(name.clone(), 10.0),
                                            ui::need_mono(name.clone(), 10.0),
                                            full.clone(),
                                            c(ui::FROSTED),
                                        ))
                                }),
                        )
                        .when(width >= 870.0 && f.tables.conditions.is_empty(), |legend| {
                            legend.child(hover(ui::mono("⇧drag add", 10.0)))
                        }),
                        ),
                )
            })
            // FD after the legend, not in it: the legend gives way, the
            // FD words never do.
            .when_some(fd_chip.filter(|_| width >= 700.0), |row, chip| row.child(chip))
            .child(chip("drawer-open", "drawer ▴").flex_none().on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.set_drawer(Some(super::drawer::Page::Grid), cx);
                },
            )))
            .child(chip("to-segment", "segment").flex_none().on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    if let Some(f) = &mut this.fourd {
                        f.sample_mode = false;
                        f.drawer.page = None;
                        f.show_menu = false;
                        f.hover.set(None);
                    }
                    this.dirty = true;
                    cx.notify();
                },
            )))
        };
        let header = if width < STACK_CONTROLS_BELOW {
            div()
                .flex()
                .flex_col()
                .gap(px(CONTROLS_GAP))
                .child(playback)
                .child(controls(row(), fd_chip))
        } else {
            controls(playback, fd_chip)
        };
        Some(
            place(ui::glass(8.0).id("timeline"))
                .group("timeline")
                .px(px(PAD_X))
                .pt(px(PAD_Y))
                .flex()
                .flex_col()
                .gap(px(ROW_GAP))
                .occlude()
                .child(header.flex_none())
                .child(
                    div()
                        .map(|d| ui::probe(d, ui::Probe::Region, "timeline-dots"))
                        .id("timeline-dots")
                        .child(dots)
                        .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                            if !inside
                                && let Some(f) = &mut this.fourd
                                && f.hover.set(None)
                            {
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                let Some(t) = this.timeline_index(&lay, e.position) else {
                                    return;
                                };
                                if e.modifiers.shift {
                                    let on = !this.fourd.as_ref().is_some_and(|f| f.sample[t]);
                                    this.fourd_toggle_sample(t, Some(on));
                                    if let Some(f) = &mut this.fourd {
                                        f.drag = Some((t, on));
                                    }
                                } else {
                                    this.fourd_set_frame(t);
                                }
                                cx.notify();
                            }),
                        )
                        .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                            let target = this.timeline_index(&lay, e.position);
                            if let Some(f) = &mut this.fourd
                                && f.hover.set(target)
                            {
                                cx.notify();
                            }
                            let Some((_, on)) = this.fourd.as_ref().and_then(|f| f.drag) else {
                                return;
                            };
                            if e.pressed_button != Some(MouseButton::Left) {
                                if let Some(f) = &mut this.fourd {
                                    f.drag = None;
                                }
                                return;
                            }
                            if let Some(t) = target {
                                let (a, b) = {
                                    let from = this.fourd.as_ref().unwrap().drag.unwrap().0;
                                    (from.min(t), from.max(t))
                                };
                                for k in a..=b {
                                    this.fourd_toggle_sample(k, Some(on));
                                }
                                cx.notify();
                            }
                        })),
                )
                .children(events_row)
                .children(fd_row)
                .children(menu)
                .children(fd_card)
                .into_any_element(),
        )
    }

    /// 09 · Time course at the crosshair.
    pub(crate) fn course_card(&self) -> Option<Div> {
        let f = self.fourd.as_ref()?;
        let (v, tc) = f.course.as_ref()?;
        let n = tc.len();
        let mean = f.series.mean.get(*v);
        let tsnr = f.series.tsnr.get(*v);
        let now = tc[f.frame.min(n - 1)];
        let delta = if mean.abs() > 1e-6 {
            (now - mean) / mean * 100.0
        } else {
            0.0
        };
        // A dot sparkline (DotField::plot): one column per frame or group of
        // frames, DVARS spikes red, the current frame a larger dot.
        let (pitch, rows) = (4.0, 22);
        let cols = n.min(((vb_app::chrome::INSPECTOR_W as f32 - 28.0) / pitch) as usize);
        let spikes = &f.series.spikes;
        let mut field = vb_app::dots::DotField::plot(tc, cols, rows, |t| {
            if spikes.contains(&t) {
                vb_app::dots::Ink::Live
            } else {
                vb_app::dots::Ink::Paper(1.0)
            }
        });
        let now_col = (f.frame * cols / n.max(1)).min(cols.saturating_sub(1));
        let knob = (0..rows)
            .map(|r| r * cols + now_col)
            .find(|&k| field.ink[k].visible());
        field = field.with_knob(knob);
        let plot = ui::probe(div(), ui::Probe::Region, "course-plot")
            .child(ui::field(field).dot(2.5).pitch(pitch).knob(5.0));
        let stat = |k: &'static str, val: String| {
            div()
                .flex()
                .gap(px(6.0))
                .child(ui::mono(k, 10.0).text_color(c(TEXT_3)))
                .child(div().font_family(ui::MONO).text_size(px(11.0)).child(val))
        };
        Some(
            ui::card()
                .child(ui::section_head(
                    "time course",
                    Some(
                        ui::mono(format!("voxel {} {} {}", v[0], v[1], v[2]), 10.0)
                            .text_color(c(TEXT_3))
                            .into_any_element(),
                    ),
                ))
                .child(
                    div()
                        .px(px(14.0))
                        .pb(px(12.0))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(
                            div()
                                .pb(px(4.0))
                                .border_b_1()
                                .border_color(line(0.10))
                                .child(plot),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(16.0))
                                .child(stat("mean", format!("{mean:.0}")))
                                .child(stat("tsnr", format!("{tsnr:.1}")))
                                .child(stat("Δ", format!("{delta:+.1}%"))),
                        ),
                ),
        )
    }

    /// 10 · Laminar profile of the sampled frames around the crosshair.
    pub(crate) fn profile_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        let f = self.fourd.as_ref()?;
        let n_sample = f.sample.iter().filter(|&&x| x).count();
        let mut body = div()
            .px(px(14.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(10.0));
        let field = self.viewer.layer_field();
        let means = f.means.as_ref().filter(|(g, ..)| *g == f.sample_gen);
        let note = |t: &str| {
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(c(TEXT_2))
                .child(ui::prose(t))
        };
        body = body.child(note(self.tr("在当前分割的分层上按深度采样：区域 = 十字线附近的灰质，对比 = 采样帧 vs 其余帧（去掉 DVARS 尖峰）。", "Sample cortical depth in gray matter near the crosshair. Compare selected frames with the rest, excluding DVARS spikes.")));
        let mut profile = None;
        match (field, means) {
            (None, _) if self.layers_progress().is_some() => {
                body = body.child(ui::mono("computing layers…", 10.0))
            }
            (None, _) => {
                body = body
                    .child(note(
                        self.tr("需要皮层分层：在均值图上画好 CSF/WM 边界与灰质后打开分层（Y）。", "Draw CSF/WM boundaries and gray matter on the mean image, then enable layers (Y)."),
                    ))
                    .child(
                        ui::raised("profile-layers", 4.0)
                            .h(px(30.0))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .child(ui::mono("turn on layers  y", 10.0))
                            .on_click(Self::act(cx, |v| v.toggle_layers())),
                    );
            }
            (Some(_), None) if n_sample == 0 => {
                body = body.child(note(self.tr(
                    "在时间轴上 ⇧ 点击或拖动选择要采样的帧。",
                    "Shift-click or drag on the timeline to select sample frames.",
                )))
            }
            (Some(_), None) => {
                body = body.child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .items_center()
                        .child(ui::waiting_dots(5, 4.0, 3.0, self.motion.ambient))
                        .child(ui::mono("averaging frames", 10.0)),
                )
            }
            (Some(field), Some(_))
                if series::region_by_layer(
                    field,
                    &f.series.affine,
                    self.viewer.cursor,
                    f.radius_mm,
                )
                .iter()
                .all(Vec::is_empty) =>
            {
                body = body.child(note(
                    self.tr("十字线附近没有灰质分层：把十字线移到皮层上，或加大区域。", "No layered gray matter near the crosshair. Move it onto the cortex or enlarge the region."),
                ));
            }
            (Some(field), Some((_, s, b))) => {
                let region = series::region_by_layer(
                    field,
                    &f.series.affine,
                    self.viewer.cursor,
                    f.radius_mm,
                );
                let p = series::laminar_profile(s, b, &region);
                let maxabs = p.iter().map(|l| l.psc.abs()).fold(1e-9, f64::max);
                let ramp = LAYER_RAMP;
                for l in p.iter().rev() {
                    let k = ((l.layer - 1) as usize * (ramp.len() - 1)) / (p.len() - 1).max(1);
                    let name = if l.layer == 1 {
                        "wm 1".to_string()
                    } else if l.layer as usize == p.len() {
                        format!("csf {}", l.layer)
                    } else {
                        format!("{}", l.layer)
                    };
                    body = body.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(ui::mono(name, 10.0).w(px(40.0)).text_color(c(TEXT_4)))
                            .child(div().size(px(8.0)).rounded(px(2.0)).bg(c(ramp[k])))
                            .child(ui::dot_bar((l.psc.abs() / maxabs) as f32, 16, 6.0))
                            .child(div().flex_1())
                            .child(
                                ui::dots(format!("{:+.2}%", l.psc), 13.0)
                                    .text_color(c(if l.voxels == 0 { TEXT_4 } else { TEXT })),
                            ),
                    );
                }
                profile = Some(p);
            }
        }
        let radius = f.radius_mm;
        let tab = |id: &'static str, label: &'static str, mm: f64| {
            ui::segment(id, label, (radius - mm).abs() < 1e-9).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    let words = ["depth4d".to_string(), "radius".into(), format!("{mm}")];
                    if let Ok(a) = vb_app::ctl::Action::parse(&words) {
                        this.perform_ui(a, cx);
                    }
                },
            ))
        };
        body = body.child(
            ui::segmented()
                .h(px(30.0))
                .child(tab("r6", "6 MM", 6.0))
                .child(tab("r10", "10 MM", 10.0))
                .child(tab("r15", "15 MM", 15.0)),
        );
        let summary = profile.as_ref().map(|p| {
            p.iter()
                .map(|l| format!("L{} {:+.2}%", l.layer, l.psc))
                .collect::<Vec<_>>()
                .join(" · ")
        });
        let btn = |id: &'static str, label: &'static str| {
            ui::raised(id, 4.0)
                .flex_1()
                .h(px(32.0))
                .flex()
                .items_center()
                .justify_center()
                .text_color(c(TEXT))
                .child(ui::mono(label, 10.0))
        };
        body = body.child(
            div()
                .flex()
                .gap(px(6.0))
                .child(
                    btn("export-tsv", "export tsv")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.fourd_export(cx))),
                )
                .child(btn("pin-profile", "pin as note").on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        if let Some(sm) = &summary {
                            this.viewer.add_note(&if vb_app::i18n::english() {
                                format!("Layer profile ({n_sample} frames): {sm}")
                            } else {
                                format!("层剖面（{n_sample} 帧）：{sm}")
                            });
                            this.changed(cx);
                        }
                    },
                ))),
        );
        Some(
            ui::card()
                .child(ui::section_head(
                    "laminar profile",
                    Some(
                        ui::mono(format!("{n_sample} frames"), 10.0)
                            .text_color(c(TEXT))
                            .into_any_element(),
                    ),
                ))
                .child(body),
        )
    }

    /// Per-layer time series of the region to TSV, next to the saves.
    pub(crate) fn fourd_export(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &self.fourd else { return };
        let Some(field) = self.viewer.layer_field() else {
            self.show_toast(
                self.tr("先打开皮层分层（Y）", "Enable cortical layers first (Y).")
                    .into(),
                false,
                cx,
            );
            return;
        };
        let region =
            series::region_by_layer(field, &f.series.affine, self.viewer.cursor, f.radius_mm);
        let (s, sample) = (f.series.clone(), f.sample.clone());
        let stem = self
            .save_path
            .file_name()
            .map(|n| {
                let name = n.to_string_lossy();
                let stem = vb_core::nifti::file_stem(&name).unwrap_or(&name);
                stem.strip_suffix("_dseg").unwrap_or(stem).to_string()
            })
            .unwrap_or_else(|| "series".into());
        let out = self
            .save_path
            .with_file_name(format!("{stem}_desc-laminar_timeseries.tsv"));
        let (tx, rx) = std::sync::mpsc::channel();
        let o2 = out.clone();
        std::thread::spawn(move || {
            let r = series::layer_timeseries(&s, &region)
                .and_then(|t| {
                    if let Some(d) = o2.parent() {
                        std::fs::create_dir_all(d)?;
                    }
                    std::fs::write(&o2, series::timeseries_tsv(&s, &t, &sample))
                })
                .map_err(|e| e.to_string());
            let _ = tx.send(r);
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                if let Ok(r) = rx.try_recv() {
                    let _ = this.update(cx, |this: &mut VoxelBase, cx| match r {
                        Ok(()) => {
                            let done = this.tr("已导出 ", "Exported ");
                            this.show_toast(format!("{done}{}", out.display()), true, cx)
                        }
                        Err(e) => {
                            let failed = this.tr("导出失败：", "Export failed: ");
                            this.show_toast(format!("{failed}{e}"), false, cx)
                        }
                    });
                    break;
                }
            }
        })
        .detach();
        self.show_toast(
            self.tr("正在导出层时间序列…", "Exporting layer time series…")
                .into(),
            true,
            cx,
        );
    }
}

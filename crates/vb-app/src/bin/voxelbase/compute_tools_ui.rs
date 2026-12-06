//! The compute window's TOOLS page (board ComputeTools, ①–⑥ by the
//! recommendations, 2026-12-03) and the scope and verb rows above it
//! (ComputeOpen 04, ComputeWindow 01 C).
//!
//! The scope row says what a tool runs on: the file on the left (FOLLOW),
//! its subject, or the dataset; PROC joins the verb row in front only for
//! a subject or the dataset. Under a verb its picks come first, the other
//! commands folded by group (01 A); a tool opens as a card: READ, the rows
//! that stay, MORE, CMD and RUN (02). One thing runs at a time: PROC and
//! tools share one queue (06). The work is `vb_app::compute::tools`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant; // clock: real

use vb_app::compute::tools::{self, Left, Scope, Tool, ToolToml, Tools, Verb};
use vb_app::compute::{self, env, run, schema};

use super::compute_ui::{Edit, breath, clock_text, hair, head, link, word};
use super::*;

/// A tool waiting or running (06).
pub(crate) struct Job {
    cmd: String,
    argv: Vec<String>,
    out: PathBuf,
    subject: Option<String>,
    /// What the RUNS row says (MOCO · run-1).
    label: String,
    /// The image it was computed on: results are laid on it when it is
    /// still the one on the left (05).
    lay_on: Option<PathBuf>,
    /// The last time the same tool took (a reference, not an estimate).
    last: Option<f64>,
}

struct Live {
    job: Job,
    rx: Receiver<tools::Event>,
    handle: run::Handle,
    since: Instant,
}

#[derive(Default)]
pub(crate) struct ToolsUi {
    pub(crate) tools: Option<Arc<Tools>>,
    tools_for: Option<String>,
    job: Option<(Receiver<Result<Tools, String>>, Instant)>,
    error: Option<String>,
    /// The verb shown; None: PROC.
    pub page: Option<Verb>,
    pub scope: Scope,
    scope_open: bool,
    /// The tool whose card is open.
    open: Option<String>,
    more: bool,
    /// Groups unfolded (`verb/group`), for the open folder.
    groups: BTreeSet<String>,
    groups_for: Option<PathBuf>,
    /// What was set per tool, for the open folder (05 A).
    sets: BTreeMap<String, ToolToml>,
    queue: VecDeque<Job>,
    live: Option<Live>,
    /// This session's finished runs, newest first.
    pub(crate) done: Vec<tools::Record>,
    log: VecDeque<String>,
    /// PROC's RUN pressed while a tool runs: it goes after (06).
    pub proc_after: Option<bool>,
}

impl ToolsUi {
    pub(crate) fn busy(&self) -> bool {
        self.job.is_some() || self.live.is_some() || !self.queue.is_empty()
    }

    pub(crate) fn running(&self) -> bool {
        self.live.is_some()
    }

    /// Seconds the running tool has gone.
    pub(crate) fn run_secs(&self) -> Option<f64> {
        self.live.as_ref().map(|l| l.since.elapsed().as_secs_f64())
    }
}

/// A file's subject (`sub-01`), from its path.
fn subject_of(p: &Path) -> Option<String> {
    p.components()
        .filter_map(|c| c.as_os_str().to_str())
        .find(|c| c.starts_with("sub-") && !c.contains('.'))
        .map(str::to_string)
}

/// `…_bold.nii.gz` → its events, beside it or (a derivative) in the raw
/// BIDS tree, by BIDS inheritance (issue #8).
fn events_of(p: &Path) -> Option<PathBuf> {
    vb_app::tables::events_file(p)
}

/// The sidecar's RepetitionTime.
fn sidecar_tr(p: &Path) -> Option<f64> {
    let name = p.file_name()?.to_str()?;
    let stem = name.strip_suffix(".nii.gz").or_else(|| name.strip_suffix(".nii"))?;
    let text = std::fs::read_to_string(p.with_file_name(format!("{stem}.json"))).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    v.get("RepetitionTime")?.as_f64()
}

/// A short name for a file on the READ line (run-1 from a BIDS name).
fn short_file(p: &Path) -> String {
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    name.split('_')
        .find(|w| w.starts_with("run-"))
        .map(str::to_string)
        .unwrap_or(name)
}

fn value_text(v: &toml::Value) -> String {
    match v {
        toml::Value::String(s) => s.clone(),
        toml::Value::Array(a) => a.iter().map(value_text).collect::<Vec<_>>().join(" "),
        other => other.to_string(),
    }
}

impl VoxelBase {
    /// The table of the installed ffs's commands, read once per commit.
    pub(crate) fn tools_refresh(&mut self) {
        let Some(commit) = self.compute.commit() else { return };
        let t = &mut self.compute.tools;
        if t.tools_for.as_deref() == Some(commit.as_str()) || t.job.is_some() || !env::installed(&commit) {
            return;
        }
        t.tools_for = Some(commit.clone());
        if let Some(cached) = Tools::cached(&commit) {
            t.tools = Some(Arc::new(cached));
            return;
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(Tools::load(&commit));
        });
        t.job = Some((rx, Instant::now())); // clock: real
    }

    /// The open folder's remembered groups and settings.
    fn tools_folder(&mut self) {
        let folder = self.compute.folder.clone();
        let t = &mut self.compute.tools;
        if t.groups_for == folder {
            return;
        }
        t.groups_for = folder.clone();
        t.sets.clear();
        t.open = None;
        t.groups = folder
            .as_ref()
            .and_then(|f| self.compute.settings.tool_groups.get(&f.display().to_string()))
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default();
    }

    /// Where results and settings go: the dataset root (BIDS) or the
    /// folder.
    fn tools_root(&self) -> Option<(PathBuf, bool)> {
        let k = &self.compute;
        let check = k.check.as_ref()?;
        let bids = !matches!(check.level, compute::bids::Level::NotBids);
        Some((check.root.clone(), bids))
    }

    /// The scope in effect: with nothing on the left, the dataset.
    pub(crate) fn tools_scope(&self) -> Scope {
        if self.start || self.image_path.is_none() {
            Scope::Dataset
        } else {
            self.compute.tools.scope
        }
    }

    /// The page shown: PROC only for a subject or the dataset.
    pub(crate) fn tools_page(&self) -> Option<Verb> {
        let t = &self.compute.tools;
        match t.page {
            None if self.tools_scope() == Scope::Follow => Some(Verb::Clean),
            p => p,
        }
    }

    fn tools_left(&self) -> Left {
        let Some(p) = &self.image_path else { return Left::Nothing };
        if self.fourd.is_some() {
            return Left::Func;
        }
        let name = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if ["stat", "tstat", "fstat", "zstat", "_t.", "_f.", "_z."].iter().any(|w| name.contains(w)) {
            Left::Stat
        } else {
            Left::Anat
        }
    }

    /// What a card is filled from (03).
    fn tools_context(&self) -> tools::Context {
        let (dataset, bids) = self.tools_root().unwrap_or_default();
        let file = self.image_path.clone().filter(|_| !self.start);
        let subject = file.as_deref().and_then(subject_of);
        let scope = self.tools_scope();
        let left = self.tools_left();
        // The subject's runs of the same kind: the same suffix in its
        // func folder(s).
        let runs = match (&file, &subject, scope) {
            (Some(f), Some(_), Scope::Subject) if left == Left::Func => {
                let dir = f.parent().map(Path::to_path_buf).unwrap_or_default();
                let mut v: Vec<PathBuf> = std::fs::read_dir(&dir)
                    .map(|rd| {
                        rd.filter_map(Result::ok)
                            .map(|e| e.path())
                            .filter(|p| {
                                let n = p.to_string_lossy();
                                n.ends_with("_bold.nii.gz") || n.ends_with("_bold.nii")
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                v.sort();
                v
            }
            _ => Vec::new(),
        };
        let inputs: Vec<PathBuf> = if runs.is_empty() { file.iter().cloned().collect() } else { runs.clone() };
        let events: Vec<PathBuf> = inputs.iter().filter_map(|p| events_of(p)).collect();
        let events = if events.len() == inputs.len() { events } else { Vec::new() };
        let tr = file
            .as_deref()
            .and_then(sidecar_tr)
            .map(|t| (t, true))
            .or_else(|| self.fourd.as_ref().map(|f| (f.series.tr, false)).filter(|t| t.0 > 0.0));
        // AFFINE: the layer on the left onto the block's base.
        let (file, base) = match self.viewer.overlays.get(self.viewer.current_overlay).and_then(|l| l.path.clone()) {
            Some(layer) => (Some(layer), file.clone()),
            None => (file, None),
        };
        tools::Context {
            dataset,
            bids,
            subject,
            left,
            file: if base.is_some() { file } else { self.image_path.clone().filter(|_| !self.start) },
            runs,
            base,
            tr,
            events,
            mask: None,
            scope,
        }
    }

    /// The input a card reads for `tool`: AFFINE takes the layer and the
    /// base; every other tool the image on the left.
    fn tools_context_for(&self, tool: &Tool) -> tools::Context {
        let mut cx = self.tools_context();
        let pair = tools::pick(&tool.name).is_some_and(|p| p.wants == tools::Wants::Pair);
        if !pair {
            cx.file = self.image_path.clone().filter(|_| !self.start);
            cx.base = None;
        }
        cx
    }

    fn tools_out_dir(&self, cmd: &str) -> Option<PathBuf> {
        let (root, bids) = self.tools_root()?;
        let cx = self.tools_context();
        let sub = match cx.scope {
            Scope::Dataset => None,
            _ => cx.subject.as_deref(),
        };
        Some(tools::next_out(&tools::results_dir(&root, bids, sub), cmd))
    }

    fn tools_set(&mut self, cmd: &str) -> ToolToml {
        if let Some(s) = self.compute.tools.sets.get(cmd) {
            return s.clone();
        }
        let s = self
            .tools_root()
            .map(|(root, bids)| ToolToml::read(&tools::settings_path(&root, bids, cmd)))
            .unwrap_or_default();
        self.compute.tools.sets.insert(cmd.to_string(), s.clone());
        s
    }

    /// Change one value of a tool (None: back to what it fills or its
    /// default) and keep it beside the data (05 A, "记忆代替设置").
    fn tools_put(&mut self, cmd: &str, flag: &str, v: Option<toml::Value>) {
        let mut s = self.tools_set(cmd);
        match v {
            Some(v) => s.values.insert(flag.to_string(), v),
            None => s.values.remove(flag),
        };
        self.tools_keep(cmd, s);
    }

    fn tools_keep(&mut self, cmd: &str, mut s: ToolToml) {
        s.commit = self.compute.commit().unwrap_or_default();
        s.date = super::compute_ui::today();
        if let Some((root, bids)) = self.tools_root()
            && let Err(e) = s.write(&tools::settings_path(&root, bids, cmd))
        {
            self.compute.tools.error = Some(format!("{cmd}.toml: {e}"));
        }
        self.compute.tools.sets.insert(cmd.to_string(), s);
    }

    fn tools_toggle_group(&mut self, key: String) {
        let t = &mut self.compute.tools;
        if !t.groups.remove(&key) {
            t.groups.insert(key);
        }
        if let Some(f) = &t.groups_for {
            self.compute
                .settings
                .tool_groups
                .insert(f.display().to_string(), t.groups.iter().cloned().collect());
            let _ = self.compute.settings.save();
        }
    }

    /// RUN on a card: the tool goes into the queue (06).
    fn tools_run(&mut self, cmd: &str, cx: &mut Context<Self>) {
        let Some(tool) = self.compute.tools.tools.as_ref().and_then(|t| t.get(cmd)).cloned() else { return };
        let Some(out) = self.tools_out_dir(cmd) else { return };
        let tcx = self.tools_context_for(&tool);
        let filled = tools::fill(&tool, &tcx, &out);
        let set = self.tools_set(cmd);
        if tools::maps_missing(&tool, &set) {
            return;
        }
        let argv = tools::argv(&tool, &set, &filled);
        let word = tools::pick(cmd).map_or(cmd.to_uppercase(), |p| p.word.to_string());
        let on = tcx
            .file
            .as_deref()
            .map(short_file)
            .or(tcx.subject.clone())
            .unwrap_or_default();
        let label = if on.is_empty() { word } else { format!("{word} · {on}") };
        let last = out.parent().and_then(|d| tools::last_secs(d, cmd));
        self.compute.tools.queue.push_back(Job {
            cmd: cmd.to_string(),
            argv,
            out,
            subject: tcx.subject.clone(),
            label,
            lay_on: self.image_path.clone(),
            last,
        });
        self.tools_pump(cx);
    }

    /// Start the next thing when nothing runs: PROC waiting first, then
    /// the tools in order.
    pub(crate) fn tools_pump(&mut self, cx: &mut Context<Self>) {
        if self.compute.running() {
            return;
        }
        if let Some(one) = self.compute.tools.proc_after.take() {
            self.compute_run(one, cx);
            return;
        }
        let Some(commit) = self.compute.commit().filter(|c| env::installed(c)) else { return };
        let Some(job) = self.compute.tools.queue.pop_front() else { return };
        let (tx, rx) = channel();
        let handle = run::Handle::default();
        let h = handle.clone();
        let (cmd, argv, out, sub) = (job.cmd.clone(), job.argv.clone(), job.out.clone(), job.subject.clone());
        std::thread::spawn(move || {
            tools::run_tool(&commit, &cmd, &argv, &out, sub, &tx, &h);
        });
        let t = &mut self.compute.tools;
        t.log.clear();
        t.live = Some(Live { job, rx, handle, since: Instant::now() }); // clock: real
        self.compute_tick(cx);
        cx.notify();
    }

    pub(crate) fn tools_stop(&mut self) {
        if let Some(l) = &self.compute.tools.live {
            l.handle.stop();
        }
    }

    /// Take in the table and the running tool's lines and end.
    pub(crate) fn tools_drain(&mut self, cx: &mut Context<Self>) {
        let t = &mut self.compute.tools;
        if let Some((rx, _)) = &t.job {
            match rx.try_recv() {
                Ok(Ok(tools)) => {
                    t.tools = Some(Arc::new(tools));
                    t.job = None;
                    t.error = None;
                }
                Ok(Err(e)) => {
                    t.error = Some(e);
                    t.job = None;
                }
                Err(TryRecvError::Disconnected) => t.job = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        let mut ended = None;
        if let Some(l) = &t.live {
            loop {
                match l.rx.try_recv() {
                    Ok(tools::Event::Line(line)) => {
                        t.log.push_back(line);
                        while t.log.len() > 400 {
                            t.log.pop_front();
                        }
                    }
                    Ok(tools::Event::Finished(rec)) => {
                        ended = Some(rec);
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        ended.get_or_insert_with(|| tools::Record {
                            status: run::Status::Failed,
                            ..tools::Record::default()
                        });
                        break;
                    }
                }
            }
        }
        self.tools_folder();
        let Some(rec) = ended else { return };
        let Some(live) = self.compute.tools.live.take() else { return };
        // Results go back as layers on what they were computed on (05);
        // results without an image stay behind OUTPUT ›.
        if rec.status == run::Status::Done && live.job.lay_on.is_some() && live.job.lay_on == self.image_path {
            for img in rec.images() {
                self.add_layer_file(&img, vb_app::files::Class::Volume, cx);
            }
        }
        self.compute.tools.done.insert(0, rec);
        self.compute.tools.done.truncate(8);
        self.tools_pump(cx);
    }
}

// ---- drawing ----

impl VoxelBase {
    /// The scope row (ComputeOpen 04): what the window works on; a click
    /// unfolds the three choices in place.
    pub(crate) fn tools_scope_block(&self, cx: &mut Context<Self>) -> Option<Div> {
        let k = &self.compute;
        k.check.as_ref()?;
        let scope = self.tools_scope();
        let file = self.image_path.clone().filter(|_| !self.start);
        let subject = file.as_deref().and_then(subject_of);
        let name = file
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let what = match scope {
            Scope::Follow => self.ctr("跟着左边", "FOLLOW"),
            Scope::Subject => self.ctr("这个被试", "SUBJECT"),
            Scope::Dataset => self.ctr("整个数据集", "DATASET"),
        };
        let open = k.tools.scope_open && file.is_some();
        let mut out = div().flex().flex_col();
        // Not a button while there is nothing to choose (no probe either).
        let head_row = if file.is_some() { ui::hit("tools-scope") } else { div().id("tools-scope") }
            .mx(px(-4.0))
            .px(px(4.0))
            .flex()
            .items_baseline()
            .gap(px(8.0))
            .py(px(6.0))
            // With nothing on the left there is only the dataset: no ⌄,
            // no hand, no click.
            .when(file.is_some(), |d| d.cursor_pointer())
            .children(subject.clone().map(|s| ui::mono(s.to_uppercase(), 10.0).text_color(c(TEXT))))
            .child({
                let shown = if scope == Scope::Dataset {
                    k.check.as_ref().and_then(|c| c.root.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
                } else {
                    name
                };
                let need = ui::need_plain(shown.clone(), ui::SANS, 11.0);
                div().flex_1().min_w_0().child(ui::cut(
                    div().text_size(px(11.0)).text_color(c(TEXT_3)).child(shown),
                    need,
                    c(ui::FROSTED),
                ))
            })
            .child(
                ui::mono(if file.is_some() { format!("{what} ⌄") } else { what.to_string() }, 9.0)
                    .text_color(c(if file.is_some() { TEXT_2 } else { TEXT_4 })),
            )
            .when(file.is_some(), |d| {
                d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.compute.tools.scope_open = !this.compute.tools.scope_open;
                    cx.notify();
                }))
            });
        out = out.child(head_row);
        if open {
            for (s, zh, en) in [
                (Scope::Follow, "这个文件", "This file"), // i18n: pair
                (Scope::Subject, "这个被试", "This subject"), // i18n: pair
                (Scope::Dataset, "整个数据集", "The whole dataset"), // i18n: pair
            ] {
                let on = scope == s;
                out = out.child(
                    ui::hit(SharedId(format!("tools-scope-{s:?}").to_lowercase()))
                        .h(px(24.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .mx(px(-4.0))
                        .pl(px(16.0))
                        .pr(px(4.0))
                        .cursor_pointer()
                        .child(ui::dot(if on { c(TEXT) } else { line(0.2) }, 5.0))
                        .child(div().text_size(px(11.0)).text_color(c(if on { TEXT } else { TEXT_3 })).child(self.ctr(zh, en)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let t = &mut this.compute.tools;
                            t.scope = s;
                            t.scope_open = false;
                            // PROC leaves the verb row with FOLLOW.
                            if s == Scope::Follow && t.page.is_none() {
                                t.page = Some(Verb::Clean);
                            }
                            cx.notify();
                        })),
                );
            }
        }
        Some(out.child(hair()))
    }

    /// The verb row: PROC in front for a subject or the dataset, then the
    /// five verbs and ⋯, dimmed by what is on the left (04).
    pub(crate) fn tools_verb_block(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.compute.check.as_ref()?;
        let scope = self.tools_scope();
        let page = self.tools_page();
        let left = self.tools_left();
        let mut row_ = div().flex().items_center().gap(px(14.0)).py(px(8.0));
        if scope != Scope::Follow {
            row_ = row_.child(word("tools-verb-proc".into(), "PROC", page.is_none()).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.compute.tools.page = None;
                    this.compute.tools.open = None;
                    cx.notify();
                },
            )));
        }
        for v in Verb::ALL {
            let dim = tools::verb_dim(v, left, scope).is_some();
            row_ = row_.child(
                word(format!("tools-verb-{}", v.key()), v.word(), page == Some(v))
                    .when(dim, |d| d.opacity(0.35))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.compute.tools.page = Some(v);
                        this.compute.tools.open = None;
                        this.compute.tools.more = false;
                        this.tools_refresh();
                        this.compute_tick(cx);
                        cx.notify();
                    })),
            );
        }
        let mut out = div().flex().flex_col().child(row_);
        if let Some(v) = page
            && let Some((zh, en)) = tools::verb_dim(v, left, scope)
        {
            out = out.child(div().pb(px(6.0)).text_size(px(11.0)).text_color(c(TEXT_4)).child(self.ctr(zh, en)));
        }
        Some(out)
    }

    /// A verb's list or the open tool's card.
    pub(crate) fn tools_page_block(&self, cx: &mut Context<Self>) -> Option<Div> {
        let k = &self.compute;
        let verb = self.tools_page()?;
        let t = &k.tools;
        let mut out = div().flex().flex_col();
        if k.commit().is_none_or(|c| !env::installed(&c)) {
            return Some(out.child(
                div()
                    .py(px(6.0))
                    .text_size(px(11.0))
                    .text_color(c(TEXT_3))
                    .child(self.ctr("先装好计算环境，工具从装着的 ffs 里读出来。", "Install the environment first: the tools are read from the installed ffs.")),
            ));
        }
        let Some(all) = t.tools.clone() else {
            let msg: AnyElement = match &t.error {
                Some(e) => div().text_size(px(11.0)).text_color(c(LIVE)).child(e.clone()).into_any_element(),
                None => div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(ui::waiting_dots(5, 3.0, 2.0, !self.motion.reduced))
                    .child(ui::mono(self.ctr("正在读 ffs 的命令", "Reading ffs's commands"), 9.0).text_color(c(TEXT_4)))
                    .into_any_element(),
            };
            return Some(out.child(div().py(px(6.0)).child(msg)));
        };
        if let Some(name) = &t.open
            && let Some(tool) = all.get(name)
        {
            return Some(out.child(self.tools_card(tool, cx)));
        }
        let (picks, groups) = all.under(verb);
        for tool in picks {
            out = out.child(self.tools_row(tool, true, cx));
        }
        for (key, list) in groups {
            let id = format!("{}/{key}", verb.key());
            let open = t.groups.contains(&id);
            let (zh, en) = tools::GROUPS.iter().find(|g| g.0 == key).map(|g| (g.1, g.2)).unwrap_or(("", ""));
            let k2 = id.clone();
            out = out.child(
                ui::hit(SharedId(format!("tools-group-{}", id.replace('/', "-"))))
                    .h(px(28.0))
                    .mx(px(-4.0))
                    .px(px(4.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .border_t_1()
                    .border_color(line(0.06))
                    .cursor_pointer()
                    .child(ui::tracked(format!("{} · {}", self.ctr(zh, en), list.len()), ui::MONO, 10.0, 0.04).text_color(c(TEXT_3)))
                    .child(div().flex_1())
                    .child(ui::mono(if open { "⌄" } else { "›" }, 10.0).text_color(c(TEXT_4)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.tools_toggle_group(k2.clone());
                        cx.notify();
                    })),
            );
            if open {
                for tool in list {
                    out = out.child(self.tools_row(tool, false, cx));
                }
            }
        }
        Some(out)
    }

    /// A tool's row: a pick with its word and our name, any other with its
    /// command name and its help's first sentence (01 A).
    fn tools_row(&self, tool: &Tool, picked: bool, cx: &mut Context<Self>) -> Div {
        let tcx = self.tools_context_for(tool);
        let dim = tools::tool_dim(tool, &tcx);
        let p = tools::pick(&tool.name);
        let (title, body): (String, String) = match p {
            Some(p) => (p.word.to_string(), self.ctr(p.zh, p.en).to_string()),
            None => (tool.name.to_uppercase(), tool.sentence().to_string()),
        };
        let name = tool.name.clone();
        let mut out = div().flex().flex_col().child(
            ui::hit(SharedId(format!("tools-row-{}", tool.name)))
                .h(px(28.0))
                .mx(px(-4.0))
                .px(px(4.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .border_t_1()
                .border_color(line(0.06))
                .cursor_pointer()
                .when(dim.is_some(), |d| d.opacity(0.4))
                .when(!picked, |d| d.pl(px(16.0)))
                .child({
                    let t2 = title.clone();
                    let need: ui::Need = std::rc::Rc::new(move |cx| ui::tracked_width(cx, &t2, ui::MONO, 10.0, 0.04));
                    div().w(px(if picked { 92.0 } else { 120.0 })).flex_none().child(ui::cut(
                        ui::tracked(title, ui::MONO, 10.0, 0.04).text_color(c(if picked { TEXT } else { TEXT_2 })),
                        need,
                        c(ui::FROSTED),
                    ))
                })
                .child({
                    let size = if picked { 12.0 } else { 11.0 };
                    let need = ui::need_plain(body.clone(), ui::SANS, size);
                    div().flex_1().min_w_0().child(ui::cut(
                        div().text_size(px(size)).text_color(c(if picked { TEXT_2 } else { TEXT_4 })).child(body),
                        need,
                        c(ui::FROSTED),
                    ))
                })
                .when(picked, |d| d.child(ui::mono(tool.name.clone(), 9.0).text_color(c(TEXT_4))))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.compute.tools.open = Some(name.clone());
                    this.compute.tools.more = false;
                    this.compute.editing = None;
                    cx.notify();
                })),
        );
        if let Some((zh, en)) = dim
            && picked
        {
            out = out.child(div().pl(px(102.0)).pb(px(6.0)).text_size(px(11.0)).text_color(c(TEXT_4)).child(self.ctr(zh, en)));
        }
        out
    }

    /// The card (02): READ, the rows that stay, MORE, CMD, RUN.
    fn tools_card(&self, tool: &Tool, cx: &mut Context<Self>) -> Div {
        let k = &self.compute;
        let p = tools::pick(&tool.name);
        let tcx = self.tools_context_for(tool);
        let out_dir = self.tools_out_dir(&tool.name).unwrap_or_default();
        let filled = tools::fill(tool, &tcx, &out_dir);
        let set = k.tools.sets.get(&tool.name).cloned().unwrap_or_else(|| {
            self.tools_root()
                .map(|(root, bids)| ToolToml::read(&tools::settings_path(&root, bids, &tool.name)))
                .unwrap_or_default()
        });
        let en = vb_app::i18n::english();
        let mut card = div().flex().flex_col().gap(px(6.0));
        // Head: back, word, our name, the command.
        card = card.child(
            div()
                .flex()
                .items_baseline()
                .gap(px(10.0))
                .pt(px(2.0))
                .child(link("tools-back".into(), "‹").on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.compute.tools.open = None;
                    this.compute.editing = None;
                    cx.notify();
                })))
                .child(
                    ui::tracked(p.map_or(tool.name.to_uppercase(), |p| p.word.to_string()), ui::MONO, 11.0, 0.04)
                        .text_color(c(TEXT)),
                )
                .children(p.map(|p| div().text_size(px(12.0)).text_color(c(TEXT_2)).child(self.ctr(p.zh, p.en))))
                .child(div().flex_1())
                .child(ui::mono(tool.name.clone(), 9.0).text_color(c(TEXT_4))),
        );
        if p.is_none() && !tool.about.is_empty() {
            card = card.child(div().text_size(px(11.0)).text_color(c(TEXT_3)).child(tool.about.clone()));
        }
        // READ: where each filled value comes from, "—" when it can't be
        // read.
        let mut read: Vec<String> = Vec::new();
        for f in filled.iter().filter(|f| f.read) {
            let what = match (f.flag, &f.value) {
                ("-prefix" | "-Rbuck", _) => continue,
                (_, None) => format!("{} —", f.flag),
                ("-tr" | "-TR", Some(v)) => format!(
                    "{} s{}",
                    value_text(v),
                    if tcx.tr.is_some_and(|t| t.1) { "" } else { self.ctr(" · 文件头", " · header") }
                ),
                ("-mask", Some(_)) => self.ctr("掩模来自 PROC", "mask from PROC").to_string(),
                ("-events", Some(toml::Value::Array(a))) => format!("events.tsv × {}", a.len()),
                ("-base", Some(v)) => format!("base {}", short_file(Path::new(&value_text(v)))),
                (_, Some(toml::Value::Array(a))) => a
                    .iter()
                    .map(|x| short_file(Path::new(&value_text(x))))
                    .collect::<Vec<_>>()
                    .join(self.ctr("、", ", ")),
                (_, Some(v)) => short_file(Path::new(&value_text(v))),
            };
            read.push(what);
        }
        if !read.is_empty() {
            card = card.child(div().text_size(px(11.0)).text_color(c(TEXT_4)).child(read.join(" · ")));
        }
        let dim = tools::tool_dim(tool, &tcx).or_else(|| {
            tools::maps_missing(tool, &set).then_some((
                "选被试层面的效应图或对比图：在 CMD 里写进 -setA", // i18n: pair
                "Choose subject-level effect or contrast maps: write them into -setA in CMD",
            ))
        });
        if let Some((zh, en_)) = dim {
            card = card.child(div().text_size(px(11.0)).text_color(c(LIVE)).child(self.ctr(zh, en_)));
        }
        // DECIDE: a pick's rows; a small tool lists everything (under 12),
        // a large one folds the rest into MORE.
        let common = |o: &schema::Opt| {
            o.flags.iter().any(|f| tools::COMMON.contains(&f.as_str()) || f == "-verbose" || f == "-base")
                || p.is_some_and(|p| o.flags.iter().any(|f| f == p.input || f == p.output))
        };
        let rest: Vec<&schema::Opt> = tool.options().filter(|o| !common(o)).collect();
        let decide: Vec<&schema::Opt> = match p {
            Some(p) => p.decide.iter().filter_map(|f| tool.by_flag(f)).collect(),
            None if rest.len() < 12 => rest.clone(),
            None => Vec::new(),
        };
        for o in &decide {
            card = card.child(self.tools_opt_row(tool, o, &set, &filled, en, cx));
        }
        let folded: Vec<&schema::Opt> = rest.iter().filter(|o| !decide.iter().any(|d| d.dest == o.dest)).copied().collect();
        if !folded.is_empty() {
            let more = k.tools.more;
            card = card.child(
                ui::hit("tools-more")
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_color(line(0.06))
                    .cursor_pointer()
                    .child(ui::tracked(format!("MORE · {}", folded.len()), ui::MONO, 10.0, 0.04).text_color(c(TEXT_3)))
                    .child(div().flex_1())
                    .child(ui::mono(if more { "⌄" } else { "›" }, 10.0).text_color(c(TEXT_4)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.compute.tools.more = !this.compute.tools.more;
                        cx.notify();
                    })),
            );
            if more {
                for g in &tool.groups {
                    let opts: Vec<&schema::Opt> = g.options.iter().filter(|o| folded.iter().any(|f| f.dest == o.dest)).collect();
                    if opts.is_empty() {
                        continue;
                    }
                    card = card.child(head(&g.title.to_lowercase()));
                    for o in opts {
                        card = card.child(self.tools_opt_row(tool, o, &set, &filled, en, cx));
                    }
                }
            }
        }
        // CMD: the truth; typing it writes the rows back.
        let editing = matches!(&k.editing, Some((Edit::ToolCmd, _)));
        let text = if editing {
            k.editing.as_ref().map(|(_, t)| self.with_caret(t)).unwrap_or_default()
        } else {
            tools::command(tool, &set, &filled)
        };
        card = card.child(
            div()
                .flex()
                .items_baseline()
                .child(head("cmd"))
                .child(div().flex_1())
                .child(ui::mono(if editing { self.ctr("↵ 读入 · esc", "↵ read · esc") } else { "" }, 9.0).text_color(c(TEXT_4))),
        );
        let name = tool.name.clone();
        card = card.child(
            ui::probe_button(ui::well(4.0), "tools-cmd")
                .id("tools-cmd")
                .px(px(8.0))
                .py(px(6.0))
                .cursor_text()
                .font_family(ui::MONO)
                .text_size(px(9.0))
                .text_color(c(if editing { TEXT } else { TEXT_3 }))
                .child(text)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.tools_begin_cmd(&name);
                    cx.notify();
                })),
        );
        // RUN, with the last time the same tool took.
        let can = dim.is_none() && !editing;
        let last = out_dir.parent().and_then(|d| tools::last_secs(d, &tool.name));
        let busy = self.compute.running();
        let name = tool.name.clone();
        card = card.child(
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .pt(px(6.0))
                .children(last.map(|s| {
                    ui::mono(format!("{} {}", self.ctr("上次用了", "Last took"), clock_text(s)), 9.0).text_color(c(TEXT_4))
                }))
                .child(div().flex_1())
                .child(
                    ui::raised("tools-run", 4.0)
                        .px(px(12.0))
                        .py(px(6.0))
                        .border_color(line(if can { 0.32 } else { 0.08 }))
                        .when(!can, |d| d.opacity(0.35))
                        .child(ui::mono(if busy { self.ctr("排队", "QUEUE") } else { "RUN" }, 10.0).text_color(c(TEXT)))
                        .when(can, |d| {
                            d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.tools_run(&name, cx);
                                cx.notify();
                            }))
                        }),
                ),
        );
        card
    }

    /// One option of a tool: by its kind, as PROC's are; a pick's rows
    /// carry no Chinese name of ours beyond the card's own (02 lists only
    /// their words), so every row shows ffs's flag.
    fn tools_opt_row(
        &self,
        tool: &Tool,
        o: &schema::Opt,
        set: &ToolToml,
        filled: &[tools::Filled],
        _en: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let v = tools::value(set, filled, o).cloned();
        let changed = o.flags.iter().any(|f| set.values.contains_key(f));
        let flag = o.flag().to_string();
        let cmd = tool.name.clone();
        let control: AnyElement = match o.kind {
            schema::Kind::Flag | schema::Kind::Const => {
                let default_on = o.default.as_bool().unwrap_or(false) && o.kind == schema::Kind::Flag && !o.store_false;
                let on = v.as_ref().and_then(|v| v.as_bool()).unwrap_or(default_on);
                ui::hit(SharedId(format!("tools-opt-{}", flag.trim_start_matches('-'))))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .cursor_pointer()
                    .child(div().size(px(8.0)).rounded(px(4.0)).border_1().border_color(c(TEXT_3)).when(on, |d| d.bg(c(TEXT))))
                    .child(ui::mono(if on { "ON" } else { "OFF" }, 9.0).text_color(c(if changed { TEXT } else { TEXT_3 })))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let next = if changed { None } else { Some(toml::Value::Boolean(!on)) };
                        this.tools_put(&cmd, &flag, next);
                        cx.notify();
                    }))
                    .into_any_element()
            }
            schema::Kind::Choice => {
                let current = v.as_ref().map(value_text).unwrap_or_else(|| match &o.default {
                    serde_json::Value::String(s) => s.clone(),
                    serde_json::Value::Null => String::new(),
                    other => other.to_string(),
                });
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(10.0))
                    .children(o.choices.iter().map(|ch| {
                        let pick = ch.clone();
                        let (cmd, flag) = (cmd.clone(), flag.clone());
                        let same = current == *ch;
                        word(format!("tools-opt-{}-{ch}", flag.trim_start_matches('-')), ch, same).on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.tools_put(&cmd, &flag, (!same || !changed).then(|| toml::Value::String(pick.clone())).filter(|_| !same));
                                cx.notify();
                            },
                        ))
                    }))
                    .into_any_element()
            }
            _ => {
                let editing = matches!(&self.compute.editing, Some((Edit::ToolOpt(c_, f), _)) if *c_ == tool.name && *f == flag);
                let text = if editing {
                    self.compute.editing.as_ref().map(|(_, t)| self.with_caret(t)).unwrap_or_default()
                } else {
                    v.as_ref().map(value_text).unwrap_or_default()
                };
                let shown = if text.is_empty() && !editing {
                    match &o.default {
                        serde_json::Value::Null => "—".to_string(),
                        serde_json::Value::String(s) => s.clone(),
                        d => d.to_string(),
                    }
                } else {
                    text
                };
                ui::hit(SharedId(format!("tools-opt-{}", flag.trim_start_matches('-'))))
                    .min_h(px(22.0))
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(line(if editing { 0.32 } else { 0.12 }))
                    .cursor_text()
                    .overflow_hidden()
                    .font_family(ui::MONO)
                    .text_size(px(10.0))
                    .text_color(c(if changed || editing { TEXT } else if v.is_some() { TEXT_2 } else { TEXT_4 }))
                    .child(shown)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.tools_begin_opt(&cmd, &flag);
                        cx.notify();
                    }))
                    .into_any_element()
            }
        };
        let mark = || div().w(px(6.0)).flex_none().children(changed.then(|| ui::dot(c(TEXT), 4.0)));
        let name = ui::mono(o.flag().to_string(), 10.0).text_color(c(TEXT_2));
        // A name longer than its column takes a line of its own, the
        // control under it.
        if ui::mono_width(cx, o.flag(), 10.0) > OPT_NAME_W {
            return div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .py(px(6.0))
                .border_t_1()
                .border_color(line(0.06))
                .child(div().flex().items_center().gap(px(10.0)).child(mark()).child(name))
                .child(div().pl(px(16.0)).child(control));
        }
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .min_h(px(28.0))
            .border_t_1()
            .border_color(line(0.06))
            .child(mark())
            .child(div().w(px(OPT_NAME_W)).flex_none().child(name))
            .child(div().flex_1().min_w_0().child(control))
    }

    fn tools_begin_opt(&mut self, cmd: &str, flag: &str) {
        let set = self.tools_set(cmd);
        let text = set.values.get(flag).map(value_text).unwrap_or_default();
        self.composing = None;
        self.renaming = None;
        self.compute.editing = Some((Edit::ToolOpt(cmd.to_string(), flag.to_string()), text));
    }

    fn tools_begin_cmd(&mut self, cmd: &str) {
        let Some(tool) = self.compute.tools.tools.as_ref().and_then(|t| t.get(cmd)).cloned() else { return };
        let tcx = self.tools_context_for(&tool);
        let out = self.tools_out_dir(cmd).unwrap_or_default();
        let filled = tools::fill(&tool, &tcx, &out);
        let set = self.tools_set(cmd);
        self.composing = None;
        self.renaming = None;
        self.compute.editing = Some((Edit::ToolCmd, tools::command(&tool, &set, &filled)));
    }

    /// ↵ in a tool's field: a value by the option's kind, or the whole
    /// command read back into rows.
    pub(crate) fn tools_commit_edit(&mut self, what: Edit, text: String, cx: &mut Context<Self>) {
        match what {
            Edit::ToolOpt(cmd, flag) => {
                let Some(o) = self
                    .compute
                    .tools
                    .tools
                    .as_ref()
                    .and_then(|t| t.get(&cmd))
                    .and_then(|t| t.by_flag(&flag))
                    .cloned()
                else {
                    return;
                };
                let t = text.trim();
                let v = if t.is_empty() {
                    None
                } else {
                    match o.kind {
                        schema::Kind::Int => match t.parse::<i64>() {
                            Ok(i) => Some(toml::Value::Integer(i)),
                            Err(_) => {
                                let msg = self.ctr("要一个整数", "A whole number, please");
                                self.show_toast(format!("{msg}: {t}"), false, cx);
                                return;
                            }
                        },
                        schema::Kind::Float => match t.parse::<f64>() {
                            Ok(f) => Some(toml::Value::Float(f)),
                            Err(_) => {
                                let msg = self.ctr("要一个数", "A number, please");
                                self.show_toast(format!("{msg}: {t}"), false, cx);
                                return;
                            }
                        },
                        schema::Kind::List => Some(toml::Value::Array(
                            t.split([' ', ',']).filter(|w| !w.is_empty()).map(|w| toml::Value::String(w.into())).collect(),
                        )),
                        _ => Some(toml::Value::String(t.to_string())),
                    }
                };
                self.tools_put(&cmd, &flag, v);
            }
            Edit::ToolCmd => {
                let Some(cmd) = self.compute.tools.open.clone() else { return };
                let Some(tool) = self.compute.tools.tools.as_ref().and_then(|t| t.get(&cmd)).cloned() else { return };
                let tcx = self.tools_context_for(&tool);
                let out = self.tools_out_dir(&cmd).unwrap_or_default();
                let filled = tools::fill(&tool, &tcx, &out);
                match tools::parse(&tool, &text, &filled) {
                    Ok(set) => self.tools_keep(&cmd, set),
                    Err(e) => self.show_toast(e, false, cx),
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// RUNS (06): what runs, what waits (with the last time as a
    /// reference), what ended this session.
    pub(crate) fn tools_runs_block(&self, cx: &mut Context<Self>) -> Option<Div> {
        let k = &self.compute;
        let t = &k.tools;
        if t.live.is_none() && t.queue.is_empty() && t.done.is_empty() && t.proc_after.is_none() {
            return None;
        }
        let mut out = div().flex().flex_col().gap(px(2.0)).child(hair()).child(head("runs"));
        let line_row = |id: String, dot: Div, label: String, state: String| {
            div()
                .id(SharedId(id))
                .h(px(26.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .border_t_1()
                .border_color(line(0.06))
                .child(div().w(px(6.0)).flex_none().child(dot))
                .child(div().flex_1().min_w_0().child(ui::cut(
                    ui::mono(label.clone(), 10.0).text_color(c(TEXT_2)),
                    ui::need_mono(label, 10.0),
                    c(ui::FROSTED),
                )))
                .child(ui::mono(state, 9.0).text_color(c(TEXT_3)))
        };
        let hollow = || div().size(px(6.0)).rounded_full().border_1().border_color(c(TEXT_3));
        if let Some(l) = &t.live {
            out = out.child(
                line_row(
                    "tools-live".into(),
                    ui::dot(c(TEXT), 6.0).opacity(if self.motion.reduced { 1.0 } else { breath() }),
                    l.job.label.clone(),
                    clock_text(l.since.elapsed().as_secs_f64()),
                )
                .child(link("tools-stop".into(), self.ctr("停止", "Stop")).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.tools_stop();
                    cx.notify();
                }))),
            );
        }
        if t.proc_after.is_some() {
            out = out.child(line_row("tools-proc-queued".into(), hollow(), "PROC".into(), "QUEUED".into()));
        }
        for (i, j) in t.queue.iter().enumerate() {
            let state = match j.last {
                Some(s) => format!("QUEUED · {} {}", self.ctr("上次", "last"), clock_text(s)),
                None => "QUEUED".into(),
            };
            out = out.child(
                line_row(format!("tools-queued-{i}"), hollow(), j.label.clone(), state).child(
                    link(format!("tools-unqueue-{i}"), "×").on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if i < this.compute.tools.queue.len() {
                            this.compute.tools.queue.remove(i);
                        }
                        cx.notify();
                    })),
                ),
            );
        }
        for (i, r) in t.done.iter().enumerate() {
            let word = tools::pick(&r.cmd).map_or(r.cmd.to_uppercase(), |p| p.word.to_string());
            let (dot, state) = match r.status {
                run::Status::Done => (ui::dot(c(TEXT_3), 6.0), format!("DONE · {}", clock_text(r.secs))),
                run::Status::Failed => (ui::dot(c(LIVE), 6.0), "FAILED".to_string()),
                run::Status::Stopped => (hollow(), "STOPPED".to_string()),
            };
            let dir = r.out.clone();
            out = out.child(
                line_row(format!("tools-done-{i}"), dot, word, state).child(
                    link(format!("tools-out-{i}"), self.ctr("输出 ›", "Output ›")).on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.reveal_path(&dir);
                    })),
                ),
            );
            if let Some(e) = &r.error {
                out = out.child(div().pl(px(16.0)).pb(px(4.0)).text_size(px(10.0)).text_color(c(LIVE)).child(e.clone()));
            }
        }
        if t.live.is_some() && !t.log.is_empty() && k.tools.open.is_some() {
            let tail: Vec<String> = t.log.iter().rev().take(6).rev().cloned().collect();
            out = out.child(
                ui::well(4.0)
                    .px(px(8.0))
                    .py(px(6.0))
                    .font_family(ui::MONO)
                    .text_size(px(9.0))
                    .text_color(c(TEXT_4))
                    .children(tail.into_iter().map(|l| {
                        let need = ui::need_plain(l.clone(), ui::MONO, 9.0);
                        ui::cut(div().child(l), need, c(ui::SURFACE))
                    })),
            );
        }
        Some(out)
    }
}

/// The option names' column on a tool's card.
const OPT_NAME_W: f32 = 128.0;

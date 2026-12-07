//! The compute window: ffs_autoproc on the open BIDS dataset (boards
//! Compute*, all decided 2026-12-02 by the recommendations).
//!
//! It floats beside the right column, 400 wide (ComputeWindow 04 B), opened
//! and closed from the column's COMPUTE tile or ⌘⇧C (ComputeOpen ① ④). While
//! it runs and is closed, the tile's name brightens with a breathing white
//! dot (ComputeOpen ②); with the column folded too, the rail ends in the
//! running time (ComputeCoexist ③). The work itself is `vb_app::compute`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant; // clock: real

use vb_app::compute::{self, Settings, bids, env, proc_toml::ProcToml, proc_toml::Version, run, schema};

use super::*;

/// The window's width (ComputeWindow 04).
pub(crate) const PANEL_W: f32 = 400.0;
/// Lines of output kept for the OUTPUT view.
const LOG_LINES: usize = 400;

/// What the text field is for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Edit {
    /// An option's value, by ffs's name.
    Opt(String),
    /// A pasted ffs_autoproc command (Toml 03).
    Import,
    /// A missing sidecar field's value (NotBids 03).
    Fill(String),
    /// A tool's option (ComputeTools 02): the command and the flag.
    ToolOpt(String, String),
    /// A tool's whole command line (02: CMD is the truth).
    ToolCmd,
}

/// A subject's progress dot in FILES (Subjects L3): hollow, breathing
/// white, grey, red.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FilesMark {
    Queued,
    Running,
    Done,
    Failed,
}

/// A run in progress (one subject after another, Autoproc ③ A).
struct Running {
    rx: Receiver<run::Event>,
    handle: run::Handle,
    /// The subject running now, when it started, and its stage.
    subject: Option<(String, Instant)>,
    stage: Option<(String, String, Instant)>,
    /// Subjects waiting, in order.
    queue: Vec<String>,
}

/// A job whose answer comes back through a channel.
type Job<T> = Option<(Receiver<T>, Instant)>;

#[derive(Default)]
pub(crate) struct Compute {
    pub settings: Settings,
    pub open: bool,
    /// The shell clock when it opened (its arrival).
    opened_at: f64,
    schema: Option<Arc<schema::Schema>>,
    schema_for: Option<String>,
    schema_job: Job<Result<schema::Schema, String>>,
    /// Installing ffs: the commit when it is done.
    install_job: Job<Result<(String, schema::Schema), String>>,
    latest_job: Job<Option<String>>,
    parse_job: Job<Result<ProcToml, String>>,
    size_job: Job<u64>,
    /// The compute environment's size on disk (the menu's delete line).
    pub env_size: Option<u64>,
    /// The last failure, verbatim (install, read, import).
    error: Option<String>,
    /// The folder the check is for, and what it found.
    pub(crate) folder: Option<PathBuf>,
    pub(crate) check: Option<bids::Check>,
    pub(crate) proc: Option<ProcToml>,
    selected: BTreeSet<String>,
    /// Where a ⇧ click's run of subjects starts (Subjects 01).
    anchor: Option<String>,
    /// The subject whose run is open under its row (its stages, its
    /// error), from a click on its state (Subjects L5).
    opened_sub: Option<String>,
    /// The opened subject's runs as PROC's moco stage moved them (its FD),
    /// read when the record opens (board MaskFD 04 A).
    opened_fd: Vec<vb_app::tables::ProcRun>,
    /// Subjects whose run ended, and when the window first showed it: the
    /// dot in FILES stays until then and fades after (Subjects ④ A).
    finished: BTreeMap<String, Option<f64>>,
    groups_open: BTreeSet<String>,
    /// The missing field being given, and for whom: every subject that
    /// lacks it, or only the first (NotBids 03).
    pub(crate) filling: Option<String>,
    pub(crate) fill_all: bool,
    /// Upgrading proc.toml, line by line (Toml 05): per changed default,
    /// keep the old value (true) or take the new; per removed option,
    /// dropped (true).
    upgrade_pick: BTreeMap<String, bool>,
    /// The ffs this folder's proc.toml was written for, used here instead
    /// of the installed one without replacing it (Toml 05, first path).
    /// Let go when the folder changes.
    pinned: Option<String>,
    /// The install going on is for `pinned`, not a new current ffs.
    install_pin: bool,
    pub(crate) records: BTreeMap<String, run::Record>,
    /// What ffs wrote in each subject's qc/ (board ComputeQC).
    pub(crate) qc: BTreeMap<String, compute::qc::Review>,
    /// Subjects whose every QC metric is open (ComputeQC 02 A, folded).
    pub(crate) qc_all: BTreeSet<String>,
    /// The QC figure filling the views: subject and its index (01 A).
    pub(crate) figure: Option<(String, usize)>,
    running: Option<Running>,
    /// Run as soon as the environment is ready (true: the first only).
    pending_run: Option<bool>,
    log: VecDeque<String>,
    show_log: bool,
    pub editing: Option<(Edit, String)>,
    ticking: bool,
    /// The workspace menu's questions: stopping while a run is going, and
    /// deleting the environment (Menu ① ②).
    pub asking_stop: bool,
    pub asking_delete: bool,
    /// Turn the unit off when the run ends (Menu ① "等待任务结束后停用").
    pub off_after_run: bool,
    /// The grip on the window's left edge lit under the pointer
    /// (ComputeClose ① C).
    handle: Option<rows::Fold>,
    /// The TOOLS page (ComputeTools).
    pub tools: super::compute_tools_ui::ToolsUi,
}

impl Compute {
    pub(crate) fn new() -> Compute {
        Compute {
            settings: Settings::load(),
            handle: Some(rows::Fold::new(&vb_app::motion::COLUMN_HANDLE)),
            ..Compute::default()
        }
    }

    /// PROC or a tool is running (one at a time, ComputeTools 06).
    pub(crate) fn running(&self) -> bool {
        self.running.is_some() || self.tools.running()
    }

    /// The ffs this window works with: the pinned one, else the current.
    pub(crate) fn commit(&self) -> Option<String> {
        self.pinned
            .clone()
            .or_else(|| self.settings.current.clone())
    }

    /// Seconds the current run has been going.
    fn run_secs(&self) -> Option<f64> {
        if let Some(s) = self.tools.run_secs() {
            return Some(s);
        }
        let r = self.running.as_ref()?;
        Some(r.subject.as_ref().map_or(0.0, |(_, t)| t.elapsed().as_secs_f64()))
    }

    fn busy(&self) -> bool {
        self.schema_job.is_some()
            || self.install_job.is_some()
            || self.latest_job.is_some()
            || self.parse_job.is_some()
            || self.size_job.is_some()
            || self.running.is_some()
            || !self.finished.is_empty()
            || self.tools.busy()
    }
}

/// "3:07", "1:02:45".
pub(crate) fn clock_text(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// BREATH: a four-beat cycle, 0.3 … 1.
pub(crate) fn breath() -> f32 {
    let t = (ui::clock() / (4.0 * 0.625)).fract();
    (0.3 + 0.7 * (0.5 + 0.5 * (t * std::f64::consts::TAU).cos())) as f32
}

fn short_value(v: &toml::Value) -> String {
    match v {
        toml::Value::String(s) => s.clone(),
        toml::Value::Array(xs) => xs.iter().map(short_value).collect::<Vec<_>>().join(" "),
        other => other.to_string(),
    }
}

fn json_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(xs) => xs.iter().map(json_text).collect::<Vec<_>>().join(" "),
        other => other.to_string(),
    }
}

impl VoxelBase {
    pub(crate) fn ctr(&self, zh: &'static str, en: &'static str) -> &'static str {
        self.tr(zh, en)
    }

    /// Open or close the window (the COMPUTE tile, ⌘⇧C, ⌘K).
    pub(crate) fn toggle_compute(&mut self, cx: &mut Context<Self>) {
        if !self.compute.settings.enabled {
            return;
        }
        self.compute.open = !self.compute.open;
        self.compute.opened_at = ui::clock();
        if self.compute.open {
            self.compute_refresh(true);
        } else {
            self.compute.editing = None;
        }
        // Frames for the arrival, or for leaving (its reverse).
        self.compute_tick(cx);
        cx.notify();
    }

    /// Bring the window's knowledge up to date: the option table of the
    /// installed ffs, a look for a newer one (at most daily), the check of
    /// the open folder. `force` re-reads the folder.
    pub(crate) fn compute_refresh(&mut self, force: bool) {
        let k = &mut self.compute;
        if let Some(commit) = k.commit()
            && k.schema_for.as_deref() != Some(commit.as_str())
            && k.schema_job.is_none()
            && k.install_job.is_none()
        {
            k.schema_for = Some(commit.clone());
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(schema::Schema::load(&commit));
            });
            k.schema_job = Some((rx, Instant::now())); // clock: real
        }
        if k.settings.current.is_some() && k.latest_job.is_none() && k.settings.check_due(compute::now()) {
            k.settings.last_check = compute::now();
            let _ = k.settings.save();
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(env::latest_commit());
            });
            k.latest_job = Some((rx, Instant::now())); // clock: real
        }
        let folder = self.nav.ws.as_ref().map(|w| w.root.clone());
        if force || folder != self.compute.folder {
            if folder != self.compute.folder && self.compute.pinned.take().is_some() {
                self.compute.schema = None;
                self.compute.schema_for = None;
            }
            self.compute.folder = folder.clone();
            self.compute.check = folder.as_deref().map(bids::check);
            self.compute.proc = None;
            self.compute.selected.clear();
            self.compute_load_proc();
            self.compute_read_records();
        }
        self.tools_refresh();
    }

    /// While the window is open: a folder opened or closed on the left is
    /// checked again (cheap when nothing changed).
    pub(crate) fn compute_refresh_folder(&mut self, cx: &mut Context<Self>) {
        let folder = self.nav.ws.as_ref().map(|w| w.root.clone());
        if folder != self.compute.folder {
            self.compute_refresh(true);
            self.compute_tick(cx);
        }
    }

    /// proc.toml of the dataset, or a new one once the option table is in.
    fn compute_load_proc(&mut self) {
        let k = &mut self.compute;
        let Some(check) = &k.check else { return };
        if k.proc.is_some() || matches!(check.level, bids::Level::NotBids) {
            return;
        }
        let path = ProcToml::path(&check.root);
        if path.is_file() {
            match ProcToml::read(&path) {
                Ok(p) => {
                    k.selected = p.scope.subjects.iter().cloned().collect();
                    k.proc = Some(p);
                }
                Err(e) => k.error = Some(format!("proc.toml: {e}")),
            }
        } else if let Some(s) = &k.schema {
            let mut p = ProcToml::new(&check.root, s, &today());
            if let Some(sub) = &check.opened_subject {
                p.scope.subjects = vec![sub.clone()];
                k.selected.insert(sub.clone());
            }
            k.proc = Some(p);
        }
    }

    fn compute_read_records(&mut self) {
        let k = &mut self.compute;
        k.records.clear();
        k.qc.clear();
        k.figure = None;
        let Some(check) = &k.check else { return };
        for s in &check.subjects {
            if let Some(r) = run::Record::read(&check.root, &s.name) {
                k.records.insert(s.name.clone(), r);
            }
            if let Some(q) = compute::qc::Review::read(&run::work_dir(&check.root, &s.name)) {
                k.qc.insert(s.name.clone(), q);
            }
        }
    }

    /// Write proc.toml after a change (only after one: opening PROC writes
    /// nothing into the dataset).
    pub(crate) fn compute_save_proc(&mut self) {
        let k = &mut self.compute;
        let (Some(p), Some(check)) = (k.proc.as_mut(), &k.check) else { return };
        p.scope.subjects = k.selected.iter().cloned().collect();
        if let Err(e) = p.write(&ProcToml::path(&check.root)) {
            k.error = Some(format!("proc.toml: {e}"));
        }
    }

    /// Repaint while something moves or waits: 16 ms while the window
    /// arrives, 100 ms while a job runs; stops when nothing does.
    pub(crate) fn compute_tick(&mut self, cx: &mut Context<Self>) {
        if self.compute.ticking {
            return;
        }
        self.compute.ticking = true;
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            loop {
                let fast = this
                    .update(cx, |this, _| this.compute_arriving())
                    .unwrap_or(false);
                cx.background_executor()
                    .timer(Duration::from_millis(if fast { 16 } else { 100 }))
                    .await;
                let go = this
                    .update(cx, |this, cx| {
                        this.compute_drain(cx);
                        cx.notify();
                        let go = this.compute.busy() || this.compute_arriving();
                        if !go {
                            this.compute.ticking = false;
                        }
                        go
                    })
                    .unwrap_or(false);
                if !go {
                    break;
                }
            }
        })
        .detach();
    }

    /// Opening takes half a beat (SETTLE), closing a quarter (LEAVE)
    /// (ComputeFloat 02).
    fn compute_curve(&self) -> &'static vb_app::ease::Curve {
        if self.compute.open {
            &vb_app::ease::SETTLE
        } else {
            &vb_app::ease::LEAVE
        }
    }

    fn compute_arriving(&self) -> bool {
        !self.motion.reduced && ui::clock() - self.compute.opened_at < self.compute_curve().secs()
    }

    /// Take in whatever the jobs have sent.
    fn compute_drain(&mut self, cx: &mut Context<Self>) {
        let k = &mut self.compute;
        // An ending shown in the window has been seen: its FILES dot fades
        // two beats later and goes (Subjects ④ A).
        let now = ui::clock();
        let beat = vb_app::rhythm::TEMPO.beat();
        if k.open {
            for seen in k.finished.values_mut() {
                seen.get_or_insert(now);
            }
        }
        k.finished
            .retain(|_, seen| seen.is_none_or(|t| now - t < 3.0 * beat));
        if let Some((rx, _)) = &k.schema_job {
            match rx.try_recv() {
                Ok(Ok(s)) => {
                    k.schema = Some(Arc::new(s));
                    k.schema_job = None;
                }
                Ok(Err(e)) => {
                    k.error = Some(e);
                    k.schema_job = None;
                }
                Err(TryRecvError::Disconnected) => k.schema_job = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some((rx, _)) = &k.latest_job {
            match rx.try_recv() {
                Ok(newest) => {
                    k.settings.newer = newest.filter(|n| Some(n) != k.settings.current.as_ref());
                    let _ = k.settings.save();
                    k.latest_job = None;
                }
                Err(TryRecvError::Disconnected) => k.latest_job = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some((rx, _)) = &k.install_job {
            match rx.try_recv() {
                Ok(Ok((commit, s))) if k.install_pin => {
                    k.install_pin = false;
                    k.pinned = Some(commit.clone());
                    k.schema_for = Some(commit);
                    k.schema = Some(Arc::new(s));
                    k.install_job = None;
                    k.error = None;
                }
                Ok(Ok((commit, s))) => {
                    if k.settings.current.as_ref() != Some(&commit) {
                        k.settings.previous = k.settings.current.take();
                    }
                    k.settings.current = Some(commit.clone());
                    if k.settings.newer.as_ref() == Some(&commit) {
                        k.settings.newer = None;
                    }
                    let _ = k.settings.save();
                    let keep: Vec<&str> = [
                        k.settings.current.as_deref(),
                        k.settings.previous.as_deref(),
                        k.pinned.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .collect();
                    env::prune(&keep);
                    k.schema_for = Some(commit);
                    k.schema = Some(Arc::new(s));
                    k.install_job = None;
                    k.error = None;
                }
                Ok(Err(e)) => {
                    k.error = Some(e);
                    k.install_pin = false;
                    k.install_job = None;
                    k.pending_run = None;
                }
                Err(TryRecvError::Disconnected) => k.install_job = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some((rx, _)) = &k.parse_job {
            match rx.try_recv() {
                Ok(Ok(p)) => {
                    k.selected = p.scope.subjects.iter().cloned().collect();
                    k.proc = Some(p);
                    k.parse_job = None;
                    k.error = None;
                    self.compute_save_proc();
                }
                Ok(Err(e)) => {
                    k.error = Some(e);
                    k.parse_job = None;
                }
                Err(TryRecvError::Disconnected) => k.parse_job = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        let k = &mut self.compute;
        if let Some((rx, _)) = &k.size_job
            && let Ok(n) = rx.try_recv()
        {
            k.env_size = Some(n);
            k.size_job = None;
        }
        if self.compute.proc.is_none() && self.compute.schema.is_some() {
            self.compute_load_proc();
        }
        if let Some(one) = self.compute.pending_run
            && self.compute.schema.is_some()
            && self.compute.install_job.is_none()
        {
            self.compute.pending_run = None;
            self.compute_run(one, cx);
        }
        self.compute_drain_run(cx);
        self.tools_drain(cx);
    }

    fn compute_drain_run(&mut self, cx: &mut Context<Self>) {
        let mut events = Vec::new();
        let mut finished = false;
        let Some(r) = &self.compute.running else { return };
        loop {
            match r.rx.try_recv() {
                Ok(e) => events.push(e),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
            }
        }
        let k = &mut self.compute;
        for e in events {
            match e {
                run::Event::Line { line, .. } => {
                    k.log.push_back(line);
                    while k.log.len() > LOG_LINES {
                        k.log.pop_front();
                    }
                }
                run::Event::Finished { subject, record } => {
                    if let Some(r) = k.running.as_mut() {
                        r.queue.retain(|s| s != &subject);
                        r.subject = None;
                        r.stage = None;
                    }
                    k.finished.insert(subject.clone(), None);
                    if let Some(check) = &k.check
                        && let Some(q) = compute::qc::Review::read(&run::work_dir(&check.root, &subject))
                    {
                        k.qc.insert(subject.clone(), q);
                    }
                    k.records.insert(subject, record);
                }
                run::Event::Writing { subject } => {
                    if let Some(r) = k.running.as_mut() {
                        r.queue.retain(|s| s != &subject);
                        r.subject = Some((subject, Instant::now())); // clock: real
                        r.stage = None;
                    }
                }
                run::Event::Stage { subject, stage, label } => {
                    if let Some(r) = k.running.as_mut() {
                        if r.subject.as_ref().is_none_or(|(s, _)| s != &subject) {
                            r.queue.retain(|s| s != &subject);
                            r.subject = Some((subject, Instant::now())); // clock: real
                        }
                        r.stage = Some((stage, label, Instant::now())); // clock: real
                    }
                }
            }
        }
        if finished {
            self.compute.running = None;
            if self.compute.off_after_run {
                self.compute.off_after_run = false;
                self.compute_set_enabled(false, cx);
            }
            // The queue goes on (ComputeTools 06).
            self.tools_pump(cx);
        }
    }
}

pub(crate) fn today() -> String {
    // Days since the epoch to a civil date (Howard Hinnant's algorithm).
    let days = (compute::now() / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

// --- Actions ----------------------------------------------------------------

impl VoxelBase {
    /// Install ffs: `commit`, or the newest on its default branch. The
    /// environment is made with uv; there is no progress, only time.
    fn compute_install(&mut self, commit: Option<String>, cx: &mut Context<Self>) {
        if self.compute.install_job.is_some() {
            return;
        }
        self.compute.error = None;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let result = (|| {
                let commit = match commit {
                    Some(c) => c,
                    None => env::latest_commit().ok_or_else(|| "git ls-remote: no answer".to_string())?,
                };
                env::install(&commit).map_err(|e| e.0)?;
                let s = schema::Schema::load(&commit)?;
                Ok((commit, s))
            })();
            let _ = tx.send(result);
        });
        self.compute.install_job = Some((rx, Instant::now())); // clock: real
        self.compute_tick(cx);
    }

    /// Back to the ffs before (Latest ③ A).
    fn compute_go_back(&mut self, cx: &mut Context<Self>) {
        let k = &mut self.compute;
        let Some(prev) = k.settings.previous.clone() else { return };
        if !env::installed(&prev) {
            return self.compute_install(Some(prev), cx);
        }
        k.settings.previous = k.settings.current.replace(prev);
        let _ = k.settings.save();
        k.schema = None;
        k.schema_for = None;
        self.compute_refresh(false);
        self.compute_tick(cx);
    }

    /// RUN: the chosen subjects one after another; `one_only` stops after
    /// the first so it can be looked at (Subjects ③ A).
    pub(crate) fn compute_run(&mut self, one_only: bool, cx: &mut Context<Self>) {
        if self.compute.running.is_some() {
            return;
        }
        // One thing at a time: PROC waits for the tool (ComputeTools 06).
        if self.compute.tools.running() {
            self.compute.tools.proc_after = Some(one_only);
            cx.notify();
            return;
        }
        let Some(commit) = self.compute.commit().filter(|c| env::installed(c)) else {
            self.compute.pending_run = Some(one_only);
            return self.compute_install(None, cx);
        };
        let (Some(s), Some(check)) = (self.compute.schema.clone(), self.compute.check.as_ref()) else {
            self.compute.pending_run = Some(one_only);
            return self.compute_tick(cx);
        };
        let mut queue: Vec<String> = self
            .compute
            .selected
            .iter()
            .filter(|n| check.runnable(n))
            .cloned()
            .collect();
        if one_only {
            queue.truncate(1);
        }
        if queue.is_empty() {
            return;
        }
        self.compute_save_proc();
        let Some(proc) = self.compute.proc.clone() else { return };
        let handle = run::Handle::default();
        let (tx, rx) = channel();
        let h = handle.clone();
        let subjects = queue.clone();
        std::thread::spawn(move || {
            for sub in subjects {
                if h.stopped() {
                    break;
                }
                run::run_subject(&commit, &proc, &s, &sub, &tx, &h);
            }
        });
        self.compute.log.clear();
        self.compute.running = Some(Running { rx, handle, subject: None, stage: None, queue });
        self.compute_tick(cx);
        cx.notify();
    }

    pub(crate) fn compute_stop(&mut self) {
        if let Some(r) = &self.compute.running {
            r.handle.stop();
        }
    }

    /// The workspace menu's switch (Menu). Off hides the tile, the window
    /// and the ⌘K entries; results and layers stay.
    pub(crate) fn compute_set_enabled(&mut self, on: bool, cx: &mut Context<Self>) {
        let k = &mut self.compute;
        k.settings.enabled = on;
        k.asking_stop = false;
        k.asking_delete = false;
        if !on {
            k.open = false;
            k.editing = None;
            k.env_size = None;
        }
        if let Err(e) = k.settings.save() {
            self.show_toast(format!("compute.json: {e}"), false, cx);
        }
        cx.notify();
    }

    /// Delete the compute environment (Menu ② ③ A: only while off; the
    /// environments and option tables go, results and proc.toml stay).
    pub(crate) fn compute_delete_env(&mut self, cx: &mut Context<Self>) {
        let k = &mut self.compute;
        k.asking_delete = false;
        match env::delete_all() {
            Ok(()) => {
                k.settings.current = None;
                k.settings.previous = None;
                k.settings.newer = None;
                let _ = k.settings.save();
                k.schema = None;
                k.schema_for = None;
                k.env_size = Some(0);
                let text = self.ctr("计算环境已删除。", "The compute environment was deleted.").to_string();
                self.show_toast(text, true, cx);
            }
            Err(e) => self.show_toast(format!("{e}"), false, cx),
        }
        cx.notify();
    }

    /// Measure the environment for the menu (a walk over ~2 GB of files,
    /// so off the interface thread).
    pub(crate) fn compute_measure(&mut self, cx: &mut Context<Self>) {
        let k = &mut self.compute;
        if k.env_size.is_some() || k.size_job.is_some() {
            return;
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(env::size(&env::root()));
        });
        k.size_job = Some((rx, Instant::now())); // clock: real
        self.compute_tick(cx);
    }

    /// Set or clear an option shared by every subject.
    pub(crate) fn compute_set(&mut self, dest: &str, v: Option<toml::Value>) {
        if let Some(p) = self.compute.proc.as_mut() {
            p.set(dest, v);
        }
        self.compute_save_proc();
    }

    pub(crate) fn compute_set_recipe(&mut self, r: Option<String>) {
        if let Some(p) = self.compute.proc.as_mut() {
            p.recipe.base = r;
        }
        self.compute_save_proc();
    }

    /// Choose a subject or let it go; with ⇧, every runnable subject from
    /// the last one clicked to this one takes this one's new state.
    pub(crate) fn compute_toggle_subject(&mut self, name: &str, range: bool) {
        let k = &mut self.compute;
        let on = !k.selected.contains(name);
        let names: Vec<String> = match (&k.check, k.anchor.as_deref()) {
            (Some(check), Some(from)) if range => {
                let order: Vec<&str> = check.subjects.iter().map(|s| s.name.as_str()).collect();
                let (a, b) = (
                    order.iter().position(|n| *n == from),
                    order.iter().position(|n| *n == name),
                );
                match (a, b) {
                    (Some(a), Some(b)) => order[a.min(b)..=a.max(b)]
                        .iter()
                        .filter(|n| check.runnable(n))
                        .map(|n| n.to_string())
                        .collect(),
                    _ => vec![name.to_string()],
                }
            }
            _ => vec![name.to_string()],
        };
        for n in names {
            if on {
                k.selected.insert(n);
            } else {
                k.selected.remove(&n);
            }
        }
        k.anchor = Some(name.to_string());
        self.compute_save_proc();
    }

    /// The left shows `name` (`sub-07`), as ⌘⇧↑↓ would (Subjects L2).
    fn compute_show_subject(&mut self, name: &str, cx: &mut Context<Self>) {
        let key = name.strip_prefix("sub-").unwrap_or(name).to_string();
        self.go_to_subject(key, true, cx);
        cx.notify();
    }

    /// A ⌘ click on a subject in FILES while PROC is open: the same choice
    /// as the dot here (Subjects ① C). False when PROC is not there to take
    /// it, so the click does what it always does.
    pub(crate) fn compute_pick_from_files(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let name = format!("sub-{key}");
        let k = &self.compute;
        if !k.open
            || k.proc.is_none()
            || k.running.is_some()
            || !k.check.as_ref().is_some_and(|c| c.runnable(&name))
        {
            return false;
        }
        self.compute_toggle_subject(&name, false);
        cx.notify();
        true
    }

    /// A FILES subject row while PROC is open: chosen (drawn with the
    /// multi-choice ground).
    pub(crate) fn compute_chosen(&self, key: &str) -> bool {
        let k = &self.compute;
        k.open && k.proc.is_some() && k.selected.contains(&format!("sub-{key}"))
    }

    /// The progress dot at the end of a FILES subject row (Subjects L3):
    /// queued, running, done or failed, and how strongly it shows. Only
    /// while it runs and until the window has shown the ending (④ A).
    pub(crate) fn compute_files_mark(&self, key: &str) -> Option<(FilesMark, f32)> {
        let k = &self.compute;
        let name = format!("sub-{key}");
        if let Some(r) = &k.running {
            if r.subject.as_ref().is_some_and(|(n, _)| *n == name) {
                return Some((FilesMark::Running, 1.0));
            }
            if r.queue.contains(&name) {
                return Some((FilesMark::Queued, 1.0));
            }
        }
        let seen = k.finished.get(&name)?;
        let beat = vb_app::rhythm::TEMPO.beat();
        let a = seen.map_or(1.0, |t| {
            (1.0 - (ui::clock() - t - 2.0 * beat) / beat).clamp(0.0, 1.0) as f32
        });
        let failed = k
            .records
            .get(&name)
            .is_some_and(|r| r.status == run::Status::Failed);
        (a > 0.0).then_some((
            if failed {
                FilesMark::Failed
            } else {
                FilesMark::Done
            },
            a,
        ))
    }

    /// Start typing into an option's field (or the import field).
    fn compute_begin_edit(&mut self, what: Edit) {
        let text = match &what {
            Edit::Opt(dest) => self
                .compute
                .proc
                .as_ref()
                .and_then(|p| p.value(None, dest))
                .map(short_value)
                .unwrap_or_default(),
            Edit::Import | Edit::Fill(_) | Edit::ToolOpt(..) | Edit::ToolCmd => String::new(),
        };
        self.composing = None;
        self.renaming = None;
        self.compute.editing = Some((what, text));
    }

    /// ↵ in the field: the value is read by the option's kind; an empty
    /// field clears it. A pasted command goes to ffs's own parser.
    pub(crate) fn compute_commit_edit(&mut self, cx: &mut Context<Self>) {
        let Some((what, text)) = self.compute.editing.take() else { return };
        if matches!(what, Edit::ToolOpt(..) | Edit::ToolCmd) {
            return self.tools_commit_edit(what, text, cx);
        }
        match what {
            Edit::Opt(dest) => {
                let Some(o) = self.compute.schema.as_ref().and_then(|s| s.get(&dest)).cloned() else { return };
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
                self.compute_set(&dest, v);
            }
            Edit::Fill(field) => {
                let t = text.trim();
                if t.is_empty() {
                    return;
                }
                let value = match field.as_str() {
                    "PhaseEncodingDirection" => toml::Value::String(t.to_string()),
                    f => {
                        let nums: Result<Vec<f64>, _> = t
                            .split([' ', ','])
                            .filter(|w| !w.is_empty())
                            .map(str::parse::<f64>)
                            .collect();
                        match nums {
                            Ok(n) if f == "SliceTiming" && !n.is_empty() => {
                                toml::Value::Array(n.into_iter().map(toml::Value::Float).collect())
                            }
                            Ok(n) if n.len() == 1 => toml::Value::Float(n[0]),
                            _ => {
                                let msg = self.ctr("要数字（秒）", "Numbers, please (seconds)");
                                self.show_toast(format!("{msg}: {t}"), false, cx);
                                return;
                            }
                        }
                    }
                };
                if self.compute.proc.is_none() {
                    let t = self.ctr("先装好计算环境，才能记下补的值", "Install the environment first to keep what is filled in");
                    self.show_toast(t.into(), false, cx);
                    return;
                }
                let k = &mut self.compute;
                let (Some(check), Some(p)) = (k.check.as_ref(), k.proc.as_mut()) else {
                    return;
                };
                let Some(g) = check.gaps.iter().find(|g| g.field == field) else {
                    return;
                };
                let missing: Vec<String> = g
                    .subjects
                    .iter()
                    .filter(|s| !p.fill.get(*s).is_some_and(|m| m.contains_key(&field)))
                    .cloned()
                    .collect();
                let whom: Vec<String> = if k.fill_all {
                    missing
                } else {
                    missing.into_iter().take(1).collect()
                };
                p.set_fill(&whom, &field, value, &today());
                k.filling = None;
                self.compute_save_proc();
            }
            Edit::Import => {
                let Some(commit) = self.compute.commit() else {
                    return;
                };
                let Some(s) = self.compute.schema.clone() else {
                    return;
                };
                let root = self.compute.check.as_ref().map(|c| c.root.clone());
                let words = match compute::cmdline::split(&text) {
                    Ok(w) => w,
                    Err(e) => {
                        self.show_toast(e, false, cx);
                        return;
                    }
                };
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let argv = serde_json::to_string(&words).unwrap_or_default();
                    let r = compute::worker::call(&commit, "parse", Some(&argv)).map(|v| {
                        let values = v.get("values").and_then(|x| x.as_object()).cloned().unwrap_or_default();
                        let unknown: Vec<String> = v
                            .get("unknown")
                            .and_then(|x| x.as_array())
                            .map(|a| a.iter().filter_map(|w| w.as_str().map(str::to_string)).collect())
                            .unwrap_or_default();
                        let mut p = ProcToml::from_parsed(&values, &unknown, &s, &today());
                        // The dataset is the one open on the left.
                        if let Some(root) = root {
                            p.scope.dataset = root.display().to_string();
                        }
                        p
                    });
                    let _ = tx.send(r);
                });
                self.compute.parse_job = Some((rx, Instant::now())); // clock: real
                self.compute_tick(cx);
            }
            Edit::ToolOpt(..) | Edit::ToolCmd => {}
        }
        cx.notify();
    }

    /// Keys while the window's field is being typed in: ↵ keeps, Esc drops.
    pub(crate) fn compute_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.compute.editing.is_none() {
            // Esc puts the window away when nothing is being typed
            // (ComputeClose ② A); in a field it leaves the field first.
            if e.keystroke.key == "escape" && self.compute.open {
                self.toggle_compute(cx);
                return true;
            }
            return false;
        }
        match e.keystroke.key.as_str() {
            "enter" => {
                self.compute_commit_edit(cx);
                true
            }
            "escape" => {
                self.compute.editing = None;
                cx.notify();
                true
            }
            _ => false,
        }
    }

    /// ⌘K "导入 ffs_autoproc 命令": the window opens on the import field.
    pub(crate) fn compute_import_from_palette(&mut self, cx: &mut Context<Self>) {
        if !self.compute.settings.enabled {
            return;
        }
        if !self.compute.open {
            self.toggle_compute(cx);
        }
        self.compute_begin_edit(Edit::Import);
        cx.notify();
    }

    /// Upgrade proc.toml to the installed ffs (Toml 05, second path).
    pub(crate) fn compute_upgrade(&mut self) {
        let Some(s) = self.compute.schema.clone() else {
            return;
        };
        let keep: Vec<String> = self
            .compute
            .upgrade_pick
            .iter()
            .filter(|(_, k)| **k)
            .map(|(n, _)| n.clone())
            .collect();
        if let Some(p) = self.compute.proc.as_mut() {
            p.upgrade(&s, &keep, &today());
        }
        self.compute.upgrade_pick.clear();
        self.compute_save_proc();
    }

    /// Run with the ffs the file was written for (Toml 05, first path).
    pub(crate) fn compute_use_file_version(&mut self, cx: &mut Context<Self>) {
        let Some(commit) = self.compute.proc.as_ref().map(|p| p.ffs.commit.clone()) else { return };
        if commit.is_empty() {
            return;
        }
        // Only for this folder: the installed ffs stays the current one.
        if env::installed(&commit) {
            let k = &mut self.compute;
            k.pinned = (k.settings.current.as_ref() != Some(&commit)).then_some(commit);
            k.schema = None;
            k.schema_for = None;
            self.compute_refresh(false);
            self.compute_tick(cx);
        } else {
            self.compute_install(Some(commit), cx);
            self.compute.install_pin = self.compute.install_job.is_some();
        }
    }

    /// Back to the installed ffs after running at the file's version.
    fn compute_unpin(&mut self, cx: &mut Context<Self>) {
        let k = &mut self.compute;
        if k.pinned.take().is_none() {
            return;
        }
        k.schema = None;
        k.schema_for = None;
        let keep: Vec<&str> = [
            k.settings.current.as_deref(),
            k.settings.previous.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect();
        env::prune(&keep);
        self.compute_refresh(false);
        self.compute_tick(cx);
    }
}

// --- Drawing ----------------------------------------------------------------

pub(crate) fn hair() -> Div {
    div().h(px(1.0)).flex_none().bg(line(0.06))
}

pub(crate) fn head(title: &str) -> Div {
    div().pt(px(4.0)).child(ui::mono(title.to_string(), 10.0).text_color(c(TEXT_4)))
}

/// A row: a status dot, a key, then what it says.
fn row(dot: Option<gpui::Rgba>, key: impl Into<SharedString>, value: impl IntoElement) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(10.0))
        .py(px(5.0))
        .child(
            div()
                .w(px(6.0))
                .h(px(14.0))
                .flex()
                .items_center()
                .flex_none()
                .children(dot.map(|d| ui::dot(d, 5.0))),
        )
        .child(
            {
                let key: SharedString = key.into();
                let k2 = key.clone();
                let need: ui::Need = std::rc::Rc::new(move |cx| ui::tracked_width(cx, &k2, ui::MONO, 10.0, 0.04));
                div().w(px(116.0)).flex_none().child(ui::cut(
                    ui::tracked(key, ui::MONO, 10.0, 0.04).text_color(c(TEXT_3)),
                    need,
                    c(ui::FROSTED),
                ))
            },
        )
        .child(div().flex_1().min_w_0().text_size(px(11.0)).text_color(c(TEXT_2)).child(value))
}

pub(crate) fn word(id: String, text: &str, on: bool) -> Stateful<Div> {
    // 4 px of room on each side to click in, taken back by the margin so
    // the words keep their places; the underline stays under the word.
    ui::hit(SharedId(id))
        .flex_none()
        .mx(px(-4.0))
        .px(px(4.0))
        .cursor_pointer()
        .text_color(if on { c(TEXT) } else { c(TEXT_4) })
        .hover(|s| s.text_color(c(TEXT)))
        .child(
            div()
                .pb(px(1.0))
                .border_b_1()
                .border_color(if on { c(TEXT) } else { gpui::transparent_black().into() })
                .child(ui::tracked(text, ui::MONO, 10.0, 0.04)),
        )
}

pub(crate) fn link(id: String, text: impl Into<SharedString>) -> Stateful<Div> {
    ui::hit(SharedId(id))
        .flex_none()
        .mx(px(-4.0))
        .px(px(4.0))
        .cursor_pointer()
        .child(ui::tracked(text.into(), ui::MONO, 9.0, 0.06).text_color(c(TEXT_2)))
        .hover(|s| s.opacity(0.75))
}

impl VoxelBase {
    /// The window, floating beside the column (or its rail).
    pub(crate) fn compute_panel(&self, layout: &Layout, cx: &mut Context<Self>) -> Option<AnyElement> {
        let k = &self.compute;
        // Leaving plays the arrival backwards (ComputeClose 03).
        let leaving = !k.open && self.compute_arriving();
        if !(k.open || leaving) || !k.settings.enabled || (self.start && !self.idle_column()) {
            return None;
        }
        let s = self.scale as f32;
        let r = layout.inspector;
        let right = r.x as f32 / s - vb_app::chrome::COLUMN_GAP as f32;
        // Room first, then content (ComputeFloat 02): opening, the width
        // grows from the right edge and the content fades in over the
        // second half; closing, the content goes over the first half while
        // the width follows. A click mid-way jumps to the end and turns
        // back (toggle restarts the clock); reduced motion is the end.
        let (width, shown) = if self.motion.reduced {
            (1.0, 1.0)
        } else {
            let curve = self.compute_curve();
            let p = ((ui::clock() - k.opened_at) / curve.secs()).clamp(0.0, 1.0);
            let half = |x: f64| x.clamp(0.0, 1.0) as f32;
            if k.open {
                (curve.at(p) as f32, half((p - 0.5) * 2.0))
            } else {
                (1.0 - curve.at(p) as f32, 1.0 - half(p * 2.0))
            }
        };
        let w = PANEL_W * width;
        let grip = k
            .handle
            .as_ref()
            .map_or(0.0, |h| h.eased(self.motion.reduced));
        let halo = |blur: f32, o: f32| gpui::BoxShadow {
            color: ca(0xFFFFFF, o * grip).into(),
            offset: gpui::point(px(0.0), px(0.0)),
            blur_radius: px(blur),
            spread_radius: px(0.0),
            inset: false,
        };
        // Five dots down the middle of the left edge, lit together under
        // the pointer, as the column's own handle is; a click puts the
        // window away (ComputeClose ① C). Only the dots and a little round
        // them answer: the rest of the edge is passed over on the way in
        // from the column, and a click there closed the window by mistake.
        let handle = div()
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(px(14.0))
            .flex()
            .items_center()
            .child(
                ui::hit("compute-handle")
                    .w_full()
                    .h(px(HANDLE_H))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(div().flex().flex_col().gap(px(2.0)).children((0..5).map(|_| {
                        div()
                            .size(px(3.0))
                            .rounded_full()
                            .bg(ca(0xFFFFFF, 0.3 + 0.7 * grip))
                            .when(grip > 0.0, |d| d.shadow(vec![halo(4.0, 0.6), halo(10.0, 0.25)]))
                    })))
                    .on_hover(cx.listener(|this, over: &bool, _, cx| {
                        if this.compute.handle.as_mut().is_some_and(|h| h.set(*over)) {
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_compute(cx))),
            );
        let body = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(14.0))
            .pb(px(14.0))
            .children(self.compute_env_block(cx))
            .children(self.tools_scope_block(cx))
            .children(self.tools_verb_block(cx));
        // PROC (a subject or the dataset) or a verb's tools (ComputeOpen 04).
        let body = if self.tools_page().is_none() {
            body.children(self.compute_data_block(cx))
                .children(self.compute_version_block(cx))
                .children(self.compute_recipe_block(cx))
                .children(self.compute_subjects_block(cx))
                .children(self.compute_options_block(cx))
                .children(self.compute_command_block(cx))
                .children(self.compute_run_block(cx))
        } else {
            body.children(self.tools_page_block(cx))
        }
        .children(self.tools_runs_block(cx));
        let commit = k.commit();
        let commit = commit.as_deref().map(compute::short).unwrap_or("");
        Some(
            div()
                .absolute()
                .left(px(right - w))
                .top(px(r.y as f32 / s))
                .w(px(w))
                .h(px(r.h as f32 / s))
                .overflow_hidden()
                .occlude()
                .child(
                    ui::glass(8.0).size_full().overflow_hidden().child(
                        // Laid out at the full width and cut by the moving
                        // left edge: nothing re-wraps while it moves.
                        div()
                            .absolute()
                            .top_0()
                            .right_0()
                            .w(px(PANEL_W))
                            .h_full()
                            .opacity(shown)
                            .flex()
                            .flex_col()
                            .child(
                                ui::section_head(
                                    "compute",
                                    Some(
                                        ui::mono(format!("ffs {commit}"), 9.0)
                                            .text_color(c(TEXT_4))
                                            .into_any_element(),
                                    ),
                                )
                                .flex_none(),
                            )
                            .child(
                                ui::probe(div(), ui::Probe::Scroll, "compute-scroll")
                                    .id("compute-scroll")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .child(body),
                            ),
                    ),
                )
                .child(handle)
                .into_any_element(),
        )
    }

    /// The environment: missing uv, not installed, installing, a newer ffs,
    /// going back (Latest 03).
    fn compute_env_block(&self, cx: &mut Context<Self>) -> Option<Div> {
        let k = &self.compute;
        let mut out = div().flex().flex_col().gap(px(6.0));
        let mut any = false;
        if let Some((_, since)) = &k.install_job {
            any = true;
            out = out.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(ui::waiting_dots(5, 3.0, 2.0, !self.motion.reduced))
                    .child(ui::mono(self.ctr("正在安装 ffs", "Installing ffs"), 10.0).text_color(c(TEXT_2)))
                    .child(div().flex_1())
                    .child(ui::mono(clock_text(since.elapsed().as_secs_f64()), 10.0).text_color(c(TEXT_3))),
            );
        } else if k.settings.current.is_none() {
            any = true;
            if env::uv().is_none() {
                out = out.child(
                    ui::prose(self.ctr(
                        "计算环境要用 uv 安装。先在终端里装好 uv（astral.sh/uv），再回到这里。",
                        "The compute environment is installed with uv. Install uv first (astral.sh/uv), then come back here.",
                    ))
                    .text_size(px(11.0))
                    .text_color(c(TEXT_2)),
                );
            } else {
                out = out
                    .child(
                        ui::prose(self.ctr(
                            "计算环境还没有安装（约 2 GB）。第一次运行时会装上最新的 ffs，也可以现在装。",
                            "The compute environment is not installed yet (about 2 GB). The first run installs the newest ffs; it can be installed now too.",
                        ))
                        .text_size(px(11.0))
                        .text_color(c(TEXT_2)),
                    )
                    .child(
                        div().flex().child(
                            ui::raised("compute-install", 4.0)
                                .px(px(12.0))
                                .py(px(6.0))
                                .child(ui::mono(self.ctr("现在安装", "Install now"), 10.0).text_color(c(TEXT)))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.compute_install(None, cx);
                                    cx.notify();
                                })),
                        ),
                    );
            }
        } else if k.schema.is_none() && k.schema_job.is_some() {
            any = true;
            out = out.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(ui::waiting_dots(5, 3.0, 2.0, !self.motion.reduced))
                    .child(ui::mono(self.ctr("读取 ffs 选项表", "Reading ffs's options"), 10.0).text_color(c(TEXT_3))),
            );
        }
        if let Some(e) = &k.error {
            any = true;
            out = out.child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(div().pt(px(4.0)).child(ui::dot(c(LIVE), 5.0)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(ui::MONO)
                            .text_size(px(10.0))
                            .text_color(c(TEXT_2))
                            .child(e.clone()),
                    ),
            );
        }
        // A newer ffs, and how far the interface was checked (Latest 03).
        if let Some(cur) = k.settings.current.as_deref()
            && k.install_job.is_none()
        {
            let mut line = div().flex().items_center().gap(px(10.0));
            let mut shown = false;
            if let Some(newer) = k.settings.newer.as_deref().filter(|_| !self.compute.running()) {
                shown = true;
                let label = format!("{} · {}", self.ctr("ffs 有新提交", "A newer ffs"), compute::short(newer));
                line = line
                    .child(ui::dot(c(TEXT_4), 5.0))
                    .child(ui::mono(label, 9.0).text_color(c(TEXT_4)))
                    .child(div().flex_1())
                    .child(link("compute-update".into(), self.ctr("更新 ›", "Update ›")).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            let n = this.compute.settings.newer.clone();
                            this.compute_install(n, cx);
                            cx.notify();
                        },
                    )));
            } else if compute::short(cur) != compute::VERIFIED_FFS {
                shown = true;
                let label = format!(
                    "ffs {} · {} {}",
                    compute::short(cur),
                    self.ctr("界面验证到", "interface checked to"),
                    compute::VERIFIED_FFS
                );
                line = line.child(ui::dot(c(TEXT_4), 5.0)).child(ui::mono(label, 9.0).text_color(c(TEXT_4))).child(div().flex_1());
                if let Some(prev) = k.settings.previous.as_deref() {
                    let label = format!("{} {}", self.ctr("退回", "Back to"), compute::short(prev));
                    line = line.child(link("compute-back".into(), label).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.compute_go_back(cx);
                        cx.notify();
                    })));
                }
            }
            if shown {
                any = true;
                out = out.child(line);
            }
        }
        any.then_some(out)
    }

    /// DATA: what the open folder is to ffs (NotBids L0–L4).
    fn compute_data_block(&self, cx: &mut Context<Self>) -> Option<Div> {
        let k = &self.compute;
        let mut out = div().flex().flex_col().child(head("data"));
        let Some(check) = &k.check else {
            return Some(out.child(
                ui::prose(self.ctr(
                    "PROC 需要一个 BIDS 数据集：在左边打开它的文件夹。",
                    "PROC needs a BIDS dataset: open its folder on the left.",
                ))
                .text_size(px(11.0))
                .text_color(c(TEXT_3)),
            ));
        };
        let name = check.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        out = out.child(
            div()
                .flex()
                .items_baseline()
                .gap(px(10.0))
                .pt(px(4.0))
                .child(ui::mono(name, 11.0).text_color(c(TEXT)))
                .child(div().flex_1())
                .child(ui::mono(format!("{} sub", check.subjects.len()), 9.0).text_color(c(TEXT_4))),
        );
        let small = |text: &str, colour: u32| ui::prose(text).text_size(px(11.0)).text_color(c(colour));
        match check.level {
            bids::Level::NotBids => {
                out = out.child(small(
                    self.ctr("PROC 需要 BIDS 数据集。单个文件的计算以后放在 TOOLS 里。", "PROC needs a BIDS dataset. Single-file tools will live under TOOLS."),
                    TEXT_2,
                ));
                if check.dicom {
                    out = out.child(small(
                        self.ctr(
                            "这个文件夹是 DICOM，需要先在外部转换（如 dcm2niix、heudiconv）。",
                            "This folder holds DICOM: convert it outside first (dcm2niix, heudiconv).",
                        ),
                        TEXT_3,
                    ));
                }
                return Some(out);
            }
            bids::Level::Inside => {
                out = out.child(small(
                    self.ctr("你打开的是数据集里的一个文件夹，按它所在的数据集处理。", "The folder opened is inside a dataset; the whole dataset is used."),
                    TEXT_4,
                ));
            }
            bids::Level::Missing => {
                out = out.child(small(
                    self.ctr("还不能跑。下面这些要在数据集里改，改完重新打开这一页。", "Not runnable yet. These need fixing in the dataset; reopen this page after."),
                    TEXT_2,
                ));
                let en = vb_app::i18n::english();
                for p in &check.problems {
                    let at = if p.at == "/" { self.ctr("根目录", "root").to_string() } else { p.at.clone() };
                    out = out.child(row(Some(c(LIVE)), at, if en { p.what_en.clone() } else { p.what_zh.clone() }));
                }
            }
            bids::Level::Fits | bids::Level::Fields => {}
        }
        for g in &check.gaps {
            out = out.child(self.compute_gap_rows(g, cx));
        }
        Some(out)
    }

    /// A field some runs lack (NotBids L2): who lacks it, "补上 ›" to give
    /// it here, and who has been given it (grey). Given, it goes into
    /// proc.toml's [fill]; the dataset is not touched (03).
    fn compute_gap_rows(&self, g: &bids::Gap, cx: &mut Context<Self>) -> Div {
        let k = &self.compute;
        let field = g.field.to_string();
        let given = |s: &String| {
            k.proc
                .as_ref()
                .and_then(|p| p.fill.get(s))
                .and_then(|m| m.get(&field))
                .cloned()
        };
        let missing: Vec<&String> = g.subjects.iter().filter(|s| given(s).is_none()).collect();
        let can_fill = k.proc.is_some()
            && compute::proc_toml::FILLED.iter().any(|(f, dest)| {
                *f == g.field && k.schema.as_ref().is_some_and(|s| s.get(dest).is_some())
            });
        let open = k.filling.as_deref() == Some(g.field);
        let mut out = div().flex().flex_col();
        if !missing.is_empty() {
            let who = missing
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let f2 = field.clone();
            let value = div()
                .flex()
                .flex_wrap()
                .gap(px(8.0))
                .child(div().child(format!("{who} · {} {}", g.stage, self.ctr("暗", "off"))))
                .when(can_fill && !open, |d| {
                    d.child(
                        link(
                            format!("compute-fill-{field}"),
                            self.ctr("补上 ›", "Give it ›"),
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.compute.filling = Some(f2.clone());
                                this.compute.fill_all = false;
                                this.compute_begin_edit(Edit::Fill(f2.clone()));
                                cx.notify();
                            },
                        )),
                    )
                });
            out = out.child(row(Some(c(TEXT)), g.field, value));
        }
        if open && !missing.is_empty() {
            let (why_zh, why_en, unit) = match g.field {
                "SliceTiming" => (
                    "01 层时校正要它：每层的采集时间（秒），按层的顺序，空格分开。", // i18n: pair
                    "Stage 01 needs it: each slice's acquisition time (s), in slice order, space-separated.",
                    "s",
                ),
                "TotalReadoutTime" => (
                    "04 畸变校正要它。可以从扫描参数算：有效回波间隔 × (相位编码步数 − 1)。", // i18n: pair
                    "Stage 04 needs it. From the scan: effective echo spacing × (phase-encoding steps − 1).",
                    "s",
                ),
                _ => (
                    "04 要知道哪一对场图方向相反：写功能像的相位编码方向标签（如 AP）。", // i18n: pair
                    "Stage 04 pairs the opposite fieldmaps: the BOLD runs' phase-encoding label (e.g. AP).",
                    "",
                ),
            };
            let editing = matches!(&k.editing, Some((Edit::Fill(f), _)) if *f == field);
            let text = if editing {
                k.editing
                    .as_ref()
                    .map(|(_, t)| self.with_caret(t))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let f3 = field.clone();
            let first = missing[0].clone();
            let all = k.fill_all;
            let n = missing.len();
            out = out.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .pl(px(16.0))
                    .pb(px(6.0))
                    .child(
                        ui::prose(self.ctr(why_zh, why_en))
                            .text_size(px(10.0))
                            .text_color(c(TEXT_3)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                ui::hit(SharedId(format!("compute-fill-field-{field}")))
                                    .flex_1()
                                    .min_w_0()
                                    .min_h(px(22.0))
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(line(if editing { 0.32 } else { 0.12 }))
                                    .cursor_text()
                                    .font_family(ui::MONO)
                                    .text_size(px(10.0))
                                    .text_color(c(TEXT))
                                    .child(text)
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.compute_begin_edit(Edit::Fill(f3.clone()));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                ui::mono(format!("{unit} ↵"), 9.0)
                                    .flex_none()
                                    .text_color(c(TEXT_4)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(12.0))
                            .child(
                                word(
                                    format!("compute-fill-one-{field}"),
                                    &format!("{} {first}", self.ctr("只补", "only")),
                                    !all,
                                )
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.compute.fill_all = false;
                                        cx.notify();
                                    },
                                )),
                            )
                            .when(n > 1, |d| {
                                d.child(
                                    word(
                                        format!("compute-fill-all-{field}"),
                                        &format!(
                                            "{} ({n})",
                                            self.ctr("所有缺它的被试", "every subject lacking it")
                                        ),
                                        all,
                                    )
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            this.compute.fill_all = true;
                                            cx.notify();
                                        },
                                    )),
                                )
                            }),
                    ),
            );
        }
        let filled: Vec<(String, String)> = g
            .subjects
            .iter()
            .filter_map(|s| given(s).map(|f| (s.clone(), short_value(&f.value))))
            .collect();
        for (sub, v) in filled {
            out = out.child(row(
                Some(c(TEXT_4)),
                if missing.is_empty() {
                    g.field.to_string()
                } else {
                    String::new()
                },
                format!("{sub} · {} {v}", self.ctr("你填的", "given")),
            ));
        }
        out
    }

    /// Where the installed ffs stands against proc.toml (Toml 04 / 05).
    fn compute_version_block(&self, cx: &mut Context<Self>) -> Option<Div> {
        let k = &self.compute;
        // Running at the file's version: say so, with the way back.
        if let (Some(pin), Some(cur)) = (k.pinned.as_deref(), k.settings.current.as_deref()) {
            let what = format!(
                "{} {}",
                self.ctr(
                    "按文件里的版本跑，只对这个文件夹；装着的仍是",
                    "Running at the file's version, for this folder only; installed is still"
                ),
                compute::short(cur)
            );
            let back = link(
                "compute-unpin".into(),
                self.ctr("回到装着的版本 ›", "Back to the installed one ›"),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.compute_unpin(cx);
                cx.notify();
            }));
            return Some(div().flex().flex_col().child(row(
                Some(c(TEXT)),
                format!("ffs {}", compute::short(pin)),
                div().flex().flex_col().gap(px(4.0)).child(what).child(back),
            )));
        }
        let (Some(p), Some(s)) = (&k.proc, &k.schema) else {
            return None;
        };
        if p.ffs.commit.is_empty() {
            return None;
        }
        let v = p.version(s);
        let from = compute::short(&p.ffs.commit).to_string();
        let to = s.commit.as_deref().map(compute::short).unwrap_or("").to_string();
        let mut out = div().flex().flex_col();
        match &v {
            Version::Same => return None,
            Version::Differs => {
                return Some(out.child(row(
                    Some(c(TEXT_4)),
                    format!("{from} → {to}"),
                    self.ctr("ffs 版本不同，这份设置用到的没有变化", "Another ffs; nothing this file relies on changed"),
                )));
            }
            Version::Defaults(d) => {
                out = out.child(row(
                    Some(c(TEXT)),
                    format!("{from} → {to}"),
                    self.ctr("这些默认值变了，同一份设置会得到不同的处理", "These defaults changed: the same file now means other processing"),
                ));
                for (name, a, b) in d {
                    out = out.child(self.compute_upgrade_row(
                        name,
                        format!("{} → {}", json_text(a), json_text(b)),
                        [
                            (self.ctr("保持旧值", "keep old"), true),
                            (self.ctr("用新默认", "take new"), false),
                        ],
                        cx,
                    ));
                }
            }
            Version::Removed(gone) => {
                out = out.child(row(
                    Some(c(LIVE)),
                    format!("{from} → {to}"),
                    self.ctr("这些选项在装着的 ffs 里没有了，先选一条路再跑", "These options are gone in the installed ffs; choose a way before running"),
                ));
                for name in gone {
                    out = out.child(self.compute_upgrade_row(
                        name,
                        self.ctr("已删除", "removed").to_string(),
                        [(self.ctr("丢掉", "drop it"), true), ("", false)],
                        cx,
                    ));
                }
            }
        }
        out = out.child(
            div()
                .flex()
                .gap(px(16.0))
                .pl(px(16.0))
                .pt(px(4.0))
                .child(
                    link("compute-file-version".into(), format!("{} {from} ›", self.ctr("按文件里的版本跑", "Run with"))).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.compute_use_file_version(cx);
                            cx.notify();
                        }),
                    ),
                )
                .child({
                    // Only once every line has its answer (Toml 05: no
                    // default walks it for you).
                    let names: Vec<&String> = match &v {
                        Version::Defaults(d) => d.iter().map(|(n, _, _)| n).collect(),
                        Version::Removed(g) => g.iter().collect(),
                        _ => vec![],
                    };
                    let ready = names.iter().all(|n| match &v {
                        Version::Removed(_) => k.upgrade_pick.get(*n) == Some(&true),
                        _ => k.upgrade_pick.contains_key(*n),
                    });
                    let l = link(
                        "compute-upgrade".into(),
                        self.ctr("升级到装着的版本", "Upgrade to the installed one"),
                    );
                    if ready {
                        l.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.compute_upgrade();
                            cx.notify();
                        }))
                    } else {
                        l.opacity(0.35).cursor_default()
                    }
                }),
        );
        Some(out)
    }

    /// One line of an upgrade (Toml 05): the option, what changes, and the
    /// answers to choose from (an empty one is not drawn).
    fn compute_upgrade_row(
        &self,
        name: &str,
        what: String,
        answers: [(&str, bool); 2],
        cx: &mut Context<Self>,
    ) -> Div {
        let picked = self.compute.upgrade_pick.get(name).copied();
        let words = answers
            .into_iter()
            .filter(|(t, _)| !t.is_empty())
            .map(|(t, keep)| {
                let n = name.to_string();
                word(format!("compute-up-{name}-{keep}"), t, picked == Some(keep)).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.compute.upgrade_pick.insert(n.clone(), keep);
                        cx.notify();
                    }),
                )
            });
        row(
            Some(c(if picked.is_some() { TEXT_4 } else { TEXT })),
            name.to_string(),
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(what)
                .child(div().flex().gap(px(12.0)).children(words)),
        )
    }

    fn compute_recipe_block(&self, cx: &mut Context<Self>) -> Option<Div> {
        let k = &self.compute;
        let (Some(p), Some(s)) = (&k.proc, &k.schema) else { return None };
        let current = p.recipe.base.clone();
        let words = s.ladder().into_iter().map(|r| {
            let on = current.as_deref() == Some(r.as_str()) || (r == "simple" && current.as_deref() == Some("simple_linear"));
            let pick = r.clone();
            word(format!("recipe-{r}"), &r, on).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let next = (this.compute.proc.as_ref().and_then(|p| p.recipe.base.clone()) != Some(pick.clone())).then(|| pick.clone());
                this.compute_set_recipe(next);
                cx.notify();
            }))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(head("recipe"))
                .child(div().flex().flex_wrap().gap(px(12.0)).children(words))
                // bare_bones says what it leaves out (board MaskFD 05).
                .when(current.as_deref() == Some("bare_bones"), |d| {
                    d.child(
                        ui::prose(self.tr(
                            "GLM 里没有运动回归、没有 EPI mask；看效果用 simple。",
                            "No motion regressors and no EPI mask in the GLM; for results, use simple.",
                        ))
                        .text_size(px(11.0))
                        .text_color(c(TEXT_3)),
                    )
                }),
        )
    }

    fn compute_subjects_block(&self, cx: &mut Context<Self>) -> Option<Div> {
        let k = &self.compute;
        let check = k.check.as_ref()?;
        if k.proc.is_none() || check.subjects.is_empty() {
            return None;
        }
        let cur_commit = k.commit().unwrap_or_default();
        let running = k.running.as_ref();
        let picks: Vec<(&'static str, &'static str, u8)> = vec![
            ("未做", "Not done", 0), // i18n: pair
            ("全部", "All", 1), // i18n: pair
            ("清空", "None", 2), // i18n: pair
        ];
        let mut groups: BTreeSet<String> = BTreeSet::new();
        for s in &check.subjects {
            if let Some(g) = s.info.get("group") {
                groups.insert(g.clone());
            }
        }
        let quick = div()
            .flex()
            .flex_wrap()
            .gap(px(12.0))
            .children(picks.into_iter().map(|(zh, en, which)| {
                link(format!("compute-pick-{which}"), self.ctr(zh, en)).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let Some(check) = this.compute.check.as_ref() else { return };
                    let names: Vec<String> = check
                        .subjects
                        .iter()
                        .filter(|s| check.runnable(&s.name))
                        .filter(|s| {
                            which != 0
                                || !this
                                    .compute
                                    .records
                                    .get(&s.name)
                                    .is_some_and(|r| r.status == run::Status::Done)
                        })
                        .map(|s| s.name.clone())
                        .collect();
                    this.compute.selected = if which == 2 { BTreeSet::new() } else { names.into_iter().collect() };
                    this.compute_save_proc();
                    cx.notify();
                }))
            }))
            .children(groups.into_iter().map(|g| {
                let label = g.clone();
                link(format!("compute-group-{g}"), label.to_uppercase()).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let Some(check) = this.compute.check.as_ref() else { return };
                    this.compute.selected = check
                        .subjects
                        .iter()
                        .filter(|s| check.runnable(&s.name) && s.info.get("group") == Some(&label))
                        .map(|s| s.name.clone())
                        .collect();
                    this.compute_save_proc();
                    cx.notify();
                }))
            }));
        let left = self.current_subject().map(|k| format!("sub-{k}"));
        let rows = check.subjects.iter().map(|s| {
            let name = s.name.clone();
            let can = check.runnable(&s.name);
            let on = k.selected.contains(&s.name);
            let now = running.and_then(|r| r.subject.as_ref()).filter(|(n, _)| n == &s.name);
            let queued = running.is_some_and(|r| r.queue.contains(&s.name));
            let rec = k.records.get(&s.name);
            let qc = k.qc.get(&s.name);
            let warns = qc.map_or(0, |q| q.warns().count());
            let (state, colour): (String, u32) = if let Some((_, since)) = now {
                let stage = running
                    .and_then(|r| r.stage.as_ref())
                    .map(|(st, label, _)| format!("{st} {}", label.split_whitespace().next().unwrap_or("")))
                    .unwrap_or_else(|| self.ctr("写脚本", "writing").to_string());
                (format!("{} · {}", stage.to_uppercase(), clock_text(since.elapsed().as_secs_f64())), TEXT)
            } else if queued {
                (self.ctr("排队", "QUEUED").to_string(), TEXT_4)
            } else if s.runs == 0 {
                (self.ctr("没有功能像", "NO FUNC").to_string(), TEXT_4)
            } else if let Some(r) = rec {
                let changed = k
                    .proc
                    .as_ref()
                    .zip(k.schema.as_ref())
                    .is_some_and(|(p, sc)| r.settings_changed(p, &s.name, sc));
                match r.status {
                    run::Status::Done if r.commit != cur_commit => (
                        format!("DONE · {}", self.ctr("旧版本", "older ffs")),
                        TEXT_3,
                    ),
                    run::Status::Done if changed => (
                        format!("DONE · {}", self.ctr("设置改过", "settings changed")),
                        TEXT_3,
                    ),
                    run::Status::Done => (format!("DONE · {}", clock_text(r.secs)), TEXT_3),
                    run::Status::Failed => ("FAILED".into(), TEXT),
                    run::Status::Stopped => ("STOPPED".into(), TEXT_3),
                }
            } else if qc.is_some() {
                ("QC".into(), TEXT_3)
            } else {
                (String::new(), TEXT_4)
            };
            let failed = rec.filter(|r| r.status == run::Status::Failed && now.is_none());
            let external = run::external_change(&check.root, &s.name).is_some();
            // Its own values, unlike everyone's (Autoproc: a white dot).
            let own = k.proc.as_ref().map_or(0, |p| p.own_count(&s.name));
            let mark: Div = if now.is_some() {
                ui::dot(c(TEXT), 6.0).opacity(if self.motion.reduced { 1.0 } else { breath() })
            } else if failed.is_some() {
                ui::dot(c(LIVE), 6.0)
            } else if on {
                ui::dot(c(TEXT), 6.0)
            } else {
                div().size(px(6.0)).rounded(px(3.0)).border_1().border_color(line(if can { 0.4 } else { 0.12 }))
            };
            let here = left.as_deref() == Some(s.name.as_str());
            let opened = k.opened_sub.as_deref() == Some(s.name.as_str()) && (rec.is_some() || qc.is_some());
            let (n1, n2, n3) = (name.clone(), name.clone(), name.clone());
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .h(px(24.0))
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        // The dot chooses; ⇧ chooses the run from the last
                        // one (Subjects 01).
                        .child(
                            ui::hit(SharedId(format!("compute-sub-{}", s.name)))
                                .w(px(20.0))
                                .h_full()
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.0))
                                .when(can && running.is_none(), |d| {
                                    d.cursor_pointer().hover(|h| h.bg(line(0.06))).on_click(
                                        cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                            this.compute_toggle_subject(&n1, ev.modifiers().shift);
                                            cx.notify();
                                        }),
                                    )
                                })
                                .child(mark),
                        )
                        // The name shows the subject on the left, the
                        // choice unchanged (L2).
                        .child(
                            ui::hit(SharedId(format!("compute-sub-name-{}", s.name)))
                                .w(px(96.0))
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .px(px(2.0))
                                .rounded(px(3.0))
                                .cursor_pointer()
                                .hover(|h| h.bg(line(0.06)))
                                .child(ui::mono(s.name.clone(), 10.0).text_color(c(if !can {
                                    TEXT_4
                                } else if on || here {
                                    TEXT
                                } else {
                                    TEXT_2
                                })))
                                .when(own > 0, |d| d.child(ui::dot(c(TEXT), 4.0)))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.compute_show_subject(&n2, cx);
                                })),
                        )
                        .child(
                            ui::hit(SharedId(format!("compute-sub-state-{}", s.name)))
                                .flex()
                                .items_center()
                                .px(px(2.0))
                                .rounded(px(3.0))
                                .when((rec.is_some() || qc.is_some()) && now.is_none(), |d| {
                                    d.cursor_pointer().hover(|h| h.bg(line(0.06))).on_click(
                                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            let again = this.compute.opened_sub.as_deref()
                                                == Some(n3.as_str());
                                            this.compute.opened_sub = (!again).then(|| n3.clone());
                                            this.compute.opened_fd = match (&this.compute.check, again) {
                                                (Some(ch), false) => vb_app::tables::proc_runs(&run::work_dir(&ch.root, &n3)),
                                                _ => Vec::new(),
                                            };
                                            this.compute_show_subject(&n3, cx);
                                        }),
                                    )
                                })
                                .child(ui::mono(state, 9.0).text_color(c(colour)))
                                // ffs's flags, counted (ComputeQC 01 A).
                                .when(warns > 0 && now.is_none(), |d| {
                                    d.child(ui::mono(format!(" · {warns} WARN"), 9.0).text_color(c(LIVE)))
                                }),
                        )
                        .child(div().flex_1())
                        .when(external, |d| {
                            d.child(ui::dot(c(TEXT), 4.0)).child(ui::mono(self.ctr("脚本外部改过", "SCRIPT EDITED"), 8.0).text_color(c(TEXT_3)))
                        })
                        .when(here, |d| {
                            d.child(ui::mono("LEFT", 8.0).text_color(c(TEXT_4)).pr(px(4.0)))
                        }),
                )
                .children(
                    failed
                        .filter(|_| !opened)
                        .and_then(|r| r.error.clone())
                        .map(|e| {
                            div()
                                .pl(px(24.0))
                                .pb(px(4.0))
                                .font_family(ui::MONO)
                                .text_size(px(9.0))
                                .text_color(c(TEXT_2))
                                .child(e)
                        }),
                )
                .children(
                    rec.filter(|_| opened)
                        .map(|r| self.compute_record_rows(&s.name, r, cx)),
                )
                .children(
                    (opened && rec.is_none())
                        .then(|| self.compute_qc_rows(&s.name, cx))
                        .flatten()
                        .map(|q| q.pl(px(24.0)).pb(px(6.0))),
                )
        });
        let n = k.selected.len();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .child(head("subjects"))
                        .child(div().flex_1())
                        .child(ui::mono(format!("{n} / {}", check.subjects.len()), 9.0).text_color(c(TEXT_4))),
                )
                .child(quick)
                .child(div().flex().flex_col().children(rows)),
        )
    }

    /// Under the moco stage, a line per run: its largest FD and the frame,
    /// lit above 0.5 mm; a click opens the run at that frame (board MaskFD
    /// 04 A).
    fn compute_fd_rows(&self, name: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(check) = &self.compute.check else {
            return Vec::new();
        };
        self.compute
            .opened_fd
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                let (k, v) = vb_app::tables::fd_peak(&r.fd)?;
                let bold = vb_app::tables::bold_of(&check.root, name, r);
                let prov = fd_prov(&check.root, name);
                let lit = v > 0.5;
                let row = ui::hit(SharedId(format!("proc-fd-{i}")))
                    .flex()
                    .items_baseline()
                    .gap(px(8.0))
                    .pl(px(64.0))
                    .rounded(px(3.0))
                    .child(ui::mono(r.label.clone(), 9.0).flex_1().min_w_0().text_color(c(TEXT_3)))
                    .child(
                        ui::mono(
                            format!("fd ↑ {} · {v:.2}{}", k + 1, if bold.is_some() { " ›" } else { "" }),
                            9.0,
                        )
                        .flex_none()
                        .text_color(if lit { c(TEXT) } else { c(TEXT_4) }),
                    );
                Some(match bold {
                    Some(path) => row
                        .cursor_pointer()
                        .hover(|h| h.bg(line(0.06)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.nav.frame_after_open = Some((path.clone(), k));
                            this.nav.fd_prov_after_open = Some((path.clone(), prov.clone()));
                            this.request_open(path.clone(), nav::SegChoice::Default, cx);
                        }))
                        .into_any_element(),
                    None => row.into_any_element(),
                })
            })
            .collect()
    }

    /// A subject's last run, open under its row (Subjects L5, Autoproc
    /// 03): each stage and its time, the error verbatim, its own values.
    fn compute_record_rows(&self, name: &str, r: &run::Record, cx: &mut Context<Self>) -> Div {
        let mut out = div()
            .flex()
            .flex_col()
            .pl(px(24.0))
            .pb(px(6.0))
            .gap(px(1.0));
        out = out.children(self.compute_qc_rows(name, cx).map(|q| q.pb(px(6.0))));
        for st in &r.stages {
            let moco = st.label == "moco";
            out = out.child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.0))
                    .child(
                        ui::mono(st.stage.clone(), 9.0)
                            .w(px(64.0))
                            .flex_none()
                            .text_color(c(TEXT_3)),
                    )
                    .child(
                        ui::mono(st.label.clone(), 9.0)
                            .flex_1()
                            .min_w_0()
                            .text_color(c(TEXT_2)),
                    )
                    .child(
                        ui::mono(clock_text(st.secs), 9.0)
                            .flex_none()
                            .text_color(c(TEXT_4)),
                    ),
            );
            if moco && self.compute.opened_sub.as_deref() == Some(name) {
                out = out.children(self.compute_fd_rows(name, cx));
            }
        }
        if let Some(e) = &r.error {
            out = out.child(
                div()
                    .pt(px(2.0))
                    .font_family(ui::MONO)
                    .text_size(px(9.0))
                    .text_color(c(TEXT_2))
                    .child(e.clone()),
            );
        }
        // Another run of this analysis, beside this one (board
        // ProcCompare 00 A).
        if let Some(check) = &self.compute.check {
            let (sub, a) = (name.to_string(), run::work_dir(&check.root, name));
            out = out.child(
                div().pt(px(2.0)).child(
                    link(format!("compute-compare-{name}"), self.ctr("比较…", "COMPARE…")).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.compare_pick(sub.clone(), a.clone(), cx);
                        }),
                    ),
                ),
            );
        }
        out = out.children(self.compare_rows(name, cx));
        if let Some(p) = &self.compute.proc {
            for (key, v) in p.own(name) {
                let (sub, k2) = (name.to_string(), key.clone());
                out = out.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .h(px(20.0))
                        .child(ui::dot(c(TEXT), 4.0))
                        .child(ui::mono(key.clone(), 9.0).text_color(c(TEXT_2)))
                        .child(ui::mono(v, 9.0).flex_1().min_w_0().text_color(c(TEXT)))
                        .child(link(format!("compute-own-off-{name}-{key}"), "×").on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(p) = this.compute.proc.as_mut() {
                                    p.clear_own(&sub, &k2);
                                }
                                this.compute_save_proc();
                                cx.notify();
                            }),
                        )),
                );
            }
        }
        out
    }

    /// OPTIONS, drawn from the installed ffs's table (Latest 01): groups
    /// folded; ours in our words, the rest by kind with ffs's help.
    fn compute_options_block(&self, cx: &mut Context<Self>) -> Option<Div> {
        let k = &self.compute;
        let (Some(p), Some(s)) = (&k.proc, &k.schema) else { return None };
        let en = vb_app::i18n::english();
        let mut out = div().flex().flex_col().gap(px(2.0)).child(head("options"));
        for g in &s.groups {
            let opts: Vec<&schema::Opt> = g.options.iter().filter(|o| !schema::MANAGED.contains(&o.dest.as_str())).collect();
            if opts.is_empty() {
                continue;
            }
            let set = opts.iter().filter(|o| p.choices.contains_key(&o.dest)).count();
            let open = k.groups_open.contains(&g.title);
            let title = g.title.split(" (").next().unwrap_or(&g.title).to_string();
            let key = g.title.clone();
            out = out.child(
                ui::hit(SharedId(format!("compute-group-open-{}", g.title)))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .child(ui::mono(if open { "▾" } else { "▸" }, 9.0).text_color(c(TEXT_4)))
                    .child(ui::tracked(title.to_uppercase(), ui::MONO, 10.0, 0.04).text_color(c(if set > 0 { TEXT } else { TEXT_3 })))
                    .child(div().flex_1())
                    .child(ui::mono(if set > 0 { format!("{set} / {}", opts.len()) } else { opts.len().to_string() }, 9.0).text_color(c(TEXT_4)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !this.compute.groups_open.remove(&key) {
                            this.compute.groups_open.insert(key.clone());
                        }
                        cx.notify();
                    })),
            );
            if !open {
                continue;
            }
            for o in opts {
                out = out.child(self.compute_option_row(o, p.choices.get(&o.dest), en, cx));
            }
        }
        if !p.unknown.is_empty() {
            out = out.child(row(
                Some(c(LIVE)),
                "[unknown]",
                format!("{} · {}", p.unknown.join(" "), self.ctr("ffs 不认识，没有传过去", "unknown to ffs, not passed on")),
            ));
        }
        Some(out)
    }

    fn compute_option_row(&self, o: &schema::Opt, v: Option<&toml::Value>, en: bool, cx: &mut Context<Self>) -> Div {
        let dest = o.dest.clone();
        let curated = schema::curated(&o.dest);
        let (label, need): (Div, ui::Need) = match curated {
            Some((zh, eng)) => {
                let t = if en { eng } else { zh };
                (div().text_size(px(11.0)).text_color(c(TEXT)).child(t), ui::need_plain(t, ui::SANS, 11.0))
            }
            None => (ui::mono(o.dest.clone(), 9.0).text_color(c(TEXT_2)), ui::need_mono(o.dest.clone(), 9.0)),
        };
        let set = v.is_some();
        let control: AnyElement = match o.kind {
            schema::Kind::Flag | schema::Kind::Const => {
                let default_on = o.default.as_bool().unwrap_or(false);
                let on = v.and_then(|v| v.as_bool()).unwrap_or(default_on);
                ui::hit(SharedId(format!("opt-{dest}")))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .cursor_pointer()
                    .child(
                        div()
                            .size(px(8.0))
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(c(TEXT_3))
                            .when(on, |d| d.bg(c(TEXT))),
                    )
                    .child(ui::mono(if on { "ON" } else { "OFF" }, 9.0).text_color(c(if set { TEXT } else { TEXT_3 })))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let cur = this.compute.proc.as_ref().and_then(|p| p.value(None, &dest)).and_then(|v| v.as_bool());
                        let next = match cur {
                            Some(_) => None,
                            None => Some(toml::Value::Boolean(!default_on)),
                        };
                        this.compute_set(&dest, next);
                        cx.notify();
                    }))
                    .into_any_element()
            }
            schema::Kind::Choice => {
                let current = v.map(short_value).unwrap_or_else(|| json_text(&o.default));
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(10.0))
                    .children(o.choices.iter().map(|ch| {
                        let pick = ch.clone();
                        let d = dest.clone();
                        word(format!("opt-{dest}-{ch}"), ch, current == *ch).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let same = this.compute.proc.as_ref().and_then(|p| p.value(None, &d)).map(short_value) == Some(pick.clone());
                            this.compute_set(&d, (!same).then(|| toml::Value::String(pick.clone())));
                            cx.notify();
                        }))
                    }))
                    .into_any_element()
            }
            _ => {
                let editing = matches!(&self.compute.editing, Some((Edit::Opt(d), _)) if *d == o.dest);
                let text = if editing {
                    self.compute.editing.as_ref().map(|(_, t)| self.with_caret(t)).unwrap_or_default()
                } else {
                    v.map(short_value).unwrap_or_else(|| json_text(&o.default))
                };
                let raw = o.raw();
                ui::hit(SharedId(format!("opt-{dest}")))
                    .min_h(px(22.0))
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(line(if editing { 0.32 } else { 0.12 }))
                    .cursor_text()
                    .font_family(ui::MONO)
                    .text_size(px(10.0))
                    .text_color(c(if set || editing { TEXT } else { TEXT_4 }))
                    .child(if text.is_empty() && !editing {
                        if raw { self.ctr("（空 · 用默认）", "(empty · default)").to_string() } else { "—".to_string() }
                    } else {
                        text
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.compute_begin_edit(Edit::Opt(dest.clone()));
                        cx.notify();
                    }))
                    .into_any_element()
            }
        };
        let help = (curated.is_none() && !o.help.is_empty()).then(|| {
            div()
                .pl(px(16.0))
                .text_size(px(9.0))
                .text_color(c(TEXT_4))
                .child(o.help.lines().next().unwrap_or("").to_string())
        });
        div()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .py(px(5.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(div().w(px(6.0)).flex_none().children(set.then(|| ui::dot(c(TEXT), 4.0))))
                    .child(div().w(px(130.0)).flex_none().child(ui::cut(label, need, c(ui::FROSTED))))
                    .child(div().flex_1().min_w_0().child(control)),
            )
            .children(help)
    }

    /// COMMAND: what will run, for the first chosen subject, and pasting
    /// one in (Toml 01, 03).
    fn compute_command_block(&self, cx: &mut Context<Self>) -> Option<Div> {
        let k = &self.compute;
        let (Some(p), Some(s)) = (&k.proc, &k.schema) else { return None };
        let sub = k.selected.iter().next().cloned().unwrap_or_else(|| "sub-XX".into());
        let importing = matches!(&k.editing, Some((Edit::Import, _)));
        let text = if importing {
            k.editing.as_ref().map(|(_, t)| self.with_caret(t)).unwrap_or_default()
        } else {
            p.command(&sub, s)
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .child(head("command"))
                        .child(div().flex_1())
                        .child(if importing {
                            ui::mono(self.ctr("粘贴命令 · ↵ 读入 · esc", "paste · ↵ read · esc"), 9.0).text_color(c(TEXT_4)).into_any_element()
                        } else {
                            link("compute-import".into(), self.ctr("导入命令 ›", "Import a command ›"))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.compute_begin_edit(Edit::Import);
                                    cx.notify();
                                }))
                                .into_any_element()
                        }),
                )
                .child(
                    ui::well(4.0)
                        .px(px(8.0))
                        .py(px(6.0))
                        .font_family(ui::MONO)
                        .text_size(px(9.0))
                        .text_color(c(if importing { TEXT } else { TEXT_3 }))
                        .child(text),
                )
                .children(k.parse_job.as_ref().map(|_| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(ui::waiting_dots(5, 3.0, 2.0, !self.motion.reduced))
                        .child(ui::mono(self.ctr("ffs 正在读命令", "ffs is reading it"), 9.0).text_color(c(TEXT_4)))
                })),
        )
    }

    /// RUN, “先试 1 个”, the run in progress and its output.
    fn compute_run_block(&self, cx: &mut Context<Self>) -> Option<Div> {
        let k = &self.compute;
        let check = k.check.as_ref()?;
        if k.proc.is_none() && k.settings.current.is_some() {
            return None;
        }
        let blocked_level = matches!(check.level, bids::Level::Missing | bids::Level::NotBids);
        let blocked_version = matches!(
            (&k.proc, &k.schema),
            (Some(p), Some(s)) if matches!(p.version(s), Version::Removed(_))
        );
        let n = k.selected.iter().filter(|s| check.runnable(s)).count();
        let busy = k.install_job.is_some() || k.parse_job.is_some();
        let can = !blocked_level && !blocked_version && n > 0 && !busy;
        let mut out = div().flex().flex_col().gap(px(8.0)).child(hair());
        if let Some(r) = &k.running {
            let total = self.compute.run_secs().unwrap_or(0.0);
            let stage = r
                .stage
                .as_ref()
                .map(|(st, label, at)| format!("{st} {label} · {}", clock_text(at.elapsed().as_secs_f64())))
                .unwrap_or_default();
            out = out.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(ui::dot(c(TEXT), 6.0).opacity(if self.motion.reduced { 1.0 } else { breath() }))
                    .child(
                        ui::mono(r.subject.as_ref().map(|(s, _)| s.clone()).unwrap_or_default(), 10.0).text_color(c(TEXT)),
                    )
                    .child(ui::mono(clock_text(total), 10.0).text_color(c(TEXT_2)))
                    .child(div().flex_1())
                    .child(
                        ui::raised("compute-stop", 4.0)
                            .px(px(12.0))
                            .py(px(6.0))
                            .child(ui::mono(self.ctr("停止", "Stop"), 10.0).text_color(c(TEXT)))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.compute_stop();
                                cx.notify();
                            })),
                    ),
            );
            if !stage.is_empty() {
                out = out.child(div().pl(px(16.0)).child(ui::mono(stage, 9.0).text_color(c(TEXT_3))));
            }
        } else {
            let label = format!("RUN {n}");
            out = out.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().flex_1())
                    .child(
                        ui::raised("compute-try", 4.0)
                            .px(px(10.0))
                            .py(px(6.0))
                            .when(!can, |d| d.opacity(0.35))
                            .child(ui::mono(self.ctr("先试 1 个", "Try 1"), 10.0).text_color(c(TEXT_2)))
                            .when(can, |d| {
                                d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.compute_run(true, cx)))
                            }),
                    )
                    .child(
                        ui::raised("compute-run", 4.0)
                            .px(px(12.0))
                            .py(px(6.0))
                            .border_color(line(if can { 0.32 } else { 0.08 }))
                            .when(!can, |d| d.opacity(0.35))
                            .child(ui::mono(label, 10.0).text_color(c(TEXT)))
                            .when(can, |d| {
                                d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.compute_run(false, cx)))
                            }),
                    ),
            );
            if k.pending_run.is_some() {
                out = out.child(
                    div().flex().justify_end().child(
                        ui::mono(self.ctr("装好计算环境后开始", "Starts once the environment is installed"), 9.0).text_color(c(TEXT_4)),
                    ),
                );
            }
        }
        if !k.log.is_empty() {
            let show = k.show_log;
            out = out.child(
                link("compute-log".into(), if show { self.ctr("收起输出", "Hide output") } else { self.ctr("输出 ›", "Output ›") })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.compute.show_log = !this.compute.show_log;
                        cx.notify();
                    })),
            );
            if show {
                let tail: Vec<String> = k.log.iter().rev().take(60).rev().cloned().collect();
                out = out.child(
                    ui::well(4.0)
                        .px(px(8.0))
                        .py(px(6.0))
                        .font_family(ui::MONO)
                        .text_size(px(9.0))
                        .text_color(c(TEXT_3))
                        .children(tail.into_iter().map(|l| div().child(l))),
                );
            }
        }
        Some(out)
    }

    /// The end of the folded column's rail while a run goes on with the
    /// window closed (ComputeCoexist ③ A): a breathing dot and the time.
    /// While a run is going the rail's last thing is its time, whether
    /// the window is open or not and with or without an image (user
    /// 2026-12-03: "在算时间一直放在细轨最下面").
    pub(crate) fn compute_rail_mark(&self) -> Option<Div> {
        use vb_app::dots::{DotField, ON};
        let k = &self.compute;
        if !k.running() {
            return None;
        }
        let secs = k.run_secs().unwrap_or(0.0);
        let rows = ui::turned_rows(&[(&clock_text(secs), ON)]);
        Some(
            div()
                .mt_auto()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.0))
                .child(div().w(px(20.0)).h(px(1.0)).flex_none().bg(line(0.12)))
                .child(ui::dot(c(TEXT), 6.0).opacity(if self.motion.reduced { 1.0 } else { breath() }))
                .child(div().flex_none().child(ui::field(DotField::rows(&rows)).dot(1.9).gap(0.7))),
        )
    }

    /// The room `compute_rail_mark` takes at the rail's foot (0 when it is
    /// not drawn), so the readings above give way to it rather than it to
    /// them.
    pub(crate) fn compute_rail_h(&self) -> f32 {
        use vb_app::dots::ON;
        let k = &self.compute;
        if !k.running() {
            return 0.0;
        }
        let secs = k.run_secs().unwrap_or(0.0);
        let rows = ui::turned_rows(&[(&clock_text(secs), ON)]).len() as f32;
        // Gap above, hairline, gap, dot, gap, the time.
        14.0 + 1.0 + 8.0 + 6.0 + 8.0 + rows * 2.6
    }
}

// --- The workspace menu's section (board ComputeMenu) ------------------------

impl VoxelBase {
    pub(crate) fn compute_menu_section(&self, cx: &mut Context<Self>) -> Div {
        let k = &self.compute;
        let on = k.settings.enabled;
        let option = |app: &Self, cx: &mut Context<Self>, id: &'static str, label: &'static str, selected: bool| {
            app.menu_control(id, cx)
                .flex_1()
                .h(px(30.0))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(5.0))
                .child(app.menu_dots(id, 1, selected))
                .child(div().text_size(px(11.0)).text_color(c(if selected { TEXT } else { TEXT_3 })).child(label))
        };
        let switch = div()
            .flex()
            .child(option(self, cx, "wm-compute-on", self.tr("启用", "On"), on).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    if !this.compute.settings.enabled {
                        this.compute_set_enabled(true, cx);
                    }
                },
            )))
            .child(option(self, cx, "wm-compute-off", self.tr("停用", "Off"), !on).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    if !this.compute.settings.enabled {
                        return;
                    }
                    if this.compute.running() {
                        this.compute.asking_stop = true;
                        cx.notify();
                    } else {
                        this.compute_set_enabled(false, cx);
                    }
                },
            )));
        let size = k.env_size.filter(|n| *n > 0).map(env::human);
        let hint = if on {
            let base = self.tr(
                "已启用。计算入口位于右栏页签与 ⌘K。",
                "On. Compute is in the column's COMPUTE tab and ⌘K.",
            );
            match &size {
                Some(sz) => format!(
                    "{base}{} {sz}{}",
                    self.tr("计算环境占用", "The compute environment takes"),
                    self.tr("。", ".")
                ),
                None => base.to_string(),
            }
        } else {
            self.tr(
                "已停用。计算入口已隐藏，已有的结果与图层不受影响。",
                "Off. Compute is hidden; existing results and layers are not affected.",
            )
            .to_string()
        };
        let choice = |app: &Self, cx: &mut Context<Self>, id: &'static str, label: &'static str, red: bool| {
            app.menu_control(id, cx)
                .h(px(28.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(4.0))
                .children(red.then(|| ui::dot(c(LIVE), 5.0)))
                .child(div().text_size(px(11.0)).text_color(c(TEXT)).child(label))
        };
        let mut out = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(div().text_size(px(11.0)).text_color(c(TEXT_3)).child(self.tr("计算", "Compute")))
            .child(switch)
            .child(div().text_size(px(11.0)).text_color(c(TEXT_3)).child(ui::prose(hint)));
        if k.asking_stop {
            out = out
                .child(div().text_size(px(11.0)).text_color(c(TEXT_2)).child(ui::prose(self.tr(
                    "有任务正在运行。",
                    "A task is running.",
                ))))
                .child(choice(self, cx, "wm-compute-wait", self.tr("等待任务结束后停用", "Turn off when the task ends"), false).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.compute.asking_stop = false;
                        this.compute.off_after_run = true;
                        cx.notify();
                    }),
                ))
                .child(choice(self, cx, "wm-compute-kill", self.tr("立即终止任务并停用", "Stop the task and turn off now"), true).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.compute_stop();
                        this.compute.off_after_run = true;
                        this.compute.asking_stop = false;
                        cx.notify();
                    }),
                ))
                .child(choice(self, cx, "wm-compute-cancel", self.tr("取消", "Cancel"), false).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.compute.asking_stop = false;
                        cx.notify();
                    },
                )));
        } else if k.off_after_run {
            out = out.child(div().text_size(px(11.0)).text_color(c(TEXT_4)).child(ui::prose(self.tr(
                "任务结束后停用。",
                "Turns off when the task ends.",
            ))));
        }
        // Delete the environment: only while off (Menu ② A).
        if !on && size.is_some() {
            if k.asking_delete {
                out = out
                    .child(div().text_size(px(11.0)).text_color(c(TEXT_2)).child(ui::prose(self.tr(
                        "将删除：计算环境（ffs 与它的 Python 包）。将保留：结果、运行记录与 proc.toml。",
                        "Deletes: the compute environment (ffs and its Python packages). Keeps: results, run records and proc.toml.",
                    ))))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(choice(self, cx, "wm-compute-del-cancel", self.tr("取消", "Cancel"), false).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.compute.asking_delete = false;
                                    cx.notify();
                                }),
                            ))
                            .child(choice(self, cx, "wm-compute-del-yes", self.tr("删除", "Delete"), true).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.compute_delete_env(cx)),
                            )),
                    );
            } else {
                // The name, then its size at the far end (as 图谱 › has
                // its count), so a long name in English stays in the menu.
                let name = self.tr("删除计算环境", "Delete the compute environment");
                let need = ui::need_plain(name, ui::SANS, 12.0);
                out = out.child(
                    self.menu_control("wm-compute-delete", cx)
                        .h(px(30.0))
                        .pr(px(4.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(self.menu_dots("wm-compute-delete", 3, false))
                        .child(div().flex_1().min_w_0().child(ui::cut(
                            div().text_size(px(12.0)).child(name),
                            need,
                            c(ui::FROSTED),
                        )))
                        .children(size.map(|z| {
                            div().flex_none().text_size(px(11.0)).text_color(c(TEXT_4)).child(z)
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.compute.asking_delete = true;
                            cx.notify();
                        })),
                );
            }
        }
        out
    }
}

/// How tall the grip answers: the five dots (23 px) and 8 px over and
/// under them.
const HANDLE_H: f32 = 40.0;

/// The PROC run `subject`'s QC came from (board FDSource 03): its folder
/// under the dataset, and the commit and recipe its record has; nothing
/// made up where the record says nothing.
fn fd_prov(root: &std::path::Path, subject: &str) -> super::fourd::FdProv {
    let dir = run::work_dir(root, subject);
    let folder = dir
        .strip_prefix(root)
        .unwrap_or(&dir)
        .to_string_lossy()
        .to_string();
    let rec = run::Record::read(root, subject);
    let commit = rec
        .as_ref()
        .map(|r| r.commit.chars().take(12).collect::<String>())
        .filter(|c| !c.is_empty());
    let recipe = rec.as_ref().and_then(|r| {
        r.argv
            .iter()
            .position(|a| a == "-recipe")
            .and_then(|i| r.argv.get(i + 1).cloned())
    });
    super::fourd::FdProv { folder, commit, recipe }
}

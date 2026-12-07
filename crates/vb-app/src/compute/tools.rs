//! The TOOLS page: ffs's single commands (board ComputeTools).
//!
//! PROC is one pipeline; TOOLS is the other ninety-odd commands. They hang
//! under the five verbs (CLEAN · ALIGN · FIT · TEST · SPLIT) and ⋯ UTIL,
//! each verb split into groups by what they do (00). Ten are picked and
//! get our own words and a few rows that stay (02); every other command
//! is drawn from its `--help`, with only nine option names filled in for
//! you, because they mean the same in every command (03). A command line
//! stays the truth: rows write it, and arguments the interface does not
//! know are kept as typed.
//!
//! Settings go beside the data, like PROC's: `code/voxelbase/tools/
//! <command>.toml`; results go to `derivatives/voxelbase-ffs/tools/
//! <subject>/<command>-NN/`, a new number each time (05 A). One thing runs
//! at a time, PROC and tools in one queue (06).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use super::schema::{Group, Kind, Opt};
use super::{env, run, worker};

/// The five verbs and ⋯ (ComputeWindow 01 C, ComputeTools 00).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Verb {
    Clean,
    Align,
    Fit,
    Test,
    Split,
    Util,
}

impl Verb {
    pub const ALL: [Verb; 6] = [Verb::Clean, Verb::Align, Verb::Fit, Verb::Test, Verb::Split, Verb::Util];

    /// The word on the verb row (the same in both languages, as on the
    /// board; ⋯ for UTIL).
    pub fn word(self) -> &'static str {
        match self {
            Verb::Clean => "CLEAN",
            Verb::Align => "ALIGN",
            Verb::Fit => "FIT",
            Verb::Test => "TEST",
            Verb::Split => "SPLIT",
            Verb::Util => "⋯",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Verb::Clean => "clean",
            Verb::Align => "align",
            Verb::Fit => "fit",
            Verb::Test => "test",
            Verb::Split => "split",
            Verb::Util => "util",
        }
    }
}

/// A group under a verb: its key, Chinese and English words (00).
pub const GROUPS: &[(&str, &str, &str)] = &[
    ("motion", "MOTION · 头动", "MOTION"), // i18n: pair
    ("noise", "NOISE · 噪声", "NOISE"), // i18n: pair
    ("time", "TIME · 时间", "TIME"), // i18n: pair
    ("echo", "ECHO / PHASE · 多回波与相位", "ECHO / PHASE"), // i18n: pair
    ("affine", "AFFINE · 仿射", "AFFINE"), // i18n: pair
    ("nonlinear", "NONLINEAR · 非线性", "NONLINEAR"), // i18n: pair
    ("distortion", "DISTORTION · 畸变", "DISTORTION"), // i18n: pair
    ("glm", "GLM · 模型", "GLM"), // i18n: pair
    ("hrf", "HRF · 响应形状", "HRF"), // i18n: pair
    ("maps", "MAPS · 感受野与连接", "MAPS"), // i18n: pair
    ("laminar", "LAMINAR · 分层", "LAMINAR"), // i18n: pair
    ("group", "GROUP · 组", "GROUP"), // i18n: pair
    ("threshold", "THRESHOLD · 阈值", "THRESHOLD"), // i18n: pair
    ("components", "COMPONENTS · 成分", "COMPONENTS"), // i18n: pair
    ("tissue", "TISSUE · 组织", "TISSUE"), // i18n: pair
    ("surface", "SURFACE · 皮层", "SURFACE"), // i18n: pair
    ("util", "UTIL · 杂项", "UTIL"), // i18n: pair
];

/// Where each command goes: its name without `ffs_`, verb, group (00).
/// A command the installed ffs has and this table does not goes under ⋯.
pub const PLACES: &[(&str, Verb, &str)] = &[
    ("moco", Verb::Clean, "motion"),
    ("locomoco", Verb::Clean, "motion"),
    ("motsim", Verb::Clean, "motion"),
    ("util_outcount", Verb::Clean, "motion"),
    ("util_spikehunt", Verb::Clean, "motion"),
    ("nordic", Verb::Clean, "noise"),
    ("sauna", Verb::Clean, "noise"),
    ("denoise", Verb::Clean, "noise"),
    ("denoisatorial", Verb::Clean, "noise"),
    ("pathfinder", Verb::Clean, "noise"),
    ("physio", Verb::Clean, "noise"),
    ("util_tproject", Verb::Clean, "noise"),
    ("util_mp2rage_denoise", Verb::Clean, "noise"),
    ("util_blursurf", Verb::Clean, "noise"),
    ("slicetime", Verb::Clean, "time"),
    ("t2smap", Verb::Clean, "echo"),
    ("megre", Verb::Clean, "echo"),
    ("phasereg", Verb::Clean, "echo"),
    ("phasedrift", Verb::Clean, "echo"),
    ("phase_unwrap", Verb::Clean, "echo"),
    ("util_shiftcorr", Verb::Clean, "echo"),
    ("laminar_tdv", Verb::Clean, "echo"),
    ("allineate", Verb::Align, "affine"),
    ("bbr", Verb::Align, "affine"),
    ("util_cost", Verb::Align, "affine"),
    ("qwarp", Verb::Align, "nonlinear"),
    ("formwarp", Verb::Align, "nonlinear"),
    ("optiwarp", Verb::Align, "nonlinear"),
    ("rbr", Verb::Align, "nonlinear"),
    ("tunewarp", Verb::Align, "nonlinear"),
    ("nwarp", Verb::Align, "nonlinear"),
    ("util_warpqc", Verb::Align, "nonlinear"),
    ("util_pcwarp", Verb::Align, "nonlinear"),
    ("blipflip", Verb::Align, "distortion"),
    ("medic", Verb::Align, "distortion"),
    ("util_b0fmap", Verb::Align, "distortion"),
    ("reml", Verb::Fit, "glm"),
    ("design_spec", Verb::Fit, "glm"),
    ("build_design", Verb::Fit, "glm"),
    ("util_concalc", Verb::Fit, "glm"),
    ("xval_r2", Verb::Fit, "glm"),
    ("ridge", Verb::Fit, "glm"),
    ("util_noiseceiling", Verb::Fit, "glm"),
    ("simulate", Verb::Fit, "glm"),
    ("util_eventcheck", Verb::Fit, "glm"),
    ("deconvolve", Verb::Fit, "hrf"),
    ("tps", Verb::Fit, "hrf"),
    ("fitbasis", Verb::Fit, "hrf"),
    ("hrfopt", Verb::Fit, "hrf"),
    ("hrftdv", Verb::Fit, "hrf"),
    ("librarian", Verb::Fit, "hrf"),
    ("pyrf", Verb::Fit, "maps"),
    ("fc", Verb::Fit, "maps"),
    ("util_tcorr", Verb::Fit, "maps"),
    ("spatial_xcorr", Verb::Fit, "maps"),
    ("bsds", Verb::Fit, "maps"),
    ("util_localstat", Verb::Fit, "maps"),
    ("laminar", Verb::Fit, "laminar"),
    ("laminascope", Verb::Fit, "laminar"),
    ("group", Verb::Test, "group"),
    ("perm", Verb::Test, "group"),
    ("varpart", Verb::Test, "group"),
    ("clustsim", Verb::Test, "threshold"),
    ("util_fwhm", Verb::Test, "threshold"),
    ("util_gmm", Verb::Test, "threshold"),
    ("util_updatedof", Verb::Test, "threshold"),
    ("decompose", Verb::Split, "components"),
    ("ica", Verb::Split, "components"),
    ("segment", Verb::Split, "tissue"),
    ("util_presurf", Verb::Split, "tissue"),
    ("util_automask", Verb::Split, "tissue"),
    ("veinmask", Verb::Split, "tissue"),
    ("util_surf2layers", Verb::Split, "surface"),
    ("util_surfmask", Verb::Split, "surface"),
    ("util_3dmath", Verb::Util, "util"),
    ("util_autobox", Verb::Util, "util"),
    ("util_resample", Verb::Util, "util"),
    ("util_reface", Verb::Util, "util"),
    ("util_complex", Verb::Util, "util"),
    ("util_physio2bids", Verb::Util, "util"),
    ("util_convert_medic", Verb::Util, "util"),
];

/// Commands not listed as tools (00): PROC itself, what VoxelBase draws
/// itself, the QC pages (opened from a run's OUTPUT ›), development tools
/// and the one its author marked not to use.
pub const HIDDEN: &[&str] = &[
    "autoproc",
    "viewer",
    "dataviz",
    "info",
    "util_surfplot",
    "util_prfplot",
    "hrftdv_plot",
    "qc_report",
    "qc_stack",
    "qc_table",
    "benchmark",
    "profile",
    "completion",
    "pcpatch",
];

/// What a picked tool reads its main input as (its READ line, 02).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wants {
    /// The 4D run on the left (or every run of the subject).
    Func,
    /// The structural image on the left.
    Anat,
    /// The layer on the left aligned to the block's base.
    Pair,
    /// One map per subject (the dataset scope).
    Maps,
}

/// One of the ten picked tools (02): our words, the rows that stay, and
/// where its main input and output go.
#[derive(Clone, Copy, Debug)]
pub struct Pick {
    pub cmd: &'static str,
    pub verb: Verb,
    /// The word on its row and card (MOCO).
    pub word: &'static str,
    pub zh: &'static str,
    pub en: &'static str,
    /// DECIDE: option flags drawn as rows on the card.
    pub decide: &'static [&'static str],
    /// The flag its main input goes to.
    pub input: &'static str,
    /// The flag its result goes to.
    pub output: &'static str,
    pub wants: Wants,
    /// It needs the run's events.tsv (GLM, HRF).
    pub events: bool,
}

pub const PICKS: &[Pick] = &[
    Pick {
        cmd: "moco",
        verb: Verb::Clean,
        word: "MOCO",
        zh: "头动校正", // i18n: pair
        en: "Motion correction",
        decide: &["-cost", "-final"],
        input: "-input",
        output: "-prefix",
        wants: Wants::Func,
        events: false,
    },
    Pick {
        cmd: "nordic",
        verb: Verb::Clean,
        word: "NORDIC",
        zh: "热噪声去噪", // i18n: pair
        en: "Thermal-noise denoising",
        decide: &["-magnitude-only", "-retain-dof", "-temporal-phase"],
        input: "-input-magn",
        output: "-prefix",
        wants: Wants::Func,
        events: false,
    },
    Pick {
        cmd: "allineate",
        verb: Verb::Align,
        word: "AFFINE",
        zh: "仿射配准", // i18n: pair
        en: "Affine alignment",
        decide: &["-rigid", "-EPI", "-cost"],
        input: "-source",
        output: "-prefix",
        wants: Wants::Pair,
        events: false,
    },
    Pick {
        cmd: "reml",
        verb: Verb::Fit,
        word: "GLM",
        zh: "一般线性模型", // i18n: pair
        en: "General linear model",
        decide: &["-contrasts", "-hrf_model", "-tout", "-fout"],
        input: "-input",
        output: "-Rbuck",
        wants: Wants::Func,
        events: true,
    },
    Pick {
        cmd: "deconvolve",
        verb: Verb::Fit,
        word: "HRF",
        zh: "响应形状", // i18n: pair
        en: "Response shape",
        decide: &["-model", "-window"],
        input: "-input",
        output: "-prefix",
        wants: Wants::Func,
        events: true,
    },
    Pick {
        cmd: "pyrf",
        verb: Verb::Fit,
        word: "pRF",
        zh: "群体感受野", // i18n: pair
        en: "Population receptive fields",
        decide: &["-screen-extent", "-hrf", "-xval"],
        input: "-input",
        output: "-prefix",
        wants: Wants::Func,
        events: false,
    },
    Pick {
        cmd: "fc",
        verb: Verb::Fit,
        word: "FC",
        zh: "功能连接", // i18n: pair
        en: "Functional connectivity",
        decide: &["-passband", "-part_corr", "-shrink"],
        input: "-input",
        output: "-prefix",
        wants: Wants::Func,
        events: false,
    },
    Pick {
        cmd: "group",
        verb: Verb::Test,
        word: "GROUP",
        zh: "组分析", // i18n: pair
        en: "Group analysis",
        decide: &["-paired", "-model", "-etac", "-clustsim"],
        input: "-setA",
        output: "-prefix",
        wants: Wants::Maps,
        events: false,
    },
    Pick {
        cmd: "decompose",
        verb: Verb::Split,
        word: "ICA",
        zh: "独立成分", // i18n: pair
        en: "Independent components",
        decide: &["-ica", "-icasso"],
        input: "-input",
        output: "-prefix",
        wants: Wants::Func,
        events: false,
    },
    Pick {
        cmd: "segment",
        verb: Verb::Split,
        word: "SEGMENT",
        zh: "组织分割", // i18n: pair
        en: "Tissue segmentation",
        decide: &["-affreg", "-biasfwhm", "-tpm"],
        input: "-input",
        output: "-prefix",
        wants: Wants::Anat,
        events: false,
    },
];

pub fn pick(cmd: &str) -> Option<&'static Pick> {
    PICKS.iter().find(|p| p.cmd == cmd)
}

/// The verb and group of `cmd` (unknown commands: ⋯ UTIL).
pub fn place(cmd: &str) -> (Verb, &'static str) {
    PLACES
        .iter()
        .find(|p| p.0 == cmd)
        .map_or((Verb::Util, "util"), |p| (p.1, p.2))
}

/// One command of the installed ffs: its name without `ffs_`, the first
/// sentence of its `--help`, and its options.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub groups: Vec<Group>,
}

impl Tool {
    pub fn options(&self) -> impl Iterator<Item = &Opt> {
        self.groups.iter().flat_map(|g| g.options.iter())
    }

    /// The option written as `flag` (any of its spellings).
    pub fn by_flag(&self, flag: &str) -> Option<&Opt> {
        self.options().find(|o| o.flags.iter().any(|f| f == flag))
    }

    pub fn by_dest(&self, dest: &str) -> Option<&Opt> {
        self.options().find(|o| o.dest == dest)
    }

    pub fn count(&self) -> usize {
        self.options().count()
    }

    /// The first sentence of its help (shown under the card's head, in
    /// English as it is: it is data).
    pub fn sentence(&self) -> &str {
        let a = self.about.trim();
        match a.find(". ") {
            Some(i) => &a[..=i],
            None => a,
        }
    }
}

/// Every listed command of an installed ffs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tools {
    #[serde(default)]
    pub commit: Option<String>,
    pub tools: Vec<Tool>,
}

impl Tools {
    fn snapshot(commit: &str) -> PathBuf {
        env::root().join("schemas").join(format!("{commit}-tools.json"))
    }

    /// The tables of `commit`: the snapshot, or read from its environment
    /// (about twenty seconds the first time) and kept. Hidden commands
    /// and ffs_ prefixes are taken off here.
    pub fn load(commit: &str) -> Result<Tools, String> {
        if let Some(t) = Self::cached(commit) {
            return Ok(t);
        }
        let v = worker::call(commit, "tools", None)?;
        let raw: Tools = serde_json::from_value(v).map_err(|e| e.to_string())?;
        let t = raw.listed();
        let path = Self::snapshot(commit);
        let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
        let _ = std::fs::write(&path, serde_json::to_string(&t).unwrap_or_default());
        Ok(t)
    }

    pub fn cached(commit: &str) -> Option<Tools> {
        let text = std::fs::read_to_string(Self::snapshot(commit)).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Without `ffs_` and without the hidden commands.
    pub fn listed(mut self) -> Tools {
        for t in &mut self.tools {
            if let Some(n) = t.name.strip_prefix("ffs_") {
                t.name = n.to_string();
            }
        }
        self.tools.retain(|t| !HIDDEN.contains(&t.name.as_str()));
        self
    }

    pub fn get(&self, name: &str) -> Option<&Tool> {
        self.tools.iter().find(|t| t.name == name)
    }

    /// A verb's list (01 A): its picks first, then the other commands by
    /// group in the order of [`GROUPS`], each group's in ffs's order.
    pub fn under(&self, verb: Verb) -> (Vec<&Tool>, Vec<(&'static str, Vec<&Tool>)>) {
        let picks = PICKS
            .iter()
            .filter(|p| p.verb == verb)
            .filter_map(|p| self.get(p.cmd))
            .collect();
        let mut groups: Vec<(&'static str, Vec<&Tool>)> = Vec::new();
        for (key, _, _) in GROUPS {
            let list: Vec<&Tool> = self
                .tools
                .iter()
                .filter(|t| pick(&t.name).is_none())
                .filter(|t| place(&t.name) == (verb, *key) || (verb == Verb::Util && *key == "util" && place(&t.name).0 == Verb::Util))
                .collect();
            if !list.is_empty() {
                groups.push((key, list));
            }
        }
        (picks, groups)
    }
}

/// What the left side holds (04).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Left {
    #[default]
    Nothing,
    /// A 3D structural image.
    Anat,
    /// A 4D functional run.
    Func,
    /// A statistical map (t, F, z).
    Stat,
}

/// The TOOLS scope (ComputeOpen 04): the file on the left, its subject, or
/// the dataset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    #[default]
    Follow,
    Subject,
    Dataset,
}

/// Why a verb is dimmed (04), or None when it is lit.
pub fn verb_dim(verb: Verb, left: Left, scope: Scope) -> Option<(&'static str, &'static str)> {
    match (scope, verb) {
        (Scope::Dataset, _) => None,
        (_, Verb::Util) => None,
        (_, Verb::Test) => Some(("范围是数据集时用", "For the dataset scope")), // i18n: pair
        _ => match (left, verb) {
            (Left::Nothing, _) => Some(("先在左边打开一张影像", "Open an image on the left first")), // i18n: pair
            (Left::Anat, Verb::Fit) => Some(("要 4D 的功能像", "Needs a 4D functional run")), // i18n: pair
            (Left::Stat, Verb::Clean | Verb::Align | Verb::Fit | Verb::Split) => {
                Some(("要原始影像", "Needs a raw image")) // i18n: pair
            }
            _ => None,
        },
    }
}

/// What is known for filling a card (03): from the left, the dataset and
/// PROC.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Context {
    /// The dataset root (BIDS) or the folder.
    pub dataset: PathBuf,
    pub bids: bool,
    pub subject: Option<String>,
    pub left: Left,
    /// The file on the left.
    pub file: Option<PathBuf>,
    /// The subject's runs of the same kind (the subject scope).
    pub runs: Vec<PathBuf>,
    /// The block's base, under the file on the left (AFFINE's base).
    pub base: Option<PathBuf>,
    /// Seconds per frame, and where it came from (the sidecar wins).
    pub tr: Option<(f64, bool)>,
    /// The runs' events.tsv files.
    pub events: Vec<PathBuf>,
    /// PROC's brain mask for this subject.
    pub mask: Option<PathBuf>,
    pub scope: Scope,
}

impl Context {
    /// The inputs a run takes: the subject's runs, or the file on the left.
    pub fn inputs(&self) -> Vec<PathBuf> {
        if self.scope == Scope::Subject && !self.runs.is_empty() {
            self.runs.clone()
        } else {
            self.file.iter().cloned().collect()
        }
    }
}

/// Where a filled value comes from, for the READ line.
#[derive(Clone, Debug, PartialEq)]
pub struct Filled {
    pub flag: &'static str,
    pub value: Option<toml::Value>,
    /// Shown on the READ line (false: kept out of sight, 03 "藏").
    pub read: bool,
}

/// The nine names that mean the same in every command (03), what they
/// take, and where they show.
pub const COMMON: &[&str] = &["-input", "-prefix", "-mask", "-tr", "-events", "-onsets", "-device", "-verb", "-quiet"];

/// The values filled in for `tool` from `cx` (03). Only names in
/// [`COMMON`] (and a pick's own input and output) are filled; nothing else
/// is guessed: a wrong guess computes the wrong thing quietly.
pub fn fill(tool: &Tool, cx: &Context, out: &Path) -> Vec<Filled> {
    let p = pick(&tool.name);
    let mut v = Vec::new();
    let inputs: Vec<toml::Value> = cx.inputs().iter().map(|f| toml::Value::String(f.display().to_string())).collect();
    let input_flag = p.map_or("-input", |p| p.input);
    // A group test takes subject-level maps the user names; the run on the
    // left is never one (issue #41).
    let maps = p.is_some_and(|p| p.wants == Wants::Maps);
    if let Some(o) = tool.by_flag(input_flag) {
        let value = match (o.kind, inputs.len()) {
            _ if maps => None,
            (_, 0) => None,
            (Kind::List, _) => Some(toml::Value::Array(inputs.clone())),
            _ => inputs.first().cloned(),
        };
        v.push(Filled { flag: static_flag(input_flag), value, read: true });
    }
    if p.is_some_and(|p| p.wants == Wants::Pair) && tool.by_flag("-base").is_some() {
        v.push(Filled {
            flag: "-base",
            value: cx.base.as_ref().map(|b| toml::Value::String(b.display().to_string())),
            read: true,
        });
    }
    let output_flag = p.map_or("-prefix", |p| p.output);
    if tool.by_flag(output_flag).is_some() {
        v.push(Filled {
            flag: static_flag(output_flag),
            value: Some(toml::Value::String(out.join(&tool.name).display().to_string())),
            read: true,
        });
    }
    if tool.by_flag("-mask").is_some() {
        v.push(Filled {
            flag: "-mask",
            value: cx.mask.as_ref().map(|m| toml::Value::String(m.display().to_string())),
            read: true,
        });
    }
    // Commands spell it -tr or -TR.
    for flag in ["-tr", "-TR"] {
        if tool.by_flag(flag).is_some() {
            v.push(Filled { flag, value: cx.tr.map(|t| toml::Value::Float(t.0)), read: true });
            break;
        }
    }
    if tool.by_flag("-events").is_some() && (p.is_none_or(|p| p.events)) {
        let ev: Vec<toml::Value> = cx.events.iter().map(|e| toml::Value::String(e.display().to_string())).collect();
        v.push(Filled { flag: "-events", value: (!ev.is_empty()).then_some(toml::Value::Array(ev)), read: true });
    }
    if tool.by_flag("-device").is_some() {
        v.push(Filled { flag: "-device", value: Some(toml::Value::String("auto".into())), read: false });
    }
    v
}

fn static_flag(flag: &str) -> &'static str {
    PICKS
        .iter()
        .flat_map(|p| [p.input, p.output])
        .chain(COMMON.iter().copied())
        .find(|f| *f == flag)
        .unwrap_or("-input")
}

/// Why a single tool can't run here (04): only for picks and what 03 can
/// tell; other tools are never dimmed (ffs says what it lacks).
pub fn tool_dim(tool: &Tool, cx: &Context) -> Option<(&'static str, &'static str)> {
    let p = pick(&tool.name)?;
    match (p.wants, cx.left) {
        (Wants::Func, Left::Func) | (Wants::Anat, Left::Anat) | (Wants::Pair, Left::Anat | Left::Func) => {}
        (Wants::Maps, _) if cx.scope == Scope::Dataset => {}
        (Wants::Maps, _) => return Some(("范围是数据集时用", "For the dataset scope")), // i18n: pair
        (Wants::Anat, _) => return Some(("要结构像", "Needs a structural image")), // i18n: pair
        _ => return Some(("要 4D 的功能像", "Needs a 4D functional run")), // i18n: pair
    }
    if p.events && cx.events.is_empty() {
        return Some(("这个 run 没有 events.tsv", "This run has no events.tsv")); // i18n: pair
    }
    if p.wants == Wants::Pair && cx.base.is_none() {
        return Some(("要一个底：把它叠在一块上", "Needs a base: lay it on a block")); // i18n: pair
    }
    // Several inputs are echoes of one acquisition to MOCO (issue #18):
    // separate runs go one at a time.
    if ECHO_INPUTS.contains(&p.cmd) && cx.inputs().len() > 1 && !crate::tables::echoes_of_one(&cx.inputs()) {
        return Some((
            "各 run 是分开的采集：范围选跟随，一个一个做", // i18n: pair
            "The runs are separate acquisitions: use the Follow scope, one run at a time",
        ));
    }
    None
}

/// A pick that takes maps the user names, none named yet in `set`
/// (issue #41): RUN waits for them.
pub fn maps_missing(tool: &Tool, set: &ToolToml) -> bool {
    pick(&tool.name).is_some_and(|p| {
        p.wants == Wants::Maps
            && tool.by_flag(p.input).is_some()
            && !set.values.get(p.input).is_some_and(|v| match v {
                toml::Value::Array(a) => !a.is_empty(),
                toml::Value::String(s) => !s.trim().is_empty(),
                _ => true,
            })
    })
}

/// Picks whose several inputs are the echoes of one acquisition.
const ECHO_INPUTS: &[&str] = &["moco"];

/// What was set on a card, kept beside the data (05 A): the values that
/// differ, the arguments the interface did not know, and the ffs commit.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolToml {
    pub commit: String,
    pub date: String,
    /// Changed values, by flag (as written on a command line).
    pub values: BTreeMap<String, toml::Value>,
    /// Arguments the interface does not know, kept as typed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extra: Vec<String>,
}

impl ToolToml {
    pub fn read(path: &Path) -> ToolToml {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, format!("# VoxelBase · ffs tool settings (code/voxelbase/tools)\n{text}"))
    }
}

/// Where `cmd`'s settings live (05 A).
pub fn settings_path(dataset: &Path, bids: bool, cmd: &str) -> PathBuf {
    if bids {
        dataset.join("code").join("voxelbase").join("tools").join(format!("{cmd}.toml"))
    } else {
        dataset.join("voxelbase-ffs").join("tools").join(format!("{cmd}.toml"))
    }
}

/// Where a tool's results go, before the number (05 A).
pub fn results_dir(dataset: &Path, bids: bool, subject: Option<&str>) -> PathBuf {
    if bids {
        super::run::results(dataset).join("tools").join(subject.unwrap_or("group"))
    } else {
        dataset.join("voxelbase-ffs")
    }
}

/// The next unused `<cmd>-NN` folder under `dir` (a new one each run).
pub fn next_out(dir: &Path, cmd: &str) -> PathBuf {
    let used = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter_map(|e| {
                    let n = e.file_name().to_string_lossy().to_string();
                    n.strip_prefix(&format!("{cmd}-")).and_then(|k| k.parse::<u32>().ok())
                })
                .max()
                .unwrap_or(0)
        })
        .unwrap_or(0);
    dir.join(format!("{cmd}-{:02}", used + 1))
}

/// How a value is written on a command line.
fn words(v: &toml::Value) -> Vec<String> {
    match v {
        toml::Value::String(s) => vec![s.clone()],
        toml::Value::Integer(i) => vec![i.to_string()],
        toml::Value::Float(f) => vec![f.to_string()],
        toml::Value::Boolean(b) => vec![b.to_string()],
        toml::Value::Array(a) => a.iter().flat_map(words).collect(),
        other => vec![other.to_string()],
    }
}

/// The value an option has on the card: what was set, else what was
/// filled.
pub fn value<'a>(set: &'a ToolToml, filled: &'a [Filled], o: &Opt) -> Option<&'a toml::Value> {
    o.flags
        .iter()
        .find_map(|f| set.values.get(f))
        .or_else(|| filled.iter().find(|f| o.flags.iter().any(|x| x == f.flag)).and_then(|f| f.value.as_ref()))
}

/// The command's arguments: filled values, then changed ones (in ffs's
/// order), then the unknown ones as typed. A flag set false is left out.
pub fn argv(tool: &Tool, set: &ToolToml, filled: &[Filled]) -> Vec<String> {
    let mut out = Vec::new();
    for o in tool.options() {
        let Some(v) = value(set, filled, o) else { continue };
        match (o.kind, v) {
            (Kind::Flag | Kind::Const, toml::Value::Boolean(on)) => {
                if *on {
                    out.push(o.flag().to_string());
                }
            }
            (_, v) => {
                let w = words(v);
                if w.is_empty() {
                    continue;
                }
                out.push(o.flag().to_string());
                out.extend(w);
            }
        }
    }
    out.extend(set.extra.iter().cloned());
    out
}

/// The CMD line shown on the card.
pub fn command(tool: &Tool, set: &ToolToml, filled: &[Filled]) -> String {
    let mut w = vec![format!("ffs_{}", tool.name)];
    w.extend(argv(tool, set, filled));
    super::cmdline::join(&w)
}

/// A typed command back into rows (02 "改 CMD 就回写行"): values by flag
/// for options the tool has, everything else kept as typed. Filled values
/// that were typed unchanged are not kept as changes.
pub fn parse(tool: &Tool, line: &str, filled: &[Filled]) -> Result<ToolToml, String> {
    let mut words = super::cmdline::split(line)?;
    if words.first().is_some_and(|w| w.rsplit('/').next().is_some_and(|n| n.starts_with("ffs_"))) {
        words.remove(0);
    }
    let mut set = ToolToml::default();
    let mut i = 0;
    while i < words.len() {
        let w = &words[i];
        let Some(o) = tool.by_flag(w) else {
            set.extra.push(w.clone());
            i += 1;
            continue;
        };
        i += 1;
        let v = match o.kind {
            Kind::Flag | Kind::Const => toml::Value::Boolean(true),
            Kind::List => {
                let mut vals = Vec::new();
                while i < words.len() && !(words[i].starts_with('-') && tool.by_flag(&words[i]).is_some()) {
                    vals.push(toml::Value::String(words[i].clone()));
                    i += 1;
                }
                toml::Value::Array(vals)
            }
            kind => {
                let Some(raw) = words.get(i) else { break };
                i += 1;
                match kind {
                    Kind::Int => raw.parse().map(toml::Value::Integer).unwrap_or(toml::Value::String(raw.clone())),
                    Kind::Float => raw.parse().map(toml::Value::Float).unwrap_or(toml::Value::String(raw.clone())),
                    _ => toml::Value::String(raw.clone()),
                }
            }
        };
        let same = filled
            .iter()
            .find(|f| o.flags.iter().any(|x| x == f.flag))
            .and_then(|f| f.value.as_ref())
            .is_some_and(|f| words_eq(f, &v));
        if !same {
            set.values.insert(o.flag().to_string(), v);
        }
    }
    Ok(set)
}

fn words_eq(a: &toml::Value, b: &toml::Value) -> bool {
    words(a) == words(b)
}

/// `vb_tool.json`: one run of a tool (05): its command, ffs, time, state.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub cmd: String,
    pub argv: Vec<String>,
    pub commit: String,
    pub started: u64,
    pub secs: f64,
    pub status: run::Status,
    pub error: Option<String>,
    /// The subject it ran for (None: the file on the left or the dataset).
    pub subject: Option<String>,
    /// The folder it wrote to.
    pub out: PathBuf,
}

impl Record {
    /// Images it wrote, to lay on the block it was computed on (05).
    pub fn images(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(&self.out)
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| {
                        let n = p.to_string_lossy();
                        n.ends_with(".nii") || n.ends_with(".nii.gz") || n.ends_with(".HEAD")
                    })
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }
}

/// The last runs of `cmd` under `dir` (newest first).
pub fn records(dir: &Path) -> Vec<Record> {
    let mut v: Vec<Record> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter_map(|e| std::fs::read_to_string(e.path().join("vb_tool.json")).ok())
                .filter_map(|t| serde_json::from_str(&t).ok())
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|r: &Record| std::cmp::Reverse(r.started));
    v
}

/// The time the last finished run of `cmd` took (06: a reference shown
/// on queued rows, not an estimate).
pub fn last_secs(dir: &Path, cmd: &str) -> Option<f64> {
    records(dir)
        .into_iter()
        .find(|r| r.cmd == cmd && r.status == run::Status::Done)
        .map(|r| r.secs)
}

/// What a tool run tells the interface.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Line(String),
    Finished(Record),
}

/// Run `cmd` with `argv` into `out` (blocking; off the interface thread).
pub fn run_tool(
    commit: &str,
    cmd: &str,
    argv: &[String],
    out: &Path,
    subject: Option<String>,
    tx: &Sender<Event>,
    handle: &run::Handle,
) -> Record {
    use std::io::{BufRead, BufReader, Write};
    let clock = Instant::now();
    let mut rec = Record {
        cmd: cmd.to_string(),
        argv: argv.to_vec(),
        commit: commit.to_string(),
        started: super::now(),
        subject,
        out: out.to_path_buf(),
        ..Record::default()
    };
    let finish = |mut rec: Record| {
        rec.secs = clock.elapsed().as_secs_f64();
        let _ = std::fs::create_dir_all(out);
        let _ = std::fs::write(out.join("vb_tool.json"), serde_json::to_string_pretty(&rec).unwrap_or_default());
        let _ = tx.send(Event::Finished(rec.clone()));
        rec
    };
    if let Err(e) = std::fs::create_dir_all(out) {
        rec.status = run::Status::Failed;
        rec.error = Some(e.to_string());
        return finish(rec);
    }
    let mut c = Command::new("bash");
    env::prelude_env(&mut c, commit);
    c.arg("-c")
        .arg(format!("{}\"$0\" \"$@\" 2>&1", env::SHELL_PRELUDE))
        .arg(env::bin(commit, &format!("ffs_{cmd}")))
        .args(argv)
        .current_dir(out)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => {
            rec.status = run::Status::Failed;
            rec.error = Some(e.to_string());
            return finish(rec);
        }
    };
    let stdout = child.stdout.take();
    handle.hold(child);
    let mut log = std::fs::File::create(out.join("log")).ok();
    let mut tail: Vec<String> = Vec::new();
    if let Some(o) = stdout {
        for line in BufReader::new(o).lines().map_while(Result::ok) {
            if let Some(f) = log.as_mut() {
                let _ = writeln!(f, "{line}");
            }
            tail.push(line.clone());
            if tail.len() > 40 {
                tail.remove(0);
            }
            let _ = tx.send(Event::Line(line));
        }
    }
    let ok = handle.wait();
    rec.status = if handle.stopped() {
        run::Status::Stopped
    } else if ok {
        run::Status::Done
    } else {
        rec.error = run::first_error(&tail.join("\n"));
        run::Status::Failed
    };
    finish(rec)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opt(flag: &str, dest: &str, kind: Kind) -> Opt {
        Opt {
            dest: dest.into(),
            flags: vec![flag.into()],
            kind,
            store_false: false,
            choices: vec![],
            default: serde_json::Value::Null,
            help: String::new(),
            required: false,
        }
    }

    fn moco() -> Tool {
        Tool {
            name: "moco".into(),
            about: "GPU motion correction. More words.".into(),
            groups: vec![Group {
                title: "io".into(),
                options: vec![
                    opt("-input", "input_file", Kind::List),
                    opt("-prefix", "prefix", Kind::Text),
                    opt("-cost", "cost", Kind::Choice),
                    opt("-TR", "TR", Kind::Float),
                    opt("-fast", "fast", Kind::Flag),
                    opt("-device", "device", Kind::Text),
                ],
            }],
        }
    }

    #[test]
    fn every_listed_command_has_a_place() {
        // Each of the board's 81 listed commands sits under one verb.
        assert_eq!(PLACES.len(), 81);
        for p in PICKS {
            assert_eq!(place(p.cmd).0, p.verb, "{}", p.cmd);
        }
        assert!(PLACES.iter().all(|p| !HIDDEN.contains(&p.0)));
        assert_eq!(place("brand_new"), (Verb::Util, "util"));
    }

    #[test]
    fn a_card_is_filled_from_the_nine_names_only() {
        let t = moco();
        let cx = Context {
            dataset: "/d".into(),
            left: Left::Func,
            file: Some("/d/sub-01/func/r1_bold.nii.gz".into()),
            tr: Some((2.0, true)),
            ..Context::default()
        };
        let f = fill(&t, &cx, Path::new("/d/out/moco-01"));
        let set = ToolToml::default();
        let a = argv(&t, &set, &f);
        assert_eq!(
            a,
            ["-input", "/d/sub-01/func/r1_bold.nii.gz", "-prefix", "/d/out/moco-01/moco", "-TR", "2", "-device", "auto"]
        );
        // -cost is not guessed.
        assert!(!a.contains(&"-cost".to_string()));
        assert_eq!(t.sentence(), "GPU motion correction.");
    }

    #[test]
    fn a_group_test_never_takes_the_run_on_the_left() {
        // Issue #41: Dataset → GROUP filled -setA with the open raw run.
        let t = Tool {
            name: "group".into(),
            about: String::new(),
            groups: vec![Group {
                title: "io".into(),
                options: vec![opt("-setA", "setA", Kind::List), opt("-prefix", "prefix", Kind::Text)],
            }],
        };
        let cx = Context {
            left: Left::Func,
            file: Some("/d/sub-01/func/sub-01_task-flanker_run-1_bold.nii.gz".into()),
            scope: Scope::Dataset,
            ..Context::default()
        };
        let f = fill(&t, &cx, Path::new("/out"));
        assert!(f.iter().any(|f| f.flag == "-setA" && f.value.is_none()));
        let mut set = ToolToml::default();
        assert!(maps_missing(&t, &set));
        set.values.insert(
            "-setA".into(),
            toml::Value::Array(vec![toml::Value::String("/d/sub-01_beta.nii.gz".into())]),
        );
        assert!(!maps_missing(&t, &set));
        assert!(!maps_missing(&moco(), &ToolToml::default()));
    }

    #[test]
    fn a_typed_command_comes_back_as_rows() {
        let t = moco();
        let cx = Context { left: Left::Func, file: Some("/r.nii".into()), ..Context::default() };
        let f = fill(&t, &cx, Path::new("/o"));
        let set = parse(&t, "ffs_moco -input /r.nii -cost lpa -fast -zz 3", &f).unwrap();
        // The filled input typed back unchanged is not a change.
        assert!(!set.values.contains_key("-input"));
        assert_eq!(set.values["-cost"], toml::Value::String("lpa".into()));
        assert_eq!(set.values["-fast"], toml::Value::Boolean(true));
        assert_eq!(set.extra, ["-zz", "3"]);
        let line = command(&t, &set, &f);
        assert!(line.starts_with("ffs_moco -input /r.nii -prefix /o/moco -cost lpa -fast"), "{line}");
        assert!(line.ends_with("-zz 3"));
    }

    #[test]
    fn each_run_gets_a_new_folder() {
        let dir = std::env::temp_dir().join(format!("vb-tools-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(next_out(&dir, "moco"), dir.join("moco-01"));
        std::fs::create_dir_all(dir.join("moco-01")).unwrap();
        std::fs::create_dir_all(dir.join("moco-07")).unwrap();
        assert_eq!(next_out(&dir, "moco"), dir.join("moco-08"));
        assert_eq!(next_out(&dir, "reml"), dir.join("reml-01"));
        let _ = std::fs::remove_dir_all(&dir);
        let ds = Path::new("/ds");
        assert_eq!(settings_path(ds, true, "reml"), Path::new("/ds/code/voxelbase/tools/reml.toml"));
        assert_eq!(
            results_dir(ds, true, Some("sub-01")),
            Path::new("/ds/derivatives/voxelbase-ffs/tools/sub-01")
        );
        assert_eq!(results_dir(ds, false, None), Path::new("/ds/voxelbase-ffs"));
    }

    #[test]
    fn verbs_and_picks_dim_by_what_is_on_the_left() {
        assert!(verb_dim(Verb::Fit, Left::Anat, Scope::Follow).is_some());
        assert!(verb_dim(Verb::Align, Left::Anat, Scope::Follow).is_none());
        assert!(verb_dim(Verb::Test, Left::Func, Scope::Follow).is_some());
        assert!(verb_dim(Verb::Test, Left::Stat, Scope::Dataset).is_none());
        let reml = Tool { name: "reml".into(), ..Tool::default() };
        let cx = Context { left: Left::Func, ..Context::default() };
        assert!(tool_dim(&reml, &cx).is_some(), "no events.tsv");
        let cx = Context { events: vec!["/e.tsv".into()], ..cx };
        assert!(tool_dim(&reml, &cx).is_none());
        // A tool that is not picked is never dimmed.
        assert!(tool_dim(&Tool { name: "sauna".into(), ..Tool::default() }, &Context::default()).is_none());
        // Issue #18: MOCO on a subject's separate runs waits for Follow;
        // the echoes of one run go together.
        let moco = Tool { name: "moco".into(), ..Tool::default() };
        let runs = |names: &[&str]| Context {
            left: Left::Func,
            scope: Scope::Subject,
            file: Some(names[0].into()),
            runs: names.iter().map(|n| n.into()).collect(),
            ..Context::default()
        };
        assert!(tool_dim(&moco, &runs(&["sub-01_task-f_run-1_bold.nii.gz", "sub-01_task-f_run-2_bold.nii.gz"])).is_some());
        assert!(tool_dim(&moco, &runs(&["sub-01_task-f_echo-1_bold.nii.gz", "sub-01_task-f_echo-2_bold.nii.gz"])).is_none());
        assert!(tool_dim(&moco, &runs(&["sub-01_task-f_run-1_bold.nii.gz"])).is_none());
    }
}

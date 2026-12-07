//! What ffs wrote in a subject's `qc/` after a PROC run (board ComputeQC):
//! its metrics, the ones it flagged (`** WARN`), and its figures with the
//! titles of its own `index.html`. Read as ffs wrote them: no value is
//! recomputed, no threshold is ours.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One metric of one record (`== moco : ses-test.task-x` → `fd_mean`).
#[derive(Clone, Debug, PartialEq)]
pub struct Metric {
    /// The ffs tool that wrote it: moco, allineate, stack, reml, ….
    pub tool: String,
    /// The record: a run, `anat`, a stack's name.
    pub label: String,
    pub key: String,
    /// As ffs wrote it, unit included (`0.2316 mm`).
    pub value: String,
    /// ffs's rule when it flagged the value (`> 0.4`).
    pub warn: Option<String>,
}

impl Metric {
    /// The number, without its unit.
    pub fn number(&self) -> Option<f64> {
        self.value.split_whitespace().next()?.parse().ok()
    }
}

/// One figure in `qc/`.
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub path: PathBuf,
    pub tool: String,
    /// ffs's heading for it (`Motion parameters`); its file name's
    /// middle when the page has none.
    pub title: String,
    /// The record it shows (`ses-test.task-x`, `anat`).
    pub label: String,
}

/// A subject's QC.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Review {
    pub metrics: Vec<Metric>,
    /// In ffs's order (stage, then figure number).
    pub figures: Vec<Figure>,
    /// Text a record's lines carry beside its metrics (`cost lpc`).
    pub info: BTreeMap<(String, String), Vec<(String, String)>>,
}

impl Review {
    /// The subject's `qc/` under its work folder; None when there is no
    /// review to read.
    pub fn read(work: &Path) -> Option<Review> {
        let dir = work.join("qc");
        let text = std::fs::read_to_string(dir.join("qc_review.txt")).ok()?;
        let header = std::fs::read_to_string(dir.join("qc_review.tsv")).ok();
        let keys: Option<BTreeSet<String>> = header
            .as_deref()
            .and_then(|t| t.lines().next())
            .map(|h| h.split('\t').skip(1).map(str::to_string).collect());
        let mut r = parse(&text, keys.as_ref());
        let html = std::fs::read_to_string(dir.join("index.html")).unwrap_or_default();
        r.figures = figures(&dir, &html);
        Some(r)
    }

    pub fn warns(&self) -> impl Iterator<Item = &Metric> {
        self.metrics.iter().filter(|m| m.warn.is_some())
    }

    pub fn get(&self, tool: &str, label: &str, key: &str) -> Option<&Metric> {
        self.metrics
            .iter()
            .find(|m| m.tool == tool && m.label == label && m.key == key)
    }

    /// The records of `tool`, in order.
    pub fn labels(&self, tool: &str) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for m in self.metrics.iter().filter(|m| m.tool == tool) {
            if !out.contains(&m.label.as_str()) {
                out.push(&m.label);
            }
        }
        out
    }

    pub fn info(&self, tool: &str, label: &str, key: &str) -> Option<&str> {
        self.info
            .get(&(tool.to_string(), label.to_string()))?
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// `qc_review.txt`: `== tool : label` heads a record; `  key : value`
/// lines follow, `** WARN (rule)` after a flagged one. A line is a metric
/// when the TSV has its `tool.key` column (without the TSV: when its value
/// starts with a number); the rest is the record's description. A line
/// without ` : ` continues the one before (a list of frames).
pub fn parse(text: &str, keys: Option<&BTreeSet<String>>) -> Review {
    let mut r = Review::default();
    let mut at: Option<(String, String)> = None;
    for line in text.lines() {
        if let Some(head) = line.strip_prefix("== ") {
            at = head
                .split_once(" : ")
                .map(|(t, l)| (t.trim().to_string(), l.trim().to_string()));
            continue;
        }
        let Some((tool, label)) = &at else { continue };
        let Some((k, v)) = line.split_once(" : ") else { continue };
        let key = k.trim().to_string();
        if key.is_empty() || key.contains(' ') {
            continue;
        }
        let (value, warn) = match v.split_once("** WARN") {
            Some((v, w)) => {
                let w = w.trim().trim_start_matches('(').trim_end_matches(')').trim();
                (v.trim().to_string(), Some(w.to_string()))
            }
            None => (v.trim().to_string(), None),
        };
        let metric = match keys {
            Some(keys) => keys.contains(&format!("{tool}.{key}")),
            None => value.split_whitespace().next().is_some_and(|n| n.parse::<f64>().is_ok()),
        };
        if metric {
            r.metrics.push(Metric { tool: tool.clone(), label: label.clone(), key, value, warn });
        } else {
            r.info.entry((tool.clone(), label.clone())).or_default().push((key, value));
        }
    }
    r
}

/// The PNGs in `dir`, named `NN.tool.MM-slug.label.png`, titled from
/// `index.html`'s `<h3 id='t-tool-M-slug'>Title</h3>`.
pub fn figures(dir: &Path, html: &str) -> Vec<Figure> {
    let titles = titles(html);
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(".png"))
        .collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|n| {
            let stem = n.strip_suffix(".png")?;
            let mut parts = stem.splitn(4, '.');
            let (_, tool, fig) = (parts.next()?, parts.next()?, parts.next()?);
            let label = parts.next().unwrap_or("").to_string();
            let (num, slug) = fig.split_once('-').unwrap_or(("0", fig));
            let num: u32 = num.parse().unwrap_or(0);
            let title = titles
                .get(&format!("t-{tool}-{num}-{slug}"))
                .cloned()
                .unwrap_or_else(|| slug.replace('_', " "));
            Some(Figure { path: dir.join(&n), tool: tool.to_string(), title, label })
        })
        .collect()
}

fn titles(html: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for piece in html.split("<h3 id=").skip(1) {
        let q = piece.chars().next().unwrap_or('\'');
        let Some((id, rest)) = piece[1..].split_once(q) else { continue };
        let Some(t) = rest.strip_prefix('>').and_then(|r| r.split_once("</h3>")) else { continue };
        out.insert(id.to_string(), unescape(t.0));
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    const TXT: &str = "== moco : ses-test.task-x
  input                 : /data/sub-01_bold.nii.gz
  n_vols       : 184
  fd_mean      : 0.2316 mm
  outlier_vol0 : 0.8023   ** WARN (> 0.4)

== allineate : anat
  cost                  : lpc
  mask_dice : 0.8551
  coverage  : 0.8398   ** WARN (< 0.9)

== stack : stage10.QC.mask
  frames                : meanall
epi
  corr_min    : 0.4977   ** WARN (< 0.9)
";

    #[test]
    fn metrics_warns_and_descriptions_as_ffs_wrote_them() {
        let keys: BTreeSet<String> = ["moco.n_vols", "moco.fd_mean", "moco.outlier_vol0", "allineate.mask_dice", "allineate.coverage", "stack.corr_min"]
            .into_iter()
            .map(String::from)
            .collect();
        let r = parse(TXT, Some(&keys));
        assert_eq!(r.metrics.len(), 6);
        let w: Vec<_> = r.warns().map(|m| (m.key.as_str(), m.warn.as_deref().unwrap())).collect();
        assert_eq!(w, [("outlier_vol0", "> 0.4"), ("coverage", "< 0.9"), ("corr_min", "< 0.9")]);
        assert_eq!(r.get("moco", "ses-test.task-x", "fd_mean").unwrap().value, "0.2316 mm");
        assert_eq!(r.get("moco", "ses-test.task-x", "fd_mean").unwrap().number(), Some(0.2316));
        assert_eq!(r.info("allineate", "anat", "cost"), Some("lpc"));
        // Without the TSV, numbers decide.
        let r2 = parse(TXT, None);
        assert_eq!(r2.metrics.len(), 6);
        assert_eq!(r2.labels("moco"), ["ses-test.task-x"]);
    }

    #[test]
    fn figures_take_their_titles_from_the_page() {
        let dir = std::env::temp_dir().join(format!("vb-qc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["20.moco.01-motion.ses-test.task-x.png", "20.moco.00-motion_summary.runs.png", "80.reml.03-coef.stage12.task-x.png"] {
            std::fs::write(dir.join(n), b"").unwrap();
        }
        let html = "<h3 id='t-moco-1-motion'>Motion parameters</h3><h3 id='t-reml-3-coef'>Task &amp; coefficient</h3>";
        let f = figures(&dir, html);
        let got: Vec<_> = f.iter().map(|f| (f.tool.as_str(), f.title.as_str(), f.label.as_str())).collect();
        assert_eq!(
            got,
            [
                ("moco", "motion summary", "runs"),
                ("moco", "Motion parameters", "ses-test.task-x"),
                ("reml", "Task & coefficient", "stage12.task-x"),
            ]
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}

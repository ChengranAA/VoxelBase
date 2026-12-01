//! Tables that belong to a run (formats.md §2, F12): BIDS `events.tsv`
//! (onset, duration, trial_type) and fMRIPrep `desc-confounds_timeseries.tsv`
//! (framewise displacement, DVARS…). They go into the time drawer (P2);
//! this is the reading part.

use std::path::Path;

/// A tab-separated table with a header row. `n/a` cells are `None`.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

impl Table {
    pub fn read(path: &Path) -> Result<Table, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut lines = text.lines().filter(|l| !l.trim().is_empty());
        let columns: Vec<String> = lines
            .next()
            .ok_or_else(|| format!("{}: empty table", path.display()))?
            .split('\t')
            .map(|c| c.trim().to_string())
            .collect();
        let rows = lines
            .map(|l| l.split('\t').map(|c| c.trim().to_string()).collect())
            .collect();
        Ok(Table { columns, rows })
    }

    /// A numeric column (`n/a` and empty cells are NaN).
    pub fn column(&self, name: &str) -> Option<Vec<f32>> {
        let k = self.columns.iter().position(|c| c == name)?;
        Some(
            self.rows
                .iter()
                .map(|r| {
                    r.get(k)
                        .and_then(|v| v.parse::<f32>().ok())
                        .unwrap_or(f32::NAN)
                })
                .collect(),
        )
    }

    /// Framewise displacement per volume (fMRIPrep confounds), the first
    /// volume's `n/a` as 0.
    pub fn framewise_displacement(&self) -> Option<Vec<f32>> {
        let mut fd = self.column("framewise_displacement")?;
        for v in &mut fd {
            if !v.is_finite() {
                *v = 0.0;
            }
        }
        Some(fd)
    }

    /// Events as (onset s, duration s, condition).
    pub fn events(&self) -> Option<Vec<(f32, f32, String)>> {
        let onset = self.column("onset")?;
        let duration = self.column("duration")?;
        let kind = self.columns.iter().position(|c| c == "trial_type");
        Some(
            self.rows
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    (
                        onset[i],
                        duration[i],
                        kind.and_then(|k| r.get(k).cloned()).unwrap_or_default(),
                    )
                })
                .collect(),
        )
    }
}

/// A TSV the time drawer will take: BIDS events or confounds.
pub fn is_run_table(path: &Path) -> bool {
    let n = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    n.ends_with("_events.tsv") || n.contains("confounds") && n.ends_with(".tsv")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_and_confounds_read() {
        let dir = std::env::temp_dir().join(format!("vb-tables-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ev = dir.join("sub-01_task-motor_events.tsv");
        std::fs::write(
            &ev,
            "onset\tduration\ttrial_type\n0\t12\tleft\n24.5\t12\tright\n",
        )
        .unwrap();
        let t = Table::read(&ev).unwrap();
        assert_eq!(
            t.events().unwrap(),
            [(0.0, 12.0, "left".into()), (24.5, 12.0, "right".into())]
        );
        let cf = dir.join("sub-01_task-motor_desc-confounds_timeseries.tsv");
        std::fs::write(
            &cf,
            "global_signal\tframewise_displacement\n1\tn/a\n2\t0.12\n3\t0.4\n",
        )
        .unwrap();
        let c = Table::read(&cf).unwrap();
        assert_eq!(c.framewise_displacement().unwrap(), [0.0, 0.12, 0.4]);
        assert!(is_run_table(&ev) && is_run_table(&cf));
        assert!(!is_run_table(&dir.join("participants.tsv")));
        std::fs::remove_dir_all(&dir).ok();
    }
}

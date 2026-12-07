//! The label table: what each label id means and how it is shown.
//!
//! Entries are edited collaboratively like voxels: each change is a
//! [`LabelDef`] stamped with an [`OpId`], and per label id the greatest
//! stamp wins, so every replica ends up with the same table whatever the
//! order changes arrive in. Deleting an entry is a def without info (the
//! voxels keep their id; the label just has no name until redefined).
//!
//! Import/export: ITK-SNAP label descriptions and FreeSurfer colour LUTs.

use std::collections::BTreeMap;

use crate::op::OpId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelInfo {
    pub name: String,
    pub color: [u8; 3],
    /// Overlay opacity multiplier, 0–255.
    pub opacity: u8,
    pub visible: bool,
    /// Locked labels are never changed by any tool (nor painted over).
    pub locked: bool,
}

impl LabelInfo {
    pub fn new(name: impl Into<String>, color: [u8; 3]) -> Self {
        Self {
            name: name.into(),
            color,
            opacity: 255,
            visible: true,
            locked: false,
        }
    }
}

/// One change to the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelDef {
    pub id: u16,
    pub stamp: OpId,
    /// `None` removes the entry.
    pub info: Option<LabelInfo>,
}

/// The comment that carries locks in an ITK-SNAP table (issue #32).
const LOCKED_TAG: &str = "VoxelBase locked:";

/// Highest id a user label can have (higher ids are sequential overlays
/// such as cortical layers).
pub const MAX_LABEL: u16 = vb_core::SEQUENTIAL_LABEL_BASE - 1;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LabelTable {
    defs: BTreeMap<u16, (OpId, Option<LabelInfo>)>,
}

/// Distinct colours for new labels (golden-ratio hues, like the default
/// palette but in 8 bits so a table can carry them).
pub fn auto_color(id: u16) -> [u8; 3] {
    let h = (id as f32 * 0.618_034).fract();
    let k = [1.0f32, 2.0 / 3.0, 1.0 / 3.0];
    k.map(|k| {
        let p = (((h + k).fract() * 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0);
        ((1.0 + (p - 1.0) * 0.65) * 255.0).round() as u8
    })
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum TableError {
    #[error("line {line}: {reason}")]
    Parse { line: usize, reason: String },
}

impl LabelTable {
    /// The LAYNII-style rim: CSF border, WM border, grey matter.
    pub fn rim() -> Self {
        let mut t = Self::default();
        for (id, name, color) in [
            (1, "CSF 边界", [76, 154, 255]),
            (2, "WM 边界", [255, 107, 74]),
            (3, "灰质 GM", [57, 192, 138]),
        ] {
            t.defs
                .insert(id, (OpId::ORIGIN, Some(LabelInfo::new(name, color))));
        }
        t
    }

    /// Apply a change; returns whether it took effect (it is newer than
    /// what the table has for that id).
    pub fn apply(&mut self, def: &LabelDef) -> bool {
        if def.id == 0 || def.id > MAX_LABEL {
            return false;
        }
        match self.defs.get(&def.id) {
            Some((stamp, _)) if *stamp >= def.stamp => false,
            _ => {
                self.defs.insert(def.id, (def.stamp, def.info.clone()));
                true
            }
        }
    }

    pub fn get(&self, id: u16) -> Option<&LabelInfo> {
        self.defs.get(&id).and_then(|(_, i)| i.as_ref())
    }

    /// Defined labels in id order.
    pub fn iter(&self) -> impl Iterator<Item = (u16, &LabelInfo)> {
        self.defs
            .iter()
            .filter_map(|(id, (_, i))| i.as_ref().map(|i| (*id, i)))
    }

    pub fn len(&self) -> usize {
        self.iter().count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Every def, for sending a whole table (e.g. to a newcomer).
    pub fn defs(&self) -> impl Iterator<Item = LabelDef> + '_ {
        self.defs.iter().map(|(id, (stamp, info))| LabelDef {
            id: *id,
            stamp: *stamp,
            info: info.clone(),
        })
    }

    /// Smallest id with no entry (deleted entries count as free).
    pub fn next_free_id(&self) -> Option<u16> {
        (1..=MAX_LABEL).find(|id| self.get(*id).is_none())
    }

    /// Give every id in `present` without an entry a default one (stamp
    /// ORIGIN, so any real edit wins).
    pub fn ensure(&mut self, present: impl IntoIterator<Item = u16>) {
        for id in present {
            if id != 0 && id <= MAX_LABEL && !self.defs.contains_key(&id) {
                self.defs.insert(
                    id,
                    (
                        OpId::ORIGIN,
                        Some(LabelInfo::new(format!("标签 {id}"), auto_color(id))),
                    ),
                );
            }
        }
    }

    /// Set an entry as part of the initial state (stamp ORIGIN): what a
    /// table file next to the data says, before anyone edits.
    pub fn set_initial(&mut self, id: u16, info: LabelInfo) {
        if id != 0 && id <= MAX_LABEL {
            self.defs.insert(id, (OpId::ORIGIN, Some(info)));
        }
    }

    /// No name for `id` before any edit (a default that does not apply).
    pub fn clear_initial(&mut self, id: u16) {
        if id != 0 && id <= MAX_LABEL {
            self.defs.insert(id, (OpId::ORIGIN, None));
        }
    }

    pub fn is_locked(&self, id: u16) -> bool {
        self.get(id).is_some_and(|i| i.locked)
    }

    // --- ITK-SNAP --------------------------------------------------------

    /// Parse an ITK-SNAP label description file:
    /// `IDX -R- -G- -B- -A-- VIS MSH "LABEL"` per line, `#` comments.
    /// Locks ride in a comment ITK-SNAP passes over (issue #32):
    /// `# VoxelBase locked: 3 5`.
    pub fn parse_itksnap(text: &str) -> Result<Vec<(u16, LabelInfo)>, TableError> {
        let mut out = Vec::new();
        let mut locked: Vec<u16> = Vec::new();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if let Some(ids) = line.strip_prefix('#').map(str::trim).and_then(|c| c.strip_prefix(LOCKED_TAG)) {
                locked.extend(ids.split_whitespace().filter_map(|t| t.parse::<u16>().ok()));
                continue;
            }
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let err = |reason: &str| TableError::Parse {
                line: n + 1,
                reason: reason.into(),
            };
            let (head, name) = match line.find('"') {
                Some(q) => {
                    let rest = &line[q + 1..];
                    let end = rest.rfind('"').ok_or_else(|| err("unterminated name"))?;
                    (&line[..q], rest[..end].to_string())
                }
                None => (line, String::new()),
            };
            let f: Vec<&str> = head.split_whitespace().collect();
            if f.len() < 7 {
                return Err(err("expected IDX R G B A VIS MSH \"NAME\""));
            }
            let int = |s: &str| {
                s.parse::<i64>()
                    .map_err(|_| err(&format!("not a number: {s}")))
            };
            let id = int(f[0])?;
            if id == 0 {
                continue; // "Clear Label"
            }
            if !(1..=MAX_LABEL as i64).contains(&id) {
                return Err(err("label id out of range"));
            }
            let c = |s: &str| int(s).map(|v| v.clamp(0, 255) as u8);
            let alpha: f64 = f[4].parse().map_err(|_| err("bad alpha"))?;
            let name = if name.is_empty() {
                format!("标签 {id}")
            } else {
                name
            };
            out.push((
                id as u16,
                LabelInfo {
                    name,
                    color: [c(f[1])?, c(f[2])?, c(f[3])?],
                    opacity: (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
                    visible: int(f[5])? != 0,
                    locked: false,
                },
            ));
        }
        for (id, info) in &mut out {
            info.locked = locked.contains(id);
        }
        Ok(out)
    }

    pub fn to_itksnap(&self) -> String {
        let mut s = String::from(
            "################################################\n\
             # ITK-SnAP Label Description File (VoxelBase)\n\
             # IDX   -R-  -G-  -B-  -A--  VIS MSH  LABEL\n\
             ################################################\n    0     0    0    0        0  0  0    \"Clear Label\"\n",
        );
        for (id, i) in self.iter() {
            s += &format!(
                "{id:5} {:5} {:4} {:4} {:8.2}  {}  1    \"{}\"\n",
                i.color[0],
                i.color[1],
                i.color[2],
                i.opacity as f64 / 255.0,
                i.visible as u8,
                i.name.replace('"', "'")
            );
        }
        let locked: Vec<String> = self.iter().filter(|(_, i)| i.locked).map(|(id, _)| id.to_string()).collect();
        if !locked.is_empty() {
            s += &format!("# {LOCKED_TAG} {}\n", locked.join(" "));
        }
        s
    }

    // --- FreeSurfer --------------------------------------------------------

    /// Parse a FreeSurfer colour LUT: `id name r g b a` (a = 0 opaque).
    pub fn parse_freesurfer(text: &str) -> Result<Vec<(u16, LabelInfo)>, TableError> {
        let mut out = Vec::new();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let err = |reason: &str| TableError::Parse {
                line: n + 1,
                reason: reason.into(),
            };
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 5 {
                return Err(err("expected id name r g b [a]"));
            }
            let int = |s: &str| {
                s.parse::<i64>()
                    .map_err(|_| err(&format!("not a number: {s}")))
            };
            let id = int(f[0])?;
            if id == 0 {
                continue;
            }
            if !(1..=MAX_LABEL as i64).contains(&id) {
                return Err(err("label id out of range"));
            }
            let c = |s: &str| int(s).map(|v| v.clamp(0, 255) as u8);
            let transparency = f
                .get(5)
                .map(|s| int(s))
                .transpose()?
                .unwrap_or(0)
                .clamp(0, 255) as u8;
            out.push((
                id as u16,
                LabelInfo {
                    name: f[1].to_string(),
                    color: [c(f[2])?, c(f[3])?, c(f[4])?],
                    opacity: 255 - transparency,
                    visible: true,
                    locked: false,
                },
            ));
        }
        Ok(out)
    }

    pub fn to_freesurfer(&self) -> String {
        let mut s = String::from(
            "#No. Label Name                R   G   B   A\n0   Unknown                     0   0   0   0\n",
        );
        for (id, i) in self.iter() {
            let name: String = i.name.split_whitespace().collect::<Vec<_>>().join("_");
            s += &format!(
                "{id:<5}{name:<28}{:<4}{:<4}{:<4}{}\n",
                i.color[0],
                i.color[1],
                i.color[2],
                255 - i.opacity
            );
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(lamport: u64, author: u32) -> OpId {
        OpId { lamport, author }
    }

    fn def(id: u16, l: u64, a: u32, name: &str) -> LabelDef {
        LabelDef {
            id,
            stamp: stamp(l, a),
            info: Some(LabelInfo::new(name, [1, 2, 3])),
        }
    }

    #[test]
    fn last_writer_wins_per_label_in_any_order() {
        let defs = [
            def(4, 1, 1, "a"),
            def(4, 2, 2, "b"),
            def(5, 1, 2, "x"),
            def(4, 2, 1, "c"),
            LabelDef {
                id: 5,
                stamp: stamp(3, 1),
                info: None,
            },
        ];
        let mut tables = Vec::new();
        for perm in [[0, 1, 2, 3, 4], [4, 3, 2, 1, 0], [2, 4, 0, 3, 1]] {
            let mut t = LabelTable::default();
            for i in perm {
                t.apply(&defs[i]);
            }
            tables.push(t);
        }
        assert!(tables.iter().all(|t| *t == tables[0]));
        assert_eq!(tables[0].get(4).unwrap().name, "b", "(2,2) beats (2,1)");
        assert!(tables[0].get(5).is_none(), "deleted");
        assert!(
            !tables[0].clone().apply(&def(4, 1, 9, "old")),
            "older loses"
        );
    }

    #[test]
    fn rim_defaults_and_free_ids() {
        let mut t = LabelTable::rim();
        assert_eq!(t.len(), 3);
        assert_eq!(t.next_free_id(), Some(4));
        assert!(t.apply(&LabelDef {
            id: 2,
            stamp: stamp(1, 1),
            info: None
        }));
        assert_eq!(t.next_free_id(), Some(2), "deleted ids are reused");
        // Any real edit beats the defaults; invalid ids are ignored.
        assert!(t.apply(&def(1, 1, 1, "pial")));
        assert!(!t.apply(&def(0, 9, 1, "bg")));
        assert!(!t.apply(&def(MAX_LABEL + 1, 9, 1, "layer")));
    }

    #[test]
    fn labels_found_in_data_get_entries() {
        let mut t = LabelTable::rim();
        t.ensure([0, 3, 17, 17, 40000]);
        assert_eq!(t.len(), 4);
        assert_eq!(t.get(17).unwrap().name, "标签 17");
        assert_ne!(t.get(17).unwrap().color, t.get(3).unwrap().color);
        // A real definition still wins over the automatic one.
        assert!(t.apply(&def(17, 1, 1, "hippocampus")));
    }

    #[test]
    fn itksnap_roundtrip_and_parsing() {
        let text = r#"
################################################
# ITK-SnAP Label Description File
################################################
    0     0    0    0        0  0  0    "Clear Label"
    1   255    0    0        1  1  1    "Label 1"
   12     0  128  255      0.5  0  1    "Left \"Hippo\" CA1"
"#;
        let parsed = LabelTable::parse_itksnap(text).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[1].0, 12);
        assert_eq!(parsed[1].1.color, [0, 128, 255]);
        assert_eq!(parsed[1].1.opacity, 128);
        assert!(!parsed[1].1.visible);
        let mut t = LabelTable::default();
        for (id, info) in parsed.clone() {
            t.apply(&LabelDef {
                id,
                stamp: stamp(1, 1),
                info: Some(info),
            });
        }
        let back = LabelTable::parse_itksnap(&t.to_itksnap()).unwrap();
        // Issue #32: a lock survives the table written and read back.
        let mut locked = t.clone();
        let mut info = locked.get(back[0].0).unwrap().clone();
        info.locked = true;
        locked.set_initial(back[0].0, info);
        let again = LabelTable::parse_itksnap(&locked.to_itksnap()).unwrap();
        assert!(again[0].1.locked);
        assert!(again.iter().skip(1).all(|(_, i)| !i.locked));
        assert_eq!(
            back.iter()
                .map(|(id, i)| (*id, i.color, i.visible))
                .collect::<Vec<_>>(),
            parsed
                .iter()
                .map(|(id, i)| (*id, i.color, i.visible))
                .collect::<Vec<_>>()
        );
        assert!(matches!(
            LabelTable::parse_itksnap("1 2 3"),
            Err(TableError::Parse { line: 1, .. })
        ));
        assert!(LabelTable::parse_itksnap("99999 0 0 0 1 1 1 \"x\"").is_err());
    }

    #[test]
    fn freesurfer_lut_roundtrip() {
        let text = "#No. Label Name R G B A\n0 Unknown 0 0 0 0\n2 Left-Cerebral-White-Matter 245 245 245 0\n3 Left-Cerebral-Cortex 205 62 78 0\n";
        let parsed = LabelTable::parse_freesurfer(text).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[1].1.name, "Left-Cerebral-Cortex");
        assert_eq!(parsed[1].1.opacity, 255);
        let mut t = LabelTable::default();
        for (id, info) in parsed.clone() {
            t.apply(&LabelDef {
                id,
                stamp: stamp(1, 1),
                info: Some(info),
            });
        }
        assert_eq!(
            LabelTable::parse_freesurfer(&t.to_freesurfer()).unwrap(),
            parsed
        );
    }
}

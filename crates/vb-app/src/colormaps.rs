//! `colormaps.json` (board ColorMaps 01 B, 04): the three maps used last,
//! which the MAP row offers, and the user's own maps, shared by every
//! folder. Loading registers the user's maps with the renderer, so
//! `OverlayMap::Custom` reads them everywhere.

use std::path::{Path, PathBuf};

use vb_render::{CustomMap, Family, OverlayMap};

/// What the file keeps.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Colormaps {
    /// Map keys, the last used first.
    pub recent: Vec<String>,
    pub maps: Vec<CustomMap>,
    /// Maps chosen at least once: the list marks the others NEW (01 A).
    pub tried: Vec<String>,
}

impl Default for Colormaps {
    fn default() -> Self {
        Self {
            recent: vec!["hot".into(), "viridis".into(), "rdbu".into()],
            maps: Vec::new(),
            tried: Vec::new(),
        }
    }
}

/// How many maps the MAP row offers before ⋯.
pub const OFFERED: usize = 3;

impl Colormaps {
    pub fn file() -> PathBuf {
        crate::config::path("colormaps.json")
    }

    /// Read `file` (missing: the defaults) and register its maps.
    pub fn load(file: &Path) -> Self {
        let c: Self = crate::config::load(file, |_| Self::default()).unwrap_or_default();
        vb_render::set_custom_maps(c.maps.clone());
        c
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        crate::config::save(file, self)
    }

    /// The maps the MAP row shows: `current` first, then the others used
    /// last, three in all (01 B).
    pub fn offered(&self, current: OverlayMap) -> Vec<OverlayMap> {
        let mut out = vec![current];
        for k in &self.recent {
            if out.len() >= OFFERED {
                break;
            }
            if let Some(m) = OverlayMap::from_key(k).filter(|m| !out.contains(m)) {
                out.push(m);
            }
        }
        for m in [OverlayMap::Hot, OverlayMap::Viridis, OverlayMap::RdBu, OverlayMap::Coolwarm] {
            if out.len() >= OFFERED {
                break;
            }
            if !out.contains(&m) {
                out.push(m);
            }
        }
        out
    }

    /// `m` was just chosen: first among the recent ones.
    pub fn used(&mut self, m: OverlayMap) {
        let k = m.key();
        self.recent.retain(|r| r != &k);
        self.recent.insert(0, k.clone());
        self.recent.truncate(8);
        if !self.tried.contains(&k) {
            self.tried.push(k);
        }
    }

    /// Whether `m` is one of the maps added with the list and not yet
    /// chosen (the list writes NEW after it).
    pub fn is_new(&self, m: OverlayMap) -> bool {
        let old = [OverlayMap::Hot, OverlayMap::Coolwarm, OverlayMap::Viridis, OverlayMap::Magma];
        !old.contains(&m) && !matches!(m, OverlayMap::Custom(_)) && !self.tried.contains(&m.key())
    }

    /// Add or replace the map called `map.name` (names are unique, case
    /// ignored); registers the list again. Returns its index.
    pub fn put(&mut self, map: CustomMap) -> usize {
        let name = map.name.to_lowercase();
        let i = match self.maps.iter().position(|m| m.name.to_lowercase() == name) {
            Some(i) => {
                self.maps[i] = map;
                i
            }
            None => {
                self.maps.push(map);
                self.maps.len() - 1
            }
        };
        vb_render::set_custom_maps(self.maps.clone());
        i
    }

    /// Remove map `i`; registers the list again (R6: layers using it fall
    /// back to HOT, which the caller says in a toast).
    pub fn remove(&mut self, i: usize) -> Option<CustomMap> {
        (i < self.maps.len()).then(|| {
            let m = self.maps.remove(i);
            self.recent.retain(|r| r != &format!("my:{}", m.name.to_lowercase()));
            vb_render::set_custom_maps(self.maps.clone());
            m
        })
    }

    /// A name not yet taken, from `base` (a file's stem, or MY MAP).
    pub fn free_name(&self, base: &str) -> String {
        let base: String = base
            .chars()
            .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
            .collect::<String>()
            .trim_matches('-')
            .to_string();
        let base = if base.is_empty() { "my-map".to_string() } else { base };
        let taken = |n: &str| self.maps.iter().any(|m| m.name.eq_ignore_ascii_case(n));
        if !taken(&base) {
            return base;
        }
        (2..).map(|k| format!("{base}-{k}")).find(|n| !taken(n)).unwrap_or(base)
    }
}

/// A new map from a file (board ColorMaps 04 B): its stops and a name
/// from the file's stem; one ramp unless it starts dark and ends dark
/// (then cyclic) or is light in the middle (across zero).
pub fn from_file(path: &Path, taken: &Colormaps) -> Result<CustomMap, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let stops = vb_render::parse_stops(&text)?;
    let stem = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.split('.').next().unwrap_or(n).to_string())
        .unwrap_or_default();
    Ok(CustomMap {
        name: taken.free_name(&stem),
        family: guess_family(&stops),
        stops: vb_render::resample_stops(&stops, vb_render::MAX_STOPS),
    })
}

/// The family a list of stops most likely is.
pub fn guess_family(stops: &[[u8; 3]]) -> Family {
    let lum = |c: [u8; 3]| 0.2126 * c[0] as f32 + 0.7152 * c[1] as f32 + 0.0722 * c[2] as f32;
    let n = stops.len();
    if n < 3 {
        return if n == 1 { Family::Single } else { Family::Sequential };
    }
    let (a, m, b) = (lum(stops[0]), lum(stops[n / 2]), lum(stops[n - 1]));
    if stops[0] == stops[n - 1] || (a - b).abs() < 8.0 && (m - a).abs() > 40.0 {
        Family::Cyclic
    } else if m > a + 40.0 && m > b + 40.0 {
        Family::Diverging
    } else {
        Family::Sequential
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offered_puts_the_current_first_and_fills_to_three() {
        let mut c = Colormaps::default();
        assert_eq!(
            c.offered(OverlayMap::Hot),
            vec![OverlayMap::Hot, OverlayMap::Viridis, OverlayMap::RdBu]
        );
        c.used(OverlayMap::Twilight);
        assert_eq!(
            c.offered(OverlayMap::Magma),
            vec![OverlayMap::Magma, OverlayMap::Twilight, OverlayMap::Hot]
        );
    }

    #[test]
    fn maps_from_files_and_names_stay_unique() {
        let dir = std::env::temp_dir().join(format!("vb-cmap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("lab green.lut");
        std::fs::write(&f, "0 0.04 0.24 0.18\n1 0.23 0.63 0.49\n2 0.91 0.97 0.78\n").unwrap();
        let mut c = Colormaps::default();
        let m = from_file(&f, &c).unwrap();
        assert_eq!(m.name, "lab-green");
        assert_eq!(m.family, Family::Sequential);
        c.put(m.clone());
        assert_eq!(c.free_name("lab green"), "lab-green-2");
        // Re-registering keeps Custom(0) readable.
        assert_eq!(OverlayMap::from_key("my:lab-green"), Some(OverlayMap::Custom(0)));
        c.remove(0);
        assert_eq!(OverlayMap::from_key("my:lab-green"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn families_are_guessed_from_lightness() {
        let rdbu = [[4, 47, 97], [246, 246, 246], [102, 0, 31]];
        assert_eq!(guess_family(&rdbu), Family::Diverging);
        let tw = [[225, 216, 226], [47, 20, 54], [225, 216, 226]];
        assert_eq!(guess_family(&tw), Family::Cyclic);
        assert_eq!(guess_family(&[[0, 0, 0], [128, 128, 128], [255, 255, 255]]), Family::Sequential);
    }
}

//! Colour maps of overlay layers (board ColorMaps): fifteen built in, in
//! six families that decide how a signed value picks its colour, plus the
//! user's own maps (`Custom`), registered by the app from its settings.
//!
//! * `Pair`: a positive and a negative ramp, both dark → light, lightness
//!   rising with |v| (the statistic default).
//! * `Sequential` / `Rainbow`: one ramp over |v|; both signs alike.
//! * `Diverging`: one ramp across zero, from −max (one end) through a
//!   neutral middle to +max.
//! * `Single`: one colour, for masks and ROIs.
//! * `Cyclic`: one ramp whose ends meet, across −max..max (phase, angle).
//!
//! A layer's colours are worked out once per draw as a [`Paint`]: a copy
//! of the stops in fixed arrays, so a pixel needs no lock and no
//! allocation.

use std::sync::RwLock;

/// How a map turns a signed value into a colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Family {
    Pair,
    Sequential,
    Diverging,
    Single,
    Cyclic,
    Rainbow,
}

impl Family {
    /// Whether the colour follows the sign through one ramp (−max..max).
    pub fn signed(self) -> bool {
        matches!(self, Self::Diverging | Self::Cyclic)
    }
}

/// Colour map of an overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OverlayMap {
    Hot,
    Coolwarm,
    Viridis,
    Magma,
    Inferno,
    Plasma,
    Cividis,
    Gray,
    RdBu,
    RdYlBu,
    Red,
    Signal,
    Paper,
    Twilight,
    Turbo,
    /// The user's map at this index of the registry ([`set_custom`]).
    Custom(u8),
}

/// A map the user made (board ColorMaps 04): 2–16 stops and a family.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CustomMap {
    pub name: String,
    pub family: Family,
    pub stops: Vec<[u8; 3]>,
}

static CUSTOM: RwLock<Vec<CustomMap>> = RwLock::new(Vec::new());

/// Most stops a map keeps; a longer list (a 256-line LUT) is resampled.
pub const MAX_STOPS: usize = 16;

/// Replace the user's maps (the app calls this when its settings load or
/// change). `Custom(i)` reads entry `i`.
pub fn set_custom(maps: Vec<CustomMap>) {
    let maps = maps
        .into_iter()
        .filter(|m| !m.stops.is_empty())
        .map(|m| CustomMap {
            stops: resample(&m.stops, MAX_STOPS),
            ..m
        })
        .take(u8::MAX as usize)
        .collect();
    *CUSTOM.write().unwrap_or_else(|e| e.into_inner()) = maps;
}

/// The user's maps as registered.
pub fn custom() -> Vec<CustomMap> {
    CUSTOM.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// `stops` cut down to at most `n`, evenly along the ramp.
pub fn resample(stops: &[[u8; 3]], n: usize) -> Vec<[u8; 3]> {
    if stops.len() <= n || n < 2 {
        return stops.to_vec();
    }
    let s = Stops::from(stops);
    (0..n).map(|k| s.at(k as f32 / (n - 1) as f32)).collect()
}

const fn hex(x: u32) -> [u8; 3] {
    [(x >> 16) as u8, (x >> 8) as u8, x as u8]
}

macro_rules! stops {
    ($($x:expr),* $(,)?) => { &[$(hex($x)),*] };
}

const HOT_POS: &[[u8; 3]] = stops![0x7A1A0C, 0xE0521F, 0xFFB347, 0xFFF1C9];
const HOT_NEG: &[[u8; 3]] = stops![0x0C2A6B, 0x2F66D8, 0x7FB2FF, 0xE1EEFF];
const COOL_POS: &[[u8; 3]] = stops![0x6E1F14, 0xC8553D, 0xEE9A7A, 0xF7D3C2];
const COOL_NEG: &[[u8; 3]] = stops![0x16306E, 0x3B6BD0, 0x8AAEEF, 0xD6E2FA];
const VIRIDIS: &[[u8; 3]] =
    stops![0x440153, 0x453681, 0x2F6A8D, 0x20908C, 0x32B57A, 0x97D83E, 0xFDE724];
const MAGMA: &[[u8; 3]] =
    stops![0x000003, 0x281159, 0x762181, 0xB63679, 0xEE5D5D, 0xFEB57C, 0xFBFCBF];
const INFERNO: &[[u8; 3]] =
    stops![0x000003, 0x2E0A5A, 0x7D1D6C, 0xBB3754, 0xEB6527, 0xFABB21, 0xFCFEA4];
const PLASMA: &[[u8; 3]] =
    stops![0x0C0786, 0x5901A4, 0x9F1A9B, 0xCB4777, 0xEB7654, 0xFDB82C, 0xEFF821];
const CIVIDIS: &[[u8; 3]] =
    stops![0x00224D, 0x273D6D, 0x595F6D, 0x7C7B78, 0xA39A74, 0xD5C25E, 0xFDE737];
const GRAY: &[[u8; 3]] = stops![0x1A1A1A, 0xF4F4F4];
// Blue at −max, red at +max (brain maps read negative as blue).
const RDBU: &[[u8; 3]] =
    stops![0x042F61, 0x337DB8, 0xABD2E5, 0xF6F6F6, 0xF8BDA1, 0xC6403E, 0x66001F];
const RDYLBU: &[[u8; 3]] =
    stops![0x313694, 0x5D92C3, 0xC0E3EF, 0xFEFEC0, 0xFDC476, 0xE75236, 0xA50025];
const RED: &[[u8; 3]] = stops![0xD71921];
const SIGNAL: &[[u8; 3]] = stops![0xFFC700];
const PAPER: &[[u8; 3]] = stops![0xF4F4F4];
const TWILIGHT: &[[u8; 3]] =
    stops![0xE1D8E2, 0x81A6C3, 0x5C3DA0, 0x2F1436, 0x872750, 0xC78F72, 0xE1D8E1];
const TURBO: &[[u8; 3]] =
    stops![0x30123B, 0x467FF6, 0x1EE8AF, 0xA4FC3B, 0xF8BE39, 0xDE3E08, 0x7A0402];

impl OverlayMap {
    /// The built-in maps, in the list's order (board ColorMaps 02).
    pub const BUILT_IN: [OverlayMap; 15] = [
        Self::Hot,
        Self::Coolwarm,
        Self::Viridis,
        Self::Magma,
        Self::Inferno,
        Self::Plasma,
        Self::Cividis,
        Self::Gray,
        Self::RdBu,
        Self::RdYlBu,
        Self::Red,
        Self::Signal,
        Self::Paper,
        Self::Twilight,
        Self::Turbo,
    ];

    /// Every map: the built-in ones, then the user's.
    pub fn all() -> Vec<OverlayMap> {
        let n = CUSTOM.read().map(|c| c.len()).unwrap_or(0);
        Self::BUILT_IN
            .into_iter()
            .chain((0..n).map(|i| Self::Custom(i as u8)))
            .collect()
    }

    /// Upper-case display name (interface labels are mono capitals).
    pub fn name(self) -> String {
        match self {
            Self::Hot => "HOT".into(),
            Self::Coolwarm => "COOL".into(),
            Self::Viridis => "VIRIDIS".into(),
            Self::Magma => "MAGMA".into(),
            Self::Inferno => "INFERNO".into(),
            Self::Plasma => "PLASMA".into(),
            Self::Cividis => "CIVIDIS".into(),
            Self::Gray => "GRAY".into(),
            Self::RdBu => "RDBU".into(),
            Self::RdYlBu => "RDYLBU".into(),
            Self::Red => "RED".into(),
            Self::Signal => "SIGNAL".into(),
            Self::Paper => "PAPER".into(),
            Self::Twilight => "TWILIGHT".into(),
            Self::Turbo => "TURBO".into(),
            Self::Custom(i) => CUSTOM
                .read()
                .ok()
                .and_then(|c| c.get(i as usize).map(|m| m.name.to_uppercase()))
                .unwrap_or_else(|| "HOT".into()),
        }
    }

    /// The key a settings file stores: lower-case, the user's maps as
    /// `my:<name>` so they survive being reordered.
    pub fn key(self) -> String {
        match self {
            Self::Custom(_) => format!("my:{}", self.name().to_lowercase()),
            m => m.name().to_lowercase(),
        }
    }

    /// The map a stored key names (None: unknown, or a deleted map of the
    /// user's).
    pub fn from_key(key: &str) -> Option<Self> {
        let k = key.trim().to_lowercase();
        if let Some(name) = k.strip_prefix("my:") {
            let c = CUSTOM.read().ok()?;
            let i = c.iter().position(|m| m.name.to_lowercase() == name)?;
            return Some(Self::Custom(i as u8));
        }
        // Old names (before ColorMaps) too.
        let k = match k.as_str() {
            "coolwarm" => "cool",
            "viri" => "viridis",
            other => other,
        };
        Self::BUILT_IN.into_iter().find(|m| m.name().to_lowercase() == k)
    }

    pub fn family(self) -> Family {
        match self {
            Self::Hot | Self::Coolwarm => Family::Pair,
            Self::Viridis
            | Self::Magma
            | Self::Inferno
            | Self::Plasma
            | Self::Cividis
            | Self::Gray => Family::Sequential,
            Self::RdBu | Self::RdYlBu => Family::Diverging,
            Self::Red | Self::Signal | Self::Paper => Family::Single,
            Self::Twilight => Family::Cyclic,
            Self::Turbo => Family::Rainbow,
            Self::Custom(i) => CUSTOM
                .read()
                .ok()
                .and_then(|c| c.get(i as usize).map(|m| m.family))
                .unwrap_or(Family::Pair),
        }
    }

    /// The next map, for cycling with one key.
    pub fn next(self) -> Self {
        let all = Self::all();
        let i = all.iter().position(|&m| m == self).unwrap_or(0);
        all[(i + 1) % all.len()]
    }

    /// The positive and negative ramps (the same ramp but for a pair).
    fn ramps(self) -> (Stops, Stops) {
        let one = |s: &[[u8; 3]]| (Stops::from(s), Stops::from(s));
        match self {
            Self::Hot => (Stops::from(HOT_POS), Stops::from(HOT_NEG)),
            Self::Coolwarm => (Stops::from(COOL_POS), Stops::from(COOL_NEG)),
            Self::Viridis => one(VIRIDIS),
            Self::Magma => one(MAGMA),
            Self::Inferno => one(INFERNO),
            Self::Plasma => one(PLASMA),
            Self::Cividis => one(CIVIDIS),
            Self::Gray => one(GRAY),
            Self::RdBu => one(RDBU),
            Self::RdYlBu => one(RDYLBU),
            Self::Red => one(RED),
            Self::Signal => one(SIGNAL),
            Self::Paper => one(PAPER),
            Self::Twilight => one(TWILIGHT),
            Self::Turbo => one(TURBO),
            Self::Custom(i) => match CUSTOM.read().ok().and_then(|c| c.get(i as usize).cloned()) {
                Some(m) => one(&m.stops),
                None => (Stops::from(HOT_POS), Stops::from(HOT_NEG)),
            },
        }
    }

    /// The paint for this map with no reversal or bands.
    pub fn paint(self) -> Paint {
        Paint::new(self, false, 0)
    }

    /// Colour at `t` in 0..=1 along the positive or negative ramp (a pair's
    /// own ramps; other families use their one ramp for both).
    pub fn color(self, positive: bool, t: f32) -> [u8; 3] {
        self.paint().ramp(positive, t)
    }
}

/// Up to [`MAX_STOPS`] colours spread evenly over 0..=1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stops {
    n: u8,
    c: [[u8; 3]; MAX_STOPS],
}

impl From<&[[u8; 3]]> for Stops {
    fn from(s: &[[u8; 3]]) -> Self {
        let mut c = [[0; 3]; MAX_STOPS];
        let n = s.len().clamp(1, MAX_STOPS);
        if s.len() <= MAX_STOPS {
            c[..s.len()].copy_from_slice(s);
        } else {
            for (k, slot) in c.iter_mut().enumerate() {
                let f = k as f32 / (MAX_STOPS - 1) as f32 * (s.len() - 1) as f32;
                *slot = s[f.round() as usize];
            }
        }
        if s.is_empty() {
            c[0] = [0xF4; 3];
        }
        Self { n: n as u8, c }
    }
}

impl Stops {
    /// Colour at `t` in 0..=1.
    pub fn at(&self, t: f32) -> [u8; 3] {
        let n = self.n as usize;
        if n == 1 {
            return self.c[0];
        }
        let f = t.clamp(0.0, 1.0) * (n - 1) as f32;
        let i = (f.floor() as usize).min(n - 2);
        let w = f - i as f32;
        let (a, b) = (self.c[i], self.c[i + 1]);
        [0, 1, 2].map(|k| (a[k] as f32 * (1.0 - w) + b[k] as f32 * w).round() as u8)
    }

    pub fn colors(&self) -> &[[u8; 3]] {
        &self.c[..self.n as usize]
    }
}

/// A layer's colours, worked out once per draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paint {
    pub family: Family,
    pos: Stops,
    neg: Stops,
    reverse: bool,
    /// 0 or 1: continuous; else that many even blocks (AFNI's panes).
    bands: u8,
}

impl Paint {
    pub fn new(map: OverlayMap, reverse: bool, bands: u8) -> Self {
        let (pos, neg) = map.ramps();
        Self {
            family: map.family(),
            pos,
            neg,
            reverse,
            bands,
        }
    }

    /// `t` cut into the bands' middles.
    fn band(&self, t: f32) -> f32 {
        let n = self.bands as f32;
        if self.bands < 2 {
            return t;
        }
        (((t.clamp(0.0, 1.0) * n).floor().min(n - 1.0)) + 0.5) / n
    }

    /// Colour at `t` along the positive or negative ramp, reversed and
    /// banded as set. A pair's reversal swaps its two ramps.
    pub fn ramp(&self, positive: bool, t: f32) -> [u8; 3] {
        let t = self.band(t);
        if self.family == Family::Pair {
            let (p, n) = if self.reverse { (&self.neg, &self.pos) } else { (&self.pos, &self.neg) };
            return if positive { p.at(t) } else { n.at(t) };
        }
        let t = if self.reverse { 1.0 - t } else { t };
        self.pos.at(t)
    }

    /// Colour of value `v` that passes: `t` is where |v| lies on the
    /// magnitude ramp (0..=1), `signed` where v lies in −max..max (−1..=1).
    pub fn rgb(&self, v: f32, t: f32, signed: f32) -> [u8; 3] {
        match self.family {
            Family::Single => self.pos.at(0.0),
            Family::Diverging | Family::Cyclic => self.ramp(true, (signed.clamp(-1.0, 1.0) + 1.0) / 2.0),
            _ => self.ramp(v > 0.0, t),
        }
    }

    /// The ramp drawn as it reads on a card: `n` colours from one end to
    /// the other (a pair's positive ramp).
    pub fn swatch(&self, n: usize) -> Vec<[u8; 3]> {
        (0..n.max(2))
            .map(|k| self.ramp(true, k as f32 / (n.max(2) - 1) as f32))
            .collect()
    }

    /// A pair's negative ramp as a card draws it (None for one ramp).
    pub fn swatch_negative(&self, n: usize) -> Option<Vec<[u8; 3]>> {
        (self.family == Family::Pair).then(|| {
            (0..n.max(2))
                .map(|k| self.ramp(false, k as f32 / (n.max(2) - 1) as f32))
                .collect()
        })
    }
}

/// Read a colour map from a file's text (board ColorMaps 04 B): FSL LUTs
/// and three-column RGB (0–1 or 0–255), AFNI palettes, a JSON list or
/// `{"stops": [...]}`, CSV, or a run of `#hex`. Returns the stops, or why
/// it could not.
pub fn parse_stops(text: &str) -> Result<Vec<[u8; 3]>, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("empty".into());
    }
    // A run of #hex anywhere (ColorBrewer, cmocean pages).
    let hexes: Vec<[u8; 3]> = t
        .split(|c: char| c.is_whitespace() || ",;[]\"'".contains(c))
        .filter_map(|w| {
            let w = w.trim().strip_prefix('#')?;
            (w.len() == 6).then(|| u32::from_str_radix(w, 16).ok().map(hex)).flatten()
        })
        .collect();
    if hexes.len() >= 2 {
        return Ok(hexes);
    }
    // Bare hex, one colour a word (as `map new` takes them): only when
    // every word is six hex digits, so rows of numbers are not misread.
    let words: Vec<&str> = t.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty()).collect();
    if words.len() >= 2 && words.iter().all(|w| w.len() == 6 && w.chars().all(|c| c.is_ascii_hexdigit())) {
        return Ok(words.iter().filter_map(|w| u32::from_str_radix(w, 16).ok().map(hex)).collect());
    }
    // JSON: [[r,g,b], …] or {"stops": [...]}.
    if t.starts_with('[') || t.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(t) {
            let list = v.get("stops").cloned().unwrap_or(v);
            if let Some(a) = list.as_array() {
                let rows: Vec<Vec<f64>> = a
                    .iter()
                    .filter_map(|r| r.as_array().map(|x| x.iter().filter_map(|n| n.as_f64()).collect()))
                    .collect();
                if let Some(s) = rgb_rows(&rows) {
                    return Ok(s);
                }
            }
        }
        return Err("JSON without colours".into());
    }
    // Rows of numbers: the last three of each row are R G B (FSL LUTs and
    // AFNI palettes may lead with an index or a value).
    let rows: Vec<Vec<f64>> = t
        .lines()
        .map(|l| l.split('#').next().unwrap_or(""))
        .map(|l| {
            l.split(|c: char| c.is_whitespace() || c == ',' || c == ';')
                .filter_map(|w| w.trim().parse::<f64>().ok())
                .collect::<Vec<_>>()
        })
        .filter(|r| r.len() >= 3)
        .map(|r| r[r.len() - 3..].to_vec())
        .collect();
    rgb_rows(&rows).ok_or_else(|| "no colours found".into())
}

/// Rows of three numbers as colours: 0–1 when nothing exceeds 1.
fn rgb_rows(rows: &[Vec<f64>]) -> Option<Vec<[u8; 3]>> {
    let rows: Vec<&Vec<f64>> = rows.iter().filter(|r| r.len() >= 3).collect();
    if rows.len() < 2 {
        return None;
    }
    let unit = rows.iter().all(|r| r[..3].iter().all(|&x| (0.0..=1.0).contains(&x)));
    let k = if unit { 255.0 } else { 1.0 };
    Some(
        rows.iter()
            .map(|r| [0, 1, 2].map(|i| (r[i] * k).round().clamp(0.0, 255.0) as u8))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_colour_by_their_rule() {
        // A pair keeps its two ramps apart by sign.
        let hot = OverlayMap::Hot.paint();
        assert_ne!(hot.rgb(5.0, 1.0, 1.0), hot.rgb(-5.0, 1.0, -1.0));
        // One ramp: both signs alike.
        let v = OverlayMap::Viridis.paint();
        assert_eq!(v.rgb(5.0, 0.7, 0.5), v.rgb(-5.0, 0.7, -0.5));
        // Across zero: the two ends differ, zero is the neutral middle.
        let d = OverlayMap::RdBu.paint();
        assert_eq!(d.rgb(0.0, 0.0, 0.0), hex(0xF6F6F6));
        assert_eq!(d.rgb(-8.0, 1.0, -1.0), hex(0x042F61));
        // One colour whatever the value.
        let r = OverlayMap::Red.paint();
        assert_eq!(r.rgb(1.0, 0.0, 0.1), r.rgb(-9.0, 1.0, -1.0));
    }

    #[test]
    fn reverse_and_bands() {
        let v = Paint::new(OverlayMap::Viridis, true, 0);
        assert_eq!(v.ramp(true, 0.0), hex(0xFDE724));
        let hot = Paint::new(OverlayMap::Hot, true, 0);
        assert_eq!(hot.ramp(true, 1.0), OverlayMap::Hot.color(false, 1.0));
        // Four bands: everything in a quarter reads one colour.
        let b = Paint::new(OverlayMap::Viridis, false, 4);
        assert_eq!(b.ramp(true, 0.01), b.ramp(true, 0.24));
        assert_ne!(b.ramp(true, 0.24), b.ramp(true, 0.26));
    }

    #[test]
    fn keys_round_trip_and_old_names_read() {
        for m in OverlayMap::BUILT_IN {
            assert_eq!(OverlayMap::from_key(&m.key()), Some(m));
        }
        assert_eq!(OverlayMap::from_key("coolwarm"), Some(OverlayMap::Coolwarm));
        assert_eq!(OverlayMap::from_key("nope"), None);
    }

    #[test]
    fn files_read_as_stops() {
        assert_eq!(parse_stops("#000000 #ffffff").unwrap(), vec![[0; 3], [255; 3]]);
        let lut = "0 0 0 0\n1 1 0.5 0\n2 1 1 1\n";
        assert_eq!(parse_stops(lut).unwrap(), vec![[0, 0, 0], [255, 128, 0], [255, 255, 255]]);
        let json = r#"{"stops": [[10, 20, 30], [200, 100, 50]]}"#;
        assert_eq!(parse_stops(json).unwrap(), vec![[10, 20, 30], [200, 100, 50]]);
        assert!(parse_stops("hello").is_err());
        // Bare hex, as `map new` takes it.
        assert_eq!(parse_stops("000000\n2040ff\nffffff").unwrap(), vec![[0; 3], [0x20, 0x40, 0xff], [255; 3]]);
        // A long LUT keeps at most MAX_STOPS.
        let long: String = (0..256).map(|i| format!("{i} {i} {i}\n")).collect();
        assert_eq!(resample(&parse_stops(&long).unwrap(), MAX_STOPS).len(), MAX_STOPS);
    }
}

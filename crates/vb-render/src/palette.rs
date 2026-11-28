//! Label colours: one packed RGBA8 entry per label (`r | g<<8 | b<<16 |
//! a<<24`) for labels below [`vb_core::SEQUENTIAL_LABEL_BASE`]. Alpha scales
//! the overlay opacity of that label; 0 hides it. Shared bit for bit by the
//! CPU reference and the shader (a storage buffer).

use std::sync::OnceLock;

/// Entries in a palette (every non-sequential label).
pub const PALETTE_SIZE: usize = vb_core::SEQUENTIAL_LABEL_BASE as usize;

#[derive(Clone, PartialEq, Eq)]
pub struct Palette {
    entries: Vec<u32>,
}

impl std::fmt::Debug for Palette {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Palette").finish_non_exhaustive()
    }
}

pub fn pack(rgb: [u8; 3], alpha: u8) -> u32 {
    rgb[0] as u32 | (rgb[1] as u32) << 8 | (rgb[2] as u32) << 16 | (alpha as u32) << 24
}

impl Default for Palette {
    /// The built-in colours: rim labels 1–3, golden-ratio hues for the rest.
    fn default() -> Self {
        static DEFAULT: OnceLock<Vec<u32>> = OnceLock::new();
        let entries = DEFAULT
            .get_or_init(|| {
                (0..PALETTE_SIZE as u32)
                    .map(|l| {
                        let c = crate::shade::builtin_label_color(l);
                        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                        pack([q(c[0]), q(c[1]), q(c[2])], if l == 0 { 0 } else { 255 })
                    })
                    .collect()
            })
            .clone();
        Self { entries }
    }
}

impl Palette {
    pub fn default_ref() -> &'static Palette {
        static P: OnceLock<Palette> = OnceLock::new();
        P.get_or_init(Palette::default)
    }

    /// Colour and alpha of label `l` (sequential labels are not stored).
    pub fn get(&self, l: u16) -> ([u8; 3], u8) {
        let e = self.entries.get(l as usize).copied().unwrap_or(0);
        ([e as u8, (e >> 8) as u8, (e >> 16) as u8], (e >> 24) as u8)
    }

    pub fn set(&mut self, l: u16, rgb: [u8; 3], alpha: u8) {
        if let Some(e) = self.entries.get_mut(l as usize) {
            *e = pack(rgb, alpha);
        }
    }

    pub fn entries(&self) -> &[u32] {
        &self.entries
    }
}

//! The window by hand (board WindowLevel): the image's histogram behind
//! the WINDOW strip, and what a press and a drag on it do.

use vb_core::{IntensitySource, Voxel};

/// Values counted into `counts.len()` bins over `lo..hi`.
#[derive(Debug, Clone, PartialEq)]
pub struct Hist {
    pub lo: f32,
    pub hi: f32,
    pub counts: Vec<u32>,
}

impl Hist {
    /// The value at the middle of bin `k`.
    pub fn value(&self, k: usize) -> f32 {
        let n = self.counts.len().max(1) as f32;
        self.lo + (self.hi - self.lo) * (k as f32 + 0.5) / n
    }

    /// The bin holding `x` (clamped).
    pub fn bin(&self, x: f32) -> usize {
        let n = self.counts.len().max(1);
        let t = ((x - self.lo) / (self.hi - self.lo).max(f32::MIN_POSITIVE)).clamp(0.0, 0.9999);
        ((t * n as f32) as usize).min(n - 1)
    }

    /// Each bin's height in `levels` steps (0 empty), on a log scale so
    /// the tissue's peaks are seen beside the tallest (LayersTidy 03 A).
    pub fn heights(&self, levels: u32) -> Vec<u32> {
        let top = (self.counts.iter().copied().max().unwrap_or(0).max(1) as f32).ln_1p();
        self.counts
            .iter()
            .map(|&c| {
                if c == 0 {
                    0
                } else {
                    ((c as f32).ln_1p() / top * levels as f32).ceil().clamp(1.0, levels as f32) as u32
                }
            })
            .collect()
    }
}

/// About 200 000 of a source's values, evenly spread (from a coarser
/// level of a very large image: [`vb_core::sample_level`]).
pub fn sample(src: &dyn IntensitySource) -> Vec<f32> {
    const N: usize = 200_000;
    let level = vb_core::sample_level(src, N);
    let d = vb_core::level_dims(src.dims(), level).0;
    let total = d[0] as usize * d[1] as usize * d[2] as usize;
    let stride = (total / N).max(1);
    (0..total)
        .step_by(stride)
        .map(|i| {
            let v: Voxel = [
                (i % d[0] as usize) as u32,
                ((i / d[0] as usize) % d[1] as usize) as u32,
                (i / (d[0] as usize * d[1] as usize)) as u32,
            ];
            src.level_value(level, v)
        })
        .filter(|x| x.is_finite())
        .collect()
}

/// `n` bins from the 0.1st to the 99.9th percentile of `values`, widened
/// to hold `window` (so the strip's ends are always on it). Values of
/// exactly 0 are the background and are not counted, when there are
/// others (LayersTidy 03 A).
pub fn histogram(mut values: Vec<f32>, n: usize, window: (f32, f32)) -> Hist {
    let n = n.max(1);
    if values.iter().any(|&x| x != 0.0) {
        values.retain(|&x| x != 0.0);
    }
    if values.is_empty() {
        return Hist { lo: window.0, hi: window.1.max(window.0 + 1.0), counts: vec![0; n] };
    }
    values.sort_by(|a, b| a.total_cmp(b));
    let at = |q: f32| values[((values.len() - 1) as f32 * q) as usize];
    let lo = at(0.001).min(window.0);
    let mut hi = at(0.999).max(window.1);
    if hi <= lo {
        hi = lo + 1.0;
    }
    let mut h = Hist { lo, hi, counts: vec![0; n] };
    for &x in &values {
        if x >= lo && x <= hi {
            let k = h.bin(x);
            h.counts[k] += 1;
        }
    }
    h
}

/// What a press on the strip took hold of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grab {
    Low,
    High,
    /// The whole window, moved along (the level).
    Both,
}

/// What a press at bin `k` takes: the nearer end within two bins, else
/// the window between them, else the end on that side.
pub fn grab(h: &Hist, window: (f32, f32), k: usize) -> Grab {
    let (a, b) = (h.bin(window.0), h.bin(window.1));
    let (da, db) = (k.abs_diff(a), k.abs_diff(b));
    if da.min(db) <= 2 {
        return if da <= db { Grab::Low } else { Grab::High };
    }
    if k > a && k < b {
        Grab::Both
    } else if k <= a {
        Grab::Low
    } else {
        Grab::High
    }
}

/// The window after dragging `grab` from bin `from` (window `start`) to
/// bin `k`. The ends never cross: at least one bin apart.
pub fn drag(h: &Hist, grab: Grab, start: (f32, f32), from: usize, k: usize) -> (f32, f32) {
    let step = (h.hi - h.lo) / h.counts.len().max(1) as f32;
    match grab {
        Grab::Low => (h.value(k).min(start.1 - step), start.1),
        Grab::High => (start.0, h.value(k).max(start.0 + step)),
        Grab::Both => {
            let d = (k as f32 - from as f32) * step;
            (start.0 + d, start.1 + d)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_holds_the_window_and_its_ends_move_apart() {
        let values: Vec<f32> = (0..1000).map(|i| i as f32).collect();
        let h = histogram(values, 50, (100.0, 900.0));
        assert!(h.lo <= 1.0 && h.hi >= 998.0);
        // The 0 is background, past the 99.9th percentile is left out
        // (the single 999).
        assert_eq!(h.counts.iter().sum::<u32>(), 998);
        // A head in a sea of zeros: the strip is the head's.
        let mut head = vec![0.0; 9000];
        head.extend((0..1000).map(|i| 200.0 + i as f32));
        let hh = histogram(head, 10, (300.0, 900.0));
        assert!(hh.lo >= 200.0 && hh.counts.iter().all(|&c| c > 0));
        assert_eq!(histogram(vec![0.0; 5], 4, (0.0, 1.0)).counts.iter().sum::<u32>(), 5);
        // A window wider than the values: the strip widens to hold it.
        let wide = histogram(vec![5.0; 10], 10, (-100.0, 100.0));
        assert_eq!((wide.lo, wide.hi), (-100.0, 100.0));
        let w = (100.0, 900.0);
        let (a, b) = (h.bin(w.0), h.bin(w.1));
        assert_eq!(grab(&h, w, a + 1), Grab::Low);
        assert_eq!(grab(&h, w, b), Grab::High);
        assert_eq!(grab(&h, w, (a + b) / 2), Grab::Both);
        assert_eq!(grab(&h, w, 0), Grab::Low);
        // The low end dragged past the high one stops a bin short.
        let x = drag(&h, Grab::Low, w, a, 49);
        assert!(x.0 < x.1 && x.1 == 900.0);
        // The level: both ends move by the same amount.
        let y = drag(&h, Grab::Both, w, 25, 30);
        assert!(((y.0 - w.0) - (y.1 - w.1)).abs() < 1e-3 && y.0 > w.0);
        assert_eq!(h.heights(4).iter().copied().max(), Some(4));
    }
}

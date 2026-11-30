//! The dot matrix as one reusable unit.
//!
//! Every dot-matrix element in the shell — the wordmark, progress bars,
//! the collaboration Glyph, the 4D timeline, the quick-ring dial, the
//! per-subject progress cells — is a [`DotField`]: `cols × rows` dots, each
//! with an [`Ink`]. The shell has one painter for all of them, so pitch,
//! dot size and colours stay consistent, and the fields themselves are
//! plain data that can be built and tested without a window.
//!
//! Dots have two uses (see `docs/HANDOFF.md` §2.4): *information* (still,
//! exact) and *rhythm* (generated motion that pads the seams of the
//! workflow). Rhythm lives in [`crate::rhythm`] and produces `DotField`s too.

/// How one dot is drawn. Colours are resolved by the shell's painter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ink {
    /// Not drawn.
    Clear,
    /// Paper white at an opacity: lit (1.0) or dim (0.45).
    Paper(f32),
    /// Hairline white at an opacity: the unlit state of a scale.
    Faint(f32),
    /// The one accent: signal red (online, asked for you, spikes, knobs).
    Live,
    /// A data colour, `0xRRGGBB` (labels, statuses).
    Data(u32),
    /// A colour at an opacity (a fading accent or data dot).
    Tint(u32, f32),
}

/// Signal red, the colour of [`Ink::Live`].
pub const LIVE_RGB: u32 = 0xC8102E;

/// Lit.
pub const ON: Ink = Ink::Paper(1.0);
/// Half lit (in progress, partial).
pub const DIM: Ink = Ink::Paper(0.45);
/// Unlit dot of a scale.
pub const OFF: Ink = Ink::Faint(0.16);

impl Ink {
    /// This ink with its opacity multiplied by `a` (0 → clear).
    pub fn scaled(self, a: f32) -> Ink {
        let a = a.clamp(0.0, 1.0);
        if a <= 0.0 {
            return Ink::Clear;
        }
        match self {
            Ink::Clear => Ink::Clear,
            Ink::Paper(x) => Ink::Paper(x * a),
            Ink::Faint(x) => Ink::Faint(x * a),
            Ink::Live if a >= 1.0 => Ink::Live,
            Ink::Data(c) if a >= 1.0 => Ink::Data(c),
            Ink::Live => Ink::Tint(LIVE_RGB, a),
            Ink::Data(c) => Ink::Tint(c, a),
            Ink::Tint(c, x) => Ink::Tint(c, x * a),
        }
    }

    /// Whether the dot is drawn at all.
    pub fn visible(self) -> bool {
        match self {
            Ink::Clear => false,
            Ink::Paper(a) | Ink::Faint(a) | Ink::Tint(_, a) => a > 0.0,
            _ => true,
        }
    }

    /// Whether the dot counts as lit (not clear, not a faint scale dot).
    pub fn lit(self) -> bool {
        match self {
            Ink::Paper(a) | Ink::Tint(_, a) => a > 0.0,
            Ink::Live | Ink::Data(_) => true,
            _ => false,
        }
    }
}

/// The shape of a dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Shape {
    /// A round dot (the default).
    #[default]
    Circle,
    /// A square (turned by `Form::angle`).
    Square,
    /// A square standing on its corner (turned by `Form::angle`).
    Diamond,
    /// An outlined circle.
    Ring,
    /// A short stroke along `Form::angle`, like an iron filing.
    Dash,
    /// A plus (turned by `Form::angle`).
    Cross,
}

/// How one dot is drawn beyond its ink: shape, size, turn and a nudge
/// off its grid position. Lets fields carry procedural motion (dots that
/// grow, turn into strokes, align to a flow, tremble) with the same model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Form {
    pub shape: Shape,
    /// Size as a multiple of the painter's dot size (0 = invisible).
    pub size: f32,
    /// Turn in radians (Square, Diamond, Dash, Cross).
    pub angle: f32,
    /// Offset from the grid position, logical px.
    pub dx: f32,
    pub dy: f32,
    /// Soft edge reach in logical pixels. Zero selects the sharp painter.
    pub spread: f32,
}

impl Default for Form {
    fn default() -> Self {
        Form {
            shape: Shape::Circle,
            size: 1.0,
            angle: 0.0,
            dx: 0.0,
            dy: 0.0,
            spread: 0.0,
        }
    }
}

impl Form {
    pub fn shape(shape: Shape) -> Self {
        Form {
            shape,
            ..Form::default()
        }
    }

    /// Between `self` (t = 0) and `to` (t = 1): size, turn and nudge blend;
    /// the shape changes halfway.
    pub fn lerp(self, to: Form, t: f32) -> Form {
        let t = t.clamp(0.0, 1.0);
        let m = |a: f32, b: f32| a + (b - a) * t;
        Form {
            shape: if t < 0.5 { self.shape } else { to.shape },
            size: m(self.size, to.size),
            angle: m(self.angle, to.angle),
            dx: m(self.dx, to.dx),
            dy: m(self.dy, to.dy),
            spread: m(self.spread, to.spread),
        }
    }
}

/// `cols × rows` dots, row-major, plus two optional marks: a ring around
/// one dot (the current item) and a knob (one dot drawn larger). Dots are
/// round and all the same size unless `form` gives each its own.
#[derive(Clone, Debug, PartialEq)]
pub struct DotField {
    pub cols: usize,
    pub rows: usize,
    pub ink: Vec<Ink>,
    /// A dot with an outline ring (e.g. the current 4D frame).
    pub ring: Option<usize>,
    /// A dot drawn larger (e.g. the dial knob); size chosen by the painter.
    pub knob: Option<usize>,
    /// Per-dot shape, size, turn and nudge (`None`: plain round dots).
    pub form: Option<Vec<Form>>,
}

impl DotField {
    /// Geometric center in grid coordinates, independent of ink and forms.
    pub fn center(&self) -> [f32; 2] {
        [
            self.cols.saturating_sub(1) as f32 * 0.5,
            self.rows.saturating_sub(1) as f32 * 0.5,
        ]
    }

    /// All clear.
    pub fn new(cols: usize, rows: usize) -> Self {
        Self::filled(cols, rows, Ink::Clear)
    }

    pub fn filled(cols: usize, rows: usize, ink: Ink) -> Self {
        DotField {
            cols,
            rows,
            ink: vec![ink; cols * rows],
            ring: None,
            knob: None,
            form: None,
        }
    }

    /// One dot per (col, row).
    pub fn from_fn(cols: usize, rows: usize, f: impl Fn(usize, usize) -> Ink) -> Self {
        let mut out = Self::new(cols, rows);
        for r in 0..rows {
            for c in 0..cols {
                out.ink[r * cols + c] = f(c, r);
            }
        }
        out
    }

    /// A single row.
    pub fn row(ink: impl IntoIterator<Item = Ink>) -> Self {
        let ink: Vec<Ink> = ink.into_iter().collect();
        DotField {
            cols: ink.len(),
            rows: 1,
            ink,
            ring: None,
            knob: None,
            form: None,
        }
    }

    /// Rows of possibly different lengths, padded with clear dots.
    pub fn rows(rows: &[Vec<Ink>]) -> Self {
        let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
        Self::from_fn(cols, rows.len(), |c, r| {
            rows[r].get(c).copied().unwrap_or(Ink::Clear)
        })
    }

    /// A list wrapped into rows of `cols` (the last row is not padded with
    /// visible dots). An empty list is a 0 × 0 field.
    pub fn cells(ink: impl IntoIterator<Item = Ink>, cols: usize) -> Self {
        let ink: Vec<Ink> = ink.into_iter().collect();
        let cols = cols.max(1).min(ink.len().max(1));
        let rows = ink.len().div_ceil(cols);
        if ink.is_empty() {
            return Self::new(0, 0);
        }
        Self::from_fn(cols, rows, |c, r| {
            ink.get(r * cols + c).copied().unwrap_or(Ink::Clear)
        })
    }

    /// Brightness levels 0..1 as paper dots (≤ 0 is clear).
    pub fn levels(cols: usize, rows: usize, v: &[f32]) -> Self {
        Self::from_fn(cols, rows, |c, r| {
            let x = v.get(r * cols + c).copied().unwrap_or(0.0);
            if x > 0.0 {
                Ink::Paper(x.min(1.0))
            } else {
                Ink::Clear
            }
        })
    }

    /// Determinate progress: `n` dots, lit while `(k + ½) / n ≤ frac`.
    pub fn bar(n: usize, frac: f32) -> Self {
        Self::row((0..n).map(|k| {
            if (k as f32 + 0.5) / n as f32 <= frac {
                ON
            } else {
                OFF
            }
        }))
    }

    /// A scale: the first `lit` of `n` dots on, the rest `off`.
    pub fn scale(n: usize, lit: usize, off: Ink) -> Self {
        Self::row((0..n).map(|k| if k < lit { ON } else { off }))
    }

    /// Text in the 5 × 7 dot font, one empty column between letters.
    pub fn text(s: &str) -> Self {
        let n = s.chars().count();
        let cols = if n == 0 { 0 } else { n * 6 - 1 };
        let mut out = Self::new(cols, 7);
        for (i, ch) in s.chars().enumerate() {
            for (r, bits) in glyph(ch).iter().enumerate() {
                for c in 0..5 {
                    if bits & (1 << (4 - c)) != 0 {
                        out.ink[r * cols + i * 6 + c] = ON;
                    }
                }
            }
        }
        out
    }

    /// A dot sparkline: one column per sample (resampled to `cols`), the
    /// value's row lit with `ink(sample index)`.
    pub fn plot(values: &[f32], cols: usize, rows: usize, ink: impl Fn(usize) -> Ink) -> Self {
        let mut out = Self::new(cols, rows);
        if values.is_empty() || cols == 0 || rows == 0 {
            return out;
        }
        let (lo, hi) = values
            .iter()
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), &v| {
                (a.min(v), b.max(v))
            });
        let span = (hi - lo).max(1e-6);
        for c in 0..cols {
            let t = (c * values.len() / cols).min(values.len() - 1);
            let y = ((values[t] - lo) / span * (rows - 1) as f32).round() as usize;
            out.ink[(rows - 1 - y) * cols + c] = ink(t);
        }
        out
    }

    /// Indeterminate activity: a soft wave along `n` dots at `phase` (0..1,
    /// one pass per cycle), each dot a tenth of a cycle behind the last.
    pub fn wave(n: usize, phase: f64) -> Self {
        Self::row((0..n).map(|k| {
            let p = (phase - k as f64 * 0.1).rem_euclid(1.0);
            Ink::Paper((0.16 + 0.84 * (1.0 - (p * 2.0 - 1.0).abs())) as f32)
        }))
    }

    pub fn with_ring(mut self, i: Option<usize>) -> Self {
        self.ring = i.filter(|&i| i < self.ink.len());
        self
    }

    /// Every dot drawn as `shape`.
    pub fn with_shape(mut self, shape: Shape) -> Self {
        self.form = Some(vec![Form::shape(shape); self.ink.len()]);
        self
    }

    /// Give each dot a form from its (col, row), ink and current form.
    pub fn shaped(mut self, f: impl Fn(usize, usize, Ink, Form) -> Form) -> Self {
        let cols = self.cols.max(1);
        let forms = (0..self.ink.len())
            .map(|k| f(k % cols, k / cols, self.ink[k], self.form_at(k)))
            .collect();
        self.form = Some(forms);
        self
    }

    /// The form of dot `k` (the default round dot when none is set).
    pub fn form_at(&self, k: usize) -> Form {
        self.form
            .as_ref()
            .and_then(|f| f.get(k).copied())
            .unwrap_or_default()
    }

    /// Brighten and soften a dot and its nearest neighbours in the same row.
    /// Empty grid cells remain clear, including padding after the last dot.
    pub fn focus_row(&mut self, target: usize, strength: f32, spread: f32) {
        if self.cols == 0 || target >= self.ink.len() || !self.ink[target].visible() {
            return;
        }
        let row = target / self.cols * self.cols;
        let first = target.saturating_sub(2).max(row);
        let end = (target + 3).min(row + self.cols).min(self.ink.len());
        let forms = self
            .form
            .get_or_insert_with(|| vec![Form::default(); self.ink.len()]);
        for (i, form) in forms.iter_mut().enumerate().take(end).skip(first) {
            let gain = strength.clamp(0.0, 1.0) * [1.0, 0.4, 0.15][i.abs_diff(target)];
            let toward_white = |rgb: u32| {
                let channel = |shift: u32| {
                    let base = ((rgb >> shift) & 255) as f32;
                    (base + (255.0 - base) * 0.18 * gain).round() as u32
                };
                (channel(16) << 16) | (channel(8) << 8) | channel(0)
            };
            let brighten = |a: f32| a + (1.0 - a) * gain;
            self.ink[i] = match self.ink[i] {
                Ink::Clear => continue,
                Ink::Paper(a) => Ink::Faint(brighten(a * (244.0 / 255.0))),
                Ink::Faint(a) => Ink::Faint(brighten(a)),
                Ink::Live => Ink::Data(toward_white(LIVE_RGB)),
                Ink::Data(rgb) => Ink::Data(toward_white(rgb)),
                Ink::Tint(rgb, a) => Ink::Tint(toward_white(rgb), brighten(a)),
            };
            form.spread = form.spread.max(spread * gain);
        }
    }

    pub fn with_knob(mut self, i: Option<usize>) -> Self {
        self.knob = i.filter(|&i| i < self.ink.len());
        self
    }

    pub fn len(&self) -> usize {
        self.ink.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ink.is_empty()
    }

    pub fn get(&self, c: usize, r: usize) -> Ink {
        if c < self.cols && r < self.rows {
            self.ink[r * self.cols + c]
        } else {
            Ink::Clear
        }
    }

    /// Number of lit dots.
    pub fn lit(&self) -> usize {
        self.ink.iter().filter(|i| i.lit()).count()
    }

    /// Visible dots with their (col, row).
    pub fn iter(&self) -> impl Iterator<Item = (usize, usize, Ink)> + '_ {
        self.ink
            .iter()
            .enumerate()
            .filter(|(_, i)| i.visible())
            .map(|(k, &i)| (k % self.cols.max(1), k / self.cols.max(1), i))
    }

    /// Dissolve from `self` to `to` (same size): every dot switches after
    /// its own seeded delay, `t` in 0..1.
    pub fn morph(&self, to: &DotField, seed: u64, t: f64) -> DotField {
        assert_eq!(
            (self.cols, self.rows),
            (to.cols, to.rows),
            "morph needs equal sizes"
        );
        let mut out = to.clone();
        let mut forms = Vec::with_capacity(out.ink.len());
        for (k, ink) in out.ink.iter_mut().enumerate() {
            let at = rand(seed, k, 7);
            if t < at {
                *ink = self.ink[k];
            }
            // Each dot's form eases over a short span around its moment.
            let local = ((t - at) / 0.25 + 0.5).clamp(0.0, 1.0) as f32;
            forms.push(self.form_at(k).lerp(to.form_at(k), local));
        }
        if self.form.is_some() || to.form.is_some() {
            out.form = Some(forms);
        }
        out
    }
}

/// The 5 × 7 dot font (rows top to bottom, bit 4 = left column).
/// Unknown characters are blank.
pub fn glyph(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '.' => [0, 0, 0, 0, 0, 0x0C, 0x0C],
        '-' => [0, 0, 0, 0x1F, 0, 0, 0],
        '/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
        _ => [0; 7],
    }
}

fn mix(mut x: u64) -> u64 {
    // splitmix64 finaliser
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Uniform 0..1 for (seed, dot, stream): the one source of randomness for
/// every generated dot motion, so frames are pure functions of time.
pub fn rand(seed: u64, dot: usize, stream: u64) -> f64 {
    let h = mix(seed ^ mix(dot as u64 ^ (stream << 40)));
    (h >> 11) as f64 / (1u64 << 53) as f64
}

/// A stable seed for a string (a file path, an action name).
pub fn seed_of(s: &str) -> u64 {
    // FNV-1a, then mixed.
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    for b in s.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01B3);
    }
    mix(h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_stays_in_the_row_and_preserves_colour_and_padding() {
        let mut field =
            DotField::cells([OFF, OFF, OFF, OFF, Ink::Live, OFF, ON], 4).with_ring(Some(2));
        field.focus_row(4, 1.0, 1.5);
        assert_eq!(field.ring, Some(2));
        assert_eq!(field.ink[3], OFF);
        assert_eq!(field.form_at(3).spread, 0.0);
        assert!(matches!(field.ink[4], Ink::Data(rgb) if rgb & 0xff0000 > LIVE_RGB & 0xff0000));
        assert_eq!(field.form_at(4).spread, 1.5);
        assert!(field.form_at(5).spread > field.form_at(6).spread);
        assert_eq!(field.ink[7], Ink::Clear);
        assert_eq!(field.form_at(7).spread, 0.0);
    }

    #[test]
    fn text_matches_the_wordmark() {
        let f = DotField::text("VOXELBASE");
        assert_eq!(
            (f.cols, f.rows),
            (crate::wordmark::COLS, crate::wordmark::ROWS)
        );
        let letters = crate::wordmark::letters();
        for (k, &on) in letters.iter().enumerate() {
            assert_eq!(f.ink[k].lit(), on, "dot {k}");
        }
        assert_eq!(DotField::text("").len(), 0);
        // Lower case uses the same glyphs; unknown characters are blank.
        assert_eq!(DotField::text("ab"), DotField::text("AB"));
        assert_eq!(DotField::text("~").lit(), 0);
    }

    #[test]
    fn bar_lights_by_dot_centres() {
        assert_eq!(DotField::bar(10, 0.0).lit(), 0);
        assert_eq!(DotField::bar(10, 0.05).lit(), 1);
        assert_eq!(DotField::bar(10, 0.5).lit(), 5);
        assert_eq!(DotField::bar(10, 1.0).lit(), 10);
        assert_eq!(DotField::bar(10, 7.0).lit(), 10);
        assert_eq!(DotField::bar(24, f32::NAN).lit(), 0);
        let b = DotField::bar(4, 0.5);
        assert_eq!(b.ink, vec![ON, ON, OFF, OFF]);
    }

    #[test]
    fn cells_wrap_and_rows_pad() {
        let c = DotField::cells([ON; 7], 3);
        assert_eq!((c.cols, c.rows), (3, 3));
        assert_eq!(c.get(0, 2), ON);
        assert_eq!(c.get(1, 2), Ink::Clear);
        assert_eq!(c.lit(), 7);
        // Fewer items than columns: one short row.
        let c = DotField::cells([ON; 2], 30);
        assert_eq!((c.cols, c.rows), (2, 1));
        assert_eq!(DotField::cells([], 5).len(), 0);
        let r = DotField::rows(&[vec![ON], vec![ON, Ink::Live]]);
        assert_eq!((r.cols, r.rows), (2, 2));
        assert_eq!(r.get(1, 0), Ink::Clear);
        assert_eq!(r.get(1, 1), Ink::Live);
        assert_eq!(r.get(9, 9), Ink::Clear);
    }

    #[test]
    fn plot_puts_one_dot_per_column() {
        let v: Vec<f32> = (0..50).map(|t| (t as f32 / 5.0).sin()).collect();
        let p = DotField::plot(&v, 20, 6, |_| ON);
        assert_eq!(p.lit(), 20);
        for c in 0..20 {
            assert_eq!((0..6).filter(|&r| p.get(c, r).lit()).count(), 1);
        }
        // The maximum sits on the top row, the minimum on the bottom one.
        let ramp: Vec<f32> = (0..6).map(|x| x as f32).collect();
        let p = DotField::plot(&ramp, 6, 6, |_| ON);
        assert!(p.get(0, 5).lit() && p.get(5, 0).lit());
        // Flat and empty input don't panic.
        assert_eq!(DotField::plot(&[1.0; 4], 4, 3, |_| ON).lit(), 4);
        assert_eq!(DotField::plot(&[], 4, 3, |_| ON).lit(), 0);
    }

    #[test]
    fn wave_is_periodic_and_bounded() {
        for k in 0..40 {
            let p = k as f64 / 40.0;
            let a = DotField::wave(5, p);
            assert_eq!(a, DotField::wave(5, p + 1.0));
            for i in a.ink {
                let Ink::Paper(x) = i else { panic!() };
                assert!((0.159..=1.0).contains(&x));
            }
        }
    }

    #[test]
    fn morph_is_seeded_and_ends_at_the_target() {
        let a = DotField::filled(10, 4, ON);
        let b = DotField::filled(10, 4, Ink::Clear);
        assert_eq!(a.morph(&b, 1, 0.0), a);
        assert_eq!(a.morph(&b, 1, 1.0), b);
        let mid = a.morph(&b, 1, 0.5);
        assert_eq!(mid, a.morph(&b, 1, 0.5));
        assert!(mid.lit() > 5 && mid.lit() < 35, "{}", mid.lit());
        assert_ne!(mid, a.morph(&b, 2, 0.5));
    }

    #[test]
    fn forms_default_round_and_blend() {
        let f = DotField::bar(4, 1.0);
        assert_eq!(f.form_at(2), Form::default());
        let d = f.clone().with_shape(Shape::Diamond);
        assert_eq!(d.form_at(3).shape, Shape::Diamond);
        // Per-dot: grow along the row, turn the last into a dash.
        let g = f.clone().shaped(|c, _, _, form| Form {
            size: 1.0 + c as f32 * 0.5,
            shape: if c == 3 { Shape::Dash } else { form.shape },
            ..form
        });
        assert_eq!(g.form_at(0).size, 1.0);
        assert_eq!(g.form_at(3).size, 2.5);
        assert_eq!(g.form_at(3).shape, Shape::Dash);
        // Lerp: sizes and turns blend, shape flips halfway.
        let a = Form::default();
        let b = Form {
            shape: Shape::Ring,
            size: 3.0,
            angle: 1.0,
            dx: 2.0,
            dy: -2.0,
            spread: 4.0,
        };
        let m = a.lerp(b, 0.25);
        assert_eq!(m.shape, Shape::Circle);
        assert_eq!(m.spread, 1.0);
        assert!((m.size - 1.5).abs() < 1e-6 && (m.dx - 0.5).abs() < 1e-6);
        assert_eq!(a.lerp(b, 0.75).shape, Shape::Ring);
        assert_eq!(a.lerp(b, 1.0), b);
        // Morph carries forms from one field to the other.
        let ring = f.clone().with_shape(Shape::Ring);
        assert_eq!(f.morph(&ring, 3, 0.0).form_at(1).shape, Shape::Circle);
        assert_eq!(f.morph(&ring, 3, 2.0).form_at(1).shape, Shape::Ring);
        assert!(f.morph(&f, 3, 0.5).form.is_none(), "plain stays plain");
    }

    #[test]
    fn marks_stay_in_range() {
        let f = DotField::bar(5, 1.0).with_ring(Some(9)).with_knob(Some(2));
        assert_eq!((f.ring, f.knob), (None, Some(2)));
        assert_eq!(ON.scaled(0.0), Ink::Clear);
        assert_eq!(ON.scaled(0.5), Ink::Paper(0.5));
        assert_eq!(Ink::Live.scaled(1.0), Ink::Live);
        assert_eq!(Ink::Live.scaled(0.5), Ink::Tint(LIVE_RGB, 0.5));
        assert_ne!(seed_of("a.nii"), seed_of("b.nii"));
    }
}

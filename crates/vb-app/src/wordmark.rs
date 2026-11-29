//! The VOXELBASE wordmark as a dot matrix, and its hover animation.
//!
//! Everything is generated: a 5×7 dot font, and per hover a random seed
//! that drives three phases, in the spirit of Nothing's Glyph:
//!
//! 1. **scramble** — a left-to-right wave (with jitter) turns the letters
//!    into flickering noise;
//! 2. **life** — the noise runs a few steps of Conway's Game of Life on the
//!    (toroidal) grid, so the dots move with some structure;
//! 3. **resolve** — every dot settles back into its letter after its own
//!    random delay.
//!
//! While the pointer stays, a new cycle with a new seed starts after a
//! pause. When it leaves, whatever is showing resolves quickly to the
//! letters. Frames are pure functions of (seed, time), so they can be
//! drawn at any frame rate and tested.

/// Grid size: 9 letters of 5 columns with one empty column between.
pub const COLS: usize = 9 * 5 + 8;
pub const ROWS: usize = 7;

const SCRAMBLE_END: f64 = 0.7;
const LIFE_END: f64 = 1.3;
const RESOLVE_END: f64 = 2.0;
/// Hover cycle length including the pause showing the letters.
pub const CYCLE: f64 = 2.8;
/// How long the letters take to come back after the pointer leaves.
pub const LEAVE: f64 = 0.35;
/// Noise flicker rate (changes per second) and Life step length.
const FLICKER_HZ: f64 = 25.0;
const LIFE_STEP: f64 = 0.075;

fn glyph(ch: char) -> [u8; ROWS] {
    match ch {
        'V' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100,
        ],
        'O' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'X' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001,
        ],
        'E' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
        'L' => [
            0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
        ],
        'B' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110,
        ],
        'A' => [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'S' => [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        _ => [0; ROWS],
    }
}

/// The letters: `COLS * ROWS` dots, row-major.
pub fn letters() -> Vec<bool> {
    let mut m = vec![false; COLS * ROWS];
    for (i, ch) in "VOXELBASE".chars().enumerate() {
        let g = glyph(ch);
        for (r, bits) in g.iter().enumerate() {
            for c in 0..5 {
                if bits & (1 << (4 - c)) != 0 {
                    m[r * COLS + i * 6 + c] = true;
                }
            }
        }
    }
    m
}

fn mix(mut x: u64) -> u64 {
    // splitmix64 finaliser
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Uniform 0..1 for (seed, dot, stream).
fn rand(seed: u64, dot: usize, stream: u64) -> f64 {
    let h = mix(seed ^ mix(dot as u64 ^ (stream << 40)));
    (h >> 11) as f64 / (1u64 << 53) as f64
}

/// Brightness of noise dot `i` at flicker frame `k` (0 = off).
fn noise(seed: u64, i: usize, k: u64) -> f32 {
    let r = rand(seed, i, 1000 + k);
    if r < 0.42 { 0.45 + r as f32 * 1.3 } else { 0.0 }
}

fn scramble_delay(seed: u64, i: usize) -> f64 {
    let col = i % COLS;
    col as f64 / COLS as f64 * 0.35 + rand(seed, i, 1) * 0.12
}

fn scramble(seed: u64, t: f64, text: &[bool]) -> Vec<f32> {
    let k = (t * FLICKER_HZ) as u64;
    (0..COLS * ROWS)
        .map(|i| {
            if t < scramble_delay(seed, i) {
                text[i] as u8 as f32
            } else {
                noise(seed, i, k)
            }
        })
        .collect()
}

fn life_step(g: &[bool]) -> Vec<bool> {
    let mut out = vec![false; g.len()];
    for r in 0..ROWS {
        for c in 0..COLS {
            let mut n = 0;
            for dr in [ROWS - 1, 0, 1] {
                for dc in [COLS - 1, 0, 1] {
                    if (dr, dc) != (0, 0) && g[((r + dr) % ROWS) * COLS + (c + dc) % COLS] {
                        n += 1;
                    }
                }
            }
            let alive = g[r * COLS + c];
            out[r * COLS + c] = n == 3 || (alive && n == 2);
        }
    }
    out
}

/// The Life grid `steps` generations after the scramble ended.
fn life(seed: u64, steps: usize, text: &[bool]) -> Vec<bool> {
    let mut g: Vec<bool> = scramble(seed, SCRAMBLE_END, text)
        .into_iter()
        .map(|v| v > 0.0)
        .collect();
    for _ in 0..steps {
        g = life_step(&g);
    }
    g
}

fn life_steps(t: f64) -> usize {
    ((t - SCRAMBLE_END).max(0.0) / LIFE_STEP) as usize
}

/// Brightness (0..1) of every dot, `t` seconds into a hover with `seed`.
pub fn hover_frame(seed: u64, t: f64) -> Vec<f32> {
    let text = letters();
    let cycle = (t / CYCLE).floor();
    let seed = seed.wrapping_add(cycle as u64);
    let t = t - cycle * CYCLE;
    if t < SCRAMBLE_END {
        return scramble(seed, t, &text);
    }
    if t < LIFE_END {
        return life(seed, life_steps(t), &text)
            .into_iter()
            .map(|a| a as u8 as f32)
            .collect();
    }
    if t < RESOLVE_END {
        let last = life(seed, life_steps(LIFE_END), &text);
        return (0..COLS * ROWS)
            .map(|i| {
                let at = LIFE_END + rand(seed, i, 2) * (RESOLVE_END - LIFE_END - 0.1);
                (if t < at { last[i] } else { text[i] }) as u8 as f32
            })
            .collect();
    }
    text.into_iter().map(|a| a as u8 as f32).collect()
}

/// After the pointer left at `t_hover`, `t_left` seconds ago: the frame
/// that was showing resolves dot by dot to the letters.
pub fn leave_frame(seed: u64, t_hover: f64, t_left: f64) -> Vec<f32> {
    let from = hover_frame(seed, t_hover);
    let text = letters();
    (0..COLS * ROWS)
        .map(|i| {
            if t_left < rand(seed, i, 3) * LEAVE {
                from[i]
            } else {
                text[i] as u8 as f32
            }
        })
        .collect()
}

/// Whether frames still change (so the shell keeps redrawing).
pub fn animating(t_left: Option<f64>) -> bool {
    t_left.is_none_or(|t| t < LEAVE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn as_text() -> Vec<f32> {
        letters().into_iter().map(|a| a as u8 as f32).collect()
    }

    #[test]
    fn letters_are_the_wordmark() {
        let m = letters();
        assert_eq!(m.len(), COLS * ROWS);
        // V's top-left and top-right dots, the gap column, O's top middle.
        assert!(m[0] && m[4] && !m[5] && m[7]);
        // Last letter E: full top row in columns 48..53.
        assert!((48..53).all(|c| m[c]));
        // V O X E L B A S E
        assert_eq!(
            m.iter().filter(|&&d| d).count(),
            13 + 16 + 13 + 18 + 11 + 20 + 18 + 15 + 18
        );
    }

    #[test]
    fn cycle_starts_and_ends_on_the_letters() {
        assert_eq!(hover_frame(7, 0.0), as_text());
        assert_eq!(hover_frame(7, RESOLVE_END + 0.01), as_text());
        assert_eq!(hover_frame(7, CYCLE - 0.01), as_text());
    }

    #[test]
    fn scramble_moves_left_to_right_then_everything_is_noise() {
        let f = hover_frame(3, 0.15);
        let text = as_text();
        // Early on the right half still shows the letters...
        assert!((0..ROWS).all(|r| (30..COLS).all(|c| f[r * COLS + c] == text[r * COLS + c])));
        // ...while the start of the word is already noise.
        let changed = (0..ROWS * 10)
            .filter(|&i| f[(i / 10) * COLS + i % 10] != text[(i / 10) * COLS + i % 10])
            .count();
        assert!(changed > 5, "{changed}");
        // At the end of the scramble every dot is noise: about 42 % lit.
        let n = hover_frame(3, SCRAMBLE_END - 0.01);
        let lit = n.iter().filter(|&&v| v > 0.0).count() as f64 / n.len() as f64;
        assert!((0.3..0.55).contains(&lit), "{lit}");
    }

    #[test]
    fn frames_are_deterministic_and_seeds_differ() {
        for t in [0.3, 0.9, 1.5] {
            assert_eq!(hover_frame(11, t), hover_frame(11, t));
        }
        assert_ne!(hover_frame(11, 0.9), hover_frame(12, 0.9));
        // Life evolves: consecutive steps differ.
        assert_ne!(hover_frame(11, 0.8), hover_frame(11, 0.8 + LIFE_STEP));
        // The next cycle uses another seed.
        assert_ne!(hover_frame(11, 0.5), hover_frame(11, CYCLE + 0.5));
    }

    #[test]
    fn life_follows_the_rules_on_a_torus() {
        // A blinker across the wrap-around edge oscillates with period 2.
        let mut g = vec![false; COLS * ROWS];
        for c in [COLS - 1, 0, 1] {
            g[3 * COLS + c] = true;
        }
        let g1 = life_step(&g);
        assert!(g1[2 * COLS] && g1[3 * COLS] && g1[4 * COLS]);
        assert_eq!(g1.iter().filter(|&&d| d).count(), 3);
        assert_eq!(life_step(&g1), g);
    }

    #[test]
    fn leaving_resolves_to_the_letters() {
        let seed = 5;
        let t = 1.0;
        assert_eq!(leave_frame(seed, t, 0.0), hover_frame(seed, t));
        assert_eq!(leave_frame(seed, t, LEAVE), as_text());
        assert!(animating(None) && animating(Some(0.1)) && !animating(Some(LEAVE)));
    }
}

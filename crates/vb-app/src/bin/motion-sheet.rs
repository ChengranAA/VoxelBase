//! A film strip of a motion trace (docs/design/motion.md §2.4): for
//! design review, not for judging. Reads `tests/motion/<scene>.trace` (one
//! line per sixteenth of a beat) and writes a PNG: one row per animated
//! value, one column per sixteenth, a dot whose height is the value — and,
//! faint, where the value was a sixteenth before, so jumps stand out.
//!
//! ```sh
//! cargo run -p vb-app --bin motion-sheet -- enter            # → enter.png
//! cargo run -p vb-app --bin motion-sheet -- fold.turn out.png
//! ```

use std::collections::BTreeMap;
use std::process::ExitCode;

use vb_render::Image;

const CELL: u32 = 14;
const ROW: u32 = 40;
const LEFT: u32 = 8;
const INK: [u8; 4] = [4, 4, 4, 255];
const PAPER: [u8; 3] = [0xF4, 0xF4, 0xF4];
const FAINT: [u8; 3] = [0x5A, 0x5A, 0x5A];
const LIVE: [u8; 3] = [0xC8, 0x10, 0x2E];

fn dot(img: &mut Image, cx: i64, cy: i64, r: f64, c: [u8; 3]) {
    for y in (cy - 4)..=(cy + 4) {
        for x in (cx - 4)..=(cx + 4) {
            let d = (((x - cx).pow(2) + (y - cy).pow(2)) as f64).sqrt();
            if d <= r && x >= 0 && y >= 0 && (x as u32) < img.width && (y as u32) < img.height {
                let i = 4 * (y as usize * img.width as usize + x as usize);
                img.rgba[i..i + 3].copy_from_slice(&c);
            }
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(scene) = args.first() else {
        eprintln!("usage: motion-sheet <scene> [out.png]");
        return ExitCode::FAILURE;
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/motion")
        .join(format!("{scene}.trace"));
    let Ok(text) = std::fs::read_to_string(&path) else {
        eprintln!("no trace at {}", path.display());
        return ExitCode::FAILURE;
    };
    // value name → per sixteenth
    let mut rows: BTreeMap<String, Vec<f32>> = BTreeMap::new();
    let lines: Vec<&str> = text.lines().collect();
    for (k, line) in lines.iter().enumerate() {
        for kv in line.split_whitespace().skip(1) {
            if let Some((name, v)) = kv.split_once('=') {
                let r = rows
                    .entry(name.to_string())
                    .or_insert_with(|| vec![f32::NAN; lines.len()]);
                r[k] = v.parse().unwrap_or(f32::NAN);
            }
        }
    }
    // Only what moves.
    rows.retain(|_, v| {
        let f: Vec<f32> = v.iter().copied().filter(|x| x.is_finite()).collect();
        f.windows(2).any(|w| (w[0] - w[1]).abs() > 1e-3)
    });
    let n = lines.len() as u32;
    let width = LEFT * 2 + n * CELL;
    let height = (rows.len() as u32).max(1) * ROW + 8;
    let mut img = Image {
        width,
        height,
        rgba: INK.repeat((width * height) as usize),
    };
    for (r, (name, values)) in rows.iter().enumerate() {
        let (lo, hi) = values
            .iter()
            .filter(|v| v.is_finite())
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), &v| {
                (a.min(v), b.max(v))
            });
        let span = (hi - lo).max(1e-6);
        let top = 4 + r as u32 * ROW;
        let y_of = |v: f32| (top + ROW - 8) as i64 - (((v - lo) / span) * (ROW - 14) as f32) as i64;
        // Baseline dots.
        for k in 0..n {
            dot(
                &mut img,
                (LEFT + k * CELL + CELL / 2) as i64,
                (top + ROW - 4) as i64,
                1.0,
                FAINT,
            );
        }
        for (k, &v) in values.iter().enumerate() {
            if !v.is_finite() {
                continue;
            }
            let x = (LEFT + k as u32 * CELL + CELL / 2) as i64;
            if k > 0 && values[k - 1].is_finite() {
                dot(&mut img, x, y_of(values[k - 1]), 2.0, FAINT);
            }
            let jump = k > 0 && (v - values[k - 1]).abs() > 0.6 * span;
            dot(&mut img, x, y_of(v), 3.0, if jump { LIVE } else { PAPER });
        }
        eprintln!("row {r}: {name} ({lo:.2} … {hi:.2})");
    }
    let out = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| format!("{scene}.png"));
    match img.save_png(&out) {
        Ok(()) => {
            println!("{out}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

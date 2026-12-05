//! One way in for every 3D frame (board GPU3D): the same input goes to the
//! graphics card when there is one ([`crate::gpu`]) and to the CPU renderer
//! ([`crate::render`]) when there is not. The CPU renderer stays the
//! reference: the two agree to a couple of grey levels.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::Chunk;
use crate::render::{Camera, Frame, Look};

/// What a cut through the 3D view takes away.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cutaway {
    /// The octant beyond `at` on the side `away` (±1 per axis).
    Corner { at: [f64; 3], away: [f64; 3] },
    /// The half beyond `at` along `axis`, on the side `away[axis]`.
    Half {
        at: [f64; 3],
        away: [f64; 3],
        axis: usize,
    },
    /// The half where `(p − at)·normal > 0`.
    Plane { at: [f64; 3], normal: [f64; 3] },
    /// A ball about `at`: its inside taken away, or (`keep_inside`) all
    /// but its inside.
    Sphere {
        at: [f64; 3],
        radius: f64,
        keep_inside: bool,
    },
}

impl Cutaway {
    #[inline]
    pub fn removed(&self, p: [f64; 3]) -> bool {
        let side = |at: &[f64; 3], away: &[f64; 3], a: usize| (p[a] - at[a]) * away[a] > 0.0;
        match self {
            Cutaway::Corner { at, away } => {
                side(at, away, 0) && side(at, away, 1) && side(at, away, 2)
            }
            Cutaway::Half { at, away, axis } => side(at, away, (*axis).min(2)),
            Cutaway::Plane { at, normal } => {
                (0..3).map(|a| (p[a] - at[a]) * normal[a]).sum::<f64>() > 0.0
            }
            Cutaway::Sphere { at, radius, keep_inside } => {
                let d2: f64 = (0..3).map(|a| (p[a] - at[a]).powi(2)).sum();
                (d2 < radius * radius) != *keep_inside
            }
        }
    }
}

static GPU_WANTED: AtomicBool = AtomicBool::new(false);

/// Let frames go to the graphics card (the app turns this on; tests and
/// tools keep the CPU unless they ask). `VOXELBASE_3D=cpu` keeps the CPU
/// whatever this says.
pub fn use_gpu(on: bool) {
    GPU_WANTED.store(on, Ordering::Relaxed);
}

/// Whether frames go to the graphics card now.
pub fn on_gpu() -> bool {
    #[cfg(feature = "gpu")]
    {
        GPU_WANTED.load(Ordering::Relaxed)
            && std::env::var("VOXELBASE_3D").map_or(true, |v| v != "cpu")
            && crate::gpu::shared()
                .is_some_and(|g| !g.lock().unwrap_or_else(|e| e.into_inner()).broken())
    }
    #[cfg(not(feature = "gpu"))]
    {
        false
    }
}

/// Render `chunks` as [`crate::render_with`] does, cut by `cut`, on the
/// graphics card when there is one.
#[allow(clippy::too_many_arguments)]
pub fn draw<'a>(
    chunks: impl IntoIterator<Item = &'a Chunk>,
    camera: &Camera,
    width: u32,
    height: u32,
    background: [u8; 3],
    color: impl Fn(usize, &Chunk, usize) -> [u8; 3] + Sync,
    cut: Option<&Cutaway>,
    look: Look<'_>,
) -> Frame {
    let chunks: Vec<&Chunk> = chunks.into_iter().collect();
    #[cfg(feature = "gpu")]
    if on_gpu()
        && let Some(g) = crate::gpu::shared()
    {
        let r = g.lock().unwrap_or_else(|e| e.into_inner()).render(
            &chunks, camera, width, height, background, &color, cut, look,
        );
        match r {
            Ok(f) => return f,
            Err(e) => {
                eprintln!("voxelbase: 3D on the graphics card failed, drawing on the CPU: {e}")
            }
        }
    }
    // The ribbon on the CPU: per vertex, where it shows.
    let ribbon: Vec<Option<crate::ribbon::VertexColours>> = match look.ribbon {
        Some(r) => (0..chunks.len()).map(|k| r.vertex_colours(k)).collect(),
        None => Vec::new(),
    };
    let color = move |k: usize, ch: &Chunk, i: usize| {
        ribbon
            .get(k)
            .and_then(|c| c.as_ref())
            .and_then(|c| c.get(i).copied().flatten())
            .unwrap_or_else(|| color(k, ch, i))
    };
    let removed = cut.map(|c| move |p: [f32; 3]| c.removed(p.map(f64::from)));
    let clip = removed
        .as_ref()
        .map(|f| f as &(dyn Fn([f32; 3]) -> bool + Sync));
    crate::render_with(chunks, camera, width, height, background, color, clip, look)
}

//! Orthographic z-buffer rendering of surface chunks on the CPU.
//!
//! Besides colour, each pixel keeps its depth and the world position of the
//! surface seen there, so a click can be mapped back to a point in the
//! volume ([`Frame::pick`]).

use rayon::prelude::*;

use crate::Chunk;

/// Looks at `target` from direction (`yaw`, `pitch`) — radians, z is up —
/// showing a disc of `radius` mm in the shorter pane dimension.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub target: [f64; 3],
    pub yaw: f64,
    pub pitch: f64,
    pub radius: f64,
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: [f64; 3]) -> [f64; 3] {
    let l = dot(a, a).sqrt().max(1e-12);
    a.map(|x| x / l)
}

impl Camera {
    /// (right, up, forward): forward points into the screen.
    pub fn basis(&self) -> ([f64; 3], [f64; 3], [f64; 3]) {
        let (cp, sp) = (self.pitch.cos(), self.pitch.sin());
        let eye_dir = [cp * self.yaw.cos(), cp * self.yaw.sin(), sp];
        let forward = eye_dir.map(|x| -x);
        // Right depends on yaw only: horizontal, continuous at every pitch
        // (deriving it from a world-up vector that switches near the poles
        // flipped the view by tens of degrees for a few pixels of drag).
        let right = [-self.yaw.sin(), self.yaw.cos(), 0.0];
        let up = unit(cross(right, forward));
        (right, up, forward)
    }

    pub(crate) fn scale(&self, w: u32, h: u32) -> f64 {
        w.min(h) as f64 / (2.0 * self.radius.max(1e-6))
    }

    /// Pixel (and depth) of world point `p` in a `w`×`h` frame.
    pub fn project(&self, p: [f64; 3], w: u32, h: u32) -> (f64, f64, f64) {
        let (r, u, f) = self.basis();
        let d = sub(p, self.target);
        let s = self.scale(w, h);
        (
            w as f64 / 2.0 + dot(d, r) * s,
            h as f64 / 2.0 - dot(d, u) * s,
            dot(d, f),
        )
    }

    /// Scale the view by `factor` (< 1 zooms in) keeping the point under
    /// pixel (`x`, `y`) of a `w`×`h` frame where it is.
    pub fn zoom_at(&mut self, x: f64, y: f64, w: u32, h: u32, factor: f64) {
        let (r, u, _) = self.basis();
        let s = self.scale(w, h);
        let (dx, dy) = ((x - w as f64 / 2.0) / s, (h as f64 / 2.0 - y) / s);
        let k = 1.0 - factor;
        for i in 0..3 {
            self.target[i] += (r[i] * dx + u[i] * dy) * k;
        }
        self.radius *= factor;
    }

    /// Rotate by a pointer drag of (`dx`, `dy`) pixels. The turn goes on
    /// over the top of the head (pitch wraps round, the view comes back
    /// upside down); a sideways drag always turns the surface the way the
    /// hand goes.
    pub fn orbit(&mut self, dx: f64, dy: f64) {
        let upright = self.pitch.cos() >= 0.0;
        self.yaw -= if upright { dx } else { -dx } * 0.01;
        self.pitch = wrap(self.pitch + dy * 0.01);
    }

    /// [`orbit`](Self::orbit) about `pivot`, which stays where it is on
    /// screen (the 3D view turns about the crosshair).
    pub fn orbit_about(&mut self, pivot: [f64; 3], dx: f64, dy: f64) {
        let (r, u, f) = self.basis();
        let d = sub(self.target, pivot);
        let (a, b, c) = (dot(d, r), dot(d, u), dot(d, f));
        self.orbit(dx, dy);
        let (r, u, f) = self.basis();
        for k in 0..3 {
            self.target[k] = pivot[k] + a * r[k] + b * u[k] + c * f[k];
        }
    }

    /// Move the view by a pointer drag of (`dx`, `dy`) pixels in a
    /// `w`×`h` frame: what is under the pointer follows it.
    pub fn pan(&mut self, dx: f64, dy: f64, w: u32, h: u32) {
        let (r, u, _) = self.basis();
        let s = self.scale(w, h);
        for k in 0..3 {
            self.target[k] += (-r[k] * dx + u[k] * dy) / s;
        }
    }

    /// The view direction toward the eye (unit, world).
    pub fn eye(&self) -> [f64; 3] {
        let (_, _, f) = self.basis();
        f.map(|x| -x)
    }

    /// Between `self` (t = 0) and `to` (t = 1): the target and the size in
    /// a straight line, the turn the short way round.
    pub fn lerp(&self, to: &Camera, t: f64) -> Camera {
        let ang = |a: f64, b: f64| a + wrap(b - a) * t;
        Camera {
            target: [0, 1, 2].map(|k| self.target[k] + (to.target[k] - self.target[k]) * t),
            yaw: ang(self.yaw, to.yaw),
            pitch: wrap(ang(self.pitch, to.pitch)),
            radius: self.radius * (to.radius / self.radius.max(1e-12)).powf(t),
        }
    }
}

/// An angle in (−π, π].
fn wrap(a: f64) -> f64 {
    use std::f64::consts::{PI, TAU};
    let a = a.rem_euclid(TAU);
    if a > PI { a - TAU } else { a }
}

/// How surfaces are lit and how see-through they are.
#[derive(Clone, Copy)]
pub struct Look<'a> {
    /// Toward the light (unit, world); None: a headlight, both sides lit
    /// alike (the plain look).
    pub light: Option<[f64; 3]>,
    /// Opacity of a surface by its chunk's index and its label (0 =
    /// gone, 1 = solid); None: all solid.
    pub opacity: Option<&'a (dyn Fn(usize, u16) -> f32 + Sync)>,
    /// How far the light wraps round (0 hard: a dark shadow side and a
    /// sharp edge between; 1 soft).
    pub soft: f32,
    /// How bright and small the highlight is (0 matte).
    pub gloss: f32,
    /// The colours' version: the same as the last frame's, with the same
    /// chunks, and the card keeps the colours it has without asking for
    /// them again (only the camera moved). None: ask every frame.
    pub colours: Option<u64>,
    /// Only the picture and its depth are wanted (the camera turning):
    /// the card leaves labels and world positions out of the frame. The
    /// CPU draws them anyway.
    pub picture_only: bool,
    /// A volume read across the ribbon of some chunks (board SurfStats
    /// 03 A): on the card per pixel, on the CPU per vertex; where it shows
    /// it takes the place of the chunk's own colour.
    pub ribbon: Option<&'a crate::ribbon::Ribbon>,
}

/// The default softness and gloss.
pub const SOFT: f32 = 0.35;
pub const GLOSS: f32 = 0.3;

impl Look<'_> {
    pub const PLAIN: Look<'static> = Look {
        light: None,
        opacity: None,
        soft: SOFT,
        gloss: GLOSS,
        colours: None,
        picture_only: false,
        ribbon: None,
    };
}

/// Fragments kept per pixel when surfaces are see-through.
const LAYERS: usize = 4;

/// A rendered view.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Along the view direction; `f32::INFINITY` where nothing was drawn.
    pub depth: Vec<f32>,
    /// World position of the surface under each pixel; empty in a
    /// picture-only frame (`Look::picture_only`).
    pub world: Vec<[f32; 3]>,
    /// Label of the surface under each pixel (0 where nothing is drawn);
    /// empty in a picture-only frame.
    pub label: Vec<u16>,
}

impl Frame {
    /// World point of the surface at pixel (`x`, `y`), if any.
    pub fn pick(&self, x: u32, y: u32) -> Option<[f64; 3]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = (y * self.width + x) as usize;
        (self.depth[i].is_finite() && i < self.world.len()).then(|| self.world[i].map(|v| v as f64))
    }

    /// Only the picture and its depth: no labels or world positions.
    pub fn picture_only(&self) -> bool {
        self.label.is_empty() || self.world.is_empty()
    }

    /// Label of the surface at pixel (`x`, `y`), if any.
    pub fn label_at(&self, x: u32, y: u32) -> Option<u16> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = (y * self.width + x) as usize;
        (self.depth[i].is_finite() && i < self.label.len()).then(|| self.label[i])
    }

    /// Number of pixels showing the surface.
    pub fn covered(&self) -> usize {
        self.depth.iter().filter(|d| d.is_finite()).count()
    }
}

struct Projected {
    xy: Vec<[f32; 2]>,
    z: Vec<f32>,
    rgb: Vec<[f32; 3]>,
}

/// Render `chunks` with flat-ish Lambert shading (headlight). Back faces
/// are skipped (surfaces are closed).
/// `color(k, chunk, i)` is the RGB of vertex `i` of `chunk`, the `k`-th of
/// `chunks` (e.g. from its
/// label, curvature or a thickness lookup); colours are interpolated
/// across triangles.
pub fn render<'a>(
    chunks: impl IntoIterator<Item = &'a Chunk>,
    camera: &Camera,
    width: u32,
    height: u32,
    background: [u8; 3],
    color: impl Fn(usize, &Chunk, usize) -> [u8; 3] + Sync,
) -> Frame {
    render_clipped(chunks, camera, width, height, background, color, None)
}

/// A world point the renderer leaves out (a cut through the view).
pub type ClipFn<'c> = &'c (dyn Fn([f32; 3]) -> bool + Sync);

/// [`render`], leaving out the surface wherever `clip` says so (the 3D
/// view cut open along the crosshair).
pub fn render_clipped<'a>(
    chunks: impl IntoIterator<Item = &'a Chunk>,
    camera: &Camera,
    width: u32,
    height: u32,
    background: [u8; 3],
    color: impl Fn(usize, &Chunk, usize) -> [u8; 3] + Sync,
    clip: Option<ClipFn<'_>>,
) -> Frame {
    render_with(
        chunks,
        camera,
        width,
        height,
        background,
        color,
        clip,
        Look::PLAIN,
    )
}

/// [`render_clipped`] lit and see-through as `look` says. See-through
/// surfaces keep the nearest few layers of each pixel and blend them
/// front to back; the pixel's depth, position and label are those of the
/// first layer that is at least half solid.
#[allow(clippy::too_many_arguments)]
pub fn render_with<'a>(
    chunks: impl IntoIterator<Item = &'a Chunk>,
    camera: &Camera,
    width: u32,
    height: u32,
    background: [u8; 3],
    color: impl Fn(usize, &Chunk, usize) -> [u8; 3] + Sync,
    clip: Option<ClipFn<'_>>,
    look: Look<'_>,
) -> Frame {
    let chunks: Vec<&Chunk> = chunks.into_iter().collect();
    let (right, up, forward) = camera.basis();
    let s = camera.scale(width, height);
    let (cx, cy) = (width as f64 / 2.0, height as f64 / 2.0);
    let projected: Vec<Projected> = chunks
        .par_iter()
        .enumerate()
        .map(|(k, ch)| {
            let mut xy = Vec::with_capacity(ch.positions.len());
            let mut z = Vec::with_capacity(ch.positions.len());
            for p in &ch.positions {
                let d = sub(p.map(|v| v as f64), camera.target);
                xy.push([
                    (cx + dot(d, right) * s) as f32,
                    (cy - dot(d, up) * s) as f32,
                ]);
                z.push(dot(d, forward) as f32);
            }
            let rgb = (0..ch.positions.len())
                .map(|i| color(k, ch, i).map(f32::from))
                .collect();
            Projected { xy, z, rgb }
        })
        .collect();
    let eye = forward.map(|v| -v as f32);
    let light = look.light.map(|l| l.map(|v| v as f32));
    // Half-way between the light and the eye (Blinn highlight).
    let half = light.map(|l| {
        let hv = [l[0] + eye[0], l[1] + eye[1], l[2] + eye[2]];
        let n = (hv[0] * hv[0] + hv[1] * hv[1] + hv[2] * hv[2]).sqrt().max(1e-6);
        hv.map(|v| v / n)
    });
    let opacity = look.opacity;
    let (soft, gloss) = (look.soft.clamp(0.0, 1.0), look.gloss.clamp(0.0, 1.0));
    let layers = if opacity.is_some() { LAYERS } else { 1 };
    let (w, h) = (width as usize, height as usize);
    let mut rgba = vec![0u8; 4 * w * h];
    let mut depth = vec![f32::INFINITY; w * h];
    let mut world = vec![[0f32; 3]; w * h];
    let mut label = vec![0u16; w * h];
    // Back faces: surfaces are closed with outward normals, so a triangle
    // facing away is always hidden. Which screen winding means "facing us"
    // depends on the image affine's handedness; a vote of clearly facing
    // triangles (by their normals) settles it for this frame.
    let fwd = forward.map(|v| v as f32);
    let (mut agree, mut disagree) = (0usize, 0usize);
    for (ch, pr) in chunks.iter().zip(&projected) {
        for t in ch.indices.as_chunks::<3>().0.iter().step_by(7) {
            let [a, b, c] = t.map(|i| i as usize);
            let (pa, pb, pc) = (pr.xy[a], pr.xy[b], pr.xy[c]);
            let area = (pb[0] - pa[0]) * (pc[1] - pa[1]) - (pb[1] - pa[1]) * (pc[0] - pa[0]);
            let n = [0, 1, 2].map(|k| ch.normals[a][k] + ch.normals[b][k] + ch.normals[c][k]);
            let toward = -(n[0] * fwd[0] + n[1] * fwd[1] + n[2] * fwd[2]);
            if toward.abs() < 1.5 || area == 0.0 {
                continue;
            }
            if (area > 0.0) == (toward > 0.0) {
                agree += 1;
            } else {
                disagree += 1;
            }
        }
    }
    // Sign of the area of a triangle that faces the camera.
    let front = if agree >= disagree { 1.0f32 } else { -1.0 };
    // Horizontal bands in parallel. Triangles are first binned to the bands
    // they overlap (off-screen ones dropped), so each is rasterised once.
    let band = h.div_ceil(rayon::current_num_threads().max(1) * 4).max(1);
    let nbands = h.div_ceil(band);
    let bins: Vec<Vec<Vec<u32>>> = chunks
        .par_iter()
        .zip(&projected)
        .map(|(ch, pr)| {
            let mut bins = vec![Vec::new(); nbands];
            for (ti, t) in ch.indices.as_chunks::<3>().0.iter().enumerate() {
                let p = [
                    pr.xy[t[0] as usize],
                    pr.xy[t[1] as usize],
                    pr.xy[t[2] as usize],
                ];
                let (ymin, ymax) = (
                    p[0][1].min(p[1][1]).min(p[2][1]),
                    p[0][1].max(p[1][1]).max(p[2][1]),
                );
                let (xmin, xmax) = (
                    p[0][0].min(p[1][0]).min(p[2][0]),
                    p[0][0].max(p[1][0]).max(p[2][0]),
                );
                if ymax < 0.0 || xmax < 0.0 || ymin >= h as f32 || xmin >= w as f32 {
                    continue;
                }
                let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1])
                    - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0]);
                if area * front <= 0.0 {
                    continue;
                }
                let b0 = ymin.max(0.0) as usize / band;
                let b1 = (ymax.min(h as f32 - 1.0) as usize / band).min(nbands - 1);
                for b in &mut bins[b0..=b1] {
                    b.push(ti as u32);
                }
            }
            bins
        })
        .collect();
    rgba.par_chunks_mut(4 * w * band)
        .zip(depth.par_chunks_mut(w * band))
        .zip(world.par_chunks_mut(w * band))
        .zip(label.par_chunks_mut(w * band))
        .enumerate()
        .for_each(|(bi, (((rgba, depth), world), label))| {
            let y0 = bi * band;
            let y1 = (y0 + band).min(h);
            // Depth pass: only the nearest triangle and where in it; its
            // normal, colour and position are worked out once per pixel
            // afterwards (hidden layers cost no shading).
            let n = w * (y1 - y0);
            // Per pixel, the nearest `layers` fragments, nearest first:
            // (depth, chunk, triangle, barycentrics).
            let mut frags = vec![(f32::INFINITY, u32::MAX, 0u32, [0f32; 2]); n * layers];
            for (k, ((ch, pr), bins)) in chunks.iter().zip(&projected).zip(&bins).enumerate() {
                for &ti in &bins[bi] {
                    let t = &ch.indices[3 * ti as usize..3 * ti as usize + 3];
                    let [a, b, c] = [t[0] as usize, t[1] as usize, t[2] as usize];
                    let (pa, pb, pc) = (pr.xy[a], pr.xy[b], pr.xy[c]);
                    let ymin = pa[1].min(pb[1]).min(pc[1]).floor().max(y0 as f32) as i64;
                    let ymax = pa[1].max(pb[1]).max(pc[1]).ceil().min(y1 as f32 - 1.0) as i64;
                    if ymin > ymax {
                        continue;
                    }
                    let xmin = pa[0].min(pb[0]).min(pc[0]).floor().max(0.0) as i64;
                    let xmax = pa[0].max(pb[0]).max(pc[0]).ceil().min(w as f32 - 1.0) as i64;
                    if xmin > xmax {
                        continue;
                    }
                    let area =
                        (pb[0] - pa[0]) * (pc[1] - pa[1]) - (pb[1] - pa[1]) * (pc[0] - pa[0]);
                    if area.abs() < 1e-12 {
                        continue;
                    }
                    let inv = 1.0 / area;
                    // Barycentrics are linear in x: step them along a row.
                    let (dw0, dw1) = ((pb[1] - pc[1]) * inv, (pc[1] - pa[1]) * inv);
                    let (za, zb, zc) = (pr.z[a], pr.z[b], pr.z[c]);
                    for y in ymin..=ymax {
                        let py = y as f32 + 0.5;
                        let px = xmin as f32 + 0.5;
                        let mut w0 =
                            ((pb[0] - px) * (pc[1] - py) - (pb[1] - py) * (pc[0] - px)) * inv;
                        let mut w1 =
                            ((pc[0] - px) * (pa[1] - py) - (pc[1] - py) * (pa[0] - px)) * inv;
                        let row = (y as usize - y0) * w;
                        for x in xmin..=xmax {
                            let w2 = 1.0 - w0 - w1;
                            if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                                let z = w0 * za + w1 * zb + w2 * zc;
                                let i = row + x as usize;
                                let kept = || {
                                    clip.is_none_or(|cut| {
                                        let (pa, pb, pc) =
                                            (ch.positions[a], ch.positions[b], ch.positions[c]);
                                        !cut([0, 1, 2].map(|j| w0 * pa[j] + w1 * pb[j] + w2 * pc[j]))
                                    })
                                };
                                let slot = &mut frags[i * layers..(i + 1) * layers];
                                if z < slot[layers - 1].0 && kept() {
                                    // Insert in depth order, dropping the farthest.
                                    let mut j = layers - 1;
                                    while j > 0 && slot[j - 1].0 > z {
                                        slot[j] = slot[j - 1];
                                        j -= 1;
                                    }
                                    slot[j] = (z, k as u32, ti, [w0, w1]);
                                }
                            }
                            w0 += dw0;
                            w1 += dw1;
                        }
                    }
                }
            }
            for i in 0..n {
                let px = &mut rgba[4 * i..4 * i + 4];
                let slot = &frags[i * layers..(i + 1) * layers];
                // Front to back: colour so far, how much light still
                // comes through.
                let mut acc = [0f32; 3];
                let mut through = 1.0f32;
                let mut chosen = false;
                for (fi, &(z, k, ti, [w0, w1])) in slot.iter().enumerate() {
                    if k == u32::MAX {
                        break;
                    }
                    let (ch, pr) = (chunks[k as usize], &projected[k as usize]);
                    let t = &ch.indices[3 * ti as usize..3 * ti as usize + 3];
                    let [a, b, c] = [t[0] as usize, t[1] as usize, t[2] as usize];
                    let w2 = 1.0 - w0 - w1;
                    let mix = |p: [f32; 3], q: [f32; 3], r: [f32; 3]| {
                        [0, 1, 2].map(|j| w0 * p[j] + w1 * q[j] + w2 * r[j])
                    };
                    // The label of the nearest corner.
                    let near = if w0 >= w1 && w0 >= w2 {
                        a
                    } else if w1 >= w2 {
                        b
                    } else {
                        c
                    };
                    let lab = ch.labels.get(near).copied().unwrap_or(0);
                    let alpha = opacity.map_or(1.0, |o| o(k as usize, lab).clamp(0.0, 1.0));
                    if alpha <= 0.0 {
                        continue;
                    }
                    let last = fi + 1 == layers || slot[fi + 1].1 == u32::MAX;
                    if !chosen && (alpha >= 0.5 || last) {
                        chosen = true;
                        depth[i] = z;
                        world[i] = mix(ch.positions[a], ch.positions[b], ch.positions[c]);
                        label[i] = lab;
                    }
                    let nv = mix(ch.normals[a], ch.normals[b], ch.normals[c]);
                    let len = (nv[0] * nv[0] + nv[1] * nv[1] + nv[2] * nv[2]).sqrt().max(1e-6);
                    let mut nn = nv.map(|v| v / len);
                    let col = mix(pr.rgb[a], pr.rgb[b], pr.rgb[c]);
                    let lit = match (light, half) {
                        (Some(l), Some(hv)) => {
                            // Turned toward the eye: the side we see.
                            if nn[0] * eye[0] + nn[1] * eye[1] + nn[2] * eye[2] < 0.0 {
                                nn = nn.map(|v| -v);
                            }
                            // Soft light wraps round past the edge.
                            let wrap = soft * 1.1;
                            let d = ((nn[0] * l[0] + nn[1] * l[1] + nn[2] * l[2] + wrap)
                                / (1.0 + wrap))
                                .max(0.0);
                            // A weak fill from the eye keeps the shadowed
                            // half readable.
                            let fill = (nn[0] * eye[0] + nn[1] * eye[1] + nn[2] * eye[2]).max(0.0);
                            let shade = 0.10 + 0.25 * soft + 0.70 * d + 0.10 * fill;
                            let sp = (nn[0] * hv[0] + nn[1] * hv[1] + nn[2] * hv[2])
                                .max(0.0)
                                .powf(6.0 + 50.0 * gloss)
                                * 0.6
                                * gloss
                                * 255.0;
                            col.map(|v| v * shade + sp)
                        }
                        _ => {
                            let lambert = (nn[0] * eye[0] + nn[1] * eye[1] + nn[2] * eye[2]).abs();
                            col.map(|v| v * (0.22 + 0.78 * lambert))
                        }
                    };
                    for j in 0..3 {
                        acc[j] += through * alpha * lit[j];
                    }
                    through *= 1.0 - alpha;
                    if through < 0.02 {
                        break;
                    }
                }
                if !chosen && slot[0].1 == u32::MAX {
                    px.copy_from_slice(&[background[0], background[1], background[2], 255]);
                    continue;
                }
                for j in 0..3 {
                    px[j] = (acc[j] + through * background[j] as f32)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                }
                px[3] = 255;
            }
        });
    Frame {
        width,
        height,
        rgba,
        depth,
        world,
        label,
    }
}

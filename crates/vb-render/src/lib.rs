//! Offline (headless) rendering of slice views.
//!
//! * [`SliceRenderer`]: wgpu compute renderer, no window needed
//! * [`render_cpu`]: bit-for-bit reference of the same shading, used as a
//!   test oracle and as a fallback where no GPU is available
//! * [`composite`]: statistical overlays (threshold, sign, colour map)
//!   blended over a rendered slice
//! * [`Image`]: RGBA8 + PNG IO + tolerant diff for visual regression
//!
//! The GPUI app will display these images; keeping the renderer UI-free is
//! what makes visual regression testing possible in CI.

mod colormap;
mod gpu;
mod image;
mod overlay;
mod palette;
mod shade;
mod streamer;
mod view;

pub use colormap::{
    CustomMap, Family, MAX_STOPS, OverlayMap, Paint, Stops, custom as custom_maps, parse_stops,
    resample as resample_stops, set_custom as set_custom_maps,
};
pub use gpu::{DEFAULT_POOL_BYTES, GpuContext, GpuError, Residency, SliceRenderer};
pub use image::{Diff, Image, ImageError};
pub use overlay::{
    Cut, Edge, Overlay, OverlayStyle, Sampling, Sign, composite, supra_color,
};
pub use palette::{PALETTE_SIZE, Palette};
pub use shade::MAX_LEVELS;
pub use view::{Colormap, Plane, View};

/// Built-in display colour of a label (the default palette), as 8-bit RGB.
pub fn label_rgb(l: u16) -> [u8; 3] {
    if l >= vb_core::SEQUENTIAL_LABEL_BASE {
        return shade::sequential_label_color(l as u32, 10.0)
            .map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8);
    }
    Palette::default_ref().get(l).0
}

use std::collections::HashMap;
use std::sync::Arc;

use vb_core::{BrickCoord, BrickSource, IntensitySource, LabelSource, level_dims};

/// CPU reference renderer with the built-in label colours.
pub fn render_cpu(
    volume: &dyn IntensitySource,
    labels: Option<&dyn LabelSource>,
    view: &View,
) -> Image {
    render_cpu_palette(volume, labels, view, Palette::default_ref())
}

/// CPU reference renderer. Same math as the GPU shader.
pub fn render_cpu_palette(
    volume: &dyn IntensitySource,
    labels: Option<&dyn LabelSource>,
    view: &View,
    palette: &Palette,
) -> Image {
    if let Some(l) = labels {
        assert_eq!(l.dims(), volume.dims(), "labels must share the image grid");
    }
    let p = shade::Params::new(view, volume.dims().0, &volume.affine(), labels.is_some());
    let mut px = Vec::with_capacity((view.width * view.height) as usize);
    for y in 0..view.height {
        for x in 0..view.width {
            px.push(shade::shade(
                &p,
                x,
                y,
                |_, v| volume.value(v),
                |v| labels.map_or(0, |l| l.label(v) as u32),
                palette.entries(),
            ));
        }
    }
    Image::from_packed(view.width, view.height, &px)
}

/// CPU reference for one pyramid level: what the GPU renderer draws when
/// `level` is fully resident.
pub fn render_cpu_level(
    source: &dyn BrickSource,
    level: u32,
    labels: Option<&dyn LabelSource>,
    view: &View,
) -> Image {
    let base = source.base_dims();
    let dims: Vec<_> = (0..source.level_count())
        .map(|l| level_dims(base, l))
        .collect();
    let p = shade::Params::new(view, base.0, &source.base_affine(), labels.is_some())
        .with_levels(&dims, level);
    let level = p.level[0];
    let cache: std::cell::RefCell<HashMap<BrickCoord, Arc<[f32]>>> = Default::default();
    let sample = |c: [f32; 3], v0: [u32; 3]| {
        let q = p.level_voxel(c, v0, level);
        let b = BrickCoord::of(q);
        let mut cache = cache.borrow_mut();
        let brick = cache.entry(b).or_insert_with(|| source.brick(level, b));
        brick[BrickCoord::local_index(q)]
    };
    let mut px = Vec::with_capacity((view.width * view.height) as usize);
    for y in 0..view.height {
        for x in 0..view.width {
            px.push(shade::shade(
                &p,
                x,
                y,
                sample,
                |v| labels.map_or(0, |l| l.label(v) as u32),
                Palette::default_ref().entries(),
            ));
        }
    }
    Image::from_packed(view.width, view.height, &px)
}

/// [`render_cpu_palette`] without labels for an overview (a mini map): each
/// pixel samples the pyramid level whose voxels are about its size
/// ([`IntensitySource::level_value`]), so a whole slice of a very large
/// image reads a few coarse bricks, not every full-resolution one.
pub fn render_cpu_overview(volume: &dyn IntensitySource, view: &View, palette: &Palette) -> Image {
    let base = volume.dims();
    let levels = volume.levels().clamp(1, shade::MAX_LEVELS as u32);
    let voxel = volume.spacing().into_iter().fold(f64::INFINITY, f64::min);
    let ratio = view.mm_per_pixel / voxel;
    let want = if ratio < 2.0 || view.colormap == Colormap::Rgb {
        0
    } else {
        ratio.log2().floor() as u32
    };
    let dims: Vec<_> = (0..levels).map(|l| level_dims(base, l)).collect();
    let p = shade::Params::new(view, base.0, &volume.affine(), false).with_levels(&dims, want);
    let level = p.level[0];
    let mut px = vec![0u32; (view.width * view.height) as usize];
    {
        use rayon::prelude::*;
        px.par_chunks_mut(view.width.max(1) as usize)
            .enumerate()
            .for_each(|(y, row)| {
                // Neighbouring pixels share bricks: keep the last one.
                let last: std::cell::RefCell<Option<(BrickCoord, Arc<[f32]>)>> = Default::default();
                let sample = |c: [f32; 3], v0: [u32; 3]| {
                    let q = p.level_voxel(c, v0, level);
                    let b = BrickCoord::of(q);
                    let mut last = last.borrow_mut();
                    if last.as_ref().is_none_or(|(k, _)| *k != b) {
                        match volume.level_brick(level, b) {
                            Some(brick) => *last = Some((b, brick)),
                            None => return volume.level_value(level, q),
                        }
                    }
                    last.as_ref().unwrap().1[BrickCoord::local_index(q)]
                };
                for (x, out) in row.iter_mut().enumerate() {
                    *out = shade::shade(&p, x as u32, y as u32, sample, |_| 0, palette.entries());
                }
            });
    }
    Image::from_packed(view.width, view.height, &px)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vb_core::{Affine, Dims, Volume};

    #[test]
    fn axial_view_samples_expected_voxels() {
        // 4x4x1 ramp, 1mm voxels, view centred on the volume at 1 mm/pixel.
        let mut v = Volume::filled(Dims([4, 4, 1]), Affine::IDENTITY, 0f32);
        for j in 0..4 {
            for i in 0..4 {
                v.set([i, j, 0], (i + 4 * j) as f32);
            }
        }
        let mut view = View::orthogonal(Plane::Axial, [1.5, 1.5, 0.0], 1.0, 4, 4);
        view.window = (0.0, 15.0);
        let img = render_cpu(&v, None, &view);
        // Screen-down is -y, so the top row shows j = 3.
        assert_eq!(img.pixel(0, 0)[0], (12.0f32 / 15.0 * 255.0 + 0.5) as u8);
        assert_eq!(img.pixel(3, 3)[0], (3.0f32 / 15.0 * 255.0 + 0.5) as u8);
    }

    #[test]
    fn crosshair_and_labels() {
        let v = Volume::filled(Dims([8, 8, 8]), Affine::IDENTITY, 0f32);
        let mut l = Volume::filled(Dims([8, 8, 8]), Affine::IDENTITY, 0u16);
        l.set([0, 7, 4], 3);
        let mut view = View::orthogonal(Plane::Axial, [3.5, 3.5, 4.0], 1.0, 8, 8);
        view.label_opacity = 1.0;
        view.crosshair = Some([5.2, 3.5, 4.0]);
        let img = render_cpu(&v, Some(&l as &dyn LabelSource), &view);
        assert_eq!(&img.pixel(0, 0)[..3], &[57, 192, 138]); // GM #39C08A
        assert_eq!(img.pixel(5, 4)[0], 170); // lit intersection
        assert_eq!(img.pixel(5, 0)[0], 0); // gap in the vertical arm
        assert_eq!(img.pixel(1, 1), [0, 0, 0, 255]);
    }

    #[test]
    fn png_roundtrip() {
        let img = Image::from_packed(2, 1, &[0xff0000ff, 0xff00ff00]);
        let p = std::env::temp_dir().join(format!("vb-render-{}.png", std::process::id()));
        img.save_png(&p).unwrap();
        assert_eq!(Image::load_png(&p).unwrap(), img);
    }
}

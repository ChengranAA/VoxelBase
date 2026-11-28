//! Offline (headless) rendering of slice views.
//!
//! * [`SliceRenderer`]: wgpu compute renderer, no window needed
//! * [`render_cpu`]: bit-for-bit reference of the same shading, used as a
//!   test oracle and as a fallback where no GPU is available
//! * [`Image`]: RGBA8 + PNG IO + tolerant diff for visual regression
//!
//! The GPUI app will display these images; keeping the renderer UI-free is
//! what makes visual regression testing possible in CI.

mod gpu;
mod image;
mod shade;
mod view;

pub use gpu::{GpuContext, GpuError, SliceRenderer};
pub use image::{Diff, Image, ImageError};
pub use view::{Colormap, Plane, View};

use vb_core::{IntensitySource, LabelSource};

/// CPU reference renderer. Same math as the GPU shader.
pub fn render_cpu(
    volume: &dyn IntensitySource,
    labels: Option<&dyn LabelSource>,
    view: &View,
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
                |v| volume.value(v),
                |v| labels.map_or(0, |l| l.label(v) as u32),
            ));
        }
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
        assert_eq!(&img.pixel(0, 0)[..3], &[77, 230, 102]); // GM green
        assert_eq!(img.pixel(5, 0)[0], 179); // crosshair column over black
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

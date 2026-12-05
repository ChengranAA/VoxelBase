//! RGBA8 images, PNG IO and tolerant comparison for visual regression.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum ImageError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("png decode: {0}")]
    Decode(#[from] png::DecodingError),
    #[error("png encode: {0}")]
    Encode(#[from] png::EncodingError),
    #[error("unsupported png layout {0:?}/{1:?}")]
    Layout(png::ColorType, png::BitDepth),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Row-major RGBA8.
    pub rgba: Vec<u8>,
}

/// Result of comparing two images.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Diff {
    /// Largest per-channel difference.
    pub max_delta: u8,
    /// Pixels where any channel differs by more than the tolerance.
    pub bad_pixels: usize,
    pub total_pixels: usize,
}

impl Diff {
    pub fn bad_fraction(&self) -> f64 {
        self.bad_pixels as f64 / self.total_pixels.max(1) as f64
    }
}

impl Image {
    pub fn from_packed(width: u32, height: u32, px: &[u32]) -> Self {
        Self {
            width,
            height,
            rgba: if cfg!(target_endian = "little") {
                bytemuck::cast_slice(px).to_vec() // one copy, not byte by byte
            } else {
                px.iter().flat_map(|p| p.to_le_bytes()).collect()
            },
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = 4 * (y * self.width + x) as usize;
        self.rgba[i..i + 4].try_into().unwrap()
    }

    pub fn save_png(&self, path: impl AsRef<Path>) -> Result<(), ImageError> {
        if let Some(dir) = path.as_ref().parent() {
            std::fs::create_dir_all(dir)?;
        }
        let w = BufWriter::new(File::create(path)?);
        let mut enc = png::Encoder::new(w, self.width, self.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&self.rgba)?;
        Ok(())
    }

    pub fn load_png(path: impl AsRef<Path>) -> Result<Self, ImageError> {
        let dec = png::Decoder::new(std::io::BufReader::new(File::open(path)?));
        let mut reader = dec.read_info()?;
        let mut buf = vec![0; reader.output_buffer_size().unwrap_or(0)];
        let info = reader.next_frame(&mut buf)?;
        if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
            return Err(ImageError::Layout(info.color_type, info.bit_depth));
        }
        buf.truncate(info.buffer_size());
        Ok(Self {
            width: info.width,
            height: info.height,
            rgba: buf,
        })
    }

    /// Compare against `other` (same size), counting pixels off by more than `tol`.
    pub fn diff(&self, other: &Image, tol: u8) -> Diff {
        assert_eq!(
            (self.width, self.height),
            (other.width, other.height),
            "image size mismatch"
        );
        let mut d = Diff {
            max_delta: 0,
            bad_pixels: 0,
            total_pixels: (self.width * self.height) as usize,
        };
        let (a, _) = self.rgba.as_chunks::<4>();
        let (b, _) = other.rgba.as_chunks::<4>();
        for (a, b) in a.iter().zip(b) {
            let m = (0..4).map(|i| a[i].abs_diff(b[i])).max().unwrap();
            d.max_delta = d.max_delta.max(m);
            if m > tol {
                d.bad_pixels += 1;
            }
        }
        d
    }

    /// Visualise differences: bad pixels magenta over a dimmed copy of `self`.
    pub fn diff_image(&self, other: &Image, tol: u8) -> Image {
        let mut out = self.clone();
        let (pixels, _) = out.rgba.as_chunks_mut::<4>();
        let (other, _) = other.rgba.as_chunks::<4>();
        for (o, b) in pixels.iter_mut().zip(other) {
            let bad = (0..4).any(|i| o[i].abs_diff(b[i]) > tol);
            if bad {
                o.copy_from_slice(&[255, 0, 255, 255]);
            } else {
                for c in &mut o[..3] {
                    *c /= 3;
                }
            }
        }
        out
    }
}

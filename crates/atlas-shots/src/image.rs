//! RGB images, PNG files and the difference measure.

use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::Path;

/// An 8-bit RGB image, rows top first, tightly packed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl Image {
    /// From the renderer's RGBA8 read-back; alpha is dropped (the map is
    /// opaque).
    #[must_use]
    pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Image {
        assert_eq!(rgba.len(), width as usize * height as usize * 4);
        let rgb = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        Image { width, height, rgb }
    }

    /// One colour everywhere.
    #[must_use]
    pub fn filled(width: u32, height: u32, colour: [u8; 3]) -> Image {
        Image {
            width,
            height,
            rgb: colour.repeat(width as usize * height as usize),
        }
    }

    #[must_use]
    pub fn pixels(&self) -> usize {
        self.width as usize * self.height as usize
    }

    #[must_use]
    pub fn at(&self, x: u32, y: u32) -> [u8; 3] {
        let i = (y as usize * self.width as usize + x as usize) * 3;
        [self.rgb[i], self.rgb[i + 1], self.rgb[i + 2]]
    }

    pub fn set(&mut self, x: u32, y: u32, c: [u8; 3]) {
        let i = (y as usize * self.width as usize + x as usize) * 3;
        self.rgb[i..i + 3].copy_from_slice(&c);
    }

    /// Writes an RGB PNG, compressed hard: references are committed.
    ///
    /// # Errors
    /// If the file cannot be created or written.
    pub fn write_png(&self, path: &Path) -> Result<(), String> {
        let file = File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut encoder = png::Encoder::new(BufWriter::new(file), self.width, self.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        writer
            .write_image_data(&self.rgb)
            .and_then(|()| writer.finish())
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Reads an 8-bit RGB or RGBA PNG (alpha dropped).
    ///
    /// # Errors
    /// If the file is missing, does not decode, or has another format.
    pub fn read_png(path: &Path) -> Result<Image, String> {
        let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut reader = png::Decoder::new(BufReader::new(file))
            .read_info()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let size = reader
            .output_buffer_size()
            .ok_or_else(|| format!("{}: image too large", path.display()))?;
        let mut buf = vec![0; size];
        let info = reader
            .next_frame(&mut buf)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        buf.truncate(info.buffer_size());
        if info.bit_depth != png::BitDepth::Eight {
            return Err(format!(
                "{}: bit depth {:?}, want 8",
                path.display(),
                info.bit_depth
            ));
        }
        match info.color_type {
            png::ColorType::Rgb => Ok(Image {
                width: info.width,
                height: info.height,
                rgb: buf,
            }),
            png::ColorType::Rgba => Ok(Image::from_rgba(info.width, info.height, &buf)),
            other => Err(format!("{}: colour type {other:?}", path.display())),
        }
    }
}

/// When two images count as the same.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tolerance {
    /// A pixel differs when some channel differs by more than this.
    pub pixel_threshold: u8,
    /// The image differs when more than this share of its pixels differ.
    pub max_share: f64,
}

/// How far an image is from its reference.
#[derive(Clone, Debug, PartialEq)]
pub struct Difference {
    /// Pixels where some channel differs by more than the threshold.
    pub differing: usize,
    pub pixels: usize,
    /// Largest difference in any channel of any pixel, 0 to 255.
    pub max_delta: u8,
    /// Pixels that differ at all, whatever the threshold.
    pub any: usize,
}

impl Difference {
    /// Share of pixels over the threshold, 0 to 1.
    #[must_use]
    pub fn share(&self) -> f64 {
        if self.pixels == 0 {
            0.0
        } else {
            self.differing as f64 / self.pixels as f64
        }
    }

    #[must_use]
    pub fn within(&self, tol: Tolerance) -> bool {
        self.share() <= tol.max_share
    }
}

/// Measures `actual` against `expected`, pixel by pixel. `None` when the
/// sizes differ.
#[must_use]
pub fn difference(actual: &Image, expected: &Image, pixel_threshold: u8) -> Option<Difference> {
    if (actual.width, actual.height) != (expected.width, expected.height) {
        return None;
    }
    let mut d = Difference {
        differing: 0,
        pixels: actual.pixels(),
        max_delta: 0,
        any: 0,
    };
    for (a, e) in actual
        .rgb
        .as_chunks::<3>()
        .0
        .iter()
        .zip(expected.rgb.as_chunks::<3>().0.iter())
    {
        let delta = (0..3).map(|i| a[i].abs_diff(e[i])).max().unwrap_or(0);
        d.max_delta = d.max_delta.max(delta);
        d.any += usize::from(delta > 0);
        d.differing += usize::from(delta > pixel_threshold);
    }
    Some(d)
}

/// A picture of where the images differ: the reference dimmed to a quarter,
/// pixels over the threshold in magenta, those that differ by less in
/// yellow.
#[must_use]
pub fn difference_image(actual: &Image, expected: &Image, pixel_threshold: u8) -> Option<Image> {
    if (actual.width, actual.height) != (expected.width, expected.height) {
        return None;
    }
    let rgb = actual
        .rgb
        .as_chunks::<3>()
        .0
        .iter()
        .zip(expected.rgb.as_chunks::<3>().0.iter())
        .flat_map(|(a, e)| {
            let delta = (0..3).map(|i| a[i].abs_diff(e[i])).max().unwrap_or(0);
            if delta > pixel_threshold {
                [255, 0, 255]
            } else if delta > 0 {
                [255, 220, 0]
            } else {
                [e[0] / 4, e[1] / 4, e[2] / 4]
            }
        })
        .collect();
    Some(Image {
        width: actual.width,
        height: actual.height,
        rgb,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOL: Tolerance = Tolerance {
        pixel_threshold: 8,
        max_share: 0.0,
    };

    #[test]
    fn identical_images_do_not_differ() {
        let a = Image::filled(16, 9, [10, 20, 30]);
        let d = difference(&a, &a.clone(), TOL.pixel_threshold).unwrap();
        assert_eq!((d.differing, d.any, d.max_delta, d.pixels), (0, 0, 0, 144));
        assert!(d.within(TOL));
    }

    #[test]
    fn one_pixel_off_counts_once_and_only_over_the_threshold() {
        let a = Image::filled(16, 9, [10, 20, 30]);
        let mut b = a.clone();
        b.set(3, 4, [10, 20, 30 + TOL.pixel_threshold]);
        let d = difference(&b, &a, TOL.pixel_threshold).unwrap();
        assert_eq!((d.differing, d.any), (0, 1), "at the threshold");
        assert_eq!(d.max_delta, TOL.pixel_threshold);

        b.set(3, 4, [10, 20, 31 + TOL.pixel_threshold]);
        let d = difference(&b, &a, TOL.pixel_threshold).unwrap();
        assert_eq!((d.differing, d.any), (1, 1));
        assert!((d.share() - 1.0 / 144.0).abs() < 1e-12);
        assert!(!d.within(TOL));
        assert!(d.within(Tolerance {
            max_share: 1.0 / 144.0,
            ..TOL
        }));

        let img = difference_image(&b, &a, TOL.pixel_threshold).unwrap();
        assert_eq!(img.at(3, 4), [255, 0, 255]);
        assert_eq!(img.at(0, 0), [2, 5, 7]);
    }

    #[test]
    fn fully_different_images_differ_everywhere() {
        let a = Image::filled(16, 9, [0, 0, 0]);
        let b = Image::filled(16, 9, [255, 255, 255]);
        let d = difference(&a, &b, TOL.pixel_threshold).unwrap();
        assert_eq!((d.differing, d.any, d.max_delta), (144, 144, 255));
        assert!((d.share() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn different_sizes_are_not_compared() {
        let a = Image::filled(16, 9, [0, 0, 0]);
        let b = Image::filled(9, 16, [0, 0, 0]);
        assert_eq!(difference(&a, &b, 0), None);
        assert_eq!(difference_image(&a, &b, 0), None);
    }

    #[test]
    fn png_round_trips() {
        let dir = std::env::temp_dir().join(format!("atlas-shots-png-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut a = Image::filled(5, 3, [1, 2, 3]);
        a.set(4, 2, [250, 0, 7]);
        let path = dir.join("a.png");
        a.write_png(&path).unwrap();
        assert_eq!(Image::read_png(&path).unwrap(), a);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

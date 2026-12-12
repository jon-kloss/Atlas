//! The floor table on the GPU (#107): the scene's floor strip words
//! (`atlas_scene::floors`, #99) in an `R32Uint` texture the building
//! fragment shader reads with `textureLoad` (`texelFetch` on WebGL2, which
//! has no storage buffers).
//!
//! Word `i` sits at texel (`i % 2048`, `i / 2048`). The texture is
//! [`TABLE_WIDTH`] wide and as many rows high as the words need, grown by
//! reallocating and copying the old rows over. Its largest height is the
//! adapter's `max_texture_dimension_2d`: 2048 rows (4,194,304 words) on
//! WebGL2, 8192 rows (16,777,216 words, the whole strip address space) with
//! wgpu's default limits.

use super::log_error;

/// Texels per row: one word each. WebGL2 guarantees 2048.
pub const TABLE_WIDTH: u32 = 2048;

/// One `write_texture` call: `rows` rows of `width` words from texel
/// (`x`, `y`), taken from the written words at `start`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) start: usize,
    pub(super) x: u32,
    pub(super) y: u32,
    pub(super) width: u32,
    pub(super) rows: u32,
}

/// The writes that put `len` words at word `offset`: a partial first row,
/// the whole rows in one block, a partial last row.
pub(super) fn spans(offset: u32, len: usize) -> Vec<Span> {
    let mut out = Vec::new();
    let mut at = u64::from(offset);
    let end = at + len as u64;
    let w = u64::from(TABLE_WIDTH);
    while at < end {
        let x = at % w;
        let y = (at / w) as u32;
        let start = (at - u64::from(offset)) as usize;
        if x == 0 && end - at >= w {
            let rows = (end - at) / w;
            out.push(Span {
                start,
                x: 0,
                y,
                width: TABLE_WIDTH,
                rows: rows as u32,
            });
            at += rows * w;
        } else {
            let width = (w - x).min(end - at);
            out.push(Span {
                start,
                x: x as u32,
                y,
                width: width as u32,
                rows: 1,
            });
            at += width;
        }
    }
    out
}

/// Rows the table needs to hold `words` words.
pub(super) fn rows_for(words: u64) -> u32 {
    words.div_ceil(u64::from(TABLE_WIDTH)).max(1) as u32
}

/// Rows to allocate when `needed` are required and `current` exist: at
/// least double, so a table growing word by word reallocates rarely, and
/// never more than `max`. `None` when `needed` is over `max`.
pub(super) fn grown_rows(current: u32, needed: u32, max: u32) -> Option<u32> {
    if needed > max {
        return None;
    }
    Some(needed.max(current.saturating_mul(2)).min(max))
}

/// The table texture and the view the scene's bind group holds.
pub(super) struct FloorTexture {
    texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
    rows: u32,
}

impl FloorTexture {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        Self::with_rows(device, 1)
    }

    fn with_rows(device: &wgpu::Device, rows: u32) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("floor table"),
            size: wgpu::Extent3d {
                width: TABLE_WIDTH,
                height: rows,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            // WebGL2 binds by the texture's own dimension: a plain 2D one.
            texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2),
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            texture,
            view,
            rows,
        }
    }

    pub(super) fn rows(&self) -> u32 {
        self.rows
    }

    /// Writes `words` at word `offset`, growing the texture first when they
    /// reach past it. Returns true when the texture was replaced (the bind
    /// group holding its view must be rebuilt). Words past what the adapter
    /// can hold are dropped with a logged error.
    pub(super) fn write(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        max_rows: u32,
        offset: u32,
        words: &[u32],
    ) -> bool {
        if words.is_empty() {
            return false;
        }
        let capacity = u64::from(max_rows) * u64::from(TABLE_WIDTH);
        let end = u64::from(offset) + words.len() as u64;
        let words = if end > capacity {
            log_error(&format!(
                "floor table: words up to {end} do not fit the adapter's {capacity}; the rest are dropped"
            ));
            let keep = capacity.saturating_sub(u64::from(offset)) as usize;
            &words[..keep.min(words.len())]
        } else {
            words
        };
        if words.is_empty() {
            return false;
        }
        let needed = rows_for(u64::from(offset) + words.len() as u64);
        let mut replaced = false;
        if needed > self.rows
            && let Some(rows) = grown_rows(self.rows, needed, max_rows)
        {
            self.grow(device, queue, rows);
            replaced = true;
        }
        for s in spans(offset, words.len()) {
            let n = (s.width * s.rows) as usize;
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: s.x,
                        y: s.y,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&words[s.start..s.start + n]),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(s.width * 4),
                    rows_per_image: Some(s.rows),
                },
                wgpu::Extent3d {
                    width: s.width,
                    height: s.rows,
                    depth_or_array_layers: 1,
                },
            );
        }
        replaced
    }

    /// Replaces the texture by one of `rows` rows holding the old rows.
    fn grow(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, rows: u32) {
        let new = Self::with_rows(device, rows);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("floor table grow"),
        });
        encoder.copy_texture_to_texture(
            self.texture.as_image_copy(),
            new.texture.as_image_copy(),
            wgpu::Extent3d {
                width: TABLE_WIDTH,
                height: self.rows,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        *self = new;
    }

    /// Reads every word back (tests). Blocks until the GPU is done.
    pub(super) fn read(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Result<Vec<u32>, String> {
        let row = TABLE_WIDTH * 4; // a multiple of 256
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("floor table read-back"),
            size: u64::from(row) * u64::from(self.rows),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("floor table read-back"),
        });
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(self.rows),
                },
            },
            wgpu::Extent3d {
                width: TABLE_WIDTH,
                height: self.rows,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        rx.recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let words = {
            let mapped = buffer.get_mapped_range(..).map_err(|e| e.to_string())?;
            bytemuck::cast_slice::<u8, u32>(&mapped).to_vec()
        };
        buffer.unmap();
        Ok(words)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn covered(offset: u32, len: usize) -> Vec<u64> {
        let mut out = Vec::new();
        for s in spans(offset, len) {
            for r in 0..s.rows {
                for x in 0..s.width {
                    out.push(u64::from(s.y + r) * u64::from(TABLE_WIDTH) + u64::from(s.x + x));
                }
            }
        }
        out
    }

    #[test]
    fn spans_cover_exactly_the_words_in_order() {
        for (offset, len) in [
            (0u32, 0usize),
            (1, 1),
            (5, 2043),
            (5, 2044),
            (2047, 2),
            (0, 2048),
            (0, 2049),
            (100, 3 * 2048 + 7),
            (2048 * 5, 2048 * 2),
        ] {
            let want: Vec<u64> = (u64::from(offset)..u64::from(offset) + len as u64).collect();
            assert_eq!(covered(offset, len), want, "offset {offset} len {len}");
            // Each span's words start where the previous ended.
            let mut next = 0;
            for s in spans(offset, len) {
                assert_eq!(s.start, next);
                next += (s.width * s.rows) as usize;
            }
        }
    }

    #[test]
    fn spans_use_at_most_three_writes() {
        let s = spans(10, 5 * 2048);
        assert_eq!(s.len(), 3);
        assert_eq!((s[0].x, s[0].width, s[0].rows), (10, 2038, 1));
        assert_eq!((s[1].x, s[1].y, s[1].rows), (0, 1, 4));
        assert_eq!((s[2].y, s[2].width), (5, 10));
    }

    #[test]
    fn rows_and_growth() {
        assert_eq!(rows_for(0), 1);
        assert_eq!(rows_for(2048), 1);
        assert_eq!(rows_for(2049), 2);
        assert_eq!(rows_for(16_777_216), 8192);
        assert_eq!(grown_rows(1, 2, 8192), Some(2));
        assert_eq!(grown_rows(4, 5, 8192), Some(8));
        assert_eq!(grown_rows(4, 100, 8192), Some(100));
        assert_eq!(grown_rows(5000, 5001, 8192), Some(8192));
        assert_eq!(grown_rows(2048, 2049, 2048), None);
    }
}

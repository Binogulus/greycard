use super::*;

/// The color pick's sample sizes: the side of the square it takes
/// the mean over, in the picture's own pixels, since the viewport's
/// develop is full size: at fit on a 6000 pixel frame, 41 is about 7
/// screen pixels and 5 under one. The first is the droppers' own 5x5.
pub const SAMPLE_SIZES: [i32; 4] = [5, 11, 21, 41];

/// `size` if it is one of [`SAMPLE_SIZES`], else the first.
pub fn sample_size(size: i32) -> i32 {
    if SAMPLE_SIZES.contains(&size) {
        size
    } else {
        SAMPLE_SIZES[0]
    }
}

/// The reach each way of a square of `size` pixels a side, as
/// [`Renderer::sample`] takes it.
pub fn sample_reach(size: i32) -> u32 {
    (sample_size(size) as u32 - 1) / 2
}

/// The texture pixel holding pixel `(x, y)` of a source of `size`
/// that the texture stands `lag` quarter turns clockwise behind: the
/// shader's `texel_at` for whole pixels, which is `develop::orient`'s
/// own map for Rotate90, Rotate180 and Rotate270. What the droppers
/// read the texture at while a turn's develop is on its way.
pub fn texel_of((x, y): (i64, i64), size: (u32, u32), lag: u8) -> (i64, i64) {
    let (w, h) = (i64::from(size.0), i64::from(size.1));
    match lag % 4 {
        1 => (y, w - 1 - x),
        2 => (w - 1 - x, h - 1 - y),
        3 => (h - 1 - y, x),
        _ => (x, y),
    }
}

impl Renderer {
    pub fn has_image(&self) -> bool {
        self.source.is_some()
    }

    /// The developed picture's mean over the square of `reach` pixels
    /// each way about (`x`, `y`), in the working space at the white
    /// it was developed at, read back from the GPU; `None` with no
    /// picture, or the point off it. The point and the reach are in
    /// the picture's own pixels; a picture that went up reduced is
    /// read at the texel they land in, the reach reduced with it.
    pub fn sample(&self, x: i64, y: i64, reach: u32) -> Result<Option<[f32; 3]>> {
        let Some(source) = &self.source else {
            return Ok(None);
        };
        let (fw, fh) = (i64::from(self.full.0), i64::from(self.full.1));
        if x < 0 || y < 0 || x >= fw || y >= fh {
            return Ok(None);
        }
        let (w, h) = (source.width() as i64, source.height() as i64);
        // A reduced texture's texel i holds pixels [k i, k i + k), as
        // the shader reads it (`to_texture`).
        let k = i64::from(self.factor_of(source, self.full));
        let (x, y, reach) = (x / k, y / k, (reach as i64 + k / 2) / k);
        let (x0, y0) = ((x - reach).max(0), (y - reach).max(0));
        let (x1, y1) = ((x + reach + 1).min(w), (y + reach + 1).min(h));
        let (cw, ch) = ((x1 - x0) as u32, (y1 - y0) as u32);
        let row = (cw * 8).div_ceil(256) * 256;
        let buffer = self.device.create_buffer(&gpu::BufferDescriptor {
            label: Some("sample"),
            size: (row * ch) as u64,
            usage: gpu::BufferUsages::COPY_DST | gpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&gpu::CommandEncoderDescriptor {
                label: Some("sample"),
            });
        encoder.copy_texture_to_buffer(
            gpu::TexelCopyTextureInfo {
                texture: source,
                mip_level: 0,
                origin: gpu::Origin3d {
                    x: x0 as u32,
                    y: y0 as u32,
                    z: 0,
                },
                aspect: gpu::TextureAspect::All,
            },
            gpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: gpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(ch),
                },
            },
            gpu::Extent3d {
                width: cw,
                height: ch,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));
        let slice = buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(gpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        crate::lost::poll(&self.device, gpu::PollType::wait_indefinitely())
            .map_err(anyhow::Error::msg)
            .context("waiting for the sample")?;
        rx.recv()
            .context("map callback")?
            .context("mapping the sample buffer")?;
        let data = slice
            .get_mapped_range()
            .context("reading the sample buffer")?;
        let mut sum = [0.0f32; 3];
        for r in 0..ch as usize {
            let line = &data[r * row as usize..][..(cw * 8) as usize];
            for px in bytemuck::cast_slice::<u8, half::f16>(line)
                .as_chunks::<4>()
                .0
            {
                for k in 0..3 {
                    sum[k] += px[k].to_f32();
                }
            }
        }
        drop(data);
        buffer.unmap();
        let n = (cw * ch) as f32;
        Ok(Some(sum.map(|v| v / n)))
    }

    /// The developed picture on a grid about `across` pixels wide, a
    /// pixel at each point of it (not a mean), in the working space
    /// at the white it was developed at, as [`Self::sample`] reads
    /// it: the whole frame, small, for the auto white balance, row
    /// after row, and how many points a row has. Only the rows on the
    /// grid come back from the GPU. `None` with no picture.
    pub fn sample_grid(&self, across: u32) -> Result<Option<(Vec<[f32; 3]>, usize)>> {
        let Some(source) = &self.source else {
            return Ok(None);
        };
        let (w, h) = (source.width(), source.height());
        let step = (w / across.max(1)).max(1);
        let rows: Vec<u32> = (step / 2..h).step_by(step as usize).collect();
        // A picture no taller than half the step has no row on the
        // grid: its middle row stands in, so the buffer is never of
        // zero size (wgpu rejects one) and the auto white balance
        // still has its samples.
        let rows = if rows.is_empty() { vec![h / 2] } else { rows };
        let row = (w * 8).div_ceil(256) * 256;
        let buffer = self.device.create_buffer(&gpu::BufferDescriptor {
            label: Some("sample grid"),
            size: u64::from(row) * rows.len() as u64,
            usage: gpu::BufferUsages::COPY_DST | gpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&gpu::CommandEncoderDescriptor {
                label: Some("sample grid"),
            });
        for (i, &y) in rows.iter().enumerate() {
            encoder.copy_texture_to_buffer(
                gpu::TexelCopyTextureInfo {
                    texture: source,
                    mip_level: 0,
                    origin: gpu::Origin3d { x: 0, y, z: 0 },
                    aspect: gpu::TextureAspect::All,
                },
                gpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: gpu::TexelCopyBufferLayout {
                        offset: u64::from(row) * i as u64,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(1),
                    },
                },
                gpu::Extent3d {
                    width: w,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
        }
        self.queue.submit(Some(encoder.finish()));
        let slice = buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(gpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        crate::lost::poll(&self.device, gpu::PollType::wait_indefinitely())
            .map_err(anyhow::Error::msg)
            .context("waiting for the sample grid")?;
        rx.recv()
            .context("map callback")?
            .context("mapping the sample grid")?;
        let data = slice
            .get_mapped_range()
            .context("reading the sample grid")?;
        let mut out = Vec::with_capacity(rows.len() * (w / step) as usize);
        for i in 0..rows.len() {
            let line = &data[i * row as usize..][..(w * 8) as usize];
            let texels = bytemuck::cast_slice::<u8, half::f16>(line)
                .as_chunks::<4>()
                .0;
            out.extend(
                texels
                    .iter()
                    .skip((step / 2) as usize)
                    .step_by(step as usize)
                    .map(|px| [px[0].to_f32(), px[1].to_f32(), px[2].to_f32()]),
            );
        }
        drop(data);
        buffer.unmap();
        let width = (step / 2..w).step_by(step as usize).count();
        Ok(Some((out, width)))
    }
}

#[cfg(test)]
mod tests {
    use super::texel_of;

    /// A pixel of the turned source is read from the texture where
    /// `orient` took it from, for each quarter.
    #[test]
    fn a_texel_of_the_turned_source_is_where_orient_took_it_from() {
        use greycard_core::develop::orient;
        use greycard_core::image::WorkingImage;
        use greycard_core::raw::Orientation;
        let (w, h) = (5usize, 3usize);
        let image = WorkingImage {
            width: w,
            height: h,
            data: (0..w * h * 3).map(|v| v as f32).collect(),
        };
        for (lag, o) in [
            (0u8, Orientation::Normal),
            (1, Orientation::Rotate90),
            (2, Orientation::Rotate180),
            (3, Orientation::Rotate270),
        ] {
            let turned = orient(image.clone(), o);
            let size = (turned.width as u32, turned.height as u32);
            for y in 0..turned.height {
                for x in 0..turned.width {
                    let (tx, ty) = texel_of((x as i64, y as i64), size, lag);
                    assert_eq!(
                        turned.pixel(x, y),
                        image.pixel(tx as usize, ty as usize),
                        "{lag} quarters at {x},{y}"
                    );
                }
            }
        }
    }
}

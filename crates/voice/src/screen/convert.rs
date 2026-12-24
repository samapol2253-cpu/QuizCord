// Adapted from Serein (https://github.com/ViceVerse-cz/Serein) at commit a0e72cc,
// file `crates/discord-voice/src/screen/convert.rs`.
// Copyright (c) 2026 Serein contributors. Licensed under MIT OR Apache-2.0; RustCord's
// modifications are under the same terms. See crates/voice/NOTICE.md.
//
// RustCord changes: a direct path for unscaled sources (the common "share at native
// resolution" case: no bilinear taps, same output), and up to 8 bands instead of 4.
//! One-pass letterboxed BGRA scaling and BT.601 limited-range 4:2:0 conversion.
//!
//! Screen sources rarely match the stream preset (a 1440p monitor streamed at 1080p), so
//! scaling, color conversion and chroma packing happen together in integer arithmetic,
//! split into row bands across a few threads, and written straight into the encoder's
//! input buffer. Coefficients match openh264's converter, so both encoders look the same.
use super::{RawFrame, validate_frame};

/// Destination chroma layout after the full-size luma plane.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chroma {
    /// NV12: one interleaved UV plane (Media Foundation input).
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Interleaved,
    /// I420: separate U then V planes (openh264 input).
    Planar,
}

/// Bilinear source tap: byte offsets of the two neighbours and the 8-bit blend weight.
#[derive(Clone, Copy)]
struct Tap {
    near: usize,
    far: usize,
    weight: u32,
}

/// Destination axis mapping into a source axis, with letterbox bounds.
struct Axis {
    taps: Vec<Tap>,
    start: usize,
    end: usize,
}

impl Axis {
    fn new(source: usize, scaled: usize, destination: usize, step: usize) -> Self {
        let start = (destination - scaled) / 2;
        let taps = (0..scaled)
            .map(|index| {
                let position = ((index as f64 + 0.5) * source as f64 / scaled as f64 - 0.5)
                    .clamp(0.0, (source - 1) as f64);
                let near = position as usize;
                Tap {
                    near: near * step,
                    far: (near + 1).min(source - 1) * step,
                    weight: ((position - near as f64) * 256.0) as u32,
                }
            })
            .collect();
        Self {
            taps,
            start,
            end: start + scaled,
        }
    }

    fn tap(&self, index: usize) -> Option<Tap> {
        (self.start..self.end)
            .contains(&index)
            .then(|| self.taps[index - self.start])
    }
}

/// Fit `frame` into `width`x`height` 4:2:0 `output` (exactly `width * height * 3 / 2` bytes).
pub(crate) fn bgra_to_yuv420(
    frame: &RawFrame,
    width: usize,
    height: usize,
    chroma: Chroma,
    output: &mut [u8],
) -> Result<(), &'static str> {
    validate_frame(frame)?;
    if width == 0
        || height == 0
        || !width.is_multiple_of(2)
        || !height.is_multiple_of(2)
        || output.len() != width * height * 3 / 2
    {
        return Err("Invalid screen encoder picture size");
    }
    let (source_width, source_height) = (frame.width as usize, frame.height as usize);
    let scale = (width as f64 / source_width as f64).min(height as f64 / source_height as f64);
    let scaled_width = ((source_width as f64 * scale).round() as usize).clamp(1, width);
    let scaled_height = ((source_height as f64 * scale).round() as usize).clamp(1, height);
    // Same size: every tap lands exactly on a source pixel, so skip the interpolation.
    let identity = (source_width, source_height) == (width, height);
    let (columns, rows) = if identity {
        (Axis::empty(), Axis::empty())
    } else {
        (
            Axis::new(source_width, scaled_width, width, 4),
            Axis::new(source_height, scaled_height, height, frame.stride),
        )
    };

    let (mut luma, chroma_planes) = output.split_at_mut(width * height);
    // The bands run on the threads that turn received video into pictures
    // (`video_rgba::pool`), not on threads started for each frame: Go Live
    // converts up to 60 frames a second, and starting and ending 7 threads a
    // frame (420 a second) costs time and can leave memory behind in each
    // DLL's thread hooks (#276).
    let pool = crate::video_rgba::pool();
    let bands = pool
        .map_or(1, |pool| pool.current_num_threads())
        .min(height / 64)
        .max(1);
    // Even row counts keep every chroma row inside one band.
    let band_rows = height.div_ceil(bands).next_multiple_of(2);
    let (mut u, mut v): (&mut [u8], &mut [u8]) = match chroma {
        Chroma::Interleaved => (chroma_planes, &mut []),
        Chroma::Planar => chroma_planes.split_at_mut(width * height / 4),
    };
    let mut jobs = Vec::with_capacity(bands);
    let mut first = 0;
    while first < height {
        let count = band_rows.min(height - first);
        let (band_luma, rest) = luma.split_at_mut(count * width);
        luma = rest;
        let chroma_bytes = count / 2 * width / 2;
        let band_chroma = match chroma {
            Chroma::Interleaved => {
                let (band, rest) = std::mem::take(&mut u).split_at_mut(chroma_bytes * 2);
                u = rest;
                Out::Interleaved(band)
            }
            Chroma::Planar => {
                let (band_u, rest_u) = std::mem::take(&mut u).split_at_mut(chroma_bytes);
                let (band_v, rest_v) = std::mem::take(&mut v).split_at_mut(chroma_bytes);
                (u, v) = (rest_u, rest_v);
                Out::Planar(band_u, band_v)
            }
        };
        jobs.push(Band {
            source: &frame.data,
            stride: frame.stride,
            identity,
            columns: &columns,
            rows: &rows,
            width,
            first,
            luma: band_luma,
            chroma: band_chroma,
        });
        first += count;
    }
    match pool {
        Some(pool) if jobs.len() > 1 => pool.in_place_scope(|scope| {
            // The last band on this thread, the others on the pool's.
            let last = jobs.pop();
            for job in jobs {
                scope.spawn(move |_| job.run());
            }
            if let Some(job) = last {
                job.run();
            }
        }),
        _ => jobs.into_iter().for_each(Band::run),
    }
    Ok(())
}

enum Out<'a> {
    Interleaved(&'a mut [u8]),
    Planar(&'a mut [u8], &'a mut [u8]),
}

struct Band<'a> {
    source: &'a [u8],
    stride: usize,
    /// Source and destination sizes match: read pixels directly.
    identity: bool,
    columns: &'a Axis,
    rows: &'a Axis,
    width: usize,
    first: usize,
    luma: &'a mut [u8],
    chroma: Out<'a>,
}

impl Axis {
    fn empty() -> Self {
        Self {
            taps: Vec::new(),
            start: 0,
            end: 0,
        }
    }
}

impl Band<'_> {
    fn run(mut self) {
        if self.identity {
            self.run_identity();
            return;
        }
        let width = self.width;
        let mut top = vec![[0u32; 3]; width];
        let mut bottom = vec![[0u32; 3]; width];
        for pair in 0..self.luma.len() / width / 2 {
            let row = self.first + pair * 2;
            self.sample(row, &mut top);
            self.sample(row + 1, &mut bottom);
            let offset = pair * 2 * width;
            for (x, rgb) in top.iter().enumerate() {
                self.luma[offset + x] = luma(*rgb);
            }
            for (x, rgb) in bottom.iter().enumerate() {
                self.luma[offset + width + x] = luma(*rgb);
            }
            let chroma_row = pair * width / 2;
            for x in 0..width / 2 {
                let mut sum = [0u32; 3];
                for rgb in [top[2 * x], top[2 * x + 1], bottom[2 * x], bottom[2 * x + 1]] {
                    for (total, channel) in sum.iter_mut().zip(rgb) {
                        *total += channel;
                    }
                }
                let (u, v) = chroma(sum.map(|total| (total + 2) / 4));
                match &mut self.chroma {
                    Out::Interleaved(uv) => {
                        uv[2 * (chroma_row + x)] = u;
                        uv[2 * (chroma_row + x) + 1] = v;
                    }
                    Out::Planar(plane_u, plane_v) => {
                        plane_u[chroma_row + x] = u;
                        plane_v[chroma_row + x] = v;
                    }
                }
            }
        }
    }

    /// The unscaled path: luma per pixel and chroma per 2x2 block, straight from BGRA.
    /// Produces exactly what the interpolating path does at 1:1 (all weights zero).
    fn run_identity(mut self) {
        let width = self.width;
        for pair in 0..self.luma.len() / width / 2 {
            let row = self.first + pair * 2;
            let top = &self.source[row * self.stride..][..width * 4];
            let bottom = &self.source[(row + 1) * self.stride..][..width * 4];
            let offset = pair * 2 * width;
            let (luma_top, luma_bottom) =
                self.luma[offset..offset + 2 * width].split_at_mut(width);
            for (out, line) in [(luma_top, top), (luma_bottom, bottom)] {
                for (value, pixel) in out.iter_mut().zip(line.as_chunks::<4>().0) {
                    *value = luma([
                        u32::from(pixel[2]),
                        u32::from(pixel[1]),
                        u32::from(pixel[0]),
                    ]);
                }
            }
            let average = |a: &[u8; 8], b: &[u8; 8], byte: usize| {
                (u32::from(a[byte]) + u32::from(a[byte + 4]) + u32::from(b[byte])
                    + u32::from(b[byte + 4])
                    + 2)
                    / 4
            };
            let blocks = top.as_chunks::<8>().0.iter().zip(bottom.as_chunks::<8>().0);
            let chroma_row = pair * width / 2;
            match &mut self.chroma {
                Out::Interleaved(uv) => {
                    let uv = &mut uv[chroma_row * 2..][..width];
                    for (out, (a, b)) in uv.as_chunks_mut::<2>().0.iter_mut().zip(blocks) {
                        let (u, v) =
                            chroma([average(a, b, 2), average(a, b, 1), average(a, b, 0)]);
                        *out = [u, v];
                    }
                }
                Out::Planar(plane_u, plane_v) => {
                    let plane_u = &mut plane_u[chroma_row..][..width / 2];
                    let plane_v = &mut plane_v[chroma_row..][..width / 2];
                    for ((u, v), (a, b)) in plane_u.iter_mut().zip(plane_v.iter_mut()).zip(blocks)
                    {
                        (*u, *v) =
                            chroma([average(a, b, 2), average(a, b, 1), average(a, b, 0)]);
                    }
                }
            }
        }
    }

    /// One destination row as RGB, black outside the letterboxed picture.
    fn sample(&self, row: usize, out: &mut [[u32; 3]]) {
        let Some(y) = self.rows.tap(row) else {
            out.fill([0; 3]);
            return;
        };
        let (near, far) = (&self.source[y.near..], &self.source[y.far..]);
        for (column, rgb) in out.iter_mut().enumerate() {
            let Some(x) = self.columns.tap(column) else {
                *rgb = [0; 3];
                continue;
            };
            for (channel, value) in rgb.iter_mut().enumerate() {
                // BGRA: red is byte 2, green 1, blue 0.
                let byte = 2 - channel;
                let lerp = |line: &[u8]| {
                    let a = u32::from(line[x.near + byte]);
                    if x.weight == 0 {
                        return a << 8;
                    }
                    a * (256 - x.weight) + u32::from(line[x.far + byte]) * x.weight
                };
                let upper = lerp(near);
                *value = if y.weight == 0 {
                    (upper + 128) >> 8
                } else {
                    (upper * (256 - y.weight) + lerp(far) * y.weight + 32_768) >> 16
                };
            }
        }
    }
}

fn luma([r, g, b]: [u32; 3]) -> u8 {
    (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8
}

fn chroma([r, g, b]: [u32; 3]) -> (u8, u8) {
    let (r, g, b) = (r as i32, g as i32, b as i32);
    let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
    let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
    (u.clamp(0, 255) as u8, v.clamp(0, 255) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, stride: usize, bgra: [u8; 4]) -> RawFrame {
        let mut data = vec![0xee; stride * height as usize];
        for row in data.chunks_exact_mut(stride) {
            for pixel in row[..width as usize * 4].as_chunks_mut::<4>().0 {
                pixel.copy_from_slice(&bgra);
            }
        }
        RawFrame {
            width,
            height,
            stride,
            data,
        }
    }

    #[test]
    fn scales_letterboxes_and_matches_bt601_limited_range() {
        // Padded 4:3 red source into 16:9: red picture with black pillars, both layouts.
        let frame = solid(64, 48, 64 * 4 + 12, [0, 0, 255, 255]);
        for chroma in [Chroma::Interleaved, Chroma::Planar] {
            let (width, height) = (128, 72);
            let mut out = vec![0; width * height * 3 / 2];
            bgra_to_yuv420(&frame, width, height, chroma, &mut out).unwrap();
            let (y, uv) = out.split_at(width * height);
            assert_eq!(y[36 * width + 64], 82);
            assert_eq!(y[36 * width], 16);
            let (u, v) = match chroma {
                Chroma::Interleaved => (uv[18 * width + 64], uv[18 * width + 65]),
                Chroma::Planar => (uv[18 * 64 + 32], uv[width * height / 4 + 18 * 64 + 32]),
            };
            assert_eq!((u, v), (90, 240));
            let black = match chroma {
                Chroma::Interleaved => (uv[18 * width], uv[18 * width + 1]),
                Chroma::Planar => (uv[18 * 64], uv[width * height / 4 + 18 * 64]),
            };
            assert_eq!(black, (128, 128));
        }
        // Identity size keeps a sharp one-pixel edge.
        let mut frame = solid(4, 2, 16, [0, 0, 0, 255]);
        frame.data[4..8].copy_from_slice(&[255, 255, 255, 255]);
        let mut out = vec![0; 12];
        bgra_to_yuv420(&frame, 4, 2, Chroma::Planar, &mut out).unwrap();
        assert_eq!(&out[..4], &[16, 235, 16, 16]);
        assert!(bgra_to_yuv420(&frame, 3, 2, Chroma::Planar, &mut out).is_err());
        assert!(bgra_to_yuv420(&frame, 4, 2, Chroma::Planar, &mut out[..11]).is_err());

        {
            let (width, height) = (320, 180);
            let mut frame = solid(333, 250, 333 * 4, [0; 4]);
            for (index, byte) in frame.data.iter_mut().enumerate() {
                *byte = (index * 31 % 251) as u8;
            }
            let mut banded = vec![0; width * height * 3 / 2];
            bgra_to_yuv420(&frame, width, height, Chroma::Interleaved, &mut banded).unwrap();
            let columns = Axis::new(333, 240, width, 4);
            let rows = Axis::new(250, 180, height, frame.stride);
            let mut single = vec![0; width * height * 3 / 2];
            let (luma, uv) = single.split_at_mut(width * height);
            Band {
                source: &frame.data,
                stride: frame.stride,
                identity: false,
                columns: &columns,
                rows: &rows,
                width,
                first: 0,
                luma,
                chroma: Out::Interleaved(uv),
            }
            .run();
            assert!(banded == single);
        }
    }

    #[test]
    fn unscaled_sources_take_the_direct_path_with_identical_output() {
        let (width, height) = (322, 182);
        let stride = width * 4 + 8;
        let mut frame = solid(width as u32, height as u32, stride, [0; 4]);
        for (index, byte) in frame.data.iter_mut().enumerate() {
            *byte = (index * 37 % 253) as u8;
        }
        for chroma in [Chroma::Interleaved, Chroma::Planar] {
            let mut direct = vec![0; width * height * 3 / 2];
            bgra_to_yuv420(&frame, width, height, chroma, &mut direct).unwrap();
            // The interpolating path on the same 1:1 geometry, in one band.
            let columns = Axis::new(width, width, width, 4);
            let rows = Axis::new(height, height, height, stride);
            let mut interpolated = vec![0; width * height * 3 / 2];
            let (luma, planes) = interpolated.split_at_mut(width * height);
            let out = match chroma {
                Chroma::Interleaved => Out::Interleaved(planes),
                Chroma::Planar => {
                    let (u, v) = planes.split_at_mut(width * height / 4);
                    Out::Planar(u, v)
                }
            };
            Band {
                source: &frame.data,
                stride,
                identity: false,
                columns: &columns,
                rows: &rows,
                width,
                first: 0,
                luma,
                chroma: out,
            }
            .run();
            assert!(direct == interpolated);
        }
    }
}

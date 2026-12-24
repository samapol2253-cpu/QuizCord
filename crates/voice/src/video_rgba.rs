// RustCord's own (MIT OR Apache-2.0, like the rest of this crate); the downscaling filter
// follows Serein's `scale_i420_to_rgba` (crates/discord-voice/src/video_receive.rs at
// a0e72cc). See crates/voice/NOTICE.md.
//! Decoded 4:2:0 pictures (NV12 from Media Foundation, I420 from OpenH264) to the RGBA the
//! application uploads, in limited-range BT.601 (WebRTC's default, and what the sender
//! converts with). Rows are split into bands on a small dedicated thread pool; the per-row
//! loops are plain integer arithmetic that the compiler vectorizes (AVX2 when the CPU has
//! it, chosen at run time).
use rayon::prelude::*;
use std::sync::OnceLock;

/// The chroma plane(s) of a 4:2:0 picture.
pub(crate) enum Chroma<'a> {
    /// NV12: one plane of interleaved U/V pairs (Media Foundation).
    Interleaved { uv: &'a [u8], stride: usize },
    /// I420: separate U and V planes (OpenH264).
    Planar {
        u: &'a [u8],
        v: &'a [u8],
        u_stride: usize,
        v_stride: usize,
    },
}

/// A borrowed, cropped 4:2:0 picture.
pub(crate) struct Planes<'a> {
    pub width: usize,
    pub height: usize,
    pub y: &'a [u8],
    pub y_stride: usize,
    pub chroma: Chroma<'a>,
}

const INVALID: &str = "Invalid decoded video picture";
/// Rows per parallel task: small enough to balance, large enough to amortize scheduling.
const BAND_ROWS: usize = 16;
/// Pictures smaller than this convert on the calling thread.
const PARALLEL_PIXELS: usize = 320 * 240;

/// Whether a plane of `rows` rows, `row_bytes` wide and `stride` apart fits in `bytes`.
fn fits(bytes: usize, rows: usize, row_bytes: usize, stride: usize) -> bool {
    stride >= row_bytes
        && (rows - 1)
            .checked_mul(stride)
            .and_then(|start| start.checked_add(row_bytes))
            .is_some_and(|end| end <= bytes)
}

impl Planes<'_> {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.width == 0 || self.height == 0 {
            return Err(INVALID);
        }
        let (chroma_width, chroma_rows) = (self.width.div_ceil(2), self.height.div_ceil(2));
        let valid = fits(self.y.len(), self.height, self.width, self.y_stride)
            && match &self.chroma {
                Chroma::Interleaved { uv, stride } => {
                    fits(uv.len(), chroma_rows, chroma_width * 2, *stride)
                }
                Chroma::Planar {
                    u,
                    v,
                    u_stride,
                    v_stride,
                } => {
                    fits(u.len(), chroma_rows, chroma_width, *u_stride)
                        && fits(v.len(), chroma_rows, chroma_width, *v_stride)
                }
            };
        if valid { Ok(()) } else { Err(INVALID) }
    }
}

/// The pool shared by every conversion (decoded pictures, and Go Live's frames in
/// `screen::convert`), created on first use. `None` on a single core or if the threads
/// cannot start, in which case conversions run on the caller.
pub(crate) fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let threads = std::thread::available_parallelism()
            .map_or(1, |count| count.get())
            .clamp(1, 8);
        if threads < 2 {
            return None;
        }
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|index| format!("rustcord-video-{index}"))
            .start_handler(|_| crate::timer::raise_above_normal("video convert"))
            .build()
            .ok()
    })
    .as_ref()
}

/// Run `fill(first_row, rows)` over `out` (rows of `row_bytes`) in parallel bands.
pub(crate) fn for_each_band(
    out: &mut [u8],
    row_bytes: usize,
    pixels: usize,
    fill: impl Fn(usize, &mut [u8]) + Sync + Send,
) {
    if row_bytes == 0 {
        return;
    }
    let band = row_bytes * BAND_ROWS;
    let run = |(index, rows): (usize, &mut [u8])| fill(index * BAND_ROWS, rows);
    match pool() {
        Some(pool) if pixels >= PARALLEL_PIXELS => {
            pool.install(|| out.par_chunks_mut(band).enumerate().for_each(run));
        }
        _ => out.chunks_mut(band).enumerate().for_each(run),
    }
}

/// Convert `planes` into `out`, a `width`x`height` RGBA picture: 1:1 when the sizes match,
/// otherwise a downscale averaging a 2x2 luma footprint per pixel. `columns` is scratch
/// space reused between pictures.
pub(crate) fn to_rgba(
    planes: &Planes<'_>,
    width: usize,
    height: usize,
    columns: &mut Vec<usize>,
    out: &mut [u8],
) -> Result<(), &'static str> {
    planes.validate()?;
    if width == 0
        || height == 0
        || width > planes.width
        || height > planes.height
        || width.checked_mul(height).and_then(|p| p.checked_mul(4)) != Some(out.len())
    {
        return Err(INVALID);
    }
    let scaled = (width, height) != (planes.width, planes.height);
    columns.clear();
    if scaled {
        columns.extend((0..width).map(|x| (x * planes.width / width).min(planes.width - 1)));
    }
    let columns = &columns[..];
    let wide = simd();
    for_each_band(out, width * 4, width * height, |first, rows| {
        for (index, line) in rows.chunks_exact_mut(width * 4).enumerate() {
            let row = first + index;
            if scaled {
                scale_row(planes, row, height, columns, line);
            } else {
                full_row(planes, row, line, wide);
            }
        }
    });
    Ok(())
}

/// Whether the AVX2 build of the row loop may run on this CPU.
fn simd() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

/// Turn a `width`x`height` RGBA picture `turns` quarter turns clockwise (1, 2 or 3) into
/// `out`, which is the same length: `height` wide for 1 and 3.
pub(crate) fn rotate(source: &[u8], width: usize, height: usize, turns: u8, out: &mut [u8]) {
    let source = source.as_chunks::<4>().0;
    let out_width = if turns % 2 == 1 { height } else { width };
    for (y, line) in out.as_chunks_mut::<4>().0.chunks_exact_mut(out_width).enumerate() {
        for (x, pixel) in line.iter_mut().enumerate() {
            *pixel = source[match turns {
                1 => (height - 1 - x) * width + y,
                2 => (height - 1 - y) * width + width - 1 - x,
                _ => x * width + width - 1 - y,
            }];
        }
    }
}

#[inline(always)]
fn clamp(value: i32) -> u8 {
    (value >> 8).clamp(0, 255) as u8
}

/// One pixel pair sharing a chroma sample, written as 8 RGBA bytes.
#[inline(always)]
fn pair(luma: [u8; 2], u: u8, v: u8) -> [u8; 8] {
    let d = i32::from(u) - 128;
    let e = i32::from(v) - 128;
    // 128 rounds the >> 8 below.
    let red = 409 * e + 128;
    let green = 128 - 100 * d - 208 * e;
    let blue = 516 * d + 128;
    let first = 298 * (i32::from(luma[0]) - 16);
    let second = 298 * (i32::from(luma[1]) - 16);
    [
        clamp(first + red),
        clamp(first + green),
        clamp(first + blue),
        255,
        clamp(second + red),
        clamp(second + green),
        clamp(second + blue),
        255,
    ]
}

/// Limited-range BT.601 for a single pixel.
#[inline(always)]
pub(crate) fn rgb(y: u8, u: u8, v: u8) -> [u8; 3] {
    let [r, g, b, _, _, _, _, _] = pair([y, y], u, v);
    [r, g, b]
}

#[inline(always)]
fn convert_row(planes: &Planes<'_>, row: usize, line: &mut [u8]) {
    let width = planes.width;
    let luma = &planes.y[row * planes.y_stride..][..width];
    let pairs = width / 2;
    let (luma_pairs, _) = luma[..pairs * 2].as_chunks::<2>();
    let (out_pairs, _) = line[..pairs * 8].as_chunks_mut::<8>();
    let chroma_row = row / 2;
    match &planes.chroma {
        Chroma::Interleaved { uv, stride } => {
            let uv = &uv[chroma_row * stride..][..width.div_ceil(2) * 2];
            let (uv_pairs, _) = uv[..pairs * 2].as_chunks::<2>();
            for ((out, luma), uv) in out_pairs.iter_mut().zip(luma_pairs).zip(uv_pairs) {
                *out = pair(*luma, uv[0], uv[1]);
            }
            if width % 2 == 1 {
                let [r, g, b] = rgb(luma[width - 1], uv[pairs * 2], uv[pairs * 2 + 1]);
                line[pairs * 8..].copy_from_slice(&[r, g, b, 255]);
            }
        }
        Chroma::Planar {
            u,
            v,
            u_stride,
            v_stride,
        } => {
            let chroma_width = width.div_ceil(2);
            let u = &u[chroma_row * u_stride..][..chroma_width];
            let v = &v[chroma_row * v_stride..][..chroma_width];
            for (((out, luma), u), v) in out_pairs.iter_mut().zip(luma_pairs).zip(u).zip(v) {
                *out = pair(*luma, *u, *v);
            }
            if width % 2 == 1 {
                let [r, g, b] = rgb(luma[width - 1], u[pairs], v[pairs]);
                line[pairs * 8..].copy_from_slice(&[r, g, b, 255]);
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn convert_row_avx2(planes: &Planes<'_>, row: usize, line: &mut [u8]) {
    convert_row(planes, row, line);
}

fn full_row(planes: &Planes<'_>, row: usize, line: &mut [u8], wide: bool) {
    #[cfg(target_arch = "x86_64")]
    if wide {
        #[allow(unsafe_code)]
        // SAFETY: `wide` comes from `simd()`, true only when this CPU reports AVX2.
        unsafe {
            convert_row_avx2(planes, row, line);
        }
        return;
    }
    let _ = wide;
    convert_row(planes, row, line);
}

/// One downscaled row: each pixel averages the 2x2 luma footprint at its source position
/// (the reduction is at most 1.5x: 3840 into 2560) and takes the chroma sample there.
fn scale_row(planes: &Planes<'_>, row: usize, height: usize, columns: &[usize], line: &mut [u8]) {
    let (source_width, source_height) = (planes.width, planes.height);
    let sy = (row * source_height / height).min(source_height - 1);
    let sy2 = (sy + 1).min(source_height - 1);
    let top = &planes.y[sy * planes.y_stride..][..source_width];
    let bottom = &planes.y[sy2 * planes.y_stride..][..source_width];
    let chroma_row = sy / 2;
    let chroma = |x: usize| -> (u8, u8) {
        match &planes.chroma {
            Chroma::Interleaved { uv, stride } => {
                let at = chroma_row * stride + (x / 2) * 2;
                (uv[at], uv[at + 1])
            }
            Chroma::Planar {
                u,
                v,
                u_stride,
                v_stride,
            } => (u[chroma_row * u_stride + x / 2], v[chroma_row * v_stride + x / 2]),
        }
    };
    for (pixel, &sx) in line.as_chunks_mut::<4>().0.iter_mut().zip(columns) {
        let sx2 = (sx + 1).min(source_width - 1);
        let luma = (u16::from(top[sx])
            + u16::from(top[sx2])
            + u16::from(bottom[sx])
            + u16::from(bottom[sx2])
            + 2)
            / 4;
        let (u, v) = chroma(sx);
        let [r, g, b] = rgb(luma as u8, u, v);
        *pixel = [r, g, b, 255];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The straightforward per-pixel reference the vectorized rows must match.
    fn reference(planes: &Planes<'_>, x: usize, y: usize) -> [u8; 4] {
        let luma = planes.y[y * planes.y_stride + x];
        let (u, v) = match &planes.chroma {
            Chroma::Interleaved { uv, stride } => {
                let at = (y / 2) * stride + (x / 2) * 2;
                (uv[at], uv[at + 1])
            }
            Chroma::Planar {
                u,
                v,
                u_stride,
                v_stride,
            } => (u[(y / 2) * u_stride + x / 2], v[(y / 2) * v_stride + x / 2]),
        };
        let c = 298 * (i32::from(luma) - 16);
        let d = i32::from(u) - 128;
        let e = i32::from(v) - 128;
        let f = |value: i32| ((value + 128) >> 8).clamp(0, 255) as u8;
        [f(c + 409 * e), f(c - 100 * d - 208 * e), f(c + 516 * d), 255]
    }

    fn noise(length: usize, seed: u32) -> Vec<u8> {
        let mut state = seed;
        (0..length)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn nv12_and_i420_match_the_bt601_reference_at_odd_sizes_and_strides() {
        for (width, height) in [(1usize, 1usize), (7, 5), (64, 48), (333, 257)] {
            let (chroma_width, chroma_rows) = (width.div_ceil(2), height.div_ceil(2));
            let y_stride = width + 13;
            let y = noise(y_stride * height, 1);
            let uv_stride = chroma_width * 2 + 6;
            let uv = noise(uv_stride * chroma_rows, 2);
            let u = noise((chroma_width + 3) * chroma_rows, 3);
            let v = noise((chroma_width + 5) * chroma_rows, 4);
            let layouts = [
                Planes {
                    width,
                    height,
                    y: &y,
                    y_stride,
                    chroma: Chroma::Interleaved {
                        uv: &uv,
                        stride: uv_stride,
                    },
                },
                Planes {
                    width,
                    height,
                    y: &y,
                    y_stride,
                    chroma: Chroma::Planar {
                        u: &u,
                        v: &v,
                        u_stride: chroma_width + 3,
                        v_stride: chroma_width + 5,
                    },
                },
            ];
            for planes in &layouts {
                let mut out = vec![0; width * height * 4];
                let mut columns = Vec::new();
                to_rgba(planes, width, height, &mut columns, &mut out).unwrap();
                for row in 0..height {
                    for x in 0..width {
                        let at = (row * width + x) * 4;
                        assert_eq!(
                            out[at..at + 4],
                            reference(planes, x, row),
                            "{width}x{height} at {x},{row}"
                        );
                    }
                }
                // Both row builds agree, whichever one this CPU uses.
                let mut generic = vec![0; width * 4];
                full_row(planes, height - 1, &mut generic, false);
                assert_eq!(generic, out[(height - 1) * width * 4..]);
            }
        }
        assert_eq!(rgb(16, 128, 128), [0, 0, 0]);
        assert_eq!(rgb(235, 128, 128), [255, 255, 255]);
    }

    #[test]
    fn wide_pictures_downscale_and_bad_geometry_is_rejected() {
        // A gray 4x2 picture scales to gray RGBA.
        let y = [126u8; 8];
        let chroma = [128u8; 2];
        let planes = Planes {
            width: 4,
            height: 2,
            y: &y,
            y_stride: 4,
            chroma: Chroma::Planar {
                u: &chroma,
                v: &chroma,
                u_stride: 2,
                v_stride: 2,
            },
        };
        let mut columns = Vec::new();
        let mut out = [0u8; 2 * 4];
        to_rgba(&planes, 2, 1, &mut columns, &mut out).unwrap();
        assert_eq!(out, [128, 128, 128, 255, 128, 128, 128, 255]);
        // A sharp vertical edge averages across the footprint.
        let y = [16u8, 16, 235, 235, 16, 16, 235, 235];
        let uv = [128u8; 4];
        let planes = Planes {
            width: 4,
            height: 2,
            y: &y,
            y_stride: 4,
            chroma: Chroma::Interleaved { uv: &uv, stride: 4 },
        };
        let mut out = [0u8; 3 * 4];
        to_rgba(&planes, 3, 1, &mut columns, &mut out).unwrap();
        assert_eq!(out[..4], [0, 0, 0, 255]);
        assert_eq!(out[4..8], [128, 128, 128, 255]);
        assert!(to_rgba(&planes, 5, 2, &mut columns, &mut [0; 40]).is_err());
        assert!(to_rgba(&planes, 4, 2, &mut columns, &mut [0; 31]).is_err());
        let short = Planes {
            width: 4,
            height: 2,
            y: &y[..7],
            y_stride: 4,
            chroma: Chroma::Interleaved { uv: &uv, stride: 4 },
        };
        assert!(short.validate().is_err());
        let narrow = Planes {
            width: 4,
            height: 2,
            y: &y,
            y_stride: 3,
            chroma: Chroma::Interleaved { uv: &uv, stride: 4 },
        };
        assert!(narrow.validate().is_err());
    }

    #[test]
    fn pictures_rotate_clockwise_by_quarter_turns() {
        // 3x2:  a b c / d e f
        let source: Vec<u8> = b"abcdef".iter().flat_map(|&p| [p; 4]).collect();
        for (turns, expected) in [(1, b"daebfc"), (2, b"fedcba"), (3, b"cfbead")] {
            let mut out = vec![0; source.len()];
            rotate(&source, 3, 2, turns, &mut out);
            let expected: Vec<u8> = expected.iter().flat_map(|&p| [p; 4]).collect();
            assert_eq!(out, expected, "{turns} quarter turns");
        }
    }

    #[test]
    fn large_pictures_convert_in_parallel_bands_identically() {
        let (width, height) = (2560, 1440);
        let y = noise(width * height, 7);
        let uv = noise(width * height / 2, 8);
        let planes = Planes {
            width,
            height,
            y: &y,
            y_stride: width,
            chroma: Chroma::Interleaved {
                uv: &uv,
                stride: width,
            },
        };
        let mut out = vec![0; width * height * 4];
        to_rgba(&planes, width, height, &mut Vec::new(), &mut out).unwrap();
        for (x, row) in [(0, 0), (2559, 1439), (1234, 777), (17, 1100)] {
            let at = (row * width + x) * 4;
            assert_eq!(out[at..at + 4], reference(&planes, x, row));
        }
    }
}

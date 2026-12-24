// Adapted from Serein (https://github.com/ViceVerse-cz/Serein) at commit 5835bac,
// file `crates/discord-voice/src/screen/gstreamer.rs`.
// Copyright (c) 2026 Serein contributors. Licensed under MIT OR Apache-2.0; RustCord's
// modifications are under the same terms. See crates/voice/NOTICE.md.
//
// RustCord changes: RustCord's 5 s keyframe interval; a preview at most 1280 wide and 15
// pictures a second, delivered as RGBA; the software encoder receives I420 from GStreamer
// instead of BGRA; GStreamer older than 1.22 (no `videoconvertscale`) scales, then converts;
// stream statistics name the encoder; cameras (`camera_linux.rs`) as a source.
//! Bounded capture/scale/encode pipeline; also exercised with an offline video source.
use super::{
    KEYFRAME_SECONDS, MAX_ENCODED_BYTES, MAX_RAW_BYTES, PREVIEW_WIDTH, Settings, SourceId,
    preview_size,
};
use crate::stats::Engine;
use ::gstreamer as gst;
use gst::prelude::*;
use gstreamer_app as app;
use gstreamer_video::{self as video, VideoFrameExt};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

const INVALID: &str = "Screen capture returned an unsupported frame";
const UNAVAILABLE: &str = "Screen capture or encoder is unavailable";
const MAX_SOURCE_BYTES: usize = 7680 * 4320 * 4;
/// The local preview's rate, as the Windows preview's 66 ms interval.
const PREVIEW_FPS: u32 = 15;

/// The hardware encoder family the installed GPU can drive. It decides which mode is tried
/// first: xdg-desktop-portal-cosmic offers only DMA-BUF, and a stream whose first attempt
/// cannot negotiate stops delivering pictures to every later attempt on the same session.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Gpu {
    Nvidia,
    Va,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Mode {
    Va,
    VaCopy,
    VaLegacy,
    Nvidia,
    NvidiaCopy,
    Software,
}
impl Mode {
    pub(super) const ALL: [Self; 6] = [
        Self::Va,
        Self::VaCopy,
        Self::VaLegacy,
        Self::Nvidia,
        Self::NvidiaCopy,
        Self::Software,
    ];
    /// Attempt order for the installed GPU. When `copy_first` is set (COSMIC, whose portal
    /// stops a stream that fails to negotiate, and KDE on NVIDIA: see `linux::copy_first`),
    /// the vendor's copy-based mode goes first:
    /// importing the portal's DMA-BUF straight into vapostproc or EGL fails on portals that
    /// only offer tiled/compressed formats, while a CPU copy into the same encoder works.
    pub(super) fn order(gpu: Gpu, copy_first: bool) -> [Self; 6] {
        if !copy_first {
            return Self::ALL;
        }
        match gpu {
            // The compositor usually renders on the integrated GPU, so VA-API goes first even
            // when a discrete NVIDIA card is present.
            Gpu::Va => [
                Self::VaCopy,
                Self::Va,
                Self::VaLegacy,
                Self::Nvidia,
                Self::NvidiaCopy,
                Self::Software,
            ],
            Gpu::Nvidia => [
                Self::NvidiaCopy,
                Self::Nvidia,
                Self::VaCopy,
                Self::Va,
                Self::VaLegacy,
                Self::Software,
            ],
            Gpu::Other => [
                Self::VaCopy,
                Self::NvidiaCopy,
                Self::Va,
                Self::Nvidia,
                Self::VaLegacy,
                Self::Software,
            ],
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Va => "VA-API hardware encoding",
            Self::VaCopy => "VA-API hardware encoding, CPU scaling",
            Self::VaLegacy => "VA-API hardware encoding, legacy plugin",
            Self::Nvidia => "NVENC hardware encoding",
            Self::NvidiaCopy => "NVENC hardware encoding, CPU scaling",
            Self::Software => "OpenH264 software encoding",
        }
    }
    pub(super) fn engine(self) -> Engine {
        match self {
            Self::Va | Self::VaCopy | Self::VaLegacy => Engine::VaApi,
            Self::Nvidia | Self::NvidiaCopy => Engine::Nvenc,
            Self::Software => Engine::OpenH264,
        }
    }
    pub(super) fn shares_gl_frames(self) -> bool {
        self == Self::Nvidia
    }
    /// Whether this mode takes a camera's pictures: those are in ordinary memory and small,
    /// so they are scaled and converted on the CPU whatever encodes them.
    pub(super) fn takes_cameras(self) -> bool {
        !matches!(self, Self::Va | Self::Nvidia)
    }
    /// Whether the scaler applies PipeWire's crop rectangle: vapostproc always does,
    /// videoconvertscale only after GStreamer 1.29.2, and the GL mixer never does.
    pub(super) fn applies_crop(self) -> bool {
        match self {
            Self::Va => true,
            Self::Nvidia => false,
            Self::VaCopy | Self::VaLegacy | Self::NvidiaCopy | Self::Software => {
                gst::version() >= (1, 29, 3, 0)
            }
        }
    }
}

/// CPU conversion and scaling into the caps that follow: `videoconvertscale` does both in one
/// pass (GStreamer 1.22+); older GStreamer (1.20 on Ubuntu 22.04) scales, then converts.
fn convert_scale() -> &'static str {
    if gst::ElementFactory::find("videoconvertscale").is_some() {
        "videoconvertscale add-borders=true"
    } else {
        "videoscale add-borders=true ! videoconvert"
    }
}

pub(super) struct Capture {
    pipeline: gst::Pipeline,
    pub frames: app::AppSink,
    pub preview: app::AppSink,
    failed: Arc<AtomicBool>,
    source_failed: Arc<AtomicBool>,
    changed: Arc<tokio::sync::Notify>,
    preview_gate: gst::Element,
    visible: Arc<AtomicU64>,
}
impl Drop for Capture {
    fn drop(&mut self) {
        // Downward transitions never complete asynchronously: this joins the streaming threads
        // and closes the encoder session before returning, which the exit wait relies on.
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}
impl Capture {
    /// `source` is either the approved PipeWire node, an X11 desktop, a camera or a test
    /// source.
    /// `has_capacity` is asked for every picture that would be encoded; while it says no,
    /// pictures are dropped before the encoder, which then never references a lost one.
    #[allow(clippy::too_many_arguments)] // One pipeline and its existing media gates.
    pub(super) fn new(
        settings: Settings,
        mode: Mode,
        bitrate: u32,
        source: gst::Element,
        stop: Arc<AtomicBool>,
        ready: Arc<AtomicBool>,
        keyframe: Arc<AtomicBool>,
        has_capacity: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Result<Self, &'static str> {
        if !settings.valid() {
            return Err(INVALID);
        }
        let bitrate = bitrate.clamp(250_000, settings.bit_rate());
        let keyframe_interval = settings.fps * KEYFRAME_SECONDS;
        // A fixed rate keeps the GL mixer from fixating a rate from another tee branch.
        let size = format!(
            "width={},height={},pixel-aspect-ratio=1/1,framerate={}/1",
            settings.width, settings.height, settings.fps
        );
        let (preview_width, preview_height) = preview_size(
            settings.width as usize,
            settings.height as usize,
            PREVIEW_WIDTH,
        );
        let preview_size = format!("width={preview_width},height={preview_height}");
        // Cameras come in several colour ranges and matrices (Motion JPEG is full range), and
        // viewers assume WebRTC's: limited-range BT.601. By way of RGB, because GStreamer
        // leaves the range as it is between two YUV pictures with the same matrix.
        let yuv = |format: &str| {
            if matches!(settings.source, SourceId::Camera(_)) {
                format!(
                    "video/x-raw,format=BGRx,{size} ! videoconvert ! video/x-raw,format={format},{size},colorimetry=bt601"
                )
            } else {
                format!("video/x-raw,format={format},{size}")
            }
        };
        let convert_scale = convert_scale();
        let (scale, preview_scale) = match mode {
            Mode::Va => (
                format!(
                    "vapostproc add-borders=true ! video/x-raw(memory:VAMemory),format=NV12,{size}"
                ),
                format!(
                    "vapostproc add-borders=true ! video/x-raw,format=BGRA,{preview_size} ! videoconvert ! video/x-raw,format=RGBA"
                ),
            ),
            Mode::Nvidia => (
                format!(
                    "glupload ! glcolorconvert ! glvideomixer name=fit background=black sink_0::sizing-policy=keep-aspect-ratio sink_0::width={width} sink_0::height={height} ! video/x-raw(memory:GLMemory),format=RGBA,{size}",
                    width = settings.width,
                    height = settings.height
                ),
                format!(
                    "glcolorscale ! video/x-raw(memory:GLMemory),format=RGBA,{preview_size} ! gldownload ! video/x-raw,format=RGBA"
                ),
            ),
            // CPU scaling avoids mixing VAMemory and legacy VASurface buffers.
            Mode::VaCopy | Mode::VaLegacy => (
                format!("{convert_scale} ! {}", yuv("NV12")),
                format!("{convert_scale} ! video/x-raw,format=RGBA,{preview_size}"),
            ),
            Mode::NvidiaCopy => (
                format!("{convert_scale} ! video/x-raw,format=BGRA,{size}"),
                format!("{convert_scale} ! video/x-raw,format=RGBA,{preview_size}"),
            ),
            // OpenH264 takes I420: GStreamer's conversion replaces a pass over BGRA in Rust.
            Mode::Software => (
                format!("{convert_scale} ! {}", yuv("I420")),
                format!("{convert_scale} ! video/x-raw,format=RGBA,{preview_size}"),
            ),
        };
        let encoder = match mode {
            Mode::Va | Mode::VaCopy => format!(
                "vah264enc name=encoder rate-control=cbr bitrate={} key-int-max={keyframe_interval} b-frames=0",
                bitrate / 1000
            ),
            Mode::VaLegacy => format!(
                "vaapih264enc name=encoder rate-control=cbr bitrate={} keyframe-period={keyframe_interval} max-bframes=0 cabac=false dct8x8=false",
                bitrate / 1000
            ),
            Mode::Nvidia | Mode::NvidiaCopy => format!(
                "nvh264enc name=encoder rc-mode=cbr bitrate={} gop-size={keyframe_interval} bframes=0 rc-lookahead=0 zerolatency=true",
                bitrate / 1000
            ),
            Mode::Software => String::new(),
        };
        let encode = if mode == Mode::Software {
            String::new()
        } else {
            format!(
                "{encoder} ! h264parse config-interval=-1 ! video/x-h264,stream-format=byte-stream,alignment=au,profile=constrained-baseline !"
            )
        };
        // Raw queues discard stale pictures. The encoded sink blocks upstream instead of
        // discarding reference pictures; pressure then reaches the raw queue.
        // Some portals (xdph 1.4.1) send no pixel aspect; listing 1/1 first stops pipewiresrc
        // fixating 1/2147483647 while still accepting match_crop_aspect's ratio.
        let description = format!(
            "capsfilter caps=\"video/x-raw(ANY),width=[1,7680],height=[1,4320],pixel-aspect-ratio={{1/1,[1/2147483647,2147483647/1]}}\" ! \
            queue max-size-buffers=1 max-size-bytes={MAX_SOURCE_BYTES} max-size-time=0 leaky=downstream ! \
            videorate drop-only=true ! video/x-raw(ANY),framerate={fps}/1 ! {scale} ! tee name=split \
            split. ! queue max-size-buffers=1 max-size-bytes={MAX_RAW_BYTES} max-size-time=0 leaky=downstream ! \
            identity name=gate ! {encode} appsink name=frames sync=false async=false max-buffers=1 enable-last-sample=false wait-on-eos=false \
            split. ! queue max-size-buffers=1 max-size-bytes={MAX_RAW_BYTES} max-size-time=0 leaky=downstream ! \
            valve name=preview-gate ! videorate drop-only=true ! video/x-raw(ANY),framerate={PREVIEW_FPS}/1 ! {preview_scale} ! \
            appsink name=preview sync=false async=false max-buffers=1 drop=true enable-last-sample=false wait-on-eos=false",
            fps = settings.fps,
        );
        let bin = gst::parse::bin_from_description(&description, true).map_err(|_| UNAVAILABLE)?;
        let pipeline = gst::Pipeline::new();
        // pipewiresrc's clock never advances on some portals (xdg-desktop-portal-hyprland),
        // so GstBaseSrc would hold every live picture after the first.
        pipeline.use_clock(Some(&gst::SystemClock::obtain()));
        let failed = Arc::new(AtomicBool::new(false));
        let source_failed = Arc::new(AtomicBool::new(false));
        let changed = Arc::new(tokio::sync::Notify::new());
        let bus = pipeline.bus().ok_or(UNAVAILABLE)?;
        bus.set_sync_handler({
            let failed = failed.clone();
            let source_failed = source_failed.clone();
            let source = source.downgrade();
            let changed = changed.clone();
            move |_, message| {
                // A source also reports an encoder that refused its pictures, but not as a
                // resource error: those are its own (busy, unplugged).
                if let gst::MessageView::Error(error) = message.view()
                    && error.error().is::<gst::ResourceError>()
                    && let (Some(from), Some(source)) = (message.src(), source.upgrade())
                    && (from == source.upcast_ref::<gst::Object>() || from.has_as_ancestor(&source))
                {
                    source_failed.store(true, Ordering::Release);
                }
                if matches!(
                    message.view(),
                    gst::MessageView::Error(_) | gst::MessageView::Eos(_)
                ) {
                    failed.store(true, Ordering::Release);
                    changed.notify_one();
                }
                // Do not retain bus messages or expose native error text/source names.
                gst::BusSyncReply::Drop
            }
        });
        pipeline
            .add_many([&source, bin.upcast_ref()])
            .map_err(|_| UNAVAILABLE)?;
        source.link(&bin).map_err(|_| UNAVAILABLE)?;
        let visible = Arc::new(AtomicU64::new(0));
        if mode.applies_crop() {
            match_crop_aspect(
                &source.static_pad("src").ok_or(UNAVAILABLE)?,
                visible.clone(),
            );
        }
        let frames = sink(&bin, "frames")?;
        let preview = sink(&bin, "preview")?;
        let preview_gate = bin.by_name("preview-gate").ok_or(UNAVAILABLE)?;
        // The preview's caps must still reach its sink while the valve is shut (GStreamer
        // 1.22+; older valves resend them when they open).
        if preview_gate.find_property("drop-mode").is_some() {
            preview_gate.set_property_from_str("drop-mode", "forward-sticky-events");
        }
        bound(
            &source.static_pad("src").ok_or(UNAVAILABLE)?,
            MAX_SOURCE_BYTES,
            failed.clone(),
        );
        bound(
            &frames.static_pad("sink").ok_or(UNAVAILABLE)?,
            if mode == Mode::Software {
                MAX_RAW_BYTES
            } else {
                MAX_ENCODED_BYTES
            },
            failed.clone(),
        );
        bound(
            &preview.static_pad("sink").ok_or(UNAVAILABLE)?,
            MAX_RAW_BYTES,
            failed.clone(),
        );
        for sink in [&frames, &preview] {
            let changed = changed.clone();
            sink.set_callbacks(
                app::AppSinkCallbacks::builder()
                    .new_sample(move |_| {
                        changed.notify_one();
                        Ok(gst::FlowSuccess::Ok)
                    })
                    .build(),
            );
        }
        bin.by_name("gate")
            .and_then(|gate| gate.static_pad("src"))
            .ok_or(UNAVAILABLE)?
            .add_probe(gst::PadProbeType::BUFFER, move |pad, _| {
                if stop.load(Ordering::Acquire) || !ready.load(Ordering::Acquire) {
                    keyframe.store(true, Ordering::Release);
                    return gst::PadProbeReturn::Drop;
                }
                if !has_capacity() {
                    return gst::PadProbeReturn::Drop;
                }
                if mode != Mode::Software
                    && keyframe.swap(false, Ordering::AcqRel)
                    && !pad.push_event(
                        video::DownstreamForceKeyUnitEvent::builder()
                            .all_headers(true)
                            .build(),
                    )
                {
                    keyframe.store(true, Ordering::Release);
                }
                gst::PadProbeReturn::Ok
            });
        let capture = Self {
            pipeline,
            frames,
            preview,
            failed,
            source_failed,
            changed,
            preview_gate,
            visible,
        };
        capture
            .pipeline
            .set_state(gst::State::Playing)
            .map_err(|_| UNAVAILABLE)?;
        Ok(capture)
    }
    pub(super) fn set_bitrate(&self, bitrate: u32) -> bool {
        let Some(encoder) = self.pipeline.by_name("encoder") else {
            return false;
        };
        if !encoder
            .find_property("bitrate")
            .is_some_and(|property| property.flags().contains(gst::PARAM_FLAG_MUTABLE_PLAYING))
        {
            return false;
        }
        encoder.set_property("bitrate", bitrate / 1000);
        true
    }

    pub(super) fn set_preview_open(&self, open: bool) {
        self.preview_gate.set_property("drop", !open);
    }
    pub(super) async fn changed(&self) {
        let _ = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            self.changed.notified(),
        )
        .await;
    }
    pub(super) fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
    /// Whether it was the source itself that failed, not what encodes its pictures.
    pub(super) fn source_failed(&self) -> bool {
        self.source_failed.load(Ordering::Acquire)
    }
    /// The shown size of this pipeline's latest source buffer, in modes that apply crops.
    /// `None` until a buffer arrives, so raw caps never resize a cropped window cast.
    pub(super) fn visible_size(&self) -> Option<(u32, u32)> {
        let packed = self.visible.load(Ordering::Acquire);
        let (width, height) = (
            u32::try_from(packed >> 32).ok()?,
            u32::try_from(packed & u64::from(u32::MAX)).ok()?,
        );
        (width > 0 && height > 0).then_some((width, height))
    }
}
fn sink(bin: &gst::Bin, name: &str) -> Result<app::AppSink, &'static str> {
    bin.by_name(name)
        .and_then(|element| element.downcast().ok())
        .ok_or(UNAVAILABLE)
}
/// Window casts may keep the stream size and mark the window with a crop rectangle. Scalers
/// that apply it still place borders by the caps' aspect ratio, stretching the window, so
/// declare the (square) source pixels in a shape that gives the caps the crop's aspect ratio.
/// `visible` receives the latest buffer's shown size (the crop, else the whole stream).
fn match_crop_aspect(pad: &gst::Pad, visible: Arc<AtomicU64>) {
    pad.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
        let (Some(buffer), Some(caps)) = (info.buffer(), pad.current_caps()) else {
            return gst::PadProbeReturn::Ok;
        };
        let Some((width, height)) = caps.structure(0).and_then(|structure| {
            Some((
                structure.get::<i32>("width").ok()?,
                structure.get::<i32>("height").ok()?,
            ))
        }) else {
            return gst::PadProbeReturn::Ok;
        };
        let crop = buffer.meta::<video::VideoCropMeta>().and_then(|crop| {
            let (x, y, crop_width, crop_height) = crop.rect();
            let (crop_width, crop_height) = (
                i32::try_from(crop_width).ok()?,
                i32::try_from(crop_height).ok()?,
            );
            (crop_width > 0
                && crop_height > 0
                && i64::from(x) + i64::from(crop_width) <= i64::from(width)
                && i64::from(y) + i64::from(crop_height) <= i64::from(height))
            .then_some((crop_width, crop_height))
        });
        let (shown_width, shown_height) = crop.unwrap_or((width, height));
        visible.store(
            pack_size(
                u32::try_from(shown_width).unwrap_or(0),
                u32::try_from(shown_height).unwrap_or(0),
            ),
            Ordering::Release,
        );
        let aspect = crop
            .and_then(|(crop_width, crop_height)| {
                Some(gst::Fraction::new(
                    i32::try_from(i64::from(crop_width) * i64::from(height)).ok()?,
                    i32::try_from(i64::from(crop_height) * i64::from(width)).ok()?,
                ))
            })
            .unwrap_or(gst::Fraction::new(1, 1));
        let current = caps
            .structure(0)
            .and_then(|structure| structure.get::<gst::Fraction>("pixel-aspect-ratio").ok())
            .unwrap_or(gst::Fraction::new(1, 1));
        if current != aspect {
            let mut caps = caps.copy();
            caps.make_mut().set("pixel-aspect-ratio", aspect);
            pad.push_event(gst::event::Caps::new(&caps));
        }
        gst::PadProbeReturn::Ok
    });
}
fn pack_size(width: u32, height: u32) -> u64 {
    (u64::from(width) << 32) | u64::from(height)
}
fn bound(pad: &gst::Pad, bytes: usize, failed: Arc<AtomicBool>) {
    pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        if info.buffer().is_none_or(|buffer| buffer.size() > bytes) {
            failed.store(true, Ordering::Release);
            gst::PadProbeReturn::Drop
        } else {
            gst::PadProbeReturn::Ok
        }
    });
}

/// A raw picture of `sample`, checked to be `format` and `width`x`height`.
fn picture(
    sample: &gst::Sample,
    format: video::VideoFormat,
    (width, height): (u32, u32),
) -> Result<video::VideoFrameRef<&gst::BufferRef>, &'static str> {
    let info = video::VideoInfo::from_caps(sample.caps().ok_or(INVALID)?).map_err(|_| INVALID)?;
    if info.format() != format || (info.width(), info.height()) != (width, height) {
        return Err(INVALID);
    }
    let buffer = sample.buffer().ok_or(INVALID)?;
    if buffer.size() > MAX_RAW_BYTES {
        return Err(INVALID);
    }
    video::VideoFrameRef::from_buffer_ref_readable(buffer, &info).map_err(|_| INVALID)
}

/// One plane of `frame`: exactly `rows` rows of its stride, each at least `row` bytes.
fn plane<'a>(
    frame: &'a video::VideoFrameRef<&gst::BufferRef>,
    index: u32,
    rows: usize,
    row: usize,
) -> Result<(&'a [u8], usize), &'static str> {
    let stride = usize::try_from(frame.plane_stride()[index as usize]).map_err(|_| INVALID)?;
    let data = frame.plane_data(index).map_err(|_| INVALID)?;
    let length = stride.checked_mul(rows).ok_or(INVALID)?;
    if stride < row || data.len() < length {
        return Err(INVALID);
    }
    Ok((&data[..length], stride))
}

/// Encode a software-mode picture (I420 at the share's size) with OpenH264.
pub(super) fn encode_i420(
    sample: &gst::Sample,
    settings: Settings,
    encoder: &mut openh264::encoder::Encoder,
    force_keyframe: bool,
) -> Result<(Vec<u8>, bool), &'static str> {
    let frame = picture(
        sample,
        video::VideoFormat::I420,
        (settings.width, settings.height),
    )?;
    let (width, height) = (settings.width as usize, settings.height as usize);
    let (y, y_stride) = plane(&frame, 0, height, width)?;
    let (u, u_stride) = plane(&frame, 1, height / 2, width / 2)?;
    let (v, v_stride) = plane(&frame, 2, height / 2, width / 2)?;
    super::encode_yuv(
        encoder,
        &openh264::formats::YUVSlices::new(
            (y, u, v),
            (width, height),
            (y_stride, u_stride, v_stride),
        ),
        force_keyframe,
    )
}

/// A preview picture (RGBA, at most 1280 wide), mapped for copying into the application's.
pub(super) struct Preview<'a> {
    frame: video::VideoFrameRef<&'a gst::BufferRef>,
    pub width: usize,
    pub height: usize,
}
impl<'a> Preview<'a> {
    pub(super) fn of(sample: &'a gst::Sample, settings: Settings) -> Result<Self, &'static str> {
        let (width, height) = preview_size(
            settings.width as usize,
            settings.height as usize,
            PREVIEW_WIDTH,
        );
        let size = (
            u32::try_from(width).map_err(|_| INVALID)?,
            u32::try_from(height).map_err(|_| INVALID)?,
        );
        let frame = picture(sample, video::VideoFormat::Rgba, size)?;
        Ok(Self {
            frame,
            width,
            height,
        })
    }

    /// Copy the picture into `out` (`width * height * 4` bytes), opaque.
    pub(super) fn fill(&self, out: &mut [u8]) -> Result<(), &'static str> {
        let row = self.width * 4;
        let (data, stride) = plane(&self.frame, 0, self.height, row)?;
        if out.len() != row * self.height {
            return Err(INVALID);
        }
        for (target, source) in out.chunks_exact_mut(row).zip(data.chunks(stride)) {
            target.copy_from_slice(&source[..row]);
            // GL and padded (BGRx) sources may leave alpha undefined; the picture is opaque.
            for pixel in target.as_chunks_mut::<4>().0 {
                pixel[3] = 255;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::{SourceId, encoder};
    use gst::{glib, subclass::prelude::*};
    use std::{
        str::FromStr,
        sync::OnceLock,
        time::{Duration, Instant},
    };

    /// Like the logged PipeWire clock (ticks=0), this measures only the time since the
    /// producer's last cycle, so it never advances past one frame interval.
    mod cycle_clock {
        use super::*;
        #[derive(Default)]
        pub struct CycleClock;
        #[glib::object_subclass]
        impl ObjectSubclass for CycleClock {
            const NAME: &'static str = "RustCordTestCycleClock";
            type Type = super::CycleClock;
            type ParentType = gst::SystemClock;
        }
        impl ObjectImpl for CycleClock {}
        impl GstObjectImpl for CycleClock {}
        impl ClockImpl for CycleClock {
            fn internal_time(&self) -> gst::ClockTime {
                static ORIGIN: OnceLock<Instant> = OnceLock::new();
                let elapsed = ORIGIN.get_or_init(Instant::now).elapsed().as_nanos();
                gst::ClockTime::from_nseconds((elapsed % 33_000_000) as u64)
            }
        }
        impl SystemClockImpl for CycleClock {}

        /// A live source that offers that clock to the pipeline, as pipewiresrc does.
        #[derive(Default)]
        pub struct ClockSource;
        #[glib::object_subclass]
        impl ObjectSubclass for ClockSource {
            const NAME: &'static str = "RustCordTestClockSource";
            type Type = super::ClockSource;
            type ParentType = gst::Bin;
        }
        impl ObjectImpl for ClockSource {
            fn constructed(&self) {
                self.parent_constructed();
                let source = gst::ElementFactory::make("videotestsrc")
                    .property("is-live", true)
                    .build()
                    .unwrap();
                let bin = self.obj();
                bin.add(&source).unwrap();
                let pad = gst::GhostPad::with_target(&source.static_pad("src").unwrap()).unwrap();
                bin.add_pad(&pad).unwrap();
                bin.set_element_flags(gst::ElementFlags::PROVIDE_CLOCK);
            }
        }
        impl GstObjectImpl for ClockSource {}
        impl ElementImpl for ClockSource {
            fn provide_clock(&self) -> Option<gst::Clock> {
                Some(glib::Object::new::<super::CycleClock>().upcast())
            }
        }
        impl BinImpl for ClockSource {}
    }
    glib::wrapper! {
        pub struct CycleClock(ObjectSubclass<cycle_clock::CycleClock>)
            @extends gst::SystemClock, gst::Clock, gst::Object;
    }
    glib::wrapper! {
        pub struct ClockSource(ObjectSubclass<cycle_clock::ClockSource>)
            @extends gst::Bin, gst::Element, gst::Object;
    }

    fn settings() -> Settings {
        Settings {
            source: SourceId::Portal,
            width: 1280,
            height: 720,
            fps: 30,
            cursor: true,
            audio: false,
        }
    }

    fn capture(source: gst::Element, ready: bool) -> Capture {
        let settings = settings();
        Capture::new(
            settings,
            Mode::Software,
            settings.bit_rate(),
            source,
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(ready)),
            Arc::new(AtomicBool::new(true)),
            || true,
        )
        .unwrap()
    }

    #[test]
    fn stalled_source_clock_does_not_hold_frames() {
        gst::init().unwrap();
        let capture = capture(glib::Object::new::<ClockSource>().upcast(), true);
        let deadline = Instant::now() + Duration::from_secs(5);
        let (mut previews, mut frames) = (0, 0);
        while (previews < 4 || frames < 4) && Instant::now() < deadline {
            assert!(!capture.failed());
            let wait = gst::ClockTime::from_mseconds(50);
            previews += usize::from(capture.preview.try_pull_sample(wait).is_some());
            frames += usize::from(capture.frames.try_pull_sample(wait).is_some());
        }
        assert!(previews >= 4, "only {previews} preview pictures arrived");
        assert!(
            frames >= 4,
            "only {frames} pictures reached the encoder sink"
        );
    }

    /// The software mode end to end: a test picture becomes a decodable H.264 keyframe at the
    /// share's size, and an opaque RGBA preview at most 1280 wide.
    #[test]
    fn software_mode_encodes_the_share_and_previews_it() {
        gst::init().unwrap();
        let source = gst::ElementFactory::make("videotestsrc")
            .property("is-live", true)
            .build()
            .unwrap();
        let capture = capture(source, true);
        let settings = settings();
        let deadline = Instant::now() + Duration::from_secs(5);
        let wait = gst::ClockTime::from_mseconds(50);
        let mut preview = None;
        while preview.is_none() && Instant::now() < deadline {
            preview = capture.preview.try_pull_sample(wait);
        }
        let preview = preview.expect("a preview picture");
        let picture = Preview::of(&preview, settings).unwrap();
        assert_eq!((picture.width, picture.height), (1280, 720));
        let mut rgba = vec![0; picture.width * picture.height * 4];
        picture.fill(&mut rgba).unwrap();
        assert!(rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255));
        let mut sample = None;
        while sample.is_none() && Instant::now() < deadline {
            sample = capture.frames.try_pull_sample(wait);
        }
        let mut encoder = encoder(settings, settings.bit_rate()).unwrap();
        let (data, keyframe) = encode_i420(
            &sample.expect("a raw picture"),
            settings,
            &mut encoder,
            true,
        )
        .unwrap();
        assert!(keyframe && crate::video_codec::is_keyframe(&data));
        let mut decoder = openh264::decoder::Decoder::new().unwrap();
        let picture = decoder
            .decode(&crate::video_sps::normalize(&data).unwrap())
            .unwrap()
            .unwrap();
        use openh264::formats::YUVSource;
        assert_eq!(picture.dimensions(), (1280, 720));
    }

    /// A portal that only offers DMA-BUF stops its stream when the first attempt cannot
    /// negotiate, so COSMIC has to start with the vendor's copy-based encoder; other
    /// desktops keep the zero-copy order that costs less CPU.
    #[test]
    fn the_first_attempt_matches_the_gpu() {
        assert_eq!(Mode::order(Gpu::Va, true)[0], Mode::VaCopy);
        assert_eq!(Mode::order(Gpu::Nvidia, true)[0], Mode::NvidiaCopy);
        assert_eq!(Mode::order(Gpu::Other, true)[0], Mode::VaCopy);
        assert_eq!(Mode::order(Gpu::Va, false)[0], Mode::Va);
        for copy_first in [true, false] {
            for gpu in [Gpu::Va, Gpu::Nvidia, Gpu::Other] {
                let order = Mode::order(gpu, copy_first);
                assert_eq!(order.last(), Some(&Mode::Software), "{gpu:?}");
                for mode in Mode::ALL {
                    assert!(order.contains(&mode), "{mode:?} missing for {gpu:?}");
                }
            }
        }
    }

    /// The logged Hyprland format had no pixel aspect, and pipewiresrc's fixation of the
    /// downstream range produced 1/2147483647.
    #[test]
    fn portal_format_without_pixel_aspect_fixates_square_pixels() {
        gst::init().unwrap();
        let source = gst::ElementFactory::make("videotestsrc")
            .property("is-live", true)
            .build()
            .unwrap();
        let _capture = capture(source.clone(), false);
        let pad = source.static_pad("src").unwrap();
        let format =
            "video/x-raw,format=BGRA,width=2560,height=1440,framerate=0/1,max-framerate=120/1";
        let mut caps = gst::Caps::from_str(format)
            .unwrap()
            .intersect_with_mode(&pad.peer_query_caps(None), gst::CapsIntersectMode::First);
        caps.fixate();
        assert_eq!(
            caps.structure(0)
                .unwrap()
                .get::<gst::Fraction>("pixel-aspect-ratio")
                .unwrap(),
            gst::Fraction::new(1, 1)
        );
        let cropped = gst::Caps::from_str(&format!("{format},pixel-aspect-ratio=4/3")).unwrap();
        assert!(pad.peer_query_accept_caps(&cropped));
    }
}

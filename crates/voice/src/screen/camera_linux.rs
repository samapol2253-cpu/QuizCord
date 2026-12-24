// RustCord addition (not from Serein); MIT OR Apache-2.0 like the rest of the crate.
//! Webcams on Linux: Video4Linux devices, found and read through GStreamer (its Good
//! plugins). A camera is one more source for the pipeline that captures screens
//! (`gstreamer_linux.rs`), so scaling, the preview and the encoders are shared with Go Live.
use ::gstreamer as gst;
use gst::prelude::*;
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const NO_GSTREAMER: &str = "Cameras need GStreamer, which couldn't start";
const NO_PLUGIN: &str =
    "Cameras need GStreamer's Good plugins (gst-plugins-good or gstreamer1.0-plugins-good)";
pub(super) const OPEN_FAILED: &str = "The camera could not be opened; another app may be using it";
const NOT_FOUND: &str = "The selected camera is not connected";
pub(super) const NO_PICTURE: &str = "The camera sent no picture";
pub(super) const STOPPED: &str = "The camera stopped; it may have been unplugged";
pub(super) const NO_ENCODER: &str = "No video encoder could start; check GStreamer's plugins";

/// Sizes a camera delivers at fewer pictures a second than this are passed over for smaller,
/// smoother ones (a USB 2 webcam lists 720p uncompressed at 5 or 10).
const SMOOTH: f64 = 24.0;

/// A connected camera. `id` is derived from its name and the port it is plugged into, so it
/// stays the same across restarts, whatever number its `/dev/video*` gets.
pub(crate) struct Device {
    pub id: u64,
    pub name: String,
}

/// What a camera is asked for: a picture size and rate it lists itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Format {
    width: i32,
    height: i32,
    /// 0/1 when the camera doesn't say.
    rate: gst::Fraction,
    /// Motion JPEG, to be decoded; otherwise uncompressed in any pixel format.
    jpeg: bool,
}

/// A camera that is connected now, and how it will be read.
pub(super) struct Found {
    id: u64,
    name: String,
    path: String,
    format: Format,
}

/// A camera's end of the capture pipeline.
pub(super) struct Source {
    pub element: gst::Element,
    /// Set once the camera has sent a picture: before that its failures mean it couldn't be
    /// opened, afterwards that it went away.
    pub delivered: Arc<AtomicBool>,
}

/// Connected cameras, in the order of their device numbers.
pub(crate) fn devices() -> Result<Vec<Device>, &'static str> {
    Ok(connected((1280, 720))?
        .into_iter()
        .map(|found| Device {
            id: found.id,
            name: found.name,
        })
        .collect())
}

/// The picture size `id` will deliver for a wanted size (see [`best_format`]).
pub(crate) fn size(id: u64, want: (u32, u32)) -> Result<(u32, u32), &'static str> {
    let Format { width, height, .. } = find(id, want)?.format;
    Ok((width.unsigned_abs(), height.unsigned_abs()))
}

pub(super) fn find(id: u64, want: (u32, u32)) -> Result<Found, &'static str> {
    connected(want)?
        .into_iter()
        .find(|found| found.id == id)
        .ok_or(NOT_FOUND)
}

/// Every Video4Linux device with a picture RustCord can read. Asked of GStreamer's V4L2
/// provider rather than its device monitor, which on PipeWire desktops lists screens being
/// shared as cameras too.
fn connected(want: (u32, u32)) -> Result<Vec<Found>, &'static str> {
    gst::init().map_err(|_| NO_GSTREAMER)?;
    let provider = gst::DeviceProviderFactory::by_name("v4l2deviceprovider").ok_or(NO_PLUGIN)?;
    let mut listed: Vec<(String, String, String, Format)> = provider
        .devices()
        .iter()
        // The provider lists outputs too, such as OBS's virtual camera while it is stopped.
        .filter(|device| device.has_classes("Source"))
        .filter_map(|device| {
            let properties = device.properties()?;
            let text = |name: &str| properties.get::<String>(name).ok();
            let format = best_format(&device.caps()?, want)?;
            let name = device.display_name().to_string();
            let port = text("v4l2.device.bus_info").unwrap_or_default();
            Some((text("device.path")?, name, port, format))
        })
        .collect();
    // video2 before video10.
    listed.sort_by(|(a, ..), (b, ..)| (a.len(), a).cmp(&(b.len(), b)));
    // One device can offer two cameras under the same name (colour and infrared).
    let mut seen = HashMap::new();
    Ok(listed
        .into_iter()
        .map(|(path, name, port, format)| {
            let link = format!("{name}\n{port}");
            let earlier = seen.entry(link.clone()).or_insert(0u32);
            let id = super::camera_id(&match *earlier {
                0 => link,
                n => format!("{link}\n{n}"),
            });
            *earlier += 1;
            Found {
                id,
                name,
                path,
                format,
            }
        })
        .collect())
}

/// The camera's largest picture size that fits `want`, preferring sizes it delivers smoothly,
/// else its smallest: the pipeline scales into the stream's size either way. At the same size
/// an uncompressed picture saves decoding a JPEG.
fn best_format(caps: &gst::Caps, (want_width, want_height): (u32, u32)) -> Option<Format> {
    let want = (
        i32::try_from(want_width).ok()?,
        i32::try_from(want_height).ok()?,
    );
    let mut formats = Vec::new();
    for (structure, features) in caps.iter_with_features() {
        let jpeg = match structure.name().as_str() {
            "video/x-raw" => false,
            "image/jpeg" => true,
            _ => continue,
        };
        // Not the GPU buffers some cameras also offer.
        if !features.is_empty() && !features.contains(gst::CAPS_FEATURE_MEMORY_SYSTEM_MEMORY) {
            continue;
        }
        let (Ok(widths), Ok(heights)) = (structure.value("width"), structure.value("height"))
        else {
            continue;
        };
        let rate = structure
            .value("framerate")
            .ok()
            .and_then(best_rate)
            .unwrap_or(gst::Fraction::new(0, 1));
        for width in lengths(widths, want.0) {
            for height in lengths(heights, want.1) {
                if width >= 2 && height >= 2 {
                    formats.push(Format {
                        width,
                        height,
                        rate,
                        jpeg,
                    });
                }
            }
        }
    }
    let area = |format: &Format| i64::from(format.width) * i64::from(format.height);
    let smooth = |format: &Format| per_second(format.rate) >= SMOOTH;
    formats
        .iter()
        .filter(|format| format.width <= want.0 && format.height <= want.1)
        .max_by_key(|format| (smooth(format), area(format), !format.jpeg))
        .or_else(|| {
            formats
                .iter()
                .min_by_key(|format| (area(format), !smooth(format), format.jpeg))
        })
        .copied()
}

/// The widths (or heights) a caps field allows; of a range, the one nearest `want`.
fn lengths(value: &gst::glib::SendValue, want: i32) -> Vec<i32> {
    if let Ok(length) = value.get::<i32>() {
        vec![length]
    } else if let Ok(range) = value.get::<gst::IntRange<i32>>() {
        let (min, step) = (range.min(), range.step().max(1));
        let nearest = want.clamp(min, range.max());
        vec![min + (nearest - min) / step * step]
    } else if let Ok(list) = value.get::<gst::List>() {
        list.iter().flat_map(|value| lengths(value, want)).collect()
    } else {
        Vec::new()
    }
}

/// The slowest rate that still makes 30 pictures a second, else the fastest one.
fn best_rate(value: &gst::glib::SendValue) -> Option<gst::Fraction> {
    /// 29.97 counts as 30.
    const FULL: f64 = 29.0;
    if let Ok(rate) = value.get::<gst::Fraction>() {
        Some(rate)
    } else if let Ok(range) = value.get::<gst::FractionRange>() {
        Some(gst::Fraction::new(30, 1).clamp(range.min(), range.max()))
    } else if let Ok(list) = value.get::<gst::List>() {
        list.iter().filter_map(best_rate).reduce(|best, rate| {
            let full = |rate| per_second(rate) >= FULL;
            match (full(best), full(rate)) {
                (true, true) => best.min(rate),
                (true, false) => best,
                (false, true) => rate,
                (false, false) => best.max(rate),
            }
        })
    } else {
        None
    }
}

fn per_second(rate: gst::Fraction) -> f64 {
    f64::from(rate.numer()) / f64::from(rate.denom())
}

impl Found {
    /// A new source reading this camera, for a pipeline at `fps` pictures a second. A camera
    /// that can't be opened at all says so here, not as an encoder that failed.
    pub(super) fn source(&self, fps: u32) -> Result<Source, &'static str> {
        let element = source_bin("v4l2src name=camera", self.format, fps)?;
        let camera = element.by_name("camera").ok_or(NO_PLUGIN)?;
        camera.set_property("device", &self.path);
        let opened = camera.set_state(gst::State::Ready);
        let _ = camera.set_state(gst::State::Null);
        opened.map_err(|_| OPEN_FAILED)?;
        let delivered = Arc::new(AtomicBool::new(false));
        let arrived = delivered.clone();
        camera.static_pad("src").ok_or(NO_PLUGIN)?.add_probe(
            gst::PadProbeType::BUFFER,
            move |_, _| {
                arrived.store(true, Ordering::Release);
                gst::PadProbeReturn::Remove
            },
        );
        Ok(Source {
            element: element.upcast(),
            delivered,
        })
    }

    /// For the log: what is read, not which camera.
    pub(super) fn describe(&self) -> String {
        let Format {
            width,
            height,
            rate,
            jpeg,
        } = self.format;
        format!(
            "{width}x{height} at {:.0} fps, {}",
            per_second(rate),
            if jpeg { "Motion JPEG" } else { "uncompressed" }
        )
    }
}

/// `source` held to `format`, decoded, and at no fewer than `fps` pictures a second on paper:
/// the pipeline only drops pictures, and refuses a source that lists a lower rate.
fn source_bin(source: &str, format: Format, fps: u32) -> Result<gst::Bin, &'static str> {
    let Format {
        width,
        height,
        rate,
        jpeg,
    } = format;
    let kind = if jpeg { "image/jpeg" } else { "video/x-raw" };
    let decode = if jpeg { " ! jpegdec" } else { "" };
    let repeat = if rate.numer() > 0 && per_second(rate) < f64::from(fps) {
        format!(
            " ! videorate skip-to-first=true ! capsfilter caps=\"video/x-raw,framerate={fps}/1\""
        )
    } else {
        String::new()
    };
    gst::parse::bin_from_description(
        &format!(
            "{source} ! capsfilter caps=\"{kind},width={width},height={height},framerate={}/{}\"{decode}{repeat}",
            rate.numer(),
            rate.denom()
        ),
        true,
    )
    .map_err(|_| NO_PLUGIN)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::{
        Settings, SourceId, encoder,
        gstreamer::{Capture, Mode, Preview, encode_i420},
    };
    use std::{
        str::FromStr,
        time::{Duration, Instant},
    };

    fn best(caps: &str) -> Option<(i32, i32, f64, bool)> {
        gst::init().unwrap();
        best_format(&gst::Caps::from_str(caps).unwrap(), (1280, 720)).map(|format| {
            let rate = (per_second(format.rate) * 100.0).round() / 100.0;
            (format.width, format.height, rate, format.jpeg)
        })
    }

    #[test]
    fn the_largest_smooth_size_that_fits_is_chosen() {
        // A USB 2 webcam: 720p only moves as Motion JPEG.
        let webcam = "video/x-raw,format=YUY2,width=1280,height=720,framerate={10/1,5/1}; \
            video/x-raw,format=YUY2,width=640,height=480,framerate={30/1,15/1}; \
            image/jpeg,width=1920,height=1080,framerate=30/1; \
            image/jpeg,width=1280,height=720,framerate={60/1,30/1,15/1}";
        assert_eq!(best(webcam), Some((1280, 720, 30.0, true)));
        // At the same size, the picture that needs no decoding.
        let both = "image/jpeg,width=1280,height=720,framerate=30/1; \
            video/x-raw,format=NV12,width=1280,height=720,framerate=30000/1001";
        assert_eq!(best(both), Some((1280, 720, 29.97, false)));
        // PAL rates count as smooth.
        let pal = "video/x-raw,width=160,height=120,framerate=30/1; \
            video/x-raw,width=720,height=576,framerate=25/1";
        assert_eq!(best(pal), Some((720, 576, 25.0, false)));
    }

    #[test]
    fn virtual_and_unusual_cameras_are_read_too() {
        // Larger than wanted (OBS's virtual camera), also offered as a GPU buffer.
        let obs = "video/x-raw(memory:DMABuf),format=DMA_DRM,drm-format=YUYV,width=1920,height=1080,framerate=48/1; \
            video/x-raw,format=YUY2,width=1920,height=1080,framerate=48/1";
        assert_eq!(best(obs), Some((1920, 1080, 48.0, false)));
        let range = "video/x-raw,width=[2,8192,2],height=[1,8192],framerate=[0/1,1000/1]";
        assert_eq!(best(range), Some((1280, 720, 30.0, false)));
        // No rate listed.
        assert_eq!(
            best("video/x-raw,width=640,height=480"),
            Some((640, 480, 0.0, false))
        );
        // Nothing RustCord can read.
        assert_eq!(best("video/x-h264,width=1280,height=720"), None);
        assert_eq!(
            best("video/x-raw(memory:DMABuf),width=640,height=480"),
            None
        );
    }

    fn capture(source: &str, format: Format, settings: Settings) -> (Capture, gst::Element) {
        let source: gst::Element = source_bin(source, format, settings.fps).unwrap().upcast();
        let capture = Capture::new(
            settings,
            Mode::Software,
            settings.bit_rate(),
            source.clone(),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(true)),
            Arc::new(AtomicBool::new(true)),
            || true,
        )
        .unwrap();
        (capture, source)
    }

    fn settings(size: (u32, u32)) -> Settings {
        let quality = crate::StreamQuality {
            max_height: 720,
            fps: 30,
        };
        Settings::new(SourceId::Camera(1), size, quality, false).unwrap()
    }

    /// The colour viewers see for a white picture, and the luma sent for it.
    fn white_through(source: &str, format: Format) -> ((usize, usize), [u8; 4], u8) {
        use openh264::formats::YUVSource;
        let settings = settings((format.width.unsigned_abs(), format.height.unsigned_abs()));
        let (capture, _source) = capture(source, format, settings);
        let wait = gst::ClockTime::from_seconds(10);
        let sample = capture.preview.try_pull_sample(wait).expect("a preview");
        let preview = Preview::of(&sample, settings).unwrap();
        let mut rgba = vec![0; preview.width * preview.height * 4];
        preview.fill(&mut rgba).unwrap();
        let sample = capture.frames.try_pull_sample(wait).expect("a picture");
        let mut encoder = encoder(settings, settings.bit_rate()).unwrap();
        let (data, keyframe) = encode_i420(&sample, settings, &mut encoder, true).unwrap();
        assert!(keyframe);
        let mut decoder = openh264::decoder::Decoder::new().unwrap();
        let picture = decoder
            .decode(&crate::video_sps::normalize(&data).unwrap())
            .unwrap()
            .unwrap();
        let middle = picture.strides().0 * (picture.dimensions().1 / 2);
        (
            picture.dimensions(),
            rgba[..4].try_into().unwrap(),
            picture.y()[middle + picture.dimensions().0 / 2],
        )
    }

    #[test]
    fn a_camera_becomes_decodable_video_at_the_streams_size() {
        gst::init().unwrap();
        // As OBS's virtual camera sends it: larger, and faster than it is sent on.
        let format = Format {
            width: 1920,
            height: 1080,
            rate: gst::Fraction::new(48, 1),
            jpeg: false,
        };
        let (size, shown, luma) = white_through("videotestsrc is-live=true pattern=white", format);
        assert_eq!(size, (1280, 720));
        assert!(shown.iter().all(|&value| value >= 252), "{shown:?}");
        assert!(luma.abs_diff(235) <= 2, "{luma}");
    }

    /// Motion JPEG is full range, and some cameras are slower than the stream.
    #[test]
    fn a_slow_motion_jpeg_camera_keeps_its_colours() {
        gst::init().unwrap();
        if ["jpegenc", "jpegdec"]
            .iter()
            .any(|name| gst::ElementFactory::find(name).is_none())
        {
            eprintln!("GStreamer's Good plugins aren't installed: not tested");
            return;
        }
        let format = Format {
            width: 640,
            height: 480,
            rate: gst::Fraction::new(15, 1),
            jpeg: true,
        };
        let source = "videotestsrc is-live=true pattern=white ! video/x-raw,format=RGB ! videoconvert ! video/x-raw,format=I420,colorimetry=1:4:0:0 ! jpegenc";
        let (size, shown, luma) = white_through(source, format);
        assert_eq!(size, (640, 480));
        // (JPEG itself rounds white by a level or two.)
        assert!(shown.iter().all(|&value| value >= 250), "{shown:?}");
        assert!(luma.abs_diff(235) <= 2, "{luma}");
    }

    /// A busy or unplugged camera is told from an encoder that refuses its pictures.
    #[test]
    fn only_the_cameras_own_errors_count_as_the_cameras() {
        gst::init().unwrap();
        let format = Format {
            width: 640,
            height: 480,
            rate: gst::Fraction::new(30, 1),
            jpeg: false,
        };
        let failed = |capture: &Capture| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !capture.failed() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(capture.failed());
            capture.source_failed()
        };
        let source = "videotestsrc name=camera is-live=true";
        let (running, element) = capture(source, format, settings((640, 480)));
        let camera = element
            .downcast::<gst::Bin>()
            .unwrap()
            .by_name("camera")
            .unwrap();
        assert!(!running.failed());
        gst::element_error!(camera, gst::StreamError::Failed, ["not negotiated"]);
        assert!(!failed(&running));
        gst::element_error!(camera, gst::ResourceError::Busy, ["busy"]);
        assert!(failed(&running));
    }

    #[test]
    fn an_absent_camera_is_not_found() {
        // Without the plugin there is nothing to look with.
        assert!(matches!(
            find(1, (1280, 720)).err(),
            Some(NOT_FOUND | NO_PLUGIN)
        ));
    }

    /// The first connected camera without Discord (run by hand):
    /// `cargo test -p voice --lib --release -- --ignored --nocapture linux_camera`
    /// Opens it as the application does, encodes as if a call were secure, decodes what would
    /// be sent, and reports the encoder, size and rate. No picture is shown or kept.
    #[test]
    #[ignore]
    fn linux_camera_sends_decodable_video() {
        let listed = crate::cameras();
        eprintln!("cameras: {listed:?}");
        let device = &listed.first().expect("a camera").id;
        let opened = Instant::now();
        let camera = crate::Camera::open(device, || {}).unwrap();
        while camera.preview().is_none() {
            assert_eq!(camera.failure(), None);
            assert!(opened.elapsed() < Duration::from_secs(20), "no preview");
            std::thread::sleep(Duration::from_millis(5));
        }
        let preview = camera.preview().map(|frame| (frame.width, frame.height));
        eprintln!("first preview after {:?}: {preview:?}", opened.elapsed());
        let mut video = camera.video.lock().unwrap().take().unwrap();
        video.ready.store(true, Ordering::Release);
        let mut decoder = openh264::decoder::Decoder::new().unwrap();
        let (mut frames, mut keyframes, mut bytes, mut decoded) = (0, 0, 0, None);
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(6) {
            let Ok(frame) = video.frames.try_recv() else {
                assert_eq!(camera.failure(), None);
                std::thread::sleep(Duration::from_millis(2));
                continue;
            };
            frames += 1;
            keyframes += usize::from(frame.keyframe);
            bytes += frame.data.len();
            let normalized = crate::video_sps::normalize(&frame.data).unwrap();
            if let Some(picture) = decoder.decode(&normalized).unwrap() {
                use openh264::formats::YUVSource;
                decoded = Some(picture.dimensions());
            }
        }
        let stats = camera.stats();
        let seconds = started.elapsed().as_secs_f64();
        eprintln!(
            "{}: {}x{}, {:.1} fps, {:.2} Mbit/s, {keyframes} keyframes; decoded {decoded:?}",
            stats.engine,
            stats.width,
            stats.height,
            frames as f64 / seconds,
            bytes as f64 * 8.0 / seconds / 1e6,
        );
        assert!(keyframes >= 1, "no keyframe was sent");
        assert_eq!(decoded, Some((stats.width as usize, stats.height as usize)));
    }
}

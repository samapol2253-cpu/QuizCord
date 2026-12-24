// RustCord addition (not from Serein); MIT OR Apache-2.0 like the rest of the crate.
//! Experimental webcam capture on macOS: an AVFoundation capture session whose video
//! output hands over top-down BGRA pictures, fed into the same queue as on Windows so the
//! encoder, preview and pacing are shared. Off until Settings → Experimental turns it on.
// FFI: the AVFoundation and Core Video calls are unsafe, each block states what it relies on.
#![allow(unsafe_code)]

use super::{MAX_RAW_BYTES, RawFrame};
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::{
    AnyThread, DefinedClass, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceDiscoverySession,
    AVCaptureDeviceFormat, AVCaptureDeviceInput, AVCaptureDevicePosition, AVCaptureDeviceType,
    AVCaptureDeviceTypeBuiltInWideAngleCamera, AVCaptureDeviceWasDisconnectedNotification,
    AVCaptureOutput, AVCaptureSession, AVCaptureSessionRuntimeErrorNotification,
    AVCaptureVideoDataOutput, AVCaptureVideoDataOutputSampleBufferDelegate, AVMediaTypeVideo,
};
use objc2_core_media::{CMSampleBuffer, CMVideoFormatDescriptionGetDimensions};
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight,
    CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelFormatType_32BGRA, kCVReturnSuccess,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSNotification, NSNotificationCenter, NSNumber,
    NSOperatingSystemVersion, NSProcessInfo, NSString,
};
use std::{
    ffi::{CStr, c_char, c_void},
    ptr::NonNull,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender, TrySendError},
    },
    time::Duration,
};

const UNAVAILABLE: &str = "Cameras are unavailable on this Mac";
pub(super) const OPEN_FAILED: &str = "The camera could not be opened; another app may be using it";
pub(super) const NOT_FOUND: &str = "The selected camera is not connected";
const DENIED: &str =
    "RustCord may not use the camera: allow it in System Settings → Privacy & Security → Camera";
/// Camera types macOS 14 added: USB cameras, an iPhone (Continuity Camera), and its Desk View.
const NEWER_TYPES: [&CStr; 3] = [
    c"AVCaptureDeviceTypeExternal",
    c"AVCaptureDeviceTypeContinuityCamera",
    c"AVCaptureDeviceTypeDeskViewCamera",
];

/// A connected camera. `id` is derived from AVFoundation's unique ID, which stays the same
/// across restarts (a USB camera's includes the port it is plugged into).
pub(crate) struct Device {
    pub id: u64,
    pub name: String,
}

pub(crate) struct Outputs {
    pub frames: SyncSender<RawFrame>,
    pub recycle: Receiver<Vec<u8>>,
    /// Set when the camera fails or is unplugged.
    pub stop: Arc<AtomicBool>,
    /// A picture the encoder has not taken yet; newer ones are skipped meanwhile.
    pub pending: Arc<AtomicBool>,
    /// The worker's cancellation.
    pub cancel: Arc<AtomicBool>,
}

/// Connected cameras: built-in, USB and Continuity Camera (an iPhone).
pub(crate) fn devices() -> Result<Vec<Device>, &'static str> {
    Ok(video_devices()?
        .iter()
        .map(|device| {
            // SAFETY: Plain property reads of a device AVFoundation listed.
            let (id, name) = unsafe { (device.uniqueID(), device.localizedName()) };
            Device {
                id: super::camera_id(&id.to_string()),
                name: name.to_string(),
            }
        })
        .collect())
}

/// The picture size `id` will deliver for a wanted size (see [`best_format`]).
pub(crate) fn size(id: u64, want: (u32, u32)) -> Result<(u32, u32), &'static str> {
    let device = find(id)?;
    Ok(best_format(&device, want).map_or(want, |(_, size)| size))
}

fn video_devices() -> Result<Retained<NSArray<AVCaptureDevice>>, &'static str> {
    // SAFETY: An immutable framework constant.
    let video = unsafe { AVMediaTypeVideo }.ok_or(UNAVAILABLE)?;
    if !at_least_macos_14() {
        // Before macOS 14 the discovery session can't name USB cameras without a type
        // Apple has since deprecated; this lists every video device on those versions.
        // SAFETY: A class method with a valid media type.
        #[allow(deprecated)]
        return Ok(unsafe { AVCaptureDevice::devicesWithMediaType(video) });
    }
    // SAFETY: An immutable framework constant (macOS 10.15+).
    let mut types = vec![unsafe { AVCaptureDeviceTypeBuiltInWideAngleCamera }];
    types.extend(NEWER_TYPES.into_iter().filter_map(device_type));
    let types = NSArray::from_slice(&types);
    // SAFETY: Device types AVFoundation defines on this version, a valid media type.
    let session = unsafe {
        AVCaptureDeviceDiscoverySession::discoverySessionWithDeviceTypes_mediaType_position(
            &types,
            Some(video),
            AVCaptureDevicePosition::Unspecified,
        )
    };
    // SAFETY: A property read.
    Ok(unsafe { session.devices() })
}

fn at_least_macos_14() -> bool {
    NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
        majorVersion: 14,
        minorVersion: 0,
        patchVersion: 0,
    })
}

/// A device type that macOS 14 added, looked up when RustCord runs: naming it directly
/// would keep RustCord from starting at all on macOS 11 to 13.
fn device_type(symbol: &CStr) -> Option<&'static AVCaptureDeviceType> {
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }
    /// Search every image the process has loaded (AVFoundation is linked).
    const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
    // SAFETY: The device types are `NSString *const` variables, so dlsym returns the
    // variable's address (or null when this macOS lacks it); their strings live for the
    // whole process.
    unsafe {
        let variable = dlsym(RTLD_DEFAULT, symbol.as_ptr()).cast::<*const AVCaptureDeviceType>();
        variable.as_ref().and_then(|string| string.as_ref())
    }
}

fn find(id: u64) -> Result<Retained<AVCaptureDevice>, &'static str> {
    video_devices()?
        .iter()
        // SAFETY: A property read.
        .find(|device| super::camera_id(&unsafe { device.uniqueID() }.to_string()) == id)
        .ok_or(NOT_FOUND)
}

/// A device format and its picture size.
type Format = (Retained<AVCaptureDeviceFormat>, (u32, u32));

/// The device's largest picture size that fits `want`, preferring sizes it delivers at
/// 30 pictures a second (a USB 2 webcam lists some uncompressed sizes at 5 or 10), else
/// its smallest: the encoder scales into the stream's size either way. Any pixel format
/// will do, the output converts to BGRA.
fn best_format(device: &AVCaptureDevice, (want_width, want_height): (u32, u32)) -> Option<Format> {
    // Ranked by (reaches 30 pictures a second, area).
    let mut fits: Option<((bool, u64), Format)> = None;
    let mut smallest: Option<Format> = None;
    let area = |(width, height): (u32, u32)| u64::from(width) * u64::from(height);
    // SAFETY: A property read.
    for format in unsafe { device.formats() } {
        // SAFETY: Video formats carry a video format description.
        let dimensions =
            unsafe { CMVideoFormatDescriptionGetDimensions(&format.formatDescription()) };
        let (Ok(width), Ok(height)) = (
            u32::try_from(dimensions.width),
            u32::try_from(dimensions.height),
        ) else {
            continue;
        };
        if width < 2 || height < 2 {
            continue;
        }
        let size = (width, height);
        // SAFETY: Property reads.
        let fast = unsafe { format.videoSupportedFrameRateRanges() }
            .iter()
            .any(|range| unsafe { range.maxFrameRate() } >= 29.0);
        let rank = (fast, area(size));
        if width <= want_width
            && height <= want_height
            && fits.as_ref().is_none_or(|(best, _)| rank > *best)
        {
            fits = Some((rank, (format.clone(), size)));
        }
        if smallest
            .as_ref()
            .is_none_or(|(_, best)| area(size) < area(*best))
        {
            smallest = Some((format, size));
        }
    }
    fits.map(|(_, format)| format).or(smallest)
}

/// Camera access: asks the first time (macOS shows its own question), and waits for the
/// answer while the camera is still wanted.
fn authorize(cancel: &AtomicBool) -> Result<(), &'static str> {
    // SAFETY: An immutable framework constant.
    let video = unsafe { AVMediaTypeVideo }.ok_or(UNAVAILABLE)?;
    // SAFETY: A class method with a valid media type.
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(video) } {
        AVAuthorizationStatus::Authorized => Ok(()),
        AVAuthorizationStatus::NotDetermined => {
            let (answered, answer) = std::sync::mpsc::sync_channel(1);
            let handler = RcBlock::new(move |granted: Bool| {
                let _ = answered.try_send(granted.as_bool());
            });
            // SAFETY: A valid media type; AVFoundation copies the block.
            unsafe {
                AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &handler)
            };
            loop {
                match answer.recv_timeout(Duration::from_millis(200)) {
                    Ok(true) => return Ok(()),
                    Ok(false) => return Err(DENIED),
                    Err(_) if cancel.load(Ordering::Acquire) => return Err(DENIED),
                    Err(_) => {}
                }
            }
        }
        _ => Err(DENIED),
    }
}

/// What the capture queue needs to hand pictures over.
struct Delivery {
    frames: SyncSender<RawFrame>,
    recycle: Mutex<Receiver<Vec<u8>>>,
    stop: Arc<AtomicBool>,
    pending: Arc<AtomicBool>,
}

impl Delivery {
    fn deliver(&self, sample: &CMSampleBuffer) {
        if self.stop.load(Ordering::Acquire) || self.pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let mut data = self
            .recycle
            .lock()
            .ok()
            .and_then(|recycle| recycle.try_recv().ok())
            .unwrap_or_default();
        // SAFETY: AVFoundation's sample for the duration of the callback.
        let Some((width, height)) = (unsafe { copy(sample, &mut data) }) else {
            self.pending.store(false, Ordering::Release);
            return;
        };
        let frame = RawFrame {
            width,
            height,
            stride: width as usize * 4,
            data,
        };
        match self.frames.try_send(frame) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => {}
            Err(TrySendError::Full(_)) => self.pending.store(false, Ordering::Release),
        }
    }
}

/// Copy the sample's BGRA picture into `data` without its row padding.
///
/// # Safety
/// `sample` must be a valid sample buffer for the duration of the call.
unsafe fn copy(sample: &CMSampleBuffer, data: &mut Vec<u8>) -> Option<(u32, u32)> {
    // SAFETY: The caller's sample.
    let image = unsafe { sample.image_buffer() }?;
    if CVPixelBufferGetPixelFormatType(&image) != kCVPixelFormatType_32BGRA {
        return None;
    }
    // SAFETY: A pixel buffer AVFoundation handed over; unlocked below.
    if unsafe { CVPixelBufferLockBaseAddress(&image, CVPixelBufferLockFlags::ReadOnly) }
        != kCVReturnSuccess
    {
        return None;
    }
    let (width, height) = (
        CVPixelBufferGetWidth(&image),
        CVPixelBufferGetHeight(&image),
    );
    let (stride, base) = (
        CVPixelBufferGetBytesPerRow(&image),
        CVPixelBufferGetBaseAddress(&image),
    );
    let row = width * 4;
    let size = u32::try_from(width).ok().zip(u32::try_from(height).ok());
    let usable = !base.is_null()
        && width >= 2
        && height >= 2
        && stride >= row
        && row * height <= MAX_RAW_BYTES
        && size.is_some();
    if usable {
        // SAFETY: While locked, the base address holds `height` rows `stride` bytes apart,
        // the last one at least `row` bytes long.
        let source =
            unsafe { std::slice::from_raw_parts(base.cast::<u8>(), stride * (height - 1) + row) };
        data.resize(row * height, 0);
        for (target, source) in data.chunks_exact_mut(row).zip(source.chunks(stride)) {
            target.copy_from_slice(&source[..row]);
        }
    }
    // SAFETY: Locked above with the same flags.
    unsafe { CVPixelBufferUnlockBaseAddress(&image, CVPixelBufferLockFlags::ReadOnly) };
    size.filter(|_| usable)
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and `FrameSink` has no Drop.
    #[unsafe(super(NSObject))]
    #[name = "RustCordCameraFrames"]
    #[ivars = Delivery]
    struct FrameSink;

    unsafe impl NSObjectProtocol for FrameSink {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for FrameSink {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn did_output(
            &self,
            _output: &AVCaptureOutput,
            sample: &CMSampleBuffer,
            _connection: &AVCaptureConnection,
        ) {
            self.ivars().deliver(sample);
        }
    }
);

impl FrameSink {
    fn new(delivery: Delivery) -> Retained<Self> {
        let this = Self::alloc().set_ivars(delivery);
        // SAFETY: NSObject's designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

/// Sets `stop` when the camera is unplugged or the session fails, so the call says why
/// the picture ended. Unregisters itself when dropped.
struct Watch {
    observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

impl Watch {
    fn new(device: &AVCaptureDevice, session: &AVCaptureSession, stop: &Arc<AtomicBool>) -> Self {
        let center = NSNotificationCenter::defaultCenter();
        // SAFETY: Immutable framework constants.
        let events: [(&NSString, &AnyObject); 2] = unsafe {
            [
                (AVCaptureDeviceWasDisconnectedNotification, device),
                (AVCaptureSessionRuntimeErrorNotification, session),
            ]
        };
        let observers = events
            .into_iter()
            .map(|(name, object)| {
                let stop = stop.clone();
                let handler = RcBlock::new(move |_: NonNull<NSNotification>| {
                    log::warn!("voice camera: the camera stopped (unplugged or failed)");
                    stop.store(true, Ordering::Release);
                });
                // SAFETY: A valid name and object; the center copies the block, and the
                // observer is removed in Drop.
                unsafe {
                    center.addObserverForName_object_queue_usingBlock(
                        Some(name),
                        Some(object),
                        None,
                        &handler,
                    )
                }
            })
            .collect();
        Self { observers }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let center = NSNotificationCenter::defaultCenter();
        for observer in &self.observers {
            // SAFETY: An observer this center returned.
            unsafe { center.removeObserver(observer.as_ref()) };
        }
    }
}

/// A running camera. Dropping it stops the session and releases the device.
pub(crate) struct Camera {
    session: Retained<AVCaptureSession>,
    output: Retained<AVCaptureVideoDataOutput>,
    _sink: Retained<FrameSink>,
    _queue: DispatchRetained<DispatchQueue>,
    _watch: Watch,
}

impl Drop for Camera {
    fn drop(&mut self) {
        // SAFETY: The session and output this camera configured.
        unsafe {
            self.session.stopRunning();
            self.output.setSampleBufferDelegate_queue(None, None);
        }
        // A picture already being handed over finishes before the camera is gone.
        self._queue.exec_sync(|| {});
    }
}

impl Camera {
    /// Open the camera and start capturing. Returns once it runs (or failed to); the first
    /// time, after the person answers macOS's camera question.
    pub(crate) fn start(id: u64, want: (u32, u32), outputs: Outputs) -> Result<Self, &'static str> {
        let Outputs {
            frames,
            recycle,
            stop,
            pending,
            cancel,
        } = outputs;
        authorize(&cancel)?;
        let device = find(id)?;
        // SAFETY: A device AVFoundation listed.
        let input = unsafe { AVCaptureDeviceInput::deviceInputWithDevice_error(&device) }
            .map_err(|_| OPEN_FAILED)?;
        // SAFETY: Plain constructors.
        let (session, output) =
            unsafe { (AVCaptureSession::new(), AVCaptureVideoDataOutput::new()) };
        let queue = DispatchQueue::new("rustcord-camera", None);
        let sink = FrameSink::new(Delivery {
            frames,
            recycle: Mutex::new(recycle),
            stop: stop.clone(),
            pending,
        });
        // SAFETY: BGRA output settings; the sink and queue are kept alive by the camera; the
        // input and output are added only where the session accepts them.
        unsafe {
            // Toll-free bridged: a CFString is an NSString.
            let key = &*(kCVPixelBufferPixelFormatTypeKey as *const _ as *const NSString);
            let bgra = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
            let settings =
                NSDictionary::<NSString, AnyObject>::from_slices(&[key], &[&*bgra as &AnyObject]);
            output.setVideoSettings(Some(&settings));
            output.setAlwaysDiscardsLateVideoFrames(true);
            output.setSampleBufferDelegate_queue(
                Some(ProtocolObject::from_ref(&*sink)),
                Some(&queue),
            );
            session.beginConfiguration();
            let added = session.canAddInput(&input) && session.canAddOutput(&output);
            if added {
                session.addInput(&input);
                session.addOutput(&output);
            }
            session.commitConfiguration();
            if !added {
                return Err(OPEN_FAILED);
            }
        }
        // The picture size: set once the input is in the session, and kept locked while it
        // starts, or the session's preset would replace it.
        // SAFETY: A format from this device's own list.
        let locked = best_format(&device, want)
            .filter(|_| unsafe { device.lockForConfiguration() }.is_ok())
            .inspect(|(format, _)| unsafe { device.setActiveFormat(format) })
            .is_some();
        let watch = Watch::new(&device, &session, &stop);
        // SAFETY: A configured session; blocks until it runs (off the main thread).
        let running = unsafe {
            session.startRunning();
            if locked {
                device.unlockForConfiguration();
            }
            session.isRunning()
        };
        let camera = Self {
            session,
            output,
            _sink: sink,
            _queue: queue,
            _watch: watch,
        };
        if !running {
            return Err(OPEN_FAILED);
        }
        Ok(camera)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GitHub's Macs have no camera: this checks that listing runs, not what it finds.
    #[test]
    fn lists_cameras_and_finds_the_newer_types() {
        assert!(devices().is_ok());
        assert_eq!(size(1, (1280, 720)).err(), Some(NOT_FOUND));
        if at_least_macos_14() {
            for symbol in NEWER_TYPES {
                assert!(device_type(symbol).is_some(), "{symbol:?} is missing");
            }
        }
    }
}

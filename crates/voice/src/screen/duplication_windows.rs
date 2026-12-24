//! A whole screen through DXGI Desktop Duplication, for Windows 10.
//!
//! On Windows 10, Windows Graphics Capture draws a yellow border around a shared screen, and
//! nothing turns it off: `IsBorderRequired` arrived with Windows 11 (issue #208). Desktop
//! Duplication, which OBS's display capture also uses, draws no border. Where it can't be used
//! (a screen turned to portrait, a refusal), Windows Graphics Capture shares the screen as
//! before. Windows 11 keeps Windows Graphics Capture, which hides its border there.
#![allow(unsafe_code)]

use super::Flags;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::sync_channel,
};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::{
    Foundation::{E_ACCESSDENIED, HMODULE},
    Graphics::{
        Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
        Direct3D11::{
            D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
            D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
            D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
        },
        Dxgi::{
            Common::{
                DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_IDENTITY,
                DXGI_MODE_ROTATION_UNSPECIFIED, DXGI_SAMPLE_DESC,
            },
            CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT,
            DXGI_OUTDUPL_FRAME_INFO, IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication,
            IDXGIResource,
        },
        Gdi::HMONITOR,
    },
};
use windows::core::Interface;

/// How long one wait for a new picture lasts, so that a stop is noticed soon.
const WAIT_MS: u32 = 100;
/// The pause before opening the screen again after Windows took it away.
const REOPEN_DELAY: Duration = Duration::from_millis(250);

/// Why the screen can't be duplicated (now).
enum Error {
    /// Windows took it away for a moment: the display mode changed, or the secure desktop
    /// (a UAC prompt, Ctrl+Alt+Del) is up. It can be opened again.
    Lost,
    /// For good: the screen is gone or turned, or Windows refuses.
    Failed(&'static str),
}

/// Why a screen couldn't be duplicated, with the flags for Windows Graphics Capture.
pub(super) type Refused = (&'static str, Flags);

/// A screen being duplicated on a thread of its own; dropping it ends the thread.
pub(super) struct Duplication {
    quit: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Duplication {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Duplicate `monitor` into `flags`' frames. When it can't be, the flags come back with the
/// reason, for Windows Graphics Capture to use instead.
pub(super) fn start(monitor: HMONITOR, flags: Flags) -> Result<Duplication, Box<Refused>> {
    let quit = Arc::new(AtomicBool::new(false));
    let (opened, outcome) = sync_channel(1);
    let (hand_over, handed) = sync_channel::<Flags>(1);
    // (As a number: the handle only names the screen, and the thread must be sendable.)
    let screen_id = monitor.0 as usize;
    let thread_quit = quit.clone();
    // The screen is opened on the thread that uses it (Direct3D objects stay on one thread);
    // the flags follow once it's open, so a refusal leaves them here.
    let spawned = std::thread::Builder::new()
        .name("rustcord-screen-duplication".into())
        .spawn(move || {
            let monitor = HMONITOR(screen_id as *mut _);
            let screen = match Screen::open(monitor) {
                Ok(screen) => screen,
                Err(error) => {
                    let _ = opened.send(Err(error.reason()));
                    return;
                }
            };
            let _ = opened.send(Ok(()));
            if let Ok(mut flags) = handed.recv() {
                run(screen, monitor, &mut flags, &thread_quit);
            }
        });
    let Ok(thread) = spawned else {
        return Err(Box::new(("no thread could be started", flags)));
    };
    let refused = match outcome.recv() {
        Ok(Ok(())) => match hand_over.send(flags) {
            Ok(()) => {
                return Ok(Duplication {
                    quit,
                    thread: Some(thread),
                });
            }
            Err(returned) => ("the duplication thread ended", returned.0),
        },
        Ok(Err(reason)) => (reason, flags),
        Err(_) => ("the duplication thread ended", flags),
    };
    let _ = thread.join();
    Err(Box::new(refused))
}

impl Error {
    fn reason(&self) -> &'static str {
        match self {
            Error::Lost => "the screen is not available right now",
            Error::Failed(reason) => reason,
        }
    }
}

/// Hands on pictures until stopped, opening the screen again whenever Windows takes it away.
/// A screen that is gone for good ends the share, as Windows Graphics Capture does.
fn run(mut screen: Screen, monitor: HMONITOR, flags: &mut Flags, quit: &AtomicBool) {
    let stopped =
        |flags: &Flags| quit.load(Ordering::Acquire) || flags.stop.load(Ordering::Acquire);
    while !stopped(flags) {
        let error = match screen.next(flags) {
            Ok(sent) => {
                if sent && flags.once {
                    return;
                }
                continue;
            }
            Err(error) => error,
        };
        // A picture that didn't go out frees the encoder's slot for the next one.
        flags.pending.store(false, Ordering::Release);
        if let Error::Failed(reason) = error {
            log::warn!("Go Live: the screen can't be shared any more ({reason})");
            flags.stop.store(true, Ordering::Release);
            return;
        }
        loop {
            std::thread::sleep(REOPEN_DELAY);
            if stopped(flags) {
                return;
            }
            match Screen::open(monitor) {
                Ok(reopened) => {
                    screen = reopened;
                    break;
                }
                Err(Error::Lost) => {}
                Err(Error::Failed(reason)) => {
                    log::warn!("Go Live: the screen can't be shared any more ({reason})");
                    flags.stop.store(true, Ordering::Release);
                    return;
                }
            }
        }
    }
}

/// One screen's duplication and the Direct3D device it copies pictures with.
struct Screen {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
    /// A copy of the picture the processor can read, remade when the size changes.
    staging: Option<(ID3D11Texture2D, u32, u32)>,
}

impl Screen {
    fn open(monitor: HMONITOR) -> Result<Self, Error> {
        // SAFETY: DXGI and Direct3D 11 calls on interfaces this function holds; every out
        // pointer is a local of the type the call writes.
        unsafe {
            let factory: IDXGIFactory1 =
                CreateDXGIFactory1().map_err(|_| Error::Failed("DXGI is unavailable"))?;
            let mut adapter_index = 0;
            // Each graphics adapter's screens; the end of the list means the screen is gone.
            while let Ok(adapter) = factory.EnumAdapters1(adapter_index) {
                adapter_index += 1;
                let mut output_index = 0;
                while let Ok(output) = adapter.EnumOutputs(output_index) {
                    output_index += 1;
                    let Ok(desc) = output.GetDesc() else { continue };
                    if desc.Monitor != monitor {
                        continue;
                    }
                    // A turned screen's picture comes out unturned.
                    if desc.Rotation != DXGI_MODE_ROTATION_IDENTITY
                        && desc.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED
                    {
                        return Err(Error::Failed("the screen is turned"));
                    }
                    // On the adapter that drives the screen: Windows refuses any other.
                    let mut device = None;
                    let mut context = None;
                    D3D11CreateDevice(
                        &adapter,
                        D3D_DRIVER_TYPE_UNKNOWN,
                        HMODULE::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        None,
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut context),
                    )
                    .map_err(|_| Error::Failed("no Direct3D 11 device"))?;
                    let (Some(device), Some(context)) = (device, context) else {
                        return Err(Error::Failed("no Direct3D 11 device"));
                    };
                    let output: IDXGIOutput1 = output
                        .cast()
                        .map_err(|_| Error::Failed("Desktop Duplication is unavailable"))?;
                    let duplication = output.DuplicateOutput(&device).map_err(|error| {
                        // The secure desktop is up, or another switch is under way.
                        if error.code() == E_ACCESSDENIED || error.code() == DXGI_ERROR_ACCESS_LOST
                        {
                            Error::Lost
                        } else {
                            Error::Failed("Windows refused to duplicate the screen")
                        }
                    })?;
                    return Ok(Self {
                        device,
                        context,
                        duplication,
                        staging: None,
                    });
                }
            }
            Err(Error::Failed("the screen is gone"))
        }
    }

    /// Waits a moment for a new picture and hands it on when a frame is due. `true` once a
    /// frame went out.
    fn next(&mut self, flags: &mut Flags) -> Result<bool, Error> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        // SAFETY: both out pointers are locals of the types the call writes.
        match unsafe {
            self.duplication
                .AcquireNextFrame(WAIT_MS, &mut info, &mut resource)
        } {
            Ok(()) => {}
            Err(error) if error.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
            Err(error) if error.code() == DXGI_ERROR_ACCESS_LOST => return Err(Error::Lost),
            Err(_) => return Err(Error::Failed("Windows stopped duplicating the screen")),
        }
        let copied = if flags.due() {
            self.copy(resource).map(Some)
        } else {
            Ok(None)
        };
        // SAFETY: a picture was acquired above; it goes back as soon as it is copied.
        let released = unsafe { self.duplication.ReleaseFrame() };
        let Some((staging, width, height)) = copied? else {
            return Ok(false);
        };
        if released.is_err() {
            return Err(Error::Lost);
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: the staging texture is the processor-readable one made for this device.
        unsafe {
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        }
        .map_err(|_| Error::Lost)?;
        let stride = mapped.RowPitch as usize;
        // SAFETY: a mapped texture's memory holds `RowPitch` bytes for each of its rows, and
        // stays mapped until the Unmap below.
        let picture = unsafe {
            std::slice::from_raw_parts(mapped.pData.cast::<u8>(), stride * height as usize)
        };
        let delivered = flags.deliver(picture, stride, width, height);
        // SAFETY: mapped above.
        unsafe { self.context.Unmap(&staging, 0) };
        delivered.map(|()| true).map_err(Error::Failed)
    }

    /// Copies the acquired picture into the staging texture; its size comes with it.
    fn copy(
        &mut self,
        resource: Option<IDXGIResource>,
    ) -> Result<(ID3D11Texture2D, u32, u32), Error> {
        let picture: ID3D11Texture2D = resource
            .and_then(|resource| resource.cast().ok())
            .ok_or(Error::Lost)?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `desc` is the description type the call fills in.
        unsafe { picture.GetDesc(&mut desc) };
        // Desktop Duplication always hands out 8-bit BGRA, whatever the display mode.
        if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return Err(Error::Failed("the screen's picture format is not BGRA"));
        }
        let (width, height) = (desc.Width, desc.Height);
        let staging = match &self.staging {
            Some((texture, w, h)) if (*w, *h) == (width, height) => texture.clone(),
            _ => {
                let staging_desc = D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut texture = None;
                // SAFETY: a valid description and a local for the new texture.
                unsafe {
                    self.device
                        .CreateTexture2D(&staging_desc, None, Some(&mut texture))
                }
                .map_err(|_| Error::Failed("no memory for the screen's picture"))?;
                let texture = texture.ok_or(Error::Failed("no memory for the screen's picture"))?;
                self.staging = Some((texture.clone(), width, height));
                texture
            }
        };
        // SAFETY: two textures of the same size and format on this device.
        unsafe { self.context.CopyResource(&staging, &picture) };
        Ok((staging, width, height))
    }
}

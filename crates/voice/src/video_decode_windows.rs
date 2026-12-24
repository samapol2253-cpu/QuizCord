// RustCord's own (MIT OR Apache-2.0, like the rest of this crate). The transform handling
// follows Serein's `crates/platform/src/video/live_windows.rs` and `media_foundation.rs`
// (`dxgi_manager`) at a0e72cc, MIT OR Apache-2.0. See crates/voice/NOTICE.md.
//! Media Foundation H.264 decoding for watched Go Live streams.
//!
//! Microsoft's H.264 decoder transform (`CLSID_MSH264DecoderMFT`) runs in low-latency mode,
//! so every access unit of a B-frame-free WebRTC stream comes back as a picture at once,
//! with its own worker threads. When the GPU offers DXVA, a Direct3D 11 device makes it
//! decode in hardware; pictures are then copied into one reused staging texture and read
//! from there. Without a usable device the same transform decodes in software. Pictures are
//! handed out as borrowed NV12 planes, cropped to the display aperture, valid only for the
//! duration of the callback.
// Media Foundation and Direct3D are COM APIs: every call below goes through the `windows`
// crate's unsafe bindings. Each block states the invariant it relies on.
#![allow(unsafe_code)]

use crate::video_rgba::{Chroma, Planes};
use std::{marker::PhantomData, mem::ManuallyDrop, rc::Rc};
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::{
                D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAP_READ,
                D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
                ID3D11Multithread, ID3D11Texture2D,
            },
            Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC},
        },
        Media::MediaFoundation::*,
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            Variant::VARIANT,
        },
    },
    core::Interface,
};

const UNAVAILABLE: &str = "Media Foundation H.264 decoding is unavailable";
const FAILED: &str = "Media Foundation H.264 decoding failed";
/// Largest NV12 surface accepted from the transform: 4096x2304 with generous alignment.
const MAX_SURFACE_BYTES: usize = 4160 * 2368 * 3 / 2;
/// 100 ns units per picture at a nominal 60 fps; only monotonic timestamps matter.
const TICKS_PER_PICTURE: i64 = 166_667;
/// One access unit yields one picture in low-latency mode; a few more are tolerated.
const MAX_OUTPUTS_PER_INPUT: usize = 8;

/// COM and Media Foundation for the decoding thread, balanced in Drop on the same thread.
struct Runtime(PhantomData<Rc<()>>);
impl Runtime {
    fn open() -> Result<Self, &'static str> {
        // SAFETY: Called on the decoder's own thread; Drop balances both calls there.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(|_| UNAVAILABLE)?;
            if MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_err() {
                CoUninitialize();
                return Err(UNAVAILABLE);
            }
        }
        Ok(Self(PhantomData))
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        // SAFETY: Balances Runtime::open on this thread, after every COM field was released.
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

/// The Direct3D 11 device DXVA decodes on, and the context pictures are read back with.
struct Gpu {
    context: ID3D11DeviceContext,
    _manager: IMFDXGIDeviceManager,
    device: ID3D11Device,
}

/// The reused CPU-readable copy of the decoder's NV12 surface.
struct Staging {
    texture: ID3D11Texture2D,
    width: u32,
    height: u32,
}

/// The negotiated NV12 output: buffer size, row pitch of linear buffers, display crop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Format {
    width: u32,
    height: u32,
    stride: u32,
    crop: (u32, u32, u32, u32),
}

// Field order is drop order: the transform and every Direct3D object are released before
// the runtime shuts Media Foundation down.
pub(crate) struct Decoder {
    transform: IMFTransform,
    staging: Option<Staging>,
    gpu: Option<Gpu>,
    /// RustCord's reusable output sample when the transform does not allocate its own.
    own: Option<(IMFSample, u32)>,
    format: Option<Format>,
    provides_samples: bool,
    time: i64,
    hardware_output: bool,
    _runtime: Runtime,
}

impl Decoder {
    /// A decoder on this thread. `hardware` tries DXVA first; without it (or when the GPU
    /// path cannot be set up) the transform decodes in software.
    pub fn new(hardware: bool) -> Result<Self, &'static str> {
        let runtime = Runtime::open()?;
        // SAFETY: Plain COM calls on the thread that initialized the runtime; every
        // out-pointer refers to an initialized local.
        unsafe {
            let transform: IMFTransform =
                CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)
                    .map_err(|_| UNAVAILABLE)?;
            let attributes = transform.GetAttributes().map_err(|_| UNAVAILABLE)?;
            // One picture out per access unit, no reordering delay (MF_LOW_LATENCY is the
            // same GUID as CODECAPI_AVLowLatencyMode).
            let _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);
            if let Ok(codec) = transform.cast::<ICodecAPI>() {
                let _ = codec.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true));
                let threads = std::thread::available_parallelism()
                    .map_or(4, |count| count.get())
                    .clamp(2, 16) as u32;
                let _ = codec.SetValue(&CODECAPI_AVDecNumWorkerThreads, &VARIANT::from(threads));
            }
            let gpu = if hardware {
                enable_dxva(&transform, &attributes)
            } else {
                None
            };
            let input = MFCreateMediaType().map_err(|_| UNAVAILABLE)?;
            input
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|_| UNAVAILABLE)?;
            input
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)
                .map_err(|_| UNAVAILABLE)?;
            input
                .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(|_| UNAVAILABLE)?;
            transform
                .SetInputType(0, &input, 0)
                .map_err(|_| UNAVAILABLE)?;
            let mut decoder = Self {
                transform,
                staging: None,
                gpu,
                own: None,
                format: None,
                provides_samples: false,
                time: 0,
                hardware_output: false,
                _runtime: runtime,
            };
            decoder.negotiate().map_err(|_| UNAVAILABLE)?;
            decoder
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(|_| UNAVAILABLE)?;
            decoder
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
                .map_err(|_| UNAVAILABLE)?;
            Ok(decoder)
        }
    }

    /// Whether DXVA is set up (pictures may still come from software if the GPU rejects
    /// the stream; `hardware_output` tells).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn accelerated(&self) -> bool {
        self.gpu.is_some()
    }

    /// Whether the last picture came out of a GPU surface.
    pub fn hardware_output(&self) -> bool {
        self.hardware_output
    }

    /// Whether GPU pictures are read through RustCord's staging texture (not Media Foundation's
    /// slower fallback read-back).
    #[cfg(test)]
    pub fn staged(&self) -> bool {
        self.staging.is_some()
    }

    /// Decode one Annex-B access unit (SPS/PPS inline) and hand every released picture to
    /// `deliver`. An error from `deliver` stops decoding and is returned.
    pub fn decode(
        &mut self,
        access_unit: &[u8],
        keyframe: bool,
        deliver: &mut dyn FnMut(&Planes<'_>) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        if access_unit.is_empty() || access_unit.len() > crate::video_receive::MAX_FRAME_BYTES
        {
            return Err(FAILED);
        }
        // SAFETY: The sample owns a copy of the access unit; COM calls stay on this thread.
        unsafe {
            let sample = input_sample(access_unit, self.time, keyframe)?;
            self.time += TICKS_PER_PICTURE;
            match self.transform.ProcessInput(0, &sample, 0) {
                Ok(()) => {}
                Err(error) if error.code() == MF_E_NOTACCEPTING => {
                    self.drain(deliver)?;
                    self.transform
                        .ProcessInput(0, &sample, 0)
                        .map_err(|_| FAILED)?;
                }
                Err(_) => return Err(FAILED),
            }
        }
        self.drain(deliver)
    }

    /// Choose NV12 output and record its geometry. Called at creation and on every
    /// `MF_E_TRANSFORM_STREAM_CHANGE` (a new resolution).
    fn negotiate(&mut self) -> Result<(), &'static str> {
        // SAFETY: Media type enumeration on a live transform with bounded indices.
        unsafe {
            let mut chosen = None;
            for index in 0..64 {
                let Ok(candidate) = self.transform.GetOutputAvailableType(0, index) else {
                    break;
                };
                if candidate.GetGUID(&MF_MT_SUBTYPE).ok() == Some(MFVideoFormat_NV12) {
                    chosen = Some(candidate);
                    break;
                }
            }
            let chosen = chosen.ok_or(FAILED)?;
            self.transform
                .SetOutputType(0, &chosen, 0)
                .map_err(|_| FAILED)?;
            let current = self.transform.GetOutputCurrentType(0).map_err(|_| FAILED)?;
            let size = current.GetUINT64(&MF_MT_FRAME_SIZE).map_err(|_| FAILED)?;
            let (width, height) = ((size >> 32) as u32, size as u32);
            if width == 0
                || height == 0
                || (width as usize) * (height as usize) * 3 / 2 > MAX_SURFACE_BYTES
            {
                return Err(FAILED);
            }
            // A linear NV12 buffer's pitch; never negative (bottom-up) for YUV.
            let stride = current
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .ok()
                .filter(|stride| (*stride as i32) >= width as i32)
                .unwrap_or(width);
            let mut crop = (0, 0, width, height);
            for key in [MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_GEOMETRIC_APERTURE] {
                let mut bytes = [0_u8; std::mem::size_of::<MFVideoArea>()];
                let mut written = 0;
                if current
                    .GetBlob(&key, &mut bytes, Some(&mut written))
                    .is_ok()
                    && written as usize == bytes.len()
                {
                    // MFVideoArea holds only integers; the byte copy may be unaligned.
                    let area = std::ptr::read_unaligned(bytes.as_ptr().cast::<MFVideoArea>());
                    // 4:2:0 crops in two-sample steps; an odd origin is rounded down.
                    let (x, y) = (
                        (area.OffsetX.value.max(0) as u32) & !1,
                        (area.OffsetY.value.max(0) as u32) & !1,
                    );
                    let (w, h) = (area.Area.cx.max(0) as u32, area.Area.cy.max(0) as u32);
                    if w > 0 && h > 0 && x + w <= width && y + h <= height {
                        crop = (x, y, w, h);
                        break;
                    }
                }
            }
            let info = self.transform.GetOutputStreamInfo(0).map_err(|_| FAILED)?;
            self.provides_samples = info.dwFlags
                & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32
                    | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0 as u32)
                != 0;
            self.own = None;
            self.format = Some(Format {
                width,
                height,
                stride,
                crop,
            });
            Ok(())
        }
    }

    /// RustCord's output sample, reused while the transform asks for the same buffer size.
    fn output_sample(&mut self) -> Result<IMFSample, &'static str> {
        // SAFETY: Stream info and allocations on the owning thread; sizes are bounded.
        unsafe {
            let info = self.transform.GetOutputStreamInfo(0).map_err(|_| FAILED)?;
            if info.cbSize == 0 || info.cbSize as usize > MAX_SURFACE_BYTES {
                return Err(FAILED);
            }
            if let Some((sample, size)) = &self.own
                && *size == info.cbSize
            {
                // The transform writes from the buffer's current length onwards.
                let buffer = sample.GetBufferByIndex(0).map_err(|_| FAILED)?;
                buffer.SetCurrentLength(0).map_err(|_| FAILED)?;
                return Ok(sample.clone());
            }
            let buffer = if info.cbAlignment > 1 {
                MFCreateAlignedMemoryBuffer(info.cbSize, info.cbAlignment - 1)
            } else {
                MFCreateMemoryBuffer(info.cbSize)
            }
            .map_err(|_| FAILED)?;
            let sample = MFCreateSample().map_err(|_| FAILED)?;
            sample.AddBuffer(&buffer).map_err(|_| FAILED)?;
            self.own = Some((sample.clone(), info.cbSize));
            Ok(sample)
        }
    }

    /// Pull every available picture; a format change renegotiates and continues.
    fn drain(
        &mut self,
        deliver: &mut dyn FnMut(&Planes<'_>) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        let mut changes = 0;
        let mut pictures = 0;
        loop {
            let own = if self.provides_samples {
                None
            } else {
                Some(self.output_sample()?)
            };
            // SAFETY: The output struct is fully initialized. A sample the transform
            // provides is owned by RustCord after the call and released at the end of this
            // iteration; RustCord's own sample is only borrowed by the call.
            let sample = unsafe {
                let mut output = MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: ManuallyDrop::new(own.clone()),
                    dwStatus: 0,
                    pEvents: ManuallyDrop::new(None),
                };
                let mut status = 0;
                let result =
                    self.transform
                        .ProcessOutput(0, std::slice::from_mut(&mut output), &mut status);
                let provided = ManuallyDrop::into_inner(output.pSample);
                drop(ManuallyDrop::into_inner(output.pEvents));
                match result {
                    Ok(()) => provided.or(own),
                    Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                    Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        changes += 1;
                        if changes > 4 {
                            return Err(FAILED);
                        }
                        self.negotiate()?;
                        continue;
                    }
                    Err(_) => return Err(FAILED),
                }
            };
            let Some(sample) = sample else {
                return Ok(());
            };
            self.read(&sample, deliver)?;
            pictures += 1;
            if pictures >= MAX_OUTPUTS_PER_INPUT {
                return Ok(());
            }
        }
    }

    /// Hand one decoded sample to `deliver` as cropped NV12 planes.
    fn read(
        &mut self,
        sample: &IMFSample,
        deliver: &mut dyn FnMut(&Planes<'_>) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        let format = self.format.ok_or(FAILED)?;
        // SAFETY: Buffer access on the owning thread; every lock below is balanced.
        unsafe {
            let buffer = if sample.GetBufferCount().map_err(|_| FAILED)? == 1 {
                sample.GetBufferByIndex(0)
            } else {
                sample.ConvertToContiguousBuffer()
            }
            .map_err(|_| FAILED)?;
            if let Some(gpu) = &self.gpu
                && let Ok(surface) = buffer.cast::<IMFDXGIBuffer>()
            {
                self.hardware_output = true;
                if let Ok(result) = read_surface(gpu, &mut self.staging, &surface, format, deliver)
                {
                    return result;
                }
                // The staging copy could not be set up: Media Foundation's own read-back.
                self.staging = None;
            } else {
                self.hardware_output = false;
            }
            if let Ok(two_d) = buffer.cast::<IMF2DBuffer2>() {
                let mut scanline = std::ptr::null_mut();
                let mut pitch = 0;
                let mut start = std::ptr::null_mut();
                let mut length = 0;
                if two_d
                    .Lock2DSize(
                        MF2DBuffer_LockFlags_Read,
                        &mut scanline,
                        &mut pitch,
                        &mut start,
                        &mut length,
                    )
                    .is_ok()
                {
                    let surface = self.hardware_output;
                    let result = (|| {
                        if pitch <= 0 || scanline.is_null() || start.is_null() {
                            return Err(FAILED);
                        }
                        let offset = (scanline as usize)
                            .checked_sub(start as usize)
                            .ok_or(FAILED)?;
                        let available = (length as usize).checked_sub(offset).ok_or(FAILED)?;
                        let bytes = std::slice::from_raw_parts(scanline.cast_const(), available);
                        // A GPU surface may be taller than the frame (alignment): its luma
                        // plane height follows from the NV12 buffer size.
                        let rows = if surface {
                            available / pitch as usize * 2 / 3
                        } else {
                            format.height as usize
                        };
                        deliver_nv12(bytes, pitch as usize, rows, format, deliver)
                    })();
                    let _ = two_d.Unlock2D();
                    return result;
                }
            }
            let mut data = std::ptr::null_mut();
            let mut capacity = 0;
            let mut length = 0;
            buffer
                .Lock(&mut data, Some(&mut capacity), Some(&mut length))
                .map_err(|_| FAILED)?;
            let result = if data.is_null() || length > capacity {
                Err(FAILED)
            } else {
                let bytes = std::slice::from_raw_parts(data.cast_const(), length as usize);
                deliver_nv12(
                    bytes,
                    format.stride as usize,
                    format.height as usize,
                    format,
                    deliver,
                )
            };
            let _ = buffer.Unlock();
            result
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: Stop at once; queued pictures are disposable. Same thread as creation.
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
        }
    }
}

/// Try to give the transform a Direct3D 11 video device for DXVA. Any failure leaves the
/// decoder in software mode.
unsafe fn enable_dxva(transform: &IMFTransform, attributes: &IMFAttributes) -> Option<Gpu> {
    // SAFETY (whole function): COM/Direct3D calls on the decoder thread; out-pointers are
    // initialized locals.
    unsafe {
        if attributes.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) == 0 {
            return None;
        }
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .ok()?;
        let (device, context) = (device?, context?);
        // The transform's threads and this one share the immediate context.
        let _ = device
            .cast::<ID3D11Multithread>()
            .ok()?
            .SetMultithreadProtected(true);
        let mut token = 0;
        let mut manager: Option<IMFDXGIDeviceManager> = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager).ok()?;
        let manager = manager?;
        manager.ResetDevice(&device, token).ok()?;
        transform
            .ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)
            .ok()?;
        Some(Gpu {
            context,
            _manager: manager,
            device,
        })
    }
}

/// A Media Foundation sample holding a copy of `data`.
unsafe fn input_sample(data: &[u8], time: i64, keyframe: bool) -> Result<IMFSample, &'static str> {
    // SAFETY (whole function): the buffer is at least `data.len()` bytes (checked after
    // Lock); Lock is balanced by Unlock before the buffer is shared.
    unsafe {
        let length = u32::try_from(data.len()).map_err(|_| FAILED)?;
        let buffer = MFCreateMemoryBuffer(length).map_err(|_| FAILED)?;
        let mut target = std::ptr::null_mut();
        let mut capacity = 0;
        buffer
            .Lock(&mut target, Some(&mut capacity), None)
            .map_err(|_| FAILED)?;
        if target.is_null() || capacity < length {
            let _ = buffer.Unlock();
            return Err(FAILED);
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), target, data.len());
        buffer.Unlock().map_err(|_| FAILED)?;
        buffer.SetCurrentLength(length).map_err(|_| FAILED)?;
        let sample = MFCreateSample().map_err(|_| FAILED)?;
        sample.AddBuffer(&buffer).map_err(|_| FAILED)?;
        sample.SetSampleTime(time).map_err(|_| FAILED)?;
        sample
            .SetSampleDuration(TICKS_PER_PICTURE)
            .map_err(|_| FAILED)?;
        if keyframe {
            let _ = sample.SetUINT32(&MFSampleExtension_CleanPoint, 1);
        }
        Ok(sample)
    }
}

/// Copy the decoder's surface into the reused staging texture and hand out its planes.
/// The outer `Err` means the GPU path is unusable (fall back); the inner result is the
/// picture's.
unsafe fn read_surface(
    gpu: &Gpu,
    staging: &mut Option<Staging>,
    surface: &IMFDXGIBuffer,
    format: Format,
    deliver: &mut dyn FnMut(&Planes<'_>) -> Result<(), &'static str>,
) -> Result<Result<(), &'static str>, ()> {
    // SAFETY (whole function): Direct3D calls on the decoder thread under the device's
    // multithread protection. The mapped pointer is read only between Map and Unmap, and
    // the mapped NV12 layout (luma rows, then interleaved chroma rows, both `RowPitch`
    // apart, chroma starting at `RowPitch * Height`) is what Direct3D 11 specifies for
    // planar staging resources.
    unsafe {
        let mut raw = std::ptr::null_mut();
        surface
            .GetResource(&ID3D11Texture2D::IID, &mut raw)
            .map_err(|_| ())?;
        if raw.is_null() {
            return Err(());
        }
        let texture = ID3D11Texture2D::from_raw(raw);
        let index = surface.GetSubresourceIndex().map_err(|_| ())?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut desc);
        let (x, y, w, h) = format.crop;
        if desc.Format != DXGI_FORMAT_NV12
            || desc.Width < x + w
            || desc.Height < y + h
            || (desc.Width as usize) * (desc.Height as usize) * 3 / 2 > MAX_SURFACE_BYTES
        {
            return Err(());
        }
        if staging
            .as_ref()
            .is_none_or(|staging| (staging.width, staging.height) != (desc.Width, desc.Height))
        {
            *staging = None;
            let staging_desc = D3D11_TEXTURE2D_DESC {
                Width: desc.Width,
                Height: desc.Height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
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
            gpu.device
                .CreateTexture2D(&staging_desc, None, Some(&mut texture))
                .map_err(|_| ())?;
            *staging = Some(Staging {
                texture: texture.ok_or(())?,
                width: desc.Width,
                height: desc.Height,
            });
        }
        let target = &staging.as_ref().ok_or(())?.texture;
        gpu.context
            .CopySubresourceRegion(target, 0, 0, 0, 0, &texture, index, None);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        gpu.context
            .Map(target, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|_| ())?;
        let pitch = mapped.RowPitch as usize;
        let rows = desc.Height as usize;
        let result = if mapped.pData.is_null() || pitch < desc.Width as usize {
            Err(())
        } else {
            let length = pitch * rows + pitch * rows.div_ceil(2);
            let bytes = std::slice::from_raw_parts(mapped.pData.cast::<u8>().cast_const(), length);
            Ok(deliver_nv12(bytes, pitch, rows, format, deliver))
        };
        gpu.context.Unmap(target, 0);
        result
    }
}

/// Crop a pitched NV12 buffer (`rows` luma rows, then the chroma rows) to the display
/// aperture and hand it out.
fn deliver_nv12(
    bytes: &[u8],
    pitch: usize,
    rows: usize,
    format: Format,
    deliver: &mut dyn FnMut(&Planes<'_>) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let (x, y, width, height) = (
        format.crop.0 as usize,
        format.crop.1 as usize,
        format.crop.2 as usize,
        format.crop.3 as usize,
    );
    if x + width > pitch || y + height > rows {
        return Err(FAILED);
    }
    let luma_start = y * pitch + x;
    let chroma_start = pitch * rows + (y / 2) * pitch + x;
    if luma_start > bytes.len() || chroma_start > bytes.len() {
        return Err(FAILED);
    }
    let planes = Planes {
        width,
        height,
        y: &bytes[luma_start..],
        y_stride: pitch,
        chroma: Chroma::Interleaved {
            uv: &bytes[chroma_start..],
            stride: pitch,
        },
    };
    planes.validate().map_err(|_| FAILED)?;
    deliver(&planes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nv12_buffers_crop_to_the_display_aperture() {
        // 4x2 luma rows with pitch 6, then one chroma row.
        let mut bytes = vec![0u8; 6 * 2 + 6];
        bytes[..6].copy_from_slice(&[1, 2, 3, 4, 9, 9]);
        bytes[6..12].copy_from_slice(&[5, 6, 7, 8, 9, 9]);
        bytes[12..18].copy_from_slice(&[10, 11, 12, 13, 9, 9]);
        let format = Format {
            width: 4,
            height: 2,
            stride: 6,
            crop: (2, 0, 2, 2),
        };
        let mut seen = Vec::new();
        deliver_nv12(&bytes, 6, 2, format, &mut |planes| {
            let Chroma::Interleaved { uv, .. } = &planes.chroma else {
                unreachable!()
            };
            seen.push((
                planes.width,
                planes.height,
                planes.y[0],
                planes.y[planes.y_stride + 1],
                uv[0],
                uv[1],
            ));
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, [(2, 2, 3, 8, 12, 13)]);
        // Apertures outside the buffer and short buffers are rejected.
        let outside = Format {
            crop: (6, 0, 2, 2),
            ..format
        };
        assert!(deliver_nv12(&bytes, 6, 2, outside, &mut |_| Ok(())).is_err());
        assert!(deliver_nv12(&bytes[..15], 6, 2, format, &mut |_| Ok(())).is_err());
        // The callback's verdict is passed through.
        assert_eq!(
            deliver_nv12(&bytes, 6, 2, format, &mut |_| Err("stop")),
            Err("stop")
        );
    }

    /// Microsoft's decoder, in software and (where the GPU offers it) DXVA mode, decodes an
    /// OpenH264 stream with a resolution change and returns one picture per access unit.
    #[test]
    fn media_foundation_decodes_one_picture_per_access_unit_across_a_resize() {
        use openh264::{
            OpenH264API,
            encoder::{Encoder, EncoderConfig},
            formats::{RgbSliceU8, YUVBuffer},
        };
        for hardware in [false, true] {
            let mut decoder = match Decoder::new(hardware) {
                Ok(decoder) => decoder,
                Err(error) => {
                    eprintln!("Media Foundation H.264 decoder unavailable: {error}");
                    return;
                }
            };
            eprintln!("DXVA requested {hardware}: set up {}", decoder.accelerated());
            for (width, height) in [(320, 180), (640, 360)] {
                let mut encoder =
                    Encoder::with_api_config(OpenH264API::from_source(), EncoderConfig::new())
                        .unwrap();
                for index in 0..6 {
                    // A moving gradient, so predictions carry real data.
                    let mut rgb = vec![0u8; width * height * 3];
                    for (at, pixel) in rgb.chunks_exact_mut(3).enumerate() {
                        let (x, y) = (at % width, at / width);
                        pixel.copy_from_slice(&[(x + index * 8) as u8, y as u8, 128]);
                    }
                    let picture =
                        YUVBuffer::from_rgb_source(RgbSliceU8::new(&rgb, (width, height)));
                    let mut data = Vec::new();
                    encoder.encode(&picture).unwrap().write_vec(&mut data);
                    let keyframe = crate::video_codec::is_keyframe(&data);
                    let mut pictures = Vec::new();
                    decoder
                        .decode(&data, keyframe, &mut |planes| {
                            let mut rgba = vec![0; planes.width * planes.height * 4];
                            crate::video_rgba::to_rgba(
                                planes,
                                planes.width,
                                planes.height,
                                &mut Vec::new(),
                                &mut rgba,
                            )?;
                            // The middle of the picture: x + 8 * index red, y green.
                            let at = ((planes.height / 2) * planes.width + planes.width / 2) * 4;
                            pictures.push((planes.width, planes.height, rgba[at], rgba[at + 1]));
                            Ok(())
                        })
                        .unwrap();
                    assert_eq!(pictures.len(), 1, "{width}x{height} picture {index}");
                    let (w, h, red, green) = pictures[0];
                    assert_eq!((w, h), (width, height));
                    let expected_red = ((width / 2 + index * 8) % 256) as i32;
                    assert!(
                        (i32::from(red) - expected_red).abs() <= 12,
                        "red {red} vs {expected_red}"
                    );
                    assert!((i32::from(green) - (height / 2) as i32).abs() <= 12);
                }
            }
            eprintln!(
                "hardware output: {}, staging texture: {}",
                decoder.hardware_output(),
                decoder.staged()
            );
            assert_eq!(decoder.hardware_output(), decoder.staged());
        }
    }
}

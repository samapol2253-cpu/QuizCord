// Adapted from Serein (https://github.com/ViceVerse-cz/Serein) at commit a0e72cc,
// file `crates/discord-voice/src/video_encode_windows.rs`.
// Copyright (c) 2026 Serein contributors. Licensed under MIT OR Apache-2.0; RustCord's
// modifications are under the same terms. See crates/voice/NOTICE.md.
//
// RustCord changes: screen sharing only (the camera's Baseline profile and I420 entry
// point removed); `Config` moved here from `video_encode.rs`; the keyframe interval comes
// from the caller; a half-second rate-control buffer bounds keyframe size; a picture over
// the transport limit is reported as `OVERSIZED` (dropped) instead of a failed encoder.
//! Bounded Media Foundation hardware H.264 encoder for Windows screen sharing.
// Media Foundation is a COM API: every call below goes through the `windows` crate's
// unsafe bindings. Each block states the invariant it relies on.
#![allow(unsafe_code)]

use std::{
    marker::PhantomData,
    rc::Rc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Media::MediaFoundation::*,
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
        System::Variant::VARIANT,
    },
    core::Interface,
};

const UNAVAILABLE: &str = "Windows hardware video encoding is unavailable";
const FAILED: &str = "Windows hardware video encoding failed";
/// One encoded picture exceeded `Config::max_bytes`; the encoder itself is fine.
pub(crate) const OVERSIZED: &str = "Encoded screen frame exceeds the sharing limit";

struct Runtime(PhantomData<Rc<()>>);

impl Runtime {
    fn open() -> Result<Self, &'static str> {
        // SAFETY: The screen encoder owns this worker thread and balances both calls in Drop.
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
        // SAFETY: Balanced with Runtime::open on the same worker thread.
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

/// One hardware encoder's output format.
#[derive(Clone, Copy)]
pub(crate) struct Config {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bit_rate: u32,
    /// Largest encoded access unit the transport accepts.
    pub max_bytes: usize,
    /// Pictures between periodic keyframes (GOP length).
    pub keyframe_interval: u32,
}

pub(crate) struct Encoder {
    transform: IMFTransform,
    events: IMFMediaEventGenerator,
    codec: ICodecAPI,
    _activate: Activated,
    _runtime: Runtime,
    frame: i64,
    duration: i64,
    need_input: usize,
    have_output: usize,
    provides_samples: bool,
    max_bytes: usize,
    max_buffer_bytes: usize,
}

struct Activated(IMFActivate);

impl Drop for Activated {
    fn drop(&mut self) {
        // SAFETY: The activation and its object stay on the Media Foundation worker.
        unsafe {
            let _ = self.0.ShutdownObject();
        }
    }
}

impl Encoder {
    pub(crate) fn new(config: Config) -> Result<Self, &'static str> {
        let runtime = Runtime::open()?;
        // SAFETY: Media Foundation owns returned COM objects; the activation array is cleared
        // before its CoTaskMem allocation is released.
        unsafe {
            let activate = Activated(hardware_encoder()?);
            let transform: IMFTransform = activate.0.ActivateObject().map_err(|_| UNAVAILABLE)?;
            let attributes = transform.GetAttributes().map_err(|_| UNAVAILABLE)?;
            if attributes.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) == 0 {
                return Err(UNAVAILABLE);
            }
            attributes
                .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
                .map_err(|_| UNAVAILABLE)?;
            let _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);
            let codec: ICodecAPI = transform.cast().map_err(|_| UNAVAILABLE)?;
            let _ = codec.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true));
            let _ = codec.SetValue(
                &CODECAPI_AVEncCommonRateControlMode,
                &VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32),
            );
            let _ = codec.SetValue(
                &CODECAPI_AVEncCommonMeanBitRate,
                &VARIANT::from(config.bit_rate),
            );
            let _ = codec.SetValue(
                &CODECAPI_AVEncCommonMaxBitRate,
                &VARIANT::from(config.bit_rate),
            );
            // One-third-second rate-control buffer (in bits): keeps 1080p keyframes compact
            // enough to drain cleanly inside a few frame intervals without starving motion quality.
            let _ = codec.SetValue(
                &CODECAPI_AVEncCommonBufferSize,
                &VARIANT::from((config.bit_rate / 3).max(200_000)),
            );
            // Dedicated hardware NVENC encodes 1080p in ~6-9 ms here, leaving headroom to
            // spend on better motion/macroblock quality at Discord's ~4 Mbps REMB cap.
            let _ = codec.SetValue(&CODECAPI_AVEncCommonQualityVsSpeed, &VARIANT::from(75_u32));
            // CABAC inside H.264 Main profile improves compression efficiency (~10-20%)
            // for sharper 1080p60 gameplay at the same bitrate.
            let _ = codec.SetValue(&CODECAPI_AVEncH264CABACEnable, &VARIANT::from(true));
            let _ = codec.SetValue(
                &CODECAPI_AVEncMPVDefaultBPictureCount,
                &VARIANT::from(0_u32),
            );
            let _ = codec.SetValue(
                &CODECAPI_AVEncMPVGOPSize,
                &VARIANT::from(config.keyframe_interval.max(1)),
            );

            let output = video_type(config, MFVideoFormat_H264)?;
            output
                .SetUINT32(&MF_MT_AVG_BITRATE, config.bit_rate)
                .map_err(|_| UNAVAILABLE)?;
            // Advisory: an encoder that rejects the attribute keeps its own default profile.
            let _ = output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32);
            transform
                .SetOutputType(0, &output, 0)
                .map_err(|_| UNAVAILABLE)?;

            let input = video_type(config, MFVideoFormat_NV12)?;
            input
                .SetUINT32(&MF_MT_DEFAULT_STRIDE, config.width)
                .map_err(|_| UNAVAILABLE)?;
            transform
                .SetInputType(0, &input, 0)
                .map_err(|_| UNAVAILABLE)?;

            let info = transform.GetOutputStreamInfo(0).map_err(|_| UNAVAILABLE)?;
            // cbSize is minimum output-buffer capacity, not the encoded sample length.
            // Permit a bounded raw-picture-sized allocation while keeping the transport's
            // compressed frame cap enforced by sample_bytes after ProcessOutput.
            let max_buffer_bytes = (config.width as usize)
                .checked_mul(config.height as usize)
                .and_then(|pixels| pixels.checked_mul(4))
                .filter(|bytes| *bytes <= crate::screen::MAX_RAW_BYTES)
                .ok_or(UNAVAILABLE)?
                .max(config.max_bytes);
            let provides_samples = info.dwFlags
                & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32
                    | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0 as u32)
                != 0;
            if !provides_samples {
                output_buffer_size(&info, max_buffer_bytes)?;
            }
            let events = transform.cast().map_err(|_| UNAVAILABLE)?;
            transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(|_| UNAVAILABLE)?;
            transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
                .map_err(|_| UNAVAILABLE)?;
            Ok(Self {
                transform,
                events,
                codec,
                _activate: activate,
                _runtime: runtime,
                frame: 0,
                duration: 10_000_000 / i64::from(config.fps),
                max_bytes: config.max_bytes,
                max_buffer_bytes,
                need_input: 0,
                have_output: 0,
                provides_samples,
            })
        }
    }

    pub(crate) fn set_bitrate(&mut self, bitrate: u32) -> Result<(), &'static str> {
        // SAFETY: Dynamic codec control stays on the encoder's owning worker.
        unsafe {
            self.codec
                .SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(bitrate))
                .map_err(|_| FAILED)?;
            let _ = self
                .codec
                .SetValue(&CODECAPI_AVEncCommonMaxBitRate, &VARIANT::from(bitrate));
            let _ = self.codec.SetValue(
                &CODECAPI_AVEncCommonBufferSize,
                &VARIANT::from((bitrate / 3).max(200_000)),
            );
            Ok(())
        }
    }

    /// Encode one `length`-byte NV12 picture that `fill` writes into the native buffer.
    pub(crate) fn encode_with(
        &mut self,
        length: usize,
        force_keyframe: bool,
        fill: impl FnOnce(&mut [u8]) -> Result<(), &'static str>,
    ) -> Result<(Vec<u8>, bool), &'static str> {
        self.wait_for_input()?;
        if force_keyframe {
            // SAFETY: Codec control is called on the owning worker before this input sample.
            unsafe {
                self.codec
                    // Microsoft specifies ULONG (VT_UI4), not VARIANT_BOOL. A rejected
                    // command otherwise silently sends camera and screen share to software.
                    .SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &force_keyframe_value())
                    .map_err(|_| FAILED)?;
            }
        }
        // SAFETY: The allocation is exactly the validated NV12 size; Lock is balanced by Unlock.
        unsafe {
            let native_length = u32::try_from(length).map_err(|_| FAILED)?;
            let buffer = MFCreateMemoryBuffer(native_length).map_err(|_| FAILED)?;
            let mut data = std::ptr::null_mut();
            let mut capacity = 0;
            buffer
                .Lock(&mut data, Some(&mut capacity), None)
                .map_err(|_| FAILED)?;
            if data.is_null() || capacity < native_length {
                let _ = buffer.Unlock();
                return Err(FAILED);
            }
            let destination = std::slice::from_raw_parts_mut(data, length);
            if fill(destination).is_err() {
                let _ = buffer.Unlock();
                return Err(FAILED);
            }
            buffer.Unlock().map_err(|_| FAILED)?;
            buffer.SetCurrentLength(native_length).map_err(|_| FAILED)?;
            let sample = MFCreateSample().map_err(|_| FAILED)?;
            sample.AddBuffer(&buffer).map_err(|_| FAILED)?;
            sample
                .SetSampleTime(self.frame * self.duration)
                .map_err(|_| FAILED)?;
            sample
                .SetSampleDuration(self.duration)
                .map_err(|_| FAILED)?;
            self.frame += 1;
            self.transform
                .ProcessInput(0, &sample, 0)
                .map_err(|_| FAILED)?;
        }
        self.wait_for_output()?;
        self.take_output()
    }

    fn wait_for_input(&mut self) -> Result<(), &'static str> {
        self.wait_until(|encoder| encoder.need_input != 0)?;
        self.need_input -= 1;
        Ok(())
    }

    fn wait_for_output(&mut self) -> Result<(), &'static str> {
        self.wait_until(|encoder| encoder.have_output != 0)?;
        self.have_output -= 1;
        Ok(())
    }

    fn wait_until(&mut self, ready: impl Fn(&Self) -> bool) -> Result<(), &'static str> {
        let deadline = Instant::now() + Duration::from_millis(350);
        while !ready(self) {
            // SAFETY: Event polling stays on the worker that owns this MFT.
            let event = unsafe { self.events.GetEvent(MF_EVENT_FLAG_NO_WAIT) };
            match event {
                Ok(event) => unsafe {
                    if event.GetStatus().map_err(|_| FAILED)?.is_err() {
                        return Err(FAILED);
                    }
                    match event.GetType().map_err(|_| FAILED)? as i32 {
                        kind if kind == METransformNeedInput.0 => self.need_input += 1,
                        kind if kind == METransformHaveOutput.0 => self.have_output += 1,
                        kind if kind == MEError.0 => return Err(FAILED),
                        _ => {}
                    }
                },
                Err(error) if error.code() == MF_E_NO_EVENTS_AVAILABLE => {
                    if Instant::now() >= deadline {
                        return Err(FAILED);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(_) => return Err(FAILED),
            }
        }
        Ok(())
    }

    fn take_output(&self) -> Result<(Vec<u8>, bool), &'static str> {
        // SAFETY: The output struct is fully initialized. RustCord takes ownership of either the
        // transform-provided sample or RustCord's cloned sample before releasing its native fields.
        unsafe {
            let own = if self.provides_samples {
                None
            } else {
                let info = self.transform.GetOutputStreamInfo(0).map_err(|_| FAILED)?;
                let size = output_buffer_size(&info, self.max_buffer_bytes)?;
                let buffer = MFCreateMemoryBuffer(size).map_err(|_| FAILED)?;
                let sample = MFCreateSample().map_err(|_| FAILED)?;
                sample.AddBuffer(&buffer).map_err(|_| FAILED)?;
                Some(sample)
            };
            let mut output = MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: std::mem::ManuallyDrop::new(own.clone()),
                dwStatus: 0,
                pEvents: std::mem::ManuallyDrop::new(None),
            };
            let mut status = 0;
            let result =
                self.transform
                    .ProcessOutput(0, std::slice::from_mut(&mut output), &mut status);
            let sample = std::mem::ManuallyDrop::into_inner(output.pSample).or(own);
            drop(std::mem::ManuallyDrop::into_inner(output.pEvents));
            result.map_err(|_| FAILED)?;
            let sample = sample.ok_or(FAILED)?;
            let data = sample_bytes(&sample, self.max_bytes)?;
            crate::video::validate_source(&data).map_err(|_| FAILED)?;
            let keyframe = crate::video_codec::is_keyframe(&data);
            Ok((data, keyframe))
        }
    }
}

fn force_keyframe_value() -> VARIANT {
    VARIANT::from(1_u32)
}

fn output_buffer_size(info: &MFT_OUTPUT_STREAM_INFO, limit: usize) -> Result<u32, &'static str> {
    if info.cbSize == 0 || info.cbSize as usize > limit {
        return Err(FAILED);
    }
    Ok(info.cbSize)
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: Stop immediately; unsent video is disposable and flushing avoids blocking teardown.
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
        }
    }
}

unsafe fn hardware_encoder() -> Result<IMFActivate, &'static str> {
    unsafe {
        let input = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_NV12,
        };
        let output = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_H264,
        };
        let mut entries = std::ptr::null_mut();
        let mut count = 0;
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&input),
            Some(&output),
            &mut entries,
            &mut count,
        )
        .map_err(|_| UNAVAILABLE)?;
        if entries.is_null() {
            return Err(UNAVAILABLE);
        }
        if count == 0 {
            CoTaskMemFree(Some(entries.cast()));
            return Err(UNAVAILABLE);
        }
        let entries_slice = std::slice::from_raw_parts_mut(entries, count as usize);
        let selected = entries_slice.first_mut().and_then(Option::take);
        for entry in entries_slice {
            *entry = None;
        }
        CoTaskMemFree(Some(entries.cast()));
        selected.ok_or(UNAVAILABLE)
    }
}

unsafe fn video_type(
    config: Config,
    subtype: windows::core::GUID,
) -> Result<IMFMediaType, &'static str> {
    unsafe {
        let media_type = MFCreateMediaType().map_err(|_| UNAVAILABLE)?;
        media_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(|_| UNAVAILABLE)?;
        media_type
            .SetGUID(&MF_MT_SUBTYPE, &subtype)
            .map_err(|_| UNAVAILABLE)?;
        media_type
            .SetUINT64(
                &MF_MT_FRAME_SIZE,
                (u64::from(config.width) << 32) | u64::from(config.height),
            )
            .map_err(|_| UNAVAILABLE)?;
        media_type
            .SetUINT64(&MF_MT_FRAME_RATE, u64::from(config.fps) << 32 | 1)
            .map_err(|_| UNAVAILABLE)?;
        media_type
            .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1_u64 << 32 | 1)
            .map_err(|_| UNAVAILABLE)?;
        media_type
            .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
            .map_err(|_| UNAVAILABLE)?;
        Ok(media_type)
    }
}

fn sample_bytes(sample: &IMFSample, max_bytes: usize) -> Result<Vec<u8>, &'static str> {
    // SAFETY: Length is bounded before allocation; Lock's pointer is borrowed until Unlock.
    unsafe {
        if sample.GetTotalLength().map_err(|_| FAILED)? as usize > max_bytes {
            return Err(OVERSIZED);
        }
        let buffer = sample.ConvertToContiguousBuffer().map_err(|_| FAILED)?;
        let mut data = std::ptr::null_mut();
        let mut capacity = 0;
        let mut length = 0;
        buffer
            .Lock(&mut data, Some(&mut capacity), Some(&mut length))
            .map_err(|_| FAILED)?;
        let result = if data.is_null() || length > capacity || length as usize > max_bytes {
            Err(FAILED)
        } else {
            Ok(std::slice::from_raw_parts(data, length as usize).to_vec())
        };
        buffer.Unlock().map_err(|_| FAILED)?;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn larger_native_buffer_does_not_relax_encoded_sample_limit() {
        let _runtime = Runtime::open().unwrap();
        let limit = 64 * 1024;
        // Synthetic memory only: no transform, GPU, capture device or transport.
        unsafe {
            let capacity = 640 * 480 * 3 / 2;
            assert!(capacity > limit);
            let buffer = MFCreateMemoryBuffer(capacity as u32).unwrap();
            let mut data = std::ptr::null_mut();
            buffer.Lock(&mut data, None, None).unwrap();
            std::ptr::write_bytes(data, 0x2a, capacity);
            buffer.Unlock().unwrap();
            buffer.SetCurrentLength(limit as u32).unwrap();
            let sample = MFCreateSample().unwrap();
            sample.AddBuffer(&buffer).unwrap();
            let encoded = sample_bytes(&sample, limit).unwrap();
            assert_eq!(encoded.len(), limit);
            assert!(encoded.iter().all(|&byte| byte == 0x2a));
            buffer.SetCurrentLength(limit as u32 + 1).unwrap();
            assert!(sample_bytes(&sample, limit).is_err());
        }

        {
            let mut info = MFT_OUTPUT_STREAM_INFO {
                dwFlags: 0,
                cbSize: 1280 * 720 * 3 / 2,
                cbAlignment: 0,
            };
            assert!(info.cbSize as usize > 64 * 1024);
            assert_eq!(
                output_buffer_size(&info, 1280 * 720 * 4).unwrap(),
                info.cbSize
            );
            assert!(output_buffer_size(&info, 1024).is_err());
            info.cbSize = 0;
            assert!(output_buffer_size(&info, 1280 * 720 * 4).is_err());
            info.cbSize = u32::MAX;
            assert!(output_buffer_size(&info, 1280 * 720 * 4).is_err());
        }

        {
            let value = force_keyframe_value();
            assert_eq!(value.vt(), windows::Win32::System::Variant::VT_UI4);
            assert_eq!(u32::try_from(&value).unwrap(), 1);
        }
    }
}

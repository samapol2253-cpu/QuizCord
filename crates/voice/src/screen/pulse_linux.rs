// RustCord addition (not from Serein); MIT OR Apache-2.0 like the rest of the crate.
//! PulseAudio's client library, loaded when Go Live first captures other applications' sound
//! instead of being linked: RustCord then starts on a system without `libpulse.so.0`, and
//! only a share's sound needs it (a share without it goes on silent).
//!
//! The types and constants are `libpulse-sys`'s, which follow libpulse's headers; its
//! functions are never called, since calling them would make the library a start-up
//! dependency again (Linux CI checks the binary for that). The functions below are found by
//! name in the loaded library instead. It stays loaded for the rest of the process: libpulse
//! keeps per-thread state that unloading would leave dangling.
#![allow(unsafe_code)] // Looking C functions up by name, with the signatures of libpulse's headers.

pub(super) use libpulse_sys::{
    PA_CONTEXT_FAILED, PA_CONTEXT_NOAUTOSPAWN, PA_CONTEXT_READY, PA_CONTEXT_TERMINATED,
    PA_INVALID_INDEX, PA_SAMPLE_FLOAT32LE, PA_STREAM_ADJUST_LATENCY, PA_STREAM_DONT_MOVE,
    PA_STREAM_CREATING, PA_STREAM_FAILED, PA_STREAM_READY, PA_STREAM_TERMINATED, PA_SUBSCRIPTION_MASK_SINK_INPUT,
    pa_buffer_attr, pa_client_info, pa_context, pa_context_state_t, pa_mainloop, pa_operation,
    pa_proplist, pa_sample_spec, pa_sink_info, pa_sink_input_info, pa_stream, pa_stream_state_t,
    pa_subscription_event_type_t,
};
use libpulse_sys::{
    pa_channel_map, pa_client_info_cb_t, pa_context_flags_t, pa_context_subscribe_cb_t,
    pa_context_success_cb_t, pa_mainloop_api, pa_sink_info_cb_t, pa_sink_input_info_cb_t,
    pa_spawn_api, pa_stream_flags_t, pa_subscription_mask_t,
};
use std::{
    ffi::{c_char, c_void},
    sync::OnceLock,
};

/// The library's name in every distribution (its ABI has kept this soname since 2008).
const LIBRARY: &str = "libpulse.so.0";
const MISSING: &str = "PulseAudio's client library (libpulse.so.0) isn't installed";

/// Declares the functions RustCord calls and loads them all, or none.
macro_rules! functions {
    ($($name:ident: fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        /// The libpulse functions RustCord calls, with their C signatures.
        pub(super) struct Pulse {
            $(pub(super) $name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            /// Keeps the functions above loaded.
            _library: libloading::Library,
        }

        impl Pulse {
            fn load() -> Result<Self, libloading::Error> {
                // SAFETY: loading libpulse runs only its own initializers. Each function is
                // looked up by its C name and given the signature libpulse's headers declare
                // for it (as `libpulse-sys` spells them); the copied function pointers stay
                // valid because the library is kept, in the same struct, for good.
                unsafe {
                    let library = libloading::Library::new(LIBRARY)?;
                    Ok(Self {
                        $($name: *library.get::<unsafe extern "C" fn($($arg),*) $(-> $ret)?>(
                            concat!(stringify!($name), "\0").as_bytes(),
                        )?,)*
                        _library: library,
                    })
                }
            }
        }
    };
}

functions! {
    pa_mainloop_new: fn() -> *mut pa_mainloop;
    pa_mainloop_free: fn(*mut pa_mainloop);
    pa_mainloop_get_api: fn(*const pa_mainloop) -> *const pa_mainloop_api;
    pa_mainloop_prepare: fn(*mut pa_mainloop, i32) -> i32;
    pa_mainloop_poll: fn(*mut pa_mainloop) -> i32;
    pa_mainloop_dispatch: fn(*mut pa_mainloop) -> i32;
    pa_context_new: fn(*const pa_mainloop_api, *const c_char) -> *mut pa_context;
    pa_context_connect: fn(*mut pa_context, *const c_char, pa_context_flags_t, *const pa_spawn_api) -> i32;
    pa_context_get_state: fn(*const pa_context) -> pa_context_state_t;
    pa_context_set_subscribe_callback: fn(*mut pa_context, pa_context_subscribe_cb_t, *mut c_void);
    pa_context_subscribe: fn(*mut pa_context, pa_subscription_mask_t, pa_context_success_cb_t, *mut c_void) -> *mut pa_operation;
    pa_context_get_sink_input_info_list: fn(*mut pa_context, pa_sink_input_info_cb_t, *mut c_void) -> *mut pa_operation;
    pa_context_get_sink_info_list: fn(*mut pa_context, pa_sink_info_cb_t, *mut c_void) -> *mut pa_operation;
    pa_context_get_client_info_list: fn(*mut pa_context, pa_client_info_cb_t, *mut c_void) -> *mut pa_operation;
    pa_context_disconnect: fn(*mut pa_context);
    pa_context_unref: fn(*mut pa_context);
    pa_operation_cancel: fn(*mut pa_operation);
    pa_operation_unref: fn(*mut pa_operation);
    pa_proplist_get: fn(*const pa_proplist, *const c_char, *mut *const c_void, *mut usize) -> i32;
    pa_stream_new: fn(*mut pa_context, *const c_char, *const pa_sample_spec, *const pa_channel_map) -> *mut pa_stream;
    pa_stream_set_monitor_stream: fn(*mut pa_stream, u32) -> i32;
    pa_stream_get_monitor_stream: fn(*const pa_stream) -> u32;
    pa_stream_connect_record: fn(*mut pa_stream, *const c_char, *const pa_buffer_attr, pa_stream_flags_t) -> i32;
    pa_stream_get_state: fn(*const pa_stream) -> pa_stream_state_t;
    pa_stream_get_buffer_attr: fn(*mut pa_stream) -> *const pa_buffer_attr;
    pa_stream_peek: fn(*mut pa_stream, *mut *const c_void, *mut usize) -> i32;
    pa_stream_drop: fn(*mut pa_stream) -> i32;
    pa_stream_disconnect: fn(*mut pa_stream) -> i32;
    pa_stream_unref: fn(*mut pa_stream);
}

/// libpulse, loaded on first use (from a capture thread, never the UI's). Not retried after a
/// failure: installing the library takes a restart of RustCord, as for any library.
pub(super) fn library() -> Result<&'static Pulse, &'static str> {
    static PULSE: OnceLock<Option<Pulse>> = OnceLock::new();
    PULSE
        .get_or_init(|| {
            Pulse::load()
                .inspect_err(|error| log::warn!("go live: {LIBRARY} couldn't be loaded: {error}"))
                .ok()
        })
        .as_ref()
        .ok_or(MISSING)
}

// Adapted from Serein (https://github.com/ViceVerse-cz/Serein) at commit 5835bac,
// file `crates/discord-voice/src/screen/audio_linux.rs`.
// Copyright (c) 2026 Serein contributors. Licensed under MIT OR Apache-2.0; RustCord's
// modifications are under the same terms. See crates/voice/NOTICE.md.
//
// RustCord changes: diagnostics removed; RustCord's own playback (ALSA through PipeWire or
// PulseAudio, so its own process and binary) is what is left out; a stream that doesn't name
// its process (native PipeWire players such as Spotify, and ALSA through PipeWire) is
// identified by its client; libpulse is loaded when the capture starts instead of linked
// (`pulse_linux.rs`); the capture can be stopped on its own, without the share; the share can
// be limited to applications chosen by name, also while it runs, and the applications playing
// sound can be listed for that choice; the offline isolation check is a unit test.
//! Isolated application playback through PulseAudio (including PipeWire-Pulse).
//! The ScreenCast portal remote grants video only; this uses the existing Pulse socket.
//!
//! libpulse's C API is called from this module only, and only from the capture's own thread:
//! its main loop, context and streams are owned there and never shared, callbacks run only
//! inside `Native::poll` on that thread, and every callback's data outlives the operation or
//! subscription that can call it (each is cancelled or detached before its data is freed).
#![allow(unsafe_code)] // libpulse's C API; each block states why it is sound.
use super::{
    AudioChunk, MAX_AUDIO_SAMPLES,
    pulse::{self, Pulse},
};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    ffi::{CStr, CString, c_void},
    ptr::{null, null_mut},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const UNAVAILABLE: &str =
    "other applications' audio couldn't be captured (PulseAudio or PipeWire's PulseAudio server)";
const MAX_INPUTS: usize = 32;
const MAX_LISTED: usize = 256;
const FRAME_SAMPLES: usize = 960; // 10 ms, stereo 48 kHz.
const TICK: Duration = Duration::from_millis(10);
/// Longest wait for the sound server while nothing is being mixed: new applications are
/// listed every `LISTING` anyway, and the server's own messages wake the loop sooner.
const IDLE_POLL: Duration = Duration::from_millis(100);
/// How long one application's monitor may take to connect. Sink-input indices are recycled
/// as applications restart their streams, so an attach can name an index that is already
/// gone; that attach simply never connects. Dropping it quickly and retrying with a freshly
/// listed index recovers, where waiting would stall this application indefinitely.
const CONNECT: Duration = Duration::from_secs(1);
/// How often the applications are listed again. Listing confirms the attachments that are
/// already running and picks up new applications, so it must keep running even while the
/// reported roster is churning.
const LISTING: Duration = Duration::from_millis(500);
/// A reported roster change brings the next listing forward, but no closer than this to the
/// last one: some servers report changes continuously, and listing back to back would then
/// run a listing per server round trip.
const LISTING_SOON: Duration = Duration::from_millis(100);
const TIMEOUT: Duration = Duration::from_secs(3);

/// Which applications' sound a share includes, by name (`None`: every other application,
/// also those that start playing later). Chosen in the Go Live window; a running capture
/// notices a change through `CHOICE_REVISION` and applies it at once.
static CHOICE: Mutex<Option<Vec<String>>> = Mutex::new(None);
static CHOICE_REVISION: AtomicU64 = AtomicU64::new(0);

pub(super) fn set_choice(apps: Option<Vec<String>>) {
    *CHOICE.lock().unwrap_or_else(PoisonError::into_inner) = apps;
    CHOICE_REVISION.fetch_add(1, Ordering::AcqRel);
}

pub(super) fn choice() -> Option<Vec<String>> {
    CHOICE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// The stream is one the share's sound includes.
fn included(chosen: Option<&[String]>, input: &Input) -> bool {
    chosen.is_none_or(|apps| apps.contains(&input.name))
}

/// The other applications playing sound now, by name and sorted, for choosing which of them a
/// share includes. Blocking (one listing from the sound server, at most `TIMEOUT` when it
/// doesn't answer); empty without libpulse or a sound server.
pub(super) fn playing() -> Vec<String> {
    match list_playing() {
        Ok(names) => names,
        Err(error) => {
            log::info!("go live: applications playing sound couldn't be listed: {error}");
            Vec::new()
        }
    }
}

fn list_playing() -> Result<Vec<String>, &'static str> {
    let own = OwnApplication::current()?;
    // Dropped last: the listing below goes before the connection.
    let mut native = Native::new()?;
    let mut listing: Option<Enumeration> = None;
    let started = Instant::now();
    loop {
        if started.elapsed() > TIMEOUT {
            return Err(UNAVAILABLE);
        }
        match native.poll(IDLE_POLL.as_millis() as i32)? {
            pulse::PA_CONTEXT_READY => {}
            pulse::PA_CONTEXT_FAILED | pulse::PA_CONTEXT_TERMINATED => return Err(UNAVAILABLE),
            _ => continue,
        }
        let request = match &mut listing {
            Some(request) => request,
            None => listing.insert(Enumeration::start(&native, &own)?),
        };
        if let Some(inputs) = request.take()? {
            let mut names: Vec<String> = inputs.into_iter().map(|input| input.name).collect();
            names.sort_by_cached_key(|name| name.to_lowercase());
            names.dedup();
            return Ok(names);
        }
    }
}

/// The capture of other applications' sound for one share, on a thread of its own.
pub(super) struct Worker {
    thread: Option<std::thread::JoinHandle<Result<(), &'static str>>>,
    /// Ends this capture alone; the share's own stop ends it too.
    quit: Arc<AtomicBool>,
}

impl Worker {
    pub(super) fn start(
        send: tokio::sync::mpsc::Sender<AudioChunk>,
        stop: Arc<AtomicBool>,
        ready: Arc<AtomicBool>,
        epoch: Arc<AtomicU64>,
    ) -> Result<Self, &'static str> {
        let quit = Arc::new(AtomicBool::new(false));
        let quitting = quit.clone();
        let thread = std::thread::Builder::new()
            .name("rustcord-screen-audio".into())
            .spawn(move || {
                let ended = || stop.load(Ordering::Acquire) || quitting.load(Ordering::Acquire);
                // No device/server access for a cancelled share. All native work stays off video/UI.
                if ended() || send.is_closed() {
                    return Ok(());
                }
                run(send, &ended, &ready, &epoch)
            })
            .map_err(|_| UNAVAILABLE)?;
        Ok(Self {
            thread: Some(thread),
            quit,
        })
    }
    /// How the capture ended, once it has (and only once).
    pub(super) fn result(&mut self) -> Option<Result<(), &'static str>> {
        if !self.thread.as_ref()?.is_finished() {
            return None;
        }
        Some(self.thread.take()?.join().unwrap_or(Err(UNAVAILABLE)))
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            self.quit.store(true, Ordering::Release);
            let _ = thread.join();
        }
    }
}

/// Require an identifiable application, not a system/loopback stream that could contain the
/// call. RustCord plays the call through ALSA, which PipeWire and PulseAudio list under
/// RustCord's own process and binary.
#[derive(Clone)]
struct OwnApplication {
    pid: u32,
    binary: String,
}
impl OwnApplication {
    fn current() -> Result<Self, &'static str> {
        let path = std::env::current_exe().map_err(|_| UNAVAILABLE)?;
        let binary = path
            .file_name()
            .and_then(|v| v.to_str())
            .filter(|v| v.len() <= 256)
            .ok_or(UNAVAILABLE)?;
        Ok(Self {
            pid: std::process::id(),
            binary: binary.to_owned(),
        })
    }
    fn allows(
        &self,
        pid: Option<&str>,
        binary: Option<&str>,
        name: Option<&str>,
        app_id: Option<&str>,
    ) -> bool {
        let Some(pid) = pid
            .filter(|v| v.len() <= 10)
            .and_then(|v| v.parse::<u32>().ok())
        else {
            return false;
        };
        let Some(binary) = binary.filter(|v| !v.is_empty() && v.len() <= 256) else {
            return false;
        };
        pid != 0
            && pid != self.pid
            && !binary.eq_ignore_ascii_case(&self.binary)
            && ![Some(binary), name, app_id]
                .into_iter()
                .flatten()
                .any(|v| v.len() > 256 || v.to_ascii_lowercase().contains("rustcord"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Input {
    index: u32,
    client: u32,
    sink: u32,
    pid: u32,
    binary: String,
    /// What the person knows the application as: its name, or else its binary's.
    name: String,
    serial: Option<u64>,
    monitor: Option<CString>,
}

/// Which application a playback stream, or the client that opened it, says it is. Streams
/// from PulseAudio clients carry it themselves; native PipeWire streams (and ALSA through
/// PipeWire) leave the process to their client.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Identity {
    pid: Option<String>,
    binary: Option<String>,
    name: Option<String>,
    app_id: Option<String>,
}
impl Identity {
    /// SAFETY: `proplist` is null or a property list libpulse keeps alive during this call.
    unsafe fn read(pa: &Pulse, proplist: *const pulse::pa_proplist) -> Self {
        // SAFETY: as the caller guarantees.
        let get = |key| unsafe { property(pa, proplist, key) };
        Self {
            pid: get(c"application.process.id"),
            binary: get(c"application.process.binary"),
            name: get(c"application.name"),
            app_id: get(c"application.id"),
        }
    }
    /// What the stream left out, from its client.
    fn or(self, client: Option<&Identity>) -> Self {
        let Some(client) = client else { return self };
        Self {
            pid: self.pid.or_else(|| client.pid.clone()),
            binary: self.binary.or_else(|| client.binary.clone()),
            name: self.name.or_else(|| client.name.clone()),
            app_id: self.app_id.or_else(|| client.app_id.clone()),
        }
    }
}

/// SAFETY: `proplist` is null or a property list libpulse keeps alive during this call.
unsafe fn property(pa: &Pulse, proplist: *const pulse::pa_proplist, key: &CStr) -> Option<String> {
    let mut data = null();
    let mut size = 0;
    // SAFETY: the caller keeps the proplist alive and `key` is NUL-terminated. libpulse sets
    // `data` and `size` to the value it holds; both are checked before a byte slice borrows
    // it, and the bytes are copied before returning.
    unsafe {
        if proplist.is_null()
            || (pa.pa_proplist_get)(proplist, key.as_ptr(), &mut data, &mut size) < 0
            || data.is_null()
            || size == 0
            || size > 257
        {
            return None;
        }
        let bytes = std::slice::from_raw_parts(data.cast::<u8>(), size).strip_suffix(&[0])?;
        std::str::from_utf8(bytes).ok().map(str::to_owned)
    }
}

/// A listed playback stream, before its application is known to be another one.
#[derive(Clone, Debug)]
struct Candidate {
    index: u32,
    client: u32,
    sink: u32,
    serial: Option<u64>,
    identity: Identity,
}

/// SAFETY: as for [`Identity::read`], for `info.proplist`.
unsafe fn candidate(pa: &Pulse, info: &pulse::pa_sink_input_info) -> Option<Candidate> {
    if info.index == pulse::PA_INVALID_INDEX
        || info.sink == pulse::PA_INVALID_INDEX
        || info.client == pulse::PA_INVALID_INDEX
    {
        return None;
    }
    // SAFETY: as the caller guarantees.
    let (identity, serial) = unsafe {
        (
            Identity::read(pa, info.proplist),
            property(pa, info.proplist, c"object.serial"),
        )
    };
    Some(Candidate {
        index: info.index,
        client: info.client,
        sink: info.sink,
        serial: serial.and_then(|v| v.parse().ok()),
        identity,
    })
}

/// The stream, if it is identifiably another application's.
fn input(
    candidate: &Candidate,
    clients: &[(u32, Identity)],
    own: &OwnApplication,
) -> Option<Input> {
    let client = clients
        .iter()
        .find_map(|(index, identity)| (*index == candidate.client).then_some(identity));
    let identity = candidate.identity.clone().or(client);
    if !own.allows(
        identity.pid.as_deref(),
        identity.binary.as_deref(),
        identity.name.as_deref(),
        identity.app_id.as_deref(),
    ) {
        return None;
    }
    let binary = identity.binary?;
    Some(Input {
        index: candidate.index,
        client: candidate.client,
        sink: candidate.sink,
        pid: identity.pid?.parse().ok()?,
        name: identity
            .name
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| binary.clone()),
        binary,
        serial: candidate.serial,
        monitor: None,
    })
}

/// What one round of listing collects; written by libpulse's callbacks, read once it is done.
struct Listing {
    /// For the callbacks' property reads.
    pa: &'static Pulse,
    own: OwnApplication,
    candidates: Vec<Candidate>,
    monitors: Vec<(u32, CString)>,
    clients: Vec<(u32, Identity)>,
    seen_inputs: usize,
    seen_sinks: usize,
    inputs_done: bool,
    sinks_done: bool,
    clients_done: bool,
    failed: bool,
}
impl Listing {
    fn new(pa: &'static Pulse, own: &OwnApplication) -> Self {
        Self {
            pa,
            own: own.clone(),
            candidates: Vec::with_capacity(MAX_INPUTS),
            monitors: Vec::with_capacity(MAX_INPUTS),
            clients: Vec::with_capacity(MAX_INPUTS),
            seen_inputs: 0,
            seen_sinks: 0,
            inputs_done: false,
            sinks_done: false,
            clients_done: false,
            failed: false,
        }
    }
    /// Other applications' streams, each with its sink's monitor, once everything is listed.
    fn inputs(&mut self) -> Result<Vec<Input>, &'static str> {
        let mut inputs = Vec::with_capacity(MAX_INPUTS);
        for candidate in &self.candidates {
            if let Some(input) = input(candidate, &self.clients, &self.own) {
                if inputs.len() == MAX_INPUTS {
                    return Err(UNAVAILABLE);
                }
                inputs.push(input);
            }
        }
        inputs.sort_by_key(|v: &Input| v.index);
        resolve_monitors(&mut inputs, &self.monitors)?;
        self.candidates.clear();
        Ok(inputs)
    }
}
struct Enumeration {
    pa: &'static Pulse,
    /// Streams, sinks and clients.
    operations: [*mut pulse::pa_operation; 3],
    listing: Box<Listing>,
    started: Instant,
}

fn resolve_monitors(inputs: &mut [Input], monitors: &[(u32, CString)]) -> Result<(), &'static str> {
    for input in inputs {
        input.monitor = monitors
            .iter()
            .find_map(|(sink, monitor)| (*sink == input.sink).then(|| monitor.clone()));
        if input.monitor.is_none() {
            return Err(UNAVAILABLE);
        }
    }
    Ok(())
}

impl Enumeration {
    fn start(native: &Native, own: &OwnApplication) -> Result<Self, &'static str> {
        let pa = native.pa;
        let mut enumeration = Self {
            pa,
            operations: [null_mut(); 3],
            listing: Box::new(Listing::new(pa, own)),
            started: Instant::now(),
        };
        let data = (&mut *enumeration.listing as *mut Listing).cast();
        // SAFETY: the context is connected and owned by this thread. The callbacks' data is
        // the boxed Listing, whose address is stable and which lives until Drop has cancelled
        // and released every operation (also those already started when a later one fails);
        // the callbacks run only inside this thread's main loop dispatch, never while Rust
        // code reads the Listing.
        enumeration.operations = unsafe {
            [
                (pa.pa_context_get_sink_input_info_list)(native.context, Some(listed_input), data),
                (pa.pa_context_get_sink_info_list)(native.context, Some(listed_sink), data),
                (pa.pa_context_get_client_info_list)(native.context, Some(listed_client), data),
            ]
        };
        if enumeration
            .operations
            .iter()
            .any(|operation| operation.is_null())
        {
            return Err(UNAVAILABLE);
        }
        Ok(enumeration)
    }
    fn take(&mut self) -> Result<Option<Vec<Input>>, &'static str> {
        let listing = &mut self.listing;
        if listing.failed || self.started.elapsed() > TIMEOUT {
            return Err(UNAVAILABLE);
        }
        if !listing.inputs_done || !listing.sinks_done || !listing.clients_done {
            return Ok(None);
        }
        listing.inputs().map(Some)
    }
}
impl Drop for Enumeration {
    fn drop(&mut self) {
        // SAFETY: each non-null operation was returned by libpulse and is released exactly
        // once here. Cancelling it first means its callback can no longer run, so the
        // Listing it points to may be freed right after.
        unsafe {
            for operation in self.operations {
                if !operation.is_null() {
                    (self.pa.pa_operation_cancel)(operation);
                    (self.pa.pa_operation_unref)(operation);
                }
            }
        }
    }
}

/// Recovers a callback's Listing.
///
/// SAFETY: `data` is the boxed Listing an Enumeration registered with this callback; it is
/// alive (Enumeration cancels its operations before freeing it), and nothing else uses it
/// while libpulse runs the callback on the capture thread.
unsafe fn listing<'a>(data: *mut c_void) -> &'a mut Listing {
    // SAFETY: as the caller guarantees.
    unsafe { &mut *data.cast::<Listing>() }
}

extern "C" fn listed_input(
    _: *mut pulse::pa_context,
    info: *const pulse::pa_sink_input_info,
    eol: i32,
    data: *mut c_void,
) {
    // SAFETY: registered by Enumeration::start with its Listing (see `listing`).
    let result = unsafe { listing(data) };
    if eol != 0 {
        result.failed |= eol < 0;
        result.inputs_done = true;
        return;
    }
    result.seen_inputs = result.seen_inputs.saturating_add(1);
    if result.seen_inputs > MAX_LISTED || info.is_null() {
        result.failed = true;
        return;
    }
    // SAFETY: libpulse keeps `info` (checked non-null) and its proplist valid for the
    // duration of this callback; everything kept is copied.
    if let Some(candidate) = unsafe { candidate(result.pa, &*info) } {
        result.candidates.push(candidate);
    }
}

extern "C" fn listed_sink(
    _: *mut pulse::pa_context,
    info: *const pulse::pa_sink_info,
    eol: i32,
    data: *mut c_void,
) {
    // SAFETY: registered by Enumeration::start with its Listing (see `listing`).
    let result = unsafe { listing(data) };
    if eol != 0 {
        result.failed |= eol < 0;
        result.monitors.sort_by_key(|v| v.0);
        result.sinks_done = true;
        return;
    }
    result.seen_sinks = result.seen_sinks.saturating_add(1);
    if result.seen_sinks > MAX_LISTED || info.is_null() {
        result.failed = true;
        return;
    }
    // SAFETY: libpulse keeps `info` (checked non-null) and its monitor name valid for the
    // duration of this callback. The name is copied (bounded), because
    // pa_stream_connect_record uses it after the listing has completed.
    let info = unsafe { &*info };
    if info.index == pulse::PA_INVALID_INDEX || info.monitor_source_name.is_null() {
        return;
    }
    // SAFETY: checked non-null above; libpulse's strings are NUL-terminated.
    let monitor = unsafe { CStr::from_ptr(info.monitor_source_name) };
    if monitor.to_bytes().is_empty() || monitor.to_bytes().len() > 256 {
        return;
    }
    if result.monitors.len() == MAX_LISTED {
        result.failed = true;
    } else {
        result.monitors.push((info.index, monitor.to_owned()));
    }
}

extern "C" fn listed_client(
    _: *mut pulse::pa_context,
    info: *const pulse::pa_client_info,
    eol: i32,
    data: *mut c_void,
) {
    // SAFETY: registered by Enumeration::start with its Listing (see `listing`).
    let result = unsafe { listing(data) };
    if eol != 0 {
        result.failed |= eol < 0;
        result.clients_done = true;
        return;
    }
    // Past the bound a client stays unknown, and a stream that relies on it is left out.
    if info.is_null() || result.clients.len() == MAX_LISTED {
        return;
    }
    // SAFETY: libpulse keeps `info` (checked non-null) and its proplist valid for the
    // duration of this callback; everything kept is copied.
    let info = unsafe { &*info };
    if info.index != pulse::PA_INVALID_INDEX {
        // SAFETY: as above, for the proplist.
        let identity = unsafe { Identity::read(result.pa, info.proplist) };
        result.clients.push((info.index, identity));
    }
}

#[derive(Default)]
struct Events {
    revision: Cell<u64>,
    subscribed: Cell<Option<bool>>,
}

/// The connection to the sound server: libpulse's main loop and context, owned by the
/// capture thread (raw pointers keep it from being sent elsewhere).
struct Native {
    pa: &'static Pulse,
    mainloop: *mut pulse::pa_mainloop,
    context: *mut pulse::pa_context,
    subscription: *mut pulse::pa_operation,
    events: Box<Events>,
    /// Streams dropped while still connecting (see `Capture`'s Drop), disconnected by
    /// `close_connected` once the server has made them.
    closing: std::rc::Rc<RefCell<Vec<*mut pulse::pa_stream>>>,
}
impl Native {
    fn new() -> Result<Self, &'static str> {
        let pa = pulse::library()?;
        let mut native = Self {
            pa,
            mainloop: null_mut(),
            context: null_mut(),
            subscription: null_mut(),
            events: Box::default(),
            closing: Default::default(),
        };
        // SAFETY: the main loop and context are created here and owned by `native`, whose
        // Drop releases them, also when set-up stops half-way. The context name is
        // NUL-terminated, and libpulse keeps no reference to it. NOAUTOSPAWN: no sound server
        // is started for this connection. The subscription callback's data is the boxed
        // Events, which Drop detaches before freeing.
        unsafe {
            native.mainloop = (pa.pa_mainloop_new)();
            if native.mainloop.is_null() {
                return Err(UNAVAILABLE);
            }
            native.context = (pa.pa_context_new)(
                (pa.pa_mainloop_get_api)(native.mainloop),
                c"RustCord".as_ptr(),
            );
            if native.context.is_null()
                || (pa.pa_context_connect)(
                    native.context,
                    null(),
                    pulse::PA_CONTEXT_NOAUTOSPAWN,
                    null(),
                ) < 0
            {
                return Err(UNAVAILABLE);
            }
            (pa.pa_context_set_subscribe_callback)(
                native.context,
                Some(changed),
                (&mut *native.events as *mut Events).cast(),
            );
        }
        Ok(native)
    }
    /// Wait up to `timeout_ms` for the server, and run the callbacks its messages bring.
    /// `pa_mainloop_prepare` takes microseconds: passing milliseconds straight through would
    /// poll a thousand times too often and spin the worker.
    fn poll(&mut self, timeout_ms: i32) -> Result<pulse::pa_context_state_t, &'static str> {
        let timeout_us = timeout_ms.saturating_mul(1000);
        let pa = self.pa;
        // SAFETY: the main loop and context are alive and owned by this thread; this is the
        // only place callbacks run, and no Rust reference to their data is held across it.
        unsafe {
            if (pa.pa_mainloop_prepare)(self.mainloop, timeout_us) < 0
                || (pa.pa_mainloop_poll)(self.mainloop) < 0
                || (pa.pa_mainloop_dispatch)(self.mainloop) < 0
            {
                return Err(UNAVAILABLE);
            }
            Ok((pa.pa_context_get_state)(self.context))
        }
    }
    fn subscribe(&mut self) -> Result<(), &'static str> {
        if self.subscription.is_null() {
            // SAFETY: the context is connected (READY). The callback's data is the boxed
            // Events, which Drop frees only after cancelling this operation.
            self.subscription = unsafe {
                (self.pa.pa_context_subscribe)(
                    self.context,
                    pulse::PA_SUBSCRIPTION_MASK_SINK_INPUT,
                    Some(subscribed),
                    (&mut *self.events as *mut Events).cast(),
                )
            };
            if self.subscription.is_null() {
                return Err(UNAVAILABLE);
            }
        }
        Ok(())
    }
}
impl Native {
    /// Disconnects the streams dropped while they were still connecting, now that the
    /// server has made them (or released them, when they failed). Cheap with none waiting.
    fn close_connected(&self) {
        let pa = self.pa;
        self.closing.borrow_mut().retain(|&stream| {
            // SAFETY: each stream in `closing` still holds the reference its Capture handed
            // over, released here exactly once, and the context is alive (Native's own).
            unsafe {
                match (pa.pa_stream_get_state)(stream) {
                    pulse::PA_STREAM_CREATING => return true,
                    pulse::PA_STREAM_READY => {
                        (pa.pa_stream_disconnect)(stream);
                    }
                    _ => {}
                }
                (pa.pa_stream_unref)(stream);
            }
            false
        });
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        let pa = self.pa;
        // SAFETY: the worker drops every stream and enumeration before this; the streams
        // still connecting were handed to `closing`, released here before the context
        // goes. Each handle is released once, callbacks are cancelled and detached before
        // their data (Events) is freed, and the main loop goes last, after the context that
        // uses it.
        unsafe {
            for stream in self.closing.borrow_mut().drain(..) {
                if (pa.pa_stream_get_state)(stream) == pulse::PA_STREAM_READY {
                    (pa.pa_stream_disconnect)(stream);
                }
                (pa.pa_stream_unref)(stream);
            }
            if !self.subscription.is_null() {
                (pa.pa_operation_cancel)(self.subscription);
                (pa.pa_operation_unref)(self.subscription);
            }
            if !self.context.is_null() {
                (pa.pa_context_set_subscribe_callback)(self.context, None, null_mut());
                (pa.pa_context_disconnect)(self.context);
                (pa.pa_context_unref)(self.context);
            }
            if !self.mainloop.is_null() {
                (pa.pa_mainloop_free)(self.mainloop);
            }
        }
    }
}
extern "C" fn changed(
    _: *mut pulse::pa_context,
    _: pulse::pa_subscription_event_type_t,
    _: u32,
    data: *mut c_void,
) {
    // SAFETY: `data` is Native's boxed Events, alive until Native detaches this callback.
    let events = unsafe { &*data.cast::<Events>() };
    events.revision.set(events.revision.get().wrapping_add(1));
}
extern "C" fn subscribed(_: *mut pulse::pa_context, ok: i32, data: *mut c_void) {
    // SAFETY: `data` is Native's boxed Events, alive until Native cancels this operation.
    unsafe { &*data.cast::<Events>() }
        .subscribed
        .set(Some(ok != 0));
}

/// One application's playback, recorded through its sink's monitor.
struct Capture {
    pa: &'static Pulse,
    stream: *mut pulse::pa_stream,
    /// Native's list of streams to disconnect once made (see Drop).
    closing: std::rc::Rc<RefCell<Vec<*mut pulse::pa_stream>>>,
    pending: Pending,
    input: Input,
    /// When this attachment was made, to bound how long it may take to connect.
    started: Instant,
    /// Set once a later listing showed the same application still holding this index, so the
    /// index cannot have been recycled under the attachment.
    verified: bool,
}
impl Capture {
    fn start(native: &Native, input: Input, epoch: u64) -> Result<Self, &'static str> {
        if input.index == pulse::PA_INVALID_INDEX
            || input.sink == pulse::PA_INVALID_INDEX
            || input.monitor.is_none()
        {
            return Err(UNAVAILABLE);
        }
        let pa = native.pa;
        let spec = pulse::pa_sample_spec {
            format: pulse::PA_SAMPLE_FLOAT32LE,
            channels: 2,
            rate: 48_000,
        };
        // SAFETY: the context is connected and outlives every Capture (the worker drops them
        // first). libpulse copies the name and the sample spec, and a null channel map asks
        // for stereo's default. The returned stream is owned by the Capture made right below,
        // whose Drop releases it on every later path.
        let stream = unsafe {
            (pa.pa_stream_new)(
                native.context,
                c"RustCord shared audio".as_ptr(),
                &spec,
                null(),
            )
        };
        if stream.is_null() {
            return Err(UNAVAILABLE);
        }
        let capture = Self {
            pa,
            stream,
            closing: native.closing.clone(),
            pending: Pending::new(epoch),
            input,
            started: Instant::now(),
            verified: false,
        };
        let attr = pulse::pa_buffer_attr {
            maxlength: (MAX_AUDIO_SAMPLES * 4) as u32,
            fragsize: (FRAME_SAMPLES * 4) as u32,
            tlength: u32::MAX,
            prebuf: u32::MAX,
            minreq: u32::MAX,
        };
        // Owned by the capture, so the name outlives the connection it names.
        let monitor = capture
            .input
            .monitor
            .as_deref()
            .ok_or(UNAVAILABLE)?
            .as_ptr();
        // Pulse requires the sink's monitor source before it can isolate one sink input.
        // DONT_MOVE forbids policy/device fallback to a microphone or another monitor.
        // SAFETY: a new, unconnected stream; the monitor name is NUL-terminated and
        // libpulse copies it and the buffer attributes. The monitor stream is set BEFORE
        // connecting, and a failure returns without retrying a default source, so there is
        // no fallback to a microphone or to the whole output.
        unsafe {
            if (pa.pa_stream_set_monitor_stream)(stream, capture.input.index) < 0
                || (pa.pa_stream_connect_record)(
                    stream,
                    monitor,
                    &attr,
                    pulse::PA_STREAM_DONT_MOVE | pulse::PA_STREAM_ADJUST_LATENCY,
                ) < 0
            {
                return Err(UNAVAILABLE);
            }
        }
        Ok(capture)
    }
    fn state(&self) -> pulse::pa_stream_state_t {
        // SAFETY: the stream is owned by self and alive until Drop.
        unsafe { (self.pa.pa_stream_get_state)(self.stream) }
    }
    fn read(&mut self) -> Result<(), &'static str> {
        let pa = self.pa;
        // SAFETY: the stream is owned by self and READY. The buffer attributes and peeked
        // samples it returns are borrowed from it until the next call on it: they are checked
        // (null, length, alignment) before a slice is made, and copied into `pending` before
        // pa_stream_drop releases them.
        unsafe {
            let attr = (pa.pa_stream_get_buffer_attr)(self.stream);
            if (pa.pa_stream_get_monitor_stream)(self.stream) != self.input.index
                || attr.is_null()
                || (*attr).maxlength as usize > MAX_AUDIO_SAMPLES * 4
            {
                return Err(UNAVAILABLE);
            }
            for _ in 0..4 {
                let mut data = null();
                let mut size = 0;
                if (pa.pa_stream_peek)(self.stream, &mut data, &mut size) < 0 {
                    return Err(UNAVAILABLE);
                }
                if size == 0 {
                    break;
                }
                if size > MAX_AUDIO_SAMPLES * 4 || !size.is_multiple_of(8) {
                    return Err(UNAVAILABLE);
                }
                if data.is_null() {
                    self.pending.hole(size)?;
                } else {
                    self.pending
                        .push(std::slice::from_raw_parts(data.cast::<u8>(), size))?;
                }
                if (pa.pa_stream_drop)(self.stream) < 0 {
                    return Err(UNAVAILABLE);
                }
            }
            Ok(())
        }
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        // SAFETY: the stream is owned by self and released once (here, or by Native once it
        // is made); its context is still alive (Native is dropped after every Capture).
        unsafe {
            // Still connecting, a stream can't be disconnected yet (libpulse refuses until
            // the server has made it), and would then record for nobody until the share
            // ends: Native disconnects it once it's made.
            if (self.pa.pa_stream_get_state)(self.stream) == pulse::PA_STREAM_CREATING {
                self.closing.borrow_mut().push(self.stream);
                return;
            }
            (self.pa.pa_stream_disconnect)(self.stream);
            (self.pa.pa_stream_unref)(self.stream);
        }
    }
}

struct Pending {
    samples: VecDeque<f32>,
    epoch: u64,
}
impl Pending {
    fn new(epoch: u64) -> Self {
        Self {
            samples: VecDeque::with_capacity(MAX_AUDIO_SAMPLES),
            epoch,
        }
    }
    fn reserve(&mut self, bytes: usize) -> Result<usize, &'static str> {
        if bytes > MAX_AUDIO_SAMPLES * 4 || !bytes.is_multiple_of(8) {
            return Err(UNAVAILABLE);
        }
        let samples = bytes / 4;
        let excess = (self.samples.len() + samples).saturating_sub(MAX_AUDIO_SAMPLES);
        self.samples.drain(..excess);
        Ok(samples)
    }
    fn hole(&mut self, bytes: usize) -> Result<(), &'static str> {
        let samples = self.reserve(bytes)?;
        self.samples.extend(std::iter::repeat_n(0.0, samples));
        Ok(())
    }
    fn push(&mut self, bytes: &[u8]) -> Result<(), &'static str> {
        self.reserve(bytes.len())?;
        self.samples
            .extend(bytes.as_chunks::<4>().0.iter().map(|b| {
                let value = f32::from_le_bytes(*b);
                if value.is_finite() {
                    value.clamp(-1.0, 1.0)
                } else {
                    0.0
                }
            }));
        Ok(())
    }
    fn mix(&mut self, output: &mut [f32; FRAME_SAMPLES], epoch: u64) {
        if self.epoch != epoch {
            self.samples.clear();
            return;
        }
        for out in output {
            *out += self.samples.pop_front().unwrap_or(0.0);
        }
    }
}

fn run(
    send: tokio::sync::mpsc::Sender<AudioChunk>,
    ended: &dyn Fn() -> bool,
    ready: &AtomicBool,
    epoch: &AtomicU64,
) -> Result<(), &'static str> {
    let own = OwnApplication::current()?;
    // Dropped last: every Enumeration and Capture below is gone before the connection.
    let mut native = Native::new()?;
    let mut listing: Option<Enumeration> = None;
    let mut captures: Vec<Capture> = Vec::new();
    // Applications whose monitor was refused. Their audio is dropped, not the share.
    let mut excluded: Vec<Input> = Vec::new();
    let mut active_epoch = epoch.load(Ordering::Acquire);
    let mut active_revision = native.events.revision.get();
    let mut choice_revision = CHOICE_REVISION.load(Ordering::Acquire);
    let mut chosen = choice();
    let started = Instant::now();
    let mut next_listing = started;
    let mut listed_at = started;
    let mut last_tick = started;
    while !ended() && !send.is_closed() {
        // Mixing advances a fixed cadence instead of accumulating scheduler delay. A late
        // tick catches up one frame per dispatch; >=100 ms stalls discard queued samples.
        // With nothing to mix, the loop waits for the server or the next listing instead,
        // and while nobody watches (nothing is captured then) it only checks back now and then.
        let wait = if !ready.load(Ordering::Acquire) {
            IDLE_POLL
        } else if captures.iter().any(|capture| capture.verified) {
            TICK.saturating_sub(last_tick.elapsed())
        } else {
            next_listing
                .saturating_duration_since(Instant::now())
                .clamp(TICK, IDLE_POLL)
        };
        let timeout_ms = wait.as_micros().div_ceil(1000) as i32;
        match native.poll(timeout_ms)? {
            pulse::PA_CONTEXT_READY => native.close_connected(),
            pulse::PA_CONTEXT_FAILED | pulse::PA_CONTEXT_TERMINATED => return Err(UNAVAILABLE),
            _ if started.elapsed() > TIMEOUT => return Err(UNAVAILABLE),
            _ => continue,
        }
        native.subscribe()?;
        match native.events.subscribed.get() {
            Some(true) => {}
            Some(false) => return Err(UNAVAILABLE),
            None if started.elapsed() > TIMEOUT => return Err(UNAVAILABLE),
            None => continue,
        }
        // An encryption transition, or a share that is no longer secure, must drop every
        // captured sample: queued audio belongs to the generation that produced it.
        let current_epoch = epoch.load(Ordering::Acquire);
        if !ready.load(Ordering::Acquire) || current_epoch != active_epoch {
            captures.clear();
            listing = None;
            active_epoch = current_epoch;
            next_listing = Instant::now();
        }
        // A reported roster change only brings the next listing forward (no sooner than
        // LISTING_SOON after the last). It never tears down a running attachment, because
        // these reports arrive continuously on some servers and rebuilding for each one
        // would never finish confirming anything.
        let current_revision = native.events.revision.get();
        if current_revision != active_revision {
            active_revision = current_revision;
            next_listing = next_listing.min(listed_at + LISTING_SOON);
        }
        // Another choice of applications: those left out stop being captured now, and the
        // next listing (at once) attaches those added.
        let current_choice = CHOICE_REVISION.load(Ordering::Acquire);
        if current_choice != choice_revision {
            choice_revision = current_choice;
            chosen = choice();
            captures.retain(|capture| included(chosen.as_deref(), &capture.input));
            next_listing = Instant::now();
        }
        // Coalesce events while one bounded request completes. Do not accumulate callbacks.
        if let Some(request) = listing.as_mut()
            && let Some(inputs) = request.take()?
        {
            listing = None;
            if ready.load(Ordering::Acquire) {
                let inputs: Vec<Input> = inputs
                    .into_iter()
                    .filter(|input| included(chosen.as_deref(), input) && !excluded.contains(input))
                    .collect();
                // Applications that stopped, and indices that now belong to someone else.
                captures.retain(|capture| inputs.contains(&capture.input));
                // Listed again under the same identity, so the index cannot have been
                // recycled under the attachment: the same guarantee the paired listing gave.
                for capture in &mut captures {
                    if !capture.verified && capture.state() == pulse::PA_STREAM_READY {
                        capture.verified = true;
                    }
                }
                for input in inputs {
                    if captures.len() >= MAX_INPUTS
                        || captures.iter().any(|capture| capture.input == input)
                    {
                        continue;
                    }
                    // One application refusing to be captured must not cost the others.
                    match Capture::start(&native, input.clone(), active_epoch) {
                        Ok(capture) => captures.push(capture),
                        Err(_) => exclude(&mut excluded, input),
                    }
                }
            }
        }
        if !ready.load(Ordering::Acquire) {
            continue;
        }
        // An attachment that failed, or that never connected, names an index its application
        // has already replaced. Retry from the next listing rather than excluding the
        // application, whose new stream is listed under a new index.
        let before = captures.len();
        captures.retain(|capture| {
            let state = capture.state();
            !matches!(state, pulse::PA_STREAM_FAILED | pulse::PA_STREAM_TERMINATED)
                && (state == pulse::PA_STREAM_READY || capture.started.elapsed() <= CONNECT)
        });
        if captures.len() != before {
            next_listing = Instant::now();
        }
        if listing.is_none() && Instant::now() >= next_listing {
            listing = Some(Enumeration::start(&native, &own)?);
            listed_at = Instant::now();
            next_listing = listed_at + LISTING;
        }
        if !captures.iter().any(|capture| capture.verified) || last_tick.elapsed() < TICK {
            continue;
        }
        let stalled = last_tick.elapsed() >= Duration::from_millis(100);
        last_tick = if stalled {
            Instant::now()
        } else {
            last_tick + TICK
        };
        let mut mixed = [0.0; FRAME_SAMPLES];
        captures.retain_mut(|capture| {
            if !capture.verified || capture.state() != pulse::PA_STREAM_READY {
                return true;
            }
            // Validation failures need not change Pulse's READY state. Retire the attachment
            // explicitly so the next listing can reconnect it without retaining stale PCM.
            if capture.read().is_err() {
                next_listing = Instant::now();
                return false;
            }
            if stalled {
                capture.pending.samples.clear();
            }
            capture.pending.mix(&mut mixed, active_epoch);
            true
        });
        if ready.load(Ordering::Acquire)
            && epoch.load(Ordering::Acquire) == active_epoch
            && !ended()
            && let Ok(permit) = send.try_reserve()
        {
            permit.send(AudioChunk {
                samples: mixed.into_iter().map(|v| v.clamp(-1.0, 1.0)).collect(),
                epoch: active_epoch,
            });
        }
    }
    // Streams and listings first, then the connection.
    drop(captures);
    drop(listing);
    drop(native);
    Ok(())
}

/// Drops one application's audio after its monitor was refused, keeping the rest of the
/// share. The list is bounded, so a machine that keeps refusing simply ends up sharing no
/// audio rather than no screen.
fn exclude(excluded: &mut Vec<Input>, input: Input) {
    if excluded.len() < MAX_INPUTS && !excluded.contains(&input) {
        excluded.push(input);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records this desktop's other applications for 3 s; run it by hand while something
    /// plays: `cargo test -p voice --lib -- --ignored --nocapture records_what_plays`
    #[test]
    #[ignore]
    fn records_what_plays_on_this_desktop() {
        let (send, mut chunks) = tokio::sync::mpsc::channel(512);
        let ready = Arc::new(AtomicBool::new(true));
        let epoch = Arc::new(AtomicU64::new(0));
        let worker = Worker::start(send, Arc::new(AtomicBool::new(false)), ready, epoch).unwrap();
        std::thread::sleep(Duration::from_secs(3));
        drop(worker);
        let (mut count, mut peak) = (0, 0f32);
        while let Ok(chunk) = chunks.try_recv() {
            count += 1;
            peak = chunk.samples.iter().fold(peak, |peak, v| peak.max(v.abs()));
        }
        eprintln!("{count} chunks of 10 ms, peak {peak:.3}");
        assert!(count > 0, "nothing was captured");
    }

    /// libpulse's property-list functions, for building test metadata (loaded like the
    /// capture's; the CI machines have libpulse installed).
    struct Proplists {
        new: unsafe extern "C" fn() -> *mut pulse::pa_proplist,
        sets: unsafe extern "C" fn(
            *mut pulse::pa_proplist,
            *const std::ffi::c_char,
            *const std::ffi::c_char,
        ) -> i32,
        free: unsafe extern "C" fn(*mut pulse::pa_proplist),
        _library: libloading::Library,
    }
    impl Proplists {
        fn load() -> Self {
            // SAFETY: the signatures are those of libpulse's headers for these functions; the
            // library is kept alive in the struct with the copied pointers.
            unsafe {
                let library = libloading::Library::new("libpulse.so.0").expect("libpulse");
                let new = *library
                    .get::<unsafe extern "C" fn() -> *mut pulse::pa_proplist>(b"pa_proplist_new\0")
                    .unwrap();
                let sets = *library
                    .get::<unsafe extern "C" fn(
                        *mut pulse::pa_proplist,
                        *const std::ffi::c_char,
                        *const std::ffi::c_char,
                    ) -> i32>(b"pa_proplist_sets\0")
                    .unwrap();
                let free = *library
                    .get::<unsafe extern "C" fn(*mut pulse::pa_proplist)>(b"pa_proplist_free\0")
                    .unwrap();
                Self {
                    new,
                    sets,
                    free,
                    _library: library,
                }
            }
        }
    }

    /// Device-free: synthetic Pulse metadata only, never a server or a device.
    #[test]
    fn application_isolation_and_bounded_stereo_mix() {
        let own = OwnApplication {
            pid: 42,
            binary: "rustcord".into(),
        };
        assert!(!own.allows(Some("42"), Some("renamed-client"), None, None));
        assert!(!own.allows(Some("999"), Some("rustcord"), None, None));
        assert!(!own.allows(
            Some("999"),
            Some("other"),
            Some("ALSA plug-in [rustcord]"),
            None
        ));
        assert!(!own.allows(Some("999"), Some("other"), None, Some("RustCord")));
        assert!(!own.allows(None, Some("game"), None, None));
        assert!(!own.allows(Some("123"), None, None, None));
        assert!(own.allows(Some("123"), Some("game"), None, None));
        let pa = pulse::library().expect("libpulse");
        let proplists = Proplists::load();
        // SAFETY: pa_sink_input_info, pa_sink_info and pa_client_info consist of C
        // integers/enums/pointers for which zero is valid; the proplists are owned here and
        // freed after every callback that borrows them.
        unsafe {
            let props = (proplists.new)();
            let client_props = (proplists.new)();
            assert!(!props.is_null() && !client_props.is_null());
            let set = |props, key: &CStr, value: &CStr| {
                assert_eq!((proplists.sets)(props, key.as_ptr(), value.as_ptr()), 0);
            };
            let listed = |list: &mut Listing, info: &pulse::pa_sink_input_info| {
                listed_input(null_mut(), info, 0, (list as *mut Listing).cast());
            };
            let mut sink: pulse::pa_sink_info = std::mem::zeroed();
            sink.index = 2;
            sink.monitor_source_name = c"game-output.monitor".as_ptr();
            let new_list = || {
                let mut list = Listing::new(pa, &own);
                listed_sink(null_mut(), &sink, 0, (&mut list as *mut Listing).cast());
                list
            };
            // A PulseAudio client's stream names its own process.
            set(props, c"application.process.id", c"123");
            set(props, c"application.process.binary", c"game");
            let mut info: pulse::pa_sink_input_info = std::mem::zeroed();
            info.index = 7;
            info.client = 4;
            info.sink = 2;
            info.proplist = props;
            let mut list = new_list();
            listed(&mut list, &info);
            let inputs = list.inputs().unwrap();
            assert_eq!(inputs.len(), 1);
            assert_eq!(inputs[0].monitor.as_deref(), Some(c"game-output.monitor"));
            assert_eq!(inputs[0].name, "game", "without a name, the binary's");
            let selected = inputs[0].clone();
            // A new RustCord playback stream reusing a former game index is never admitted.
            set(props, c"application.process.binary", c"rustcord");
            let mut list = new_list();
            listed(&mut list, &info);
            assert!(list.inputs().unwrap().is_empty());
            set(props, c"application.process.binary", c"game");
            info.client = 5;
            let mut list = new_list();
            listed(&mut list, &info);
            assert_ne!(
                list.inputs().unwrap()[0],
                selected,
                "post-attachment identity must detect index reuse"
            );
            info.index = pulse::PA_INVALID_INDEX;
            assert!(
                candidate(pa, &info).is_none(),
                "invalid monitor index would reset isolation"
            );
            info.index = 7;
            info.sink = pulse::PA_INVALID_INDEX;
            assert!(candidate(pa, &info).is_none());
            info.sink = 2;
            // A native PipeWire stream (Spotify's) names only the application; its client
            // names the process.
            let native = (proplists.new)();
            set(native, c"application.name", c"Spotify");
            let mut stream: pulse::pa_sink_input_info = std::mem::zeroed();
            stream.index = 11;
            stream.client = 9;
            stream.sink = 2;
            stream.proplist = native;
            set(client_props, c"application.process.id", c"2377");
            set(client_props, c"application.process.binary", c"soloist");
            let mut client: pulse::pa_client_info = std::mem::zeroed();
            client.index = 9;
            client.proplist = client_props;
            let mut list = new_list();
            listed(&mut list, &stream);
            assert!(
                list.inputs().unwrap().is_empty(),
                "a stream whose client is unknown is left out"
            );
            let mut list = new_list();
            listed(&mut list, &stream);
            listed_client(null_mut(), &client, 0, (&mut list as *mut Listing).cast());
            let inputs = list.inputs().unwrap();
            assert_eq!(
                (
                    inputs[0].pid,
                    inputs[0].binary.as_str(),
                    inputs[0].name.as_str()
                ),
                (2377, "soloist", "Spotify")
            );
            // Only the chosen applications are shared; no choice shares them all.
            let chosen = vec!["Firefox".to_owned(), "Spotify".to_owned()];
            assert!(included(None, &inputs[0]));
            assert!(included(Some(&chosen[..]), &inputs[0]));
            assert!(!included(Some(&chosen[..1]), &inputs[0]));
            assert!(!included(Some(&[][..]), &inputs[0]));
            // RustCord's own playback through ALSA: the same shape, from RustCord's process.
            set(native, c"application.name", c"PipeWire ALSA [rustcord]");
            set(client_props, c"application.process.id", c"42");
            set(client_props, c"application.process.binary", c"rustcord");
            let mut list = new_list();
            listed(&mut list, &stream);
            listed_client(null_mut(), &client, 0, (&mut list as *mut Listing).cast());
            assert!(list.inputs().unwrap().is_empty());
            set(native, c"application.name", c"Renamed");
            let mut list = new_list();
            listed(&mut list, &stream);
            listed_client(null_mut(), &client, 0, (&mut list as *mut Listing).cast());
            assert!(list.inputs().unwrap().is_empty());
            // More applications than can be mixed end the listing.
            let mut list = new_list();
            for index in 0..=MAX_INPUTS as u32 {
                info.index = 100 + index;
                listed(&mut list, &info);
            }
            assert!(list.inputs().is_err());
            let mut missing = vec![Input {
                index: 9,
                client: 1,
                sink: 99,
                pid: 123,
                binary: "game".into(),
                name: "game".into(),
                serial: None,
                monitor: None,
            }];
            assert!(resolve_monitors(&mut missing, &new_list().monitors).is_err());
            (proplists.free)(native);
            (proplists.free)(client_props);
            (proplists.free)(props);
        }
        let mut first = Pending::new(0);
        let mut second = Pending::new(0);
        let bytes = [0.25f32.to_le_bytes(), 0.5f32.to_le_bytes()]
            .concat()
            .repeat(FRAME_SAMPLES / 2);
        first.push(&bytes).unwrap();
        second.push(&bytes).unwrap();
        let mut mixed = [0.0; FRAME_SAMPLES];
        first.mix(&mut mixed, 0);
        second.mix(&mut mixed, 0);
        assert_eq!(&mixed[..4], &[0.5, 1.0, 0.5, 1.0]);
        for _ in 0..20 {
            first.push(&bytes).unwrap();
        }
        assert_eq!(first.samples.len(), MAX_AUDIO_SAMPLES);
        let mut after_rekey = [0.0; FRAME_SAMPLES];
        first.mix(&mut after_rekey, 1);
        assert!(first.samples.is_empty());
        assert!(after_rekey.iter().all(|v| *v == 0.0));
        assert!(first.hole(MAX_AUDIO_SAMPLES * 4 + 8).is_err());
        assert!(first.push(&[0; 7]).is_err());
        first.samples.clear();
        first
            .push(&[f32::NAN.to_le_bytes(), 4.0f32.to_le_bytes()].concat())
            .unwrap();
        assert_eq!(
            first.samples.iter().copied().collect::<Vec<_>>(),
            [0.0, 1.0]
        );
    }
}
